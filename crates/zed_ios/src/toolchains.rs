//! Zed Python toolchains scoped to the paired worktree.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Deserialize, Serialize, Debug, Eq, PartialEq)]
pub(crate) struct Selection {
    pub directory: String,
    pub version: String,
    revision: String,
}

impl Selection {
    fn valid(&self) -> bool {
        !self.directory.is_empty()
            && self.directory.len() <= 1024
            && self.directory.split('/').all(|part| {
                !matches!(part, "" | "." | ".." | ".git")
                    && !part.contains(':')
                    && !part.chars().any(char::is_control)
            })
            && self.version.strip_prefix("3.").is_some_and(|v| {
                !v.is_empty() && v.len() <= 3 && v.bytes().all(|b| b.is_ascii_digit())
            })
            && self.revision.len() == 64
            && self.revision.bytes().all(|b| b.is_ascii_hexdigit())
    }

    pub(super) fn toolchain(&self, root: &Path) -> language::Toolchain {
        language::Toolchain {
            name: format!("Python {} · {}", self.version, self.directory).into(),
            path: root
                .join(&self.directory)
                .join("bin/python")
                .display()
                .to_string()
                .into(),
            language_name: "Python".into(),
            as_json: serde_json::json!({"directory":self.directory,"revision":self.revision,"version":self.version}),
        }
    }
}

#[derive(Default, Clone, Deserialize, Serialize)]
pub(crate) struct Preferences {
    active: Option<Selection>,
    custom: Vec<String>,
}

pub(crate) fn read_settings<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, Preferences>, D::Error> {
    // A malformed optional entry must not make unrelated SSH profiles unreadable.
    let data = serde_json::Value::deserialize(d)?;
    Ok(data
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, value)| {
            let prefs: Preferences = serde_json::from_value(value.clone()).ok()?;
            (prefs.active.as_ref().is_none_or(Selection::valid)
                && prefs.custom.len() <= 16
                && prefs.custom.iter().all(|p| p.len() <= 256))
            .then(|| (id.clone(), prefs))
        })
        .collect())
}

pub(super) fn scope(project: &Option<Project>, settings: &Settings) -> Option<String> {
    let Project::Server(server) = project.as_ref()? else {
        return None;
    };
    if !server.is_paired() {
        return None;
    }
    server.session_id(settings)
}

pub(super) fn selection(
    project: &Option<Project>,
    settings: &Settings,
    server: &str,
) -> Option<Selection> {
    if server != "basedpyright" {
        return None;
    }
    settings
        .python_toolchains
        .get(&scope(project, settings)?)?
        .active
        .clone()
}

#[derive(Default)]
pub(super) struct Selector {
    pub pending: Option<uuid::Uuid>,
    pub choices: Vec<Selection>,
    pub message: String,
    pub failed: bool,
    pub available: bool,
    pub cursor: usize,
    pub scroll: gpui::ScrollHandle,
}

impl Workspace {
    pub(super) fn python_environment(&self) -> Option<Selection> {
        selection(&self.project, &self.settings, "basedpyright")
    }
    pub(super) fn python_file(&self) -> bool {
        self.tabs
            .get(self.active)
            .is_some_and(|tab| semantic::server_name(&tab.path) == Some("basedpyright"))
    }
    pub(super) fn add_toolchain(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.environments.available
            && self.panel == Panel::Environments
            && self.environments.pending.is_none()
            && self.form.is_none()
            && !self.busy
        {
            self.present(Form::AddToolchain, window, cx)
        }
    }
    pub(super) fn open_toolchains(
        &mut self,
        add: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        if !self.python_file() {
            self.message("Ouvrez un fichier Python", false, cx);
            return;
        }
        self.panel = Panel::Environments;
        self.menu_open = false;
        self.file_menu_open = false;
        if self.wide_layout(window) {
            self.sidebar = true
        } else {
            self.compact_panel = true
        }
        window.focus(&self.environment_focus, cx);
        window.dismiss_virtual_keyboard();
        cx.notify();
        let Some(key) = scope(&self.project, &self.settings) else {
            self.environments = Selector {
                message: "La sélection d’un environnement Python nécessite le profil SSH Ce Mac."
                    .into(),
                ..Default::default()
            };
            return;
        };
        let Some(Project::Server(remote)) = self.project.clone() else {
            return;
        };
        let prefs = self
            .settings
            .python_toolchains
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let id = uuid::Uuid::new_v4();
        self.environments = Selector {
            available: true,
            pending: Some(id),
            message: "Recherche sur Ce Mac…".into(),
            ..Default::default()
        };
        let adding = add.is_some();
        let request = if let Some(path) = add {
            serde_json::json!({"add":path})
        } else {
            serde_json::json!({"selected":prefs.active.map(|s|s.directory),"custom":prefs.custom})
        };
        let job = cx.background_spawn(async move {
            let Reply::Toolchains(items) =
                storage::paired_request(&remote, ssh::PairedRequest::Toolchains(request))?
            else {
                anyhow::bail!("Connexion Ce Mac non vérifiée")
            };
            ensure!(
                items.len() <= 64
                    && items.iter().all(Selection::valid)
                    && (!adding || items.len() == 1),
                "Réponse Python invalide"
            );
            anyhow::Ok(items)
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |w, window, cx| {
                if w.environments.pending != Some(id)
                    || scope(&w.project, &w.settings).as_ref() != Some(&key)
                {
                    return;
                }
                w.environments.pending = None;
                let visible = if w.wide_layout(window) {
                    w.sidebar
                } else {
                    w.compact_panel
                };
                let result = result.and_then(|items| {
                    if adding {
                        if w.panel == Panel::Environments && visible && w.form.is_none() {
                            w.select_environment(Some(items[0].clone()), true, window, cx)?;
                            w.open_toolchains(None, window, cx);
                        }
                    } else {
                        w.set_environment_choices(items);
                    }
                    Ok(())
                });
                if let Err(e) = result {
                    w.environments.failed = true;
                    w.environments.message = format!("{e:#}");
                }
                cx.notify()
            });
        })
        .detach()
    }

    fn set_environment_choices(&mut self, items: Vec<Selection>) {
        let current = self.python_environment();
        let index = current
            .as_ref()
            .and_then(|s| items.iter().position(|item| item == s));
        let stale = current.is_some() && index.is_none();
        let state = &mut self.environments;
        state.message = if stale {
            "Le choix enregistré a changé ou a disparu. Sélectionnez un environnement.".into()
        } else if items.is_empty() {
            "Aucun environnement détecté dans le projet.".into()
        } else {
            "Environnement du projet".into()
        };
        state.failed = stale;
        state.cursor = index.map_or(0, |i| i + 1);
        state.scroll.scroll_to_item(state.cursor + 1);
        state.choices = items;
    }

    pub(super) fn custom_environments(&self) -> &[String] {
        scope(&self.project, &self.settings)
            .and_then(|key| self.settings.python_toolchains.get(&key))
            .map(|p| p.custom.as_slice())
            .unwrap_or_default()
    }

    pub(super) fn forget_environment(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let key = scope(&self.project, &self.settings).context("Projet Ce Mac requis")?;
        let keep = self.python_environment().filter(|s| s.directory != path);
        self.select_environment(keep, false, window, cx)?;
        self.settings
            .python_toolchains
            .entry(key)
            .or_default()
            .custom
            .retain(|p| p != path);
        self.settings.checkpoint(cx);
        self.open_toolchains(None, window, cx);
        Ok(())
    }

    pub(super) fn environment_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if key == "escape" {
            self.toggle(Panel::Environments, window, cx);
            return Ok(());
        }
        let state = &mut self.environments;
        if !state.available || state.pending.is_some() {
            return Ok(());
        }
        let count = state.choices.len() + 1;
        let item = state
            .cursor
            .checked_sub(1)
            .and_then(|i| state.choices.get(i))
            .cloned();
        match key {
            "up" => state.cursor = (state.cursor + count - 1) % count,
            "down" => state.cursor = (state.cursor + 1) % count,
            "enter" => return self.select_environment(item, false, window, cx),
            "backspace" => {
                if let Some(item) = item
                    && self.custom_environments().contains(&item.directory)
                {
                    return self.forget_environment(&item.directory, window, cx);
                }
                return Ok(());
            }
            _ => return Ok(()),
        }
        state.scroll.scroll_to_item(state.cursor + 1);
        cx.notify();
        Ok(())
    }

    pub(super) fn select_environment(
        &mut self,
        item: Option<Selection>,
        custom: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            !self.busy
                && self.jobs.id.is_none()
                && self.form.is_none()
                && self.environments.pending.is_none(),
            "Attendez la fin de l’opération."
        );
        self.settings.require_readable()?;
        let key = scope(&self.project, &self.settings).context("Projet Ce Mac requis")?;
        let prefs = self.settings.python_toolchains.entry(key).or_default();
        if custom
            && let Some(s) = &item
            && !prefs.custom.contains(&s.directory)
        {
            ensure!(
                prefs.custom.len() < 16 && s.directory.len() <= 256,
                "Limite de 16 environnements ajoutés et 256 octets par chemin"
            );
            prefs.custom.push(s.directory.clone());
        }
        self.environments.cursor = item
            .as_ref()
            .and_then(|s| self.environments.choices.iter().position(|c| c == s))
            .map_or(0, |i| i + 1);
        let changed = prefs.active != item;
        prefs.active = item;
        self.settings.checkpoint(cx);
        if changed {
            // Resolved tasks retain both argv and env. Do not rerun an obsolete interpreter.
            self.jobs = tasks::Jobs::default();
            diagnostics::invalidate(self, "basedpyright", cx);
            for (i, tab) in self.tabs.iter().enumerate() {
                if semantic::server_name(&tab.path) == Some("basedpyright") {
                    tab.editor.update(cx, |editor, cx| {
                        if i == self.active && editor.inlay_hints_enabled() {
                            editor.refresh_paired_hints(false, window, cx)
                        } else {
                            editor.invalidate_paired_hints(cx)
                        }
                    });
                }
            }
        }
        self.environments.failed = false;
        self.environments.message = "Environnement du projet".into();
        cx.notify();
        Ok(())
    }
}
