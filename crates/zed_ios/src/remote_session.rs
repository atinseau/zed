//! Explicit SSH resume. Persist view state independently of the local startup
//! session. Loading settings or opening the profile list never starts SSH.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tab_session::Layout;

const LIMIT: usize = 16;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Saved {
    pub(super) root: String,
    pub(super) paths: Vec<String>,
    pub(super) layout: Layout,
}

impl Saved {
    fn valid(&self) -> bool {
        let hash = |value: &str| value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit());
        let mut unique = HashSet::new();
        hash(&self.root)
            && hash(&self.layout.project)
            && (1..=MAX_RESTORED_TABS).contains(&self.paths.len())
            && self.paths.contains(&self.layout.active)
            && self
                .paths
                .iter()
                .all(|p| !p.is_empty() && storage::validate(p).is_ok() && unique.insert(p))
    }

    fn read(self, profile: Remote, settings: Settings) -> Result<Session> {
        ensure!(
            self.valid() && profile.session_id(&settings).as_ref() == Some(&self.layout.project),
            "Profil SSH différent"
        );
        let project = Project::Server(profile).for_open();
        let Project::Server(server) = &project else {
            unreachable!()
        };
        let pin = storage::pin(server, &settings)
            .filter(|s| !s.is_empty())
            .context("Clé d’hôte indisponible")?;
        let read = Operation::ReadTabs {
            root: self.root,
            paths: self.paths.clone(),
        };
        let Reply::Tabs(tabs) = storage::perform(&project, "", &read, Some(pin.clone()))? else {
            anyhow::bail!("Connexion SSH non vérifiée")
        };
        let mut documents = VecDeque::new();
        let mut skipped = Vec::new();
        for (path, doc) in self.paths.into_iter().zip(tabs) {
            if let Some(doc) = doc {
                prepare_document(&path, &Operation::Read);
                documents.push_back((
                    path,
                    PreparedText::from_file(doc.text, doc.parent, doc.read_only),
                ));
            } else {
                skipped.push(path);
            }
        }
        let first = documents
            .front()
            .context("Aucun fichier accessible. Ouvrez le dossier depuis SSH.")?;
        let active = self.layout.active;
        let mut directory = parent(if skipped.contains(&active) {
            &first.0
        } else {
            &active
        })
        .to_owned();
        let listing = list_directory(&project, &directory, Some(pin.clone())).or_else(|e| {
            if directory.is_empty() {
                return Err(e);
            }
            directory.clear();
            list_directory(&project, "", Some(pin))
        });
        let (entries, listing_error) = match listing {
            Ok(entries) => (entries, None),
            Err(error) => (Vec::new(), Some(format!("Fichiers · {error:#}"))),
        };
        Ok(Session {
            project,
            directory,
            documents,
            active,
            skipped,
            entries,
            listing_error,
        })
    }
}

pub(crate) fn read_sessions<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<Saved>, D::Error> {
    // Invalid optional entries must not discard trusted hosts or local tabs.
    let json = serde_json::Value::deserialize(d)?;
    let serde_json::Value::Array(entries) = json else {
        return Ok(Vec::new());
    };
    let mut seen = HashSet::new();
    Ok(entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value::<Saved>(entry).ok())
        .filter(|s| s.valid() && seen.insert(s.layout.project.clone()))
        .take(LIMIT)
        .collect())
}

impl Settings {
    pub(super) fn remote_session(&self, remote: &Remote) -> Option<&Saved> {
        let id = remote.session_id(self)?;
        self.ssh_sessions
            .iter()
            .find(|saved| saved.layout.project == id)
    }
    pub(super) fn forget_session(&mut self, remote: &Remote) {
        if let Some(id) = remote.session_id(self) {
            self.ssh_sessions.retain(|s| s.layout.project != id);
        }
    }
}

impl Workspace {
    pub(super) fn remember_remote(&mut self, cx: &mut Context<Self>) {
        let Some(Project::Server(remote)) = &self.project else {
            return;
        };
        if !self.settings.readable {
            return;
        }
        let imported = self
            .profiles
            .rows
            .iter()
            .any(|(r, saved)| !saved && remote.same_profile(r));
        if !remote.is_paired() && !Profiles::is_saved(&self.settings, remote) && !imported {
            return;
        }
        let (Some(key), Some(root)) = (remote.session_id(&self.settings), remote.root_id()) else {
            return;
        };
        self.settings.visit_remote(remote);
        if self.tabs.is_empty() {
            self.settings.checkpoint(cx);
            return;
        }
        let paths = self.session_paths();
        let Some(layout) = self.layout_snapshot(&key, &paths, cx) else {
            return;
        };
        let saved = Saved {
            paths,
            root,
            layout,
        };
        if !saved.valid() {
            return;
        }
        self.settings
            .ssh_sessions
            .retain(|s| s.layout.project != key);
        self.settings.ssh_sessions.insert(0, saved);
        self.settings.ssh_sessions.truncate(LIMIT);
        self.settings.checkpoint(cx);
    }

    pub(super) fn resume_remote(
        &mut self,
        remote: Remote,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ready = self
            .can_switch()
            .and_then(|_| self.settings.require_readable())
            .and_then(|_| self.profiles.require_key_ready());
        if let Err(error) = ready {
            self.message(error.to_string(), true, cx);
            return;
        }
        let Some(saved) = self.settings.remote_session(&remote).cloned() else {
            self.message("Aucune reprise pour ce profil", true, cx);
            return;
        };
        let settings = self.settings.snapshot();
        self.busy = true;
        self.message("Reprise des onglets SSH…", false, cx);
        let job = cx.background_spawn(async move { saved.read(remote, settings) });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |w, window, cx| {
                w.busy = false;
                match result.and_then(|session| {
                    w.can_switch()?;
                    Ok(session)
                }) {
                    Ok(session) => w.restore_session(session, window, cx),
                    Err(error) => w.message(format!("Reprise SSH · {error:#}"), true, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn open_remote_action(
        &mut self,
        action: &zed_actions::OpenRemote,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_some() {
            cx.propagate();
            return;
        }
        if action.create_new_window == Some(true) {
            self.message(
                "Les fenêtres multiples ne sont pas encore disponibles",
                false,
                cx,
            );
        } else if action.from_existing_connection
            && matches!(self.project, Some(Project::Server(_)))
        {
            self.choose(self.directory.clone(), true, window, cx);
        } else {
            self.toggle(Panel::Servers, window, cx);
        }
    }
}
