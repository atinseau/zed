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

// Keep the write barrier on the settings object so theme changes, session
// checkpoints and profile updates all honor the same startup failure.
#[derive(Default)]
pub(super) struct WorkspaceSettings {
    writer: SettingsWriter,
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
        match std::fs::symlink_metadata(storage::data().join("settings.json")) {
            Ok(metadata) => ensure!(metadata.is_file(), "Fichier de réglages non valide"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        Ok(Self {
            checkpoint: None,
            writer: SettingsWriter::default(),
            values: Settings::load()?,
            readable: true,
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
            editor_theme: self.editor_theme.clone(),
        }
    }

    pub(super) fn change(
        &mut self,
        edit: impl FnOnce(&mut Settings),
        persist: impl FnOnce(&Settings) -> Result<()>,
    ) -> Result<()> {
        self.require_readable()?;
        let mut candidate = self.snapshot();
        edit(&mut candidate);
        self.writer.ticket().write(|| persist(&candidate))?;
        self.values = candidate;
        Ok(())
    }

    pub(super) fn checkpoint(&mut self, cx: &mut Context<Workspace>) {
        if !self.readable {
            return;
        }
        let ticket = self.writer.ticket();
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
    pub(super) fn save(&self) -> Result<()> {
        self.require_readable()?;
        self.writer.ticket().write(|| self.values.save())
    }
}

#[derive(Default)]
pub(super) struct Profiles {
    pub(super) rows: Vec<(Remote, bool)>,
    pending: Option<gpui::Task<()>>,
    expiry: Option<gpui::Task<()>>,
}

impl Profiles {
    fn collect(
        pair: Option<Remote>,
        saved: Vec<Remote>,
        imported: Vec<Remote>,
    ) -> Vec<(Remote, bool)> {
        let mut seen = HashSet::new();
        pair.into_iter()
            .map(|remote| (remote, false))
            .chain(saved.into_iter().map(|remote| (remote, true)))
            .chain(imported.into_iter().map(|remote| (remote, false)))
            .filter(|(remote, _)| {
                seen.insert((remote.endpoint(), remote.user.clone(), remote.root.clone()))
            })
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
    pub(super) fn forget_profile(&mut self, remote: &Remote, cx: &mut Context<Self>) {
        if let Err(error) = self.settings.change(
            |settings| settings.servers.retain(|saved| saved != remote),
            Settings::save,
        ) {
            self.message(error.to_string(), true, cx);
            return;
        }
        self.refresh_profiles(cx);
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
    let server = Remote::parse("test@example.invalid")?;
    let mut alias = server.clone();
    alias.label = "Imported".into();
    ensure!(Profiles::collect(None, vec![server.clone()], vec![alias]) == [(server, true)]);
    Ok(())
}
