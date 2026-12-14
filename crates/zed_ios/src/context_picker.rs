use super::*;
use crate::{
    agent_context::{Selection, Source, Sources},
    agent_review::{Input, MAX_BYTES},
};
use editor::ToOffset;
use zed_actions::agent::AddSelectionToThread;

actions!(agent, [OpenAddContextMenu]);

pub(super) fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd->", AddSelectionToThread, Some("Editor || DuoAgent")),
        KeyBinding::new("ctrl-;", OpenAddContextMenu, Some("Editor || DuoAgent")),
    ]);
}

impl Document {
    fn source(&self, selected: bool, cx: &App) -> Result<Source> {
        ensure!(
            self.draft_title.is_none(),
            "Enregistrez le Markdown avant de le partager avec l’agent"
        );
        let selection = if selected {
            let editor = self.editor.read(cx);
            let buffer = editor.buffer().read(cx).read(cx);
            let spans = editor
                .selections
                .disjoint_anchors()
                .iter()
                .map(|s| s.start.to_offset(&buffer).0..s.end.to_offset(&buffer).0)
                .collect();
            Some(Selection::new(&editor.text(cx), spans)?)
        } else {
            None
        };
        Ok(Source {
            editor: self.editor.entity_id().as_u64(),
            path: self.path.clone(),
            selection,
        })
    }
}

impl Workspace {
    pub(super) fn picking_context(&self) -> bool {
        self.composer.as_ref().is_some_and(|s| s.picking)
    }
    pub(super) fn default_sources(&self, index: usize) -> Sources {
        let Some(tab) = self.tabs.get(index) else {
            return Sources::default();
        };
        let files = std::iter::once(tab.editor.entity_id())
            .chain(tab.thread.attachments.iter().copied())
            .map(|id| Source {
                editor: id.as_u64(),
                path: self
                    .tabs
                    .iter()
                    .find(|t| t.editor.entity_id() == id)
                    .map_or_else(String::new, |t| t.path.clone()),
                selection: None,
            })
            .collect();
        Sources {
            files,
            directories: Vec::new(),
            symbols: Vec::new(),
            diagnostics: None,
            branch: None,
            threads: Vec::new(),
            history: true,
        }
    }
    pub(super) fn composer_sources(&self, form: &Form) -> Sources {
        if let Form::Follow(c) = form
            && let Some(id) = c.message
            && let Some(e) = self
                .tabs
                .get(self.active)
                .and_then(|t| t.thread.queue.get(id))
        {
            return e.sources.clone();
        }
        self.default_sources(self.active)
    }
    pub(super) fn active_sources(&self, index: usize) -> Sources {
        if index == self.active
            && let Some(s) = &self.composer
        {
            return s.sources.clone();
        }
        self.default_sources(index)
    }

    pub(super) fn resolve_sources(
        &self,
        index: usize,
        edit: bool,
        sources: &Sources,
        cx: &App,
    ) -> Result<(Vec<Input>, Vec<gpui::EntityId>)> {
        let owner = self.tabs.get(index).context("Ouvrez un fichier")?;
        if edit {
            ensure!(
                sources
                    .files
                    .first()
                    .is_some_and(|s| s.editor == owner.editor.entity_id().as_u64()),
                "Le fichier actif est requis pour une modification"
            );
        }
        let mut documents = Vec::new();
        let mut targets = Vec::new();
        let mut size = sources.extra_bytes();
        ensure!(
            size <= MAX_BYTES,
            "Pièces jointes trop longues (32 Kio au total)"
        );
        if !sources.symbols.is_empty() {
            let scope = self.agent_scope()?;
            for (index, symbol) in sources.symbols.iter().enumerate() {
                ensure!(
                    scope == symbol.scope,
                    "Destination modifiée · retirez le symbole"
                );
                ensure!(
                    !sources.symbols[..index]
                        .iter()
                        .any(|other| other.same_location(symbol)),
                    "Symbole déjà joint"
                );
            }
        }
        if !sources.directories.is_empty() {
            let scope = self.agent_scope()?;
            for (index, directory) in sources.directories.iter().enumerate() {
                ensure!(
                    scope == directory.scope,
                    "Projet modifié · retirez le dossier"
                );
                ensure!(
                    !sources.directories[..index]
                        .iter()
                        .any(|d| d.path == directory.path),
                    "Dossier déjà joint"
                );
            }
        }
        if let Some(patch) = &sources.branch {
            ensure!(!edit, "Détachez le diff avant de modifier des fichiers");
            ensure!(
                patch.scope == self.agent_scope()?,
                "Destination modifiée · retirez le diff"
            );
        }
        if !sources.threads.is_empty() {
            sources.check_threads(&self.agent_scope()?, &owner.thread.record.id)?;
        }
        if let Some(snapshot) = &sources.diagnostics {
            ensure!(
                snapshot.stamp == self.diagnostic_context_stamp(cx)?,
                "Contexte modifié · actualisez les diagnostics"
            );
        }
        for source in &sources.files {
            let tab = self
                .tabs
                .iter()
                .find(|t| t.editor.entity_id().as_u64() == source.editor && t.path == source.path)
                .with_context(|| format!("{} fermé ou renommé · vérifiez Contexte", source.path))?;
            ensure!(
                tab.draft_title.is_none(),
                "Enregistrez le Markdown avant de le partager avec l’agent"
            );
            let id = tab.editor.entity_id();
            ensure!(!targets.contains(&id), "Fichier joint en double");
            targets.push(id);
            let e = tab.editor.read(cx);
            ensure!(!edit || !e.read_only(cx), "{} en lecture seule", tab.path);
            let text = e.text(cx);
            let mut add = |path: String, text: &str| -> Result<()> {
                size += text.len();
                ensure!(
                    size <= MAX_BYTES,
                    "Sélection trop longue pour l’agent (32 Kio au total)"
                );
                documents.push(Input {
                    id: documents.len(),
                    path,
                    text: text.to_owned(),
                });
                Ok(())
            };
            if let Some(selected) = &source.selection {
                ensure!(!edit, "Les modifications nécessitent des fichiers entiers");
                for (span, value) in selected.resolve(&text)? {
                    add(format!("{}:{}", tab.path, span.lines()), value)?;
                }
            } else {
                add(tab.path.clone(), &text)?;
            }
        }
        Ok((documents, targets))
    }

    pub(super) fn open_context(
        &mut self,
        quote: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.tabs.is_empty() || self.form.as_ref().is_some_and(|f| !f.composing()) {
            return;
        }
        if self.continuing_thread() {
            self.dismiss(window, cx);
            self.show_review(window, cx);
            return;
        }
        let source = if quote {
            match self.tabs[self.active].source(true, cx) {
                Ok(s) => Some(s),
                Err(e) => return self.message(e.to_string(), true, cx),
            }
        } else {
            None
        };
        if self.form.is_none() {
            let t = &self.tabs[self.active].thread;
            if t.record.archived
                || t.proposal.is_some()
                || t.deferred()
                || t.library.is_some()
                || t.failed
                || t.profiles.is_some()
            {
                return self.message("Terminez l’action en cours dans l’Agent", true, cx);
            }
            let follow = t.pending.is_some() || t.queue.first().is_some();
            self.show_review(window, cx);
            if follow {
                self.compose_follow(None, false, window, cx)
            } else {
                self.present(Form::Prompt(false), window, cx)
            }
        }
        let Some(session) = self.composer.as_mut() else {
            return;
        };
        if let Some(source) = source {
            if session.edit {
                return self.message("Une modification exige le fichier entier", true, cx);
            }
            session.sources.files.retain(|f| f.editor != source.editor);
            session.sources.files.insert(0, source);
            session.picking = true;
        } else {
            session.picking = !session.picking;
        }
        session.diagnostic_picker = Default::default();
        session.mentions = None;
        session.directory = None;
        session.symbol = None;
        if session.picking {
            window.focus(&self.agent_focus, cx);
            window.dismiss_virtual_keyboard();
        } else {
            window.focus(&self.input.focus_handle(cx), cx);
            window.request_virtual_keyboard();
        }
        cx.notify();
    }

    pub(super) fn choose_source(
        &mut self,
        id: u64,
        selected: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.composer.as_mut().filter(|s| s.picking) else {
            return;
        };
        if session.edit
            && (selected == Some(true) || self.tabs[self.active].editor.entity_id().as_u64() == id)
        {
            return;
        }
        let files = &mut session.sources.files;
        let old = files.iter().position(|f| f.editor == id);
        if let Some(selected) = selected {
            let Some(doc) = self
                .tabs
                .iter()
                .find(|t| t.editor.entity_id().as_u64() == id)
            else {
                return;
            };
            let source = match doc.source(selected, cx) {
                Ok(s) => s,
                Err(e) => return self.message(e.to_string(), true, cx),
            };
            if let Some(i) = old {
                files[i] = source
            } else {
                files.push(source)
            }
        } else if let Some(i) = old {
            files.remove(i);
        }
        self.notice.clear();
        cx.notify();
    }
}
