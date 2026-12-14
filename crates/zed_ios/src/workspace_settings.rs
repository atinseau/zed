use super::*;
use std::{
    cell::Cell,
    collections::HashSet,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Default)]
struct SettingsWriter {
    sequence: Cell<u64>,
    committed: Arc<Mutex<u64>>,
}

struct WriteTicket {
    sequence: u64,
    committed: Arc<Mutex<u64>>,
}

impl SettingsWriter {
    fn ticket(&self) -> WriteTicket {
        let sequence = self.sequence.get() + 1;
        self.sequence.set(sequence);
        WriteTicket {
            sequence,
            committed: self.committed.clone(),
        }
    }
}

impl WriteTicket {
    // A delayed session checkpoint must never replace a newer trust or theme
    // decision. Only successful writes supersede previously queued snapshots.
    fn write(self, persist: impl FnOnce() -> Result<()>) -> Result<()> {
        let mut committed = self
            .committed
            .lock()
            .map_err(|_| anyhow::anyhow!("Réglages indisponibles"))?;
        if self.sequence > *committed {
            persist()?;
            *committed = self.sequence;
        }
        Ok(())
    }
}

pub(super) struct ProfileWrite {
    ticket: WriteTicket,
    candidate: Settings,
}

impl ProfileWrite {
    pub(super) fn write(self, persist: impl FnOnce(&Settings) -> Result<()>) -> Result<Settings> {
        self.ticket.write(|| persist(&self.candidate))?;
        Ok(self.candidate)
    }
}

// Keep the write barrier on the settings object so theme changes, session
// checkpoints and profile updates all honor the same startup failure.
#[derive(Default)]
pub(super) struct WorkspaceSettings {
    writer: SettingsWriter,
    changing_profile: bool,
    checkpoint_deferred: bool,
    checkpoint: Option<gpui::Task<()>>,
    values: Settings,
    pub(super) readable: bool,
}

impl std::ops::Deref for WorkspaceSettings {
    type Target = Settings;
    fn deref(&self) -> &Settings {
        &self.values
    }
}
impl std::ops::DerefMut for WorkspaceSettings {
    fn deref_mut(&mut self) -> &mut Settings {
        &mut self.values
    }
}

impl WorkspaceSettings {
    pub(super) fn load() -> Result<Self> {
        // Path::exists also returns false for access errors and dangling links.
        match std::fs::symlink_metadata(storage::settings_path()) {
            Ok(metadata) => ensure!(metadata.is_file(), "Fichier de réglages non valide"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let mut values = Settings::load()?;
        values.migrate_recents();
        Ok(Self {
            values,
            readable: true,
            ..Default::default()
        })
    }
    pub(super) fn require_readable(&self) -> Result<()> {
        ensure!(
            self.readable,
            "Réglages illisibles · Restaurez le fichier et relancez Zed pour réactiver SSH et la sauvegarde des réglages"
        );
        Ok(())
    }
    pub(super) fn snapshot(&self) -> Settings {
        Settings {
            servers: self.servers.clone(),
            pins: self.pins.clone(),
            recent: self.recent.clone(),
            open_tabs: self.open_tabs.clone(),
            layout: self.layout.clone(),
            ssh_sessions: self.ssh_sessions.clone(),
            recent_projects: self.recent_projects.clone(),
            recents_initialized: self.recents_initialized,
            python_toolchains: self.python_toolchains.clone(),
            bookmarks: self.bookmarks.clone(),
            editor_theme: self.editor_theme.clone(),
            git_diff_base: self.git_diff_base,
            git_panel: self.git_panel,
            agent_endpoint: self.agent_endpoint.clone(),
            agent_model: self.agent_model.clone(),
            agent_buffered: self.agent_buffered,
            agent_profiles: self.agent_profiles.clone(),
            disable_open_on_paste: self.disable_open_on_paste,
            editing_mode: self.editing_mode,
        }
    }

    pub(super) fn begin_change(
        &mut self,
        edit: impl FnOnce(&mut Settings),
    ) -> Result<ProfileWrite> {
        self.require_readable()?;
        ensure!(!self.changing_profile, "Enregistrement SSH en cours");
        let mut candidate = self.snapshot();
        edit(&mut candidate);
        self.changing_profile = true;
        Ok(ProfileWrite {
            ticket: self.writer.ticket(),
            candidate,
        })
    }

    pub(super) fn finish_change(&mut self, result: Result<Settings>) -> Result<()> {
        self.changing_profile = false;
        let saved = result?;
        // Session and theme changes can arrive while the profile is on disk.
        let removed = self
            .values
            .servers
            .iter()
            .filter(|r| !Profiles::is_saved(&saved, r))
            .cloned()
            .collect::<Vec<_>>();
        for server in removed {
            self.values.forget_session(&server);
            self.values.forget_recent_remote(&server);
        }
        self.values.servers = saved.servers;
        self.values.pins = saved.pins;
        Ok(())
    }

    fn checkpoint_ticket(&mut self) -> Option<WriteTicket> {
        // A newer ticket with the old pins could supersede the pending decision.
        if self.changing_profile {
            self.checkpoint_deferred = true;
            return None;
        }
        self.checkpoint_deferred = false;
        self.readable.then(|| self.writer.ticket())
    }

    pub(super) fn checkpoint(&mut self, cx: &mut Context<Workspace>) {
        let Some(ticket) = self.checkpoint_ticket() else {
            return;
        };
        self.checkpoint = Some(cx.spawn(async move |workspace, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let Ok(snapshot) =
                workspace.read_with(cx, |workspace, _| workspace.settings.snapshot())
            else {
                return;
            };
            let write = cx.background_spawn(async move { ticket.write(|| snapshot.save()) });
            if let Err(error) = write.await
                && let Err(update_error) = workspace.update(cx, |workspace, cx| {
                    workspace.message(format!("Session · {error:#}"), true, cx);
                })
            {
                eprintln!("Session: {update_error}");
            }
        }));
    }
}

#[derive(Default)]
pub(super) struct Profiles {
    pub(super) rows: Vec<(Remote, bool)>,
    pub(super) preparing_key: bool,
    pending: Option<gpui::Task<()>>,
    expiry: Option<gpui::Task<()>>,
}

impl Profiles {
    pub(super) fn is_saved(settings: &Settings, remote: &Remote) -> bool {
        settings
            .servers
            .iter()
            .any(|saved| saved.same_profile(remote))
    }

    fn forget(settings: &mut Settings, remote: &Remote) {
        settings.forget_session(remote);
        settings.forget_recent_remote(remote);
        settings.servers.retain(|saved| !saved.same_profile(remote));
    }

    pub(super) fn require_key_ready(&self) -> Result<()> {
        // Only one caller should generate the installation identity at first launch.
        ensure!(
            !self.preparing_key,
            "Préparation de la clé SSH · Réessayez ensuite"
        );
        Ok(())
    }

    fn collect(
        pair: Option<Remote>,
        saved: Vec<Remote>,
        imported: Vec<Remote>,
    ) -> Vec<(Remote, bool)> {
        let mut seen = HashSet::new();
        // The paired project has its own identity even if a manual profile
        // happens to use the same endpoint, user and root.
        let profiles = saved
            .into_iter()
            .map(|remote| (remote, true))
            .chain(imported.into_iter().map(|remote| (remote, false)))
            .filter(|(remote, _)| {
                seen.insert((remote.endpoint(), remote.user.clone(), remote.root.clone()))
            });
        pair.into_iter()
            .map(|remote| (remote, false))
            .chain(profiles)
            .collect()
    }
}

impl Workspace {
    pub(super) fn refresh_profiles(&mut self, cx: &mut Context<Self>) {
        self.profiles.expiry = None;
        let saved = self.settings.servers.clone();
        let job = cx.background_spawn(async move {
            let pair = storage::paired();
            let expiry = pair
                .as_ref()
                .and_then(|pair| UNIX_EPOCH.checked_add(Duration::from_secs(pair.expires)));
            let rows = Profiles::collect(pair.map(|pair| pair.server), saved, storage::imported());
            (rows, expiry)
        });
        self.profiles.pending = Some(cx.spawn(async move |workspace, cx| {
            let (rows, expiry) = job.await;
            if let Err(error) = workspace.update(cx, |workspace, cx| {
                workspace.profiles.rows = rows;
                workspace.profiles.expiry = expiry.map(|expires| {
                    cx.spawn(async move |workspace, cx| {
                        let delay = expires
                            .duration_since(SystemTime::now())
                            .unwrap_or_default();
                        cx.background_executor().timer(delay).await;
                        if let Err(error) =
                            workspace.update(cx, |workspace, cx| workspace.refresh_profiles(cx))
                        {
                            eprintln!("Pairing expired: {error}");
                        }
                    })
                });
                cx.notify();
            }) {
                eprintln!("Profiles: {error}");
            }
        }));
    }
    pub(super) fn change_profile(
        &mut self,
        edit: impl FnOnce(&mut Settings),
        connect: Option<Remote>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(!self.busy, "Opération en cours");
        let write = self.settings.begin_change(edit)?;
        if connect.is_some() {
            self.dismiss(window, cx);
        }
        self.busy = true;
        self.message("Enregistrement SSH…", false, cx);
        let job = cx.background_spawn(async move { write.write(Settings::save) });
        cx.spawn_in(window, async move |workspace, cx| {
            let result = job.await;
            if let Err(error) = workspace.update_in(cx, |workspace, window, cx| {
                workspace.busy = false;
                let result = workspace.settings.finish_change(result);
                if workspace.settings.checkpoint_deferred {
                    workspace.settings.checkpoint(cx);
                }
                if let Err(error) = result {
                    workspace.message(format!("Réglages SSH · {error:#}"), true, cx);
                    return;
                }
                workspace.refresh_profiles(cx);
                if let Some(remote) = connect {
                    workspace.open_project(Project::Server(remote), window, cx);
                } else {
                    workspace.message("Serveur supprimé", false, cx);
                }
            }) {
                eprintln!("SSH: {error}");
            }
        })
        .detach();
        Ok(())
    }

    pub(super) fn forget_profile(
        &mut self,
        remote: &Remote,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.change_profile(
            |settings| Profiles::forget(settings, remote),
            None,
            window,
            cx,
        ) {
            self.message(error.to_string(), true, cx);
        }
    }
}

#[cfg(target_env = "sim")]
pub(super) fn check_ordering() -> Result<()> {
    let writer = SettingsWriter::default();
    let checkpoint = writer.ticket();
    writer.ticket().write(|| Ok(()))?;
    checkpoint.write(|| anyhow::bail!("stale checkpoint"))?;
    let checkpoint = writer.ticket();
    ensure!(writer.ticket().write(|| anyhow::bail!("full")).is_err());
    let mut saved = false;
    checkpoint.write(|| {
        saved = true;
        Ok(())
    })?;
    ensure!(saved);
    let mut settings = WorkspaceSettings {
        readable: true,
        ..Default::default()
    };
    let change = settings.begin_change(|candidate| {
        candidate.pins.insert("host".into(), "trusted".into());
    })?;
    settings.open_tabs.push("later.txt".into());
    ensure!(settings.checkpoint_ticket().is_none() && settings.checkpoint_deferred);
    ensure!(settings.pins.is_empty());
    settings.finish_change(change.write(|candidate| {
        ensure!(candidate.open_tabs.is_empty());
        Ok(())
    }))?;
    let ticket = settings.checkpoint_ticket().context("missing checkpoint")?;
    let snapshot = settings.snapshot();
    ticket.write(|| {
        ensure!(snapshot.open_tabs == ["later.txt"] && snapshot.pins["host"] == "trusted");
        Ok(())
    })?;
    let server = Remote::parse("test@example.invalid")?;
    let mut alias = server.clone();
    alias.label = "Imported".into();
    alias.host.make_ascii_uppercase();
    ensure!(
        Profiles::collect(None, vec![server.clone()], vec![alias.clone()])
            == [(server.clone(), true)]
    );
    settings.servers.push(server.clone());
    ensure!(Profiles::is_saved(&settings, &alias));
    settings.servers.push(alias);
    settings.pins.insert(server.endpoint(), "pinned".into());
    let distinct = [
        Remote::parse("other@example.invalid")?,
        Remote::parse("test@example.invalid/other")?,
        Remote::parse("test@example.invalid:2222")?,
    ];
    settings.servers.extend_from_slice(&distinct);
    let change = settings.begin_change(|candidate| Profiles::forget(candidate, &server))?;
    settings.finish_change(change.write(|candidate| {
        ensure!(candidate.servers == distinct && candidate.pins[&server.endpoint()] == "pinned");
        Ok(())
    }))?;
    ensure!(!Profiles::is_saved(&settings, &server));
    Ok(())
}
