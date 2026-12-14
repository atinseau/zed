use super::*;
use crate::project_search::{self, hash};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Serialize)]
pub(super) struct Change {
    old: String,
    new: String,
}

pub struct Preview {
    pub name: String,
    pub files: BTreeMap<String, Vec<project_search::Hit>>,
}

pub struct Session {
    pub previous: (bool, bool),
    pub old: String,
    pub error: String,
    pub pending: bool,
    pub preview: Option<Preview>,
    sources: BTreeMap<String, gpui::EntityId>,
    origin: gpui::EntityId,
    offset: usize,
    digest: [u8; 32],
    stop: Arc<AtomicBool>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Session {
    fn current(&self, tab: &Document, cx: &App) -> bool {
        self.origin == tab.editor.entity_id()
            && self.offset == cursor(tab, cx)
            && self.digest == hash(&tab.editor.read(cx).text(cx))
    }

    fn accept(&mut self, report: Report, name: Option<String>, path: &str) -> Result<()> {
        ensure!(
            !report.partial && !report.hits.is_empty() && report.hits.len() <= 300,
            "Renommage incomplet. Aucune modification."
        );
        ensure!(
            server_name(path) == Some(report.server.as_str()),
            "Serveur de langage inattendu"
        );
        let Some(name) = name else {
            let [hit] = report.hits.as_slice() else {
                anyhow::bail!("Symbole ambigu")
            };
            ensure!(
                hit.path == path
                    && hit.hash == self.digest
                    && hit.start <= self.offset
                    && self.offset <= hit.end
                    && hit.end.checked_sub(hit.start) == Some(report.description.len())
                    && !report.description.is_empty(),
                "Symbole non disponible"
            );
            self.old = report.description;
            return Ok(());
        };
        let mut files = BTreeMap::<String, Vec<project_search::Hit>>::new();
        for hit in report.hits {
            storage::validate(&hit.path)?;
            ensure!(
                server_name(&hit.path) == Some(report.server.as_str()) && hit.line > 0,
                "Fichier de destination non valide"
            );
            let edit = hit.edit.context("Modification absente")?;
            ensure!(
                hit.start < hit.end
                    && hit.end.checked_sub(hit.start) == Some(edit.before.len())
                    && !edit.after.chars().any(char::is_control)
                    && !edit.after.is_empty(),
                "Modification non valide"
            );
            let rows = files.entry(hit.path.clone()).or_default();
            ensure!(
                rows.last()
                    .is_none_or(|last| last.range.end <= hit.start && last.hash == hit.hash),
                "Modifications incompatibles"
            );
            rows.push(project_search::Hit {
                path: hit.path,
                line: hit.line as usize,
                column: 1,
                preview: hit.preview,
                range: hit.start..hit.end,
                hash: hit.hash,
                edit: Some(edit),
            });
        }
        ensure!(
            files.len() <= MAX_RESTORED_TABS,
            "Le renommage dépasse la limite de {MAX_RESTORED_TABS} fichiers"
        );
        self.preview = Some(Preview { name, files });
        Ok(())
    }
}

pub struct Group(Vec<(gpui::EntityId, language::TransactionId)>);

impl Workspace {
    pub(super) fn open_rename(
        &mut self,
        remote: Remote,
        request: Request,
        origin: gpui::EntityId,
        digest: [u8; 32],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rename = Some(Session {
            previous: (self.sidebar, self.compact_panel),
            origin,
            digest,
            offset: request.offset,
            sources: self
                .tabs
                .iter()
                .map(|tab| (tab.path.clone(), tab.editor.entity_id()))
                .collect(),
            old: String::new(),
            preview: None,
            pending: true,
            error: String::new(),
            stop: Arc::new(AtomicBool::new(false)),
        });
        self.sidebar = true;
        self.compact_panel = true;
        self.present(Form::Rename, window, cx);
        self.request_rename(remote, request, window, cx);
    }

    fn request_rename(
        &mut self,
        remote: Remote,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = self.input.entity_id();
        let path = request.path.clone();
        let name = request.change.as_ref().map(|change| change.new.clone());
        self.input.update(cx, |field, _| field.set_read_only(true));
        let job = cx.background_spawn(async move {
            let Reply::Navigation(report) =
                storage::paired_request(&remote, ssh::PairedRequest::Navigation(request))?
            else {
                anyhow::bail!("Connexion non vérifiée")
            };
            anyhow::Ok(report)
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update_in(cx, |w, window, cx| {
                if w.input.entity_id() != owner {
                    return;
                }
                let Some(state) = w.rename.as_mut() else {
                    return;
                };
                state.pending = false;
                w.input.update(cx, |field, _| field.set_read_only(false));
                let preparing = name.is_none();
                let accepted = result.and_then(|report| {
                    ensure!(
                        w.tabs
                            .get(w.active)
                            .is_some_and(|tab| state.current(tab, cx)),
                        "Le fichier a changé. Relancez le renommage."
                    );
                    ensure!(
                        name.as_ref()
                            .is_none_or(|new| *new == w.input.read(cx).text(cx)),
                        "Le nom a changé."
                    );
                    state.accept(report, name, &path)
                });
                match accepted {
                    Err(error) => state.error = error.to_string(),
                    Ok(()) if preparing => {
                        w.input.update(cx, |field, cx| {
                            field.set_text(state.old.clone(), window, cx);
                            field.set_selected_text_range(
                                0..state.old.encode_utf16().count(),
                                window,
                                cx,
                            );
                        });
                        window.request_virtual_keyboard();
                    }
                    Ok(()) => window.dismiss_virtual_keyboard(),
                }
                cx.notify();
            }) {
                eprintln!("Renommage: {error}");
            }
        })
        .detach();
    }

    pub(in crate::ios) fn rename_input_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.rename.as_mut()
            && !state.pending
        {
            if state
                .preview
                .as_ref()
                .is_some_and(|p| p.name != self.input.read(cx).text(cx))
            {
                state.preview = None;
            }
            if !state.old.is_empty() {
                state.error.clear()
            }
            cx.notify();
        }
    }

    pub(in crate::ios) fn submit_rename(
        &mut self,
        input: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(state) = self.rename.as_mut() else {
            return Ok(());
        };
        if state.pending || state.old.is_empty() {
            return Ok(());
        }
        let Some(Project::Server(remote)) = self.project.clone() else {
            anyhow::bail!("Projet fermé")
        };
        let tab = self.tabs.get(self.active).context("Fichier fermé")?;
        ensure!(
            state.current(tab, cx),
            "Le document a changé. Relancez le renommage."
        );
        ensure!(
            !input.is_empty() && input.len() <= 256 && input != state.old,
            "Saisissez un nouveau nom"
        );
        if let Some(preview) = state
            .preview
            .as_ref()
            .filter(|preview| preview.name == input)
        {
            let files = preview.files.clone();
            let token = state.stop.clone();
            let sources = state.sources.clone();
            let job = self.stage_edits(files, &sources, token.clone(), cx)?;
            let state = self.rename.as_mut().context("Renommage interrompu")?;
            state.pending = true;
            state.error.clear();
            self.input.update(cx, |field, _| field.set_read_only(true));
            window.dismiss_virtual_keyboard();
            cx.spawn_in(window, async move |view, cx| {
                let targets = job.await;
                if token.load(Ordering::Relaxed) {
                    return;
                }
                if let Err(error) = view.update_in(cx, |w, window, cx| {
                    let result = targets.and_then(|targets| {
                        let state = w.rename.as_ref().context("Renommage annulé")?;
                        ensure!(
                            w.tabs
                                .get(w.active)
                                .is_some_and(|tab| state.current(tab, cx))
                                && w.input.read(cx).text(cx) == input,
                            "Le document ou le nom a changé"
                        );
                        w.apply_staged_edits(targets, window, cx)
                    });
                    match result {
                        Ok(transactions) => {
                            let count = transactions.len();
                            w.dismiss(window, cx);
                            if count > 1 {
                                w.rename_history.push_front(Group(transactions));
                                w.rename_history.truncate(32);
                            }
                            w.message(
                                format!(
                                    "Renommé en {input} · {count} brouillon{} · ⌘Z pour annuler",
                                    if count > 1 { "s" } else { "" }
                                ),
                                false,
                                cx,
                            );
                        }
                        Err(error) => {
                            if let Some(state) = w.rename.as_mut() {
                                state.pending = false;
                                state.preview = None;
                                state.error = error.to_string();
                                w.input.update(cx, |field, _| field.set_read_only(false));
                            }
                            cx.notify();
                        }
                    }
                }) {
                    eprintln!("Application du renommage: {error}");
                }
            })
            .detach();
        } else {
            let name = tab.semantic_server().context("Langage indisponible")?;
            let request = Request {
                call_root: None,
                agent_excerpts: None,
                toolchain: toolchains::selection(&self.project, &self.settings, name),
                method: Method::Rename,
                path: tab.path.clone(),
                offset: state.offset,
                buffers: self
                    .tabs
                    .iter()
                    .filter(|doc| server_name(&doc.path) == Some(name))
                    .map(|doc| (doc.path.clone(), doc.editor.read(cx).text(cx)))
                    .collect(),
                formatting: None,
                change: Some(Change {
                    old: state.old.clone(),
                    new: input,
                }),
            };
            state.preview = None;
            state.error.clear();
            state.pending = true;
            self.request_rename(remote, request, window, cx);
        }
        cx.notify();
        Ok(())
    }

    pub(in crate::ios) fn replay_rename(
        &mut self,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.form.is_some() || self.busy {
            return false;
        }
        let Some(active) = self.tabs.get(self.active) else {
            return false;
        };
        let top = |doc: &Document, cx: &App| {
            let buffer = doc.buffer.read(cx);
            if redo {
                buffer.peek_redo_stack()
            } else {
                buffer.peek_undo_stack()
            }
            .map(|entry| entry.transaction_id())
        };
        let Some(tx) = top(active, cx) else {
            return false;
        };
        let Some(group) = self
            .rename_history
            .iter()
            .find(|g| g.0.contains(&(active.editor.entity_id(), tx)))
        else {
            return false;
        };
        // Never rewind intervening edits in a sibling tab to reach an older transaction.
        let mut editors = Vec::new();
        for (id, transaction) in &group.0 {
            let Some(doc) = self.tabs.iter().find(|t| t.editor.entity_id() == *id) else {
                return false;
            };
            if top(doc, cx) != Some(*transaction)
                || doc.editor.read(cx).read_only(cx)
                || doc
                    .editor
                    .update(cx, |e, cx| e.marked_text_range(window, cx))
                    .is_some()
            {
                return false;
            }
            editors.push(doc.editor.clone());
        }
        for editor in editors {
            editor.update(cx, |e, cx| {
                if redo {
                    e.redo(&Redo, window, cx)
                } else {
                    e.undo(&Undo, window, cx)
                }
            });
        }
        self.message(
            if redo {
                "Renommage rétabli"
            } else {
                "Renommage annulé"
            },
            false,
            cx,
        );
        true
    }
}
