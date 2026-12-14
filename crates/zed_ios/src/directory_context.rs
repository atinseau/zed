use super::*;
use crate::{agent_context::DirectoryAttachment, agent_tools, project_search};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) const PAGE: usize = 8;

pub(super) struct Picker {
    pub field: Entity<Editor>,
    pub searching: bool,
    pub path: String,
    pub children: Vec<(String, usize)>,
    pub page: usize,
    pub loading: Option<Arc<AtomicBool>>,
    pub preview: Option<DirectoryAttachment>,
    pub error: String,
    pub partial: bool,
    scope: String,
    directories: std::collections::BTreeMap<String, usize>,
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Picker {
    fn cancel(&mut self) {
        if let Some(flag) = self.loading.take() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    fn index(&mut self, report: project_search::Report) {
        self.partial = report.truncated || report.skipped > 0;
        for path in report.paths {
            if let Some(directory) = path.strip_suffix('/') {
                self.directories.entry(directory.to_owned()).or_default();
            } else {
                let mut parent = path.as_str();
                while let Some((base, _)) = parent.rsplit_once('/') {
                    *self.directories.entry(base.to_owned()).or_default() += 1;
                    parent = base;
                }
            }
        }
        self.visit(String::new());
    }

    pub fn visit(&mut self, path: String) {
        if !path.is_empty() && !self.directories.contains_key(&path) {
            return;
        }
        self.cancel();
        self.children = self
            .directories
            .iter()
            .filter(|(name, _)| name.rsplit_once('/').map_or("", |(parent, _)| parent) == path)
            .map(|(name, count)| (name.clone(), *count))
            .collect();
        self.path = path;
        self.searching = false;
        self.page = 0;
        self.preview = None;
        self.error.clear();
    }
}

impl Workspace {
    pub(super) fn directory_picker(&self) -> Option<&Picker> {
        self.composer
            .as_ref()
            .filter(|session| session.picking)?
            .directory
            .as_ref()
    }

    pub(super) fn update_directory(
        &mut self,
        change: impl FnOnce(&mut Picker),
        cx: &mut Context<Self>,
    ) {
        if let Some(picker) = self
            .composer
            .as_mut()
            .and_then(|session| session.directory.as_mut())
        {
            change(picker);
            cx.notify();
        }
    }

    pub(super) fn visit_directory(
        &mut self,
        path: String,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(field) = self.directory_picker().map(|p| p.field.clone()) {
            field.update(cx, |editor, cx| editor.set_text("", win, cx));
            win.focus(&self.agent_focus, cx);
            win.dismiss_virtual_keyboard();
            self.update_directory(|picker| picker.visit(path), cx);
        }
    }

    pub(super) fn filter_directories(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self
            .directory_picker()
            .filter(|p| p.loading.is_none() && p.preview.is_none())
        else {
            return;
        };
        let query = picker.field.read(cx).text(cx).trim().to_lowercase();
        if query.is_empty() {
            return self.visit_directory(picker.path.clone(), win, cx);
        }
        win.focus(&self.agent_focus, cx);
        win.dismiss_virtual_keyboard();
        self.update_directory(
            |picker| {
                picker.searching = true;
                picker.page = 0;
                picker.error.clear();
                picker.children = picker
                    .directories
                    .iter()
                    .filter(|(path, _)| path.to_lowercase().contains(&query))
                    .map(|(path, count)| (path.clone(), *count))
                    .collect();
            },
            cx,
        );
    }

    pub(super) fn close_directory(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.composer.as_mut() {
            session.directory = None;
            cx.notify();
        }
    }

    pub(super) fn load_directory(&mut self, text: bool, win: &mut Window, cx: &mut Context<Self>) {
        if !self.picking_context() || self.busy {
            return;
        }
        win.focus(&self.agent_focus, cx);
        win.dismiss_virtual_keyboard();
        let Some(project) = self.project.clone() else {
            return;
        };
        let scope = match self.agent_scope() {
            Ok(scope) => scope,
            Err(error) => return self.message(error.to_string(), true, cx),
        };
        let path = if text {
            let Some(picker) = self
                .directory_picker()
                .filter(|p| p.scope == scope && p.loading.is_none())
            else {
                return;
            };
            picker.path.clone()
        } else {
            String::new()
        };
        let mut buffers = std::collections::BTreeMap::new();
        if text {
            for tab in &self.tabs {
                if tab.draft_title.is_none()
                    && tab.dirty
                    && agent_tools::permitted(&tab.path)
                    && (path.is_empty()
                        || tab
                            .path
                            .strip_prefix(&path)
                            .is_some_and(|s| s.starts_with('/')))
                {
                    buffers.insert(tab.path.clone(), tab.editor.read(cx).text(cx));
                }
            }
        }
        let Some(session) = self.composer.as_mut() else {
            return;
        };
        if !text {
            let field = cx.new(|cx| {
                let mut field = Editor::single_line(win, cx);
                field.set_placeholder_text("Nom ou chemin", win, cx);
                field
            });
            session.directory = Some(Picker {
                field,
                searching: false,
                path: String::new(),
                children: Vec::new(),
                page: 0,
                loading: None,
                preview: None,
                error: String::new(),
                partial: false,
                scope: scope.clone(),
                directories: Default::default(),
            });
        }
        let Some(picker) = session.directory.as_mut() else {
            return;
        };
        picker.error.clear();
        picker.preview = None;
        let cancelled = Arc::new(AtomicBool::new(false));
        picker.loading = Some(cancelled.clone());
        cx.notify();
        let settings = if matches!(project, Project::Server(_)) {
            if let Err(error) = self
                .settings
                .require_readable()
                .and_then(|_| self.profiles.require_key_ready())
            {
                self.update_directory(
                    |picker| {
                        picker.cancel();
                        picker.error = error.to_string();
                    },
                    cx,
                );
                return;
            }
            Some(self.settings.snapshot())
        } else {
            None
        };
        let plan = project_search::Plan::directory(path.clone(), text, buffers, cancelled.clone());
        let job = cx.background_spawn(async move {
            let pin = match (&project, settings) {
                (Project::Server(remote), Some(settings)) => storage::pin(remote, &settings),
                _ => None,
            };
            let Reply::Matches(report) =
                storage::perform(&project, "", &Operation::Search(Arc::new(plan)), pin)?
            else {
                anyhow::bail!("Connexion non vérifiée");
            };
            Ok::<_, anyhow::Error>(report)
        });
        cx.spawn_in(win, async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update_in(cx, |w, _, cx| {
                let same = w.agent_scope().is_ok_and(|current| current == scope);
                w.update_directory(
                    |picker| {
                        if !picker
                            .loading
                            .as_ref()
                            .is_some_and(|flag| Arc::ptr_eq(flag, &cancelled))
                        {
                            return;
                        }
                        picker.loading = None;
                        let result = result.and_then(|report| {
                            ensure!(same, "Destination modifiée · actualisez les dossiers");
                            if text {
                                ensure!(
                                    !report.truncated,
                                    "Lecture incomplète · choisissez un sous-dossier"
                                );
                                picker.preview = Some(DirectoryAttachment::new(
                                    scope,
                                    path,
                                    Some(report.sources),
                                    report.skipped,
                                )?);
                            } else {
                                picker.index(report);
                            }
                            Ok(())
                        });
                        if let Err(error) = result {
                            picker.error = format!("{error:#}");
                        }
                    },
                    cx,
                );
            }) {
                eprintln!("Dossier fermé · {error}");
            }
        })
        .detach();
    }

    pub(super) fn attach_directory(&mut self, text: bool, cx: &mut Context<Self>) {
        let result = (|| -> Result<_> {
            let picker = self.directory_picker().context("Dossier fermé")?;
            ensure!(
                picker.loading.is_none() && self.agent_scope()? == picker.scope,
                "Destination modifiée"
            );
            let attachment = if text {
                picker.preview.clone().context("Prévisualisez le dossier")?
            } else {
                DirectoryAttachment::new(picker.scope.clone(), picker.path.clone(), None, 0)?
            };
            let session = self.composer.as_ref().context("Saisie fermée")?;
            let mut sources = session.sources.clone();
            sources.directories.retain(|d| d.path != attachment.path);
            sources.directories.push(attachment);
            self.resolve_sources(self.active, session.edit, &sources, cx)?;
            Ok(sources)
        })();
        match result {
            Ok(sources) => {
                if let Some(session) = self.composer.as_mut() {
                    session.sources = sources;
                    session.directory = None;
                    cx.notify();
                }
            }
            Err(error) => self.update_directory(|picker| picker.error = error.to_string(), cx),
        }
    }
}
