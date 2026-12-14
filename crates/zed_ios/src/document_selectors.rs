use super::*;
use view::PanelAction;

const LANGUAGES: &[(&str, &str)] = &[
    ("Détection automatique", ""),
    ("Texte brut", "file.txt"),
    ("C", "file.c"),
    ("CSS", "file.css"),
    ("Go", "file.go"),
    ("HTML", "file.html"),
    ("JavaScript", "file.js"),
    ("JSON", "file.json"),
    ("Markdown", "file.md"),
    ("Python", "file.py"),
    ("Rust", "file.rs"),
    ("TOML", "file.toml"),
    ("TSX", "file.tsx"),
    ("TypeScript", "file.ts"),
    ("YAML", "file.yaml"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Language,
    Ending,
}

#[derive(Clone, Copy)]
pub(super) struct Selector {
    owner: gpui::EntityId,
    kind: Kind,
    pub(super) previous: (Panel, bool, bool),
}

impl Selector {
    pub(super) fn is_ending(self) -> bool {
        self.kind == Kind::Ending
    }

    pub(super) fn title(self) -> &'static str {
        match self.kind {
            Kind::Language => "Choisir un langage",
            Kind::Ending => "Fins de ligne",
        }
    }

    pub(super) fn rows(
        self,
        workspace: &Workspace,
        query: &str,
    ) -> Vec<(&'static str, PanelAction)> {
        let Some(tab) = workspace
            .tabs
            .get(workspace.active)
            .filter(|t| t.editor.entity_id() == self.owner)
        else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        match self.kind {
            Kind::Language => {
                for &(label, path) in LANGUAGES {
                    if language_tools::matches(path) && workspace.market.support(path).is_none() {
                        continue;
                    }
                    let name = view::action_key(label);
                    if query.split_whitespace().all(|word| {
                        name.contains(word)
                            || path.strip_prefix("file.").is_some_and(|ext| ext == word)
                    }) {
                        rows.push((label, PanelAction::Choice(path)));
                    }
                }
            }
            Kind::Ending => {
                let current = match tab.line_endings {
                    LineEndings::Mixed => "Actuellement · mixtes",
                    LineEndings::Cr => "Actuellement · CR",
                    LineEndings::Lf => "Actuellement · LF",
                    LineEndings::CrLf => "Actuellement · CRLF",
                };
                rows.push((current, PanelAction::Heading));
                if tab.dirty {
                    rows.push((
                        "Vos modifications seront aussi enregistrées.",
                        PanelAction::Heading,
                    ));
                }
                rows.extend([
                    ("Enregistrer en LF", PanelAction::Choice("LF")),
                    ("Enregistrer en CRLF", PanelAction::Choice("CRLF")),
                ]);
            }
        }
        rows
    }

    pub(super) fn checked(self, tab: &Document, choice: &'static str) -> bool {
        match self.kind {
            Kind::Language => tab.language_override.unwrap_or_default() == choice,
            Kind::Ending => matches!(
                (tab.line_endings, choice),
                (LineEndings::Lf, "LF") | (LineEndings::CrLf, "CRLF")
            ),
        }
    }
}

impl Document {
    pub(super) fn language_path(&self) -> &str {
        self.language_override.unwrap_or(&self.path)
    }

    pub(super) fn converted_contents(
        &self,
        ending: language::LineEnding,
        cx: &App,
    ) -> Result<String> {
        ensure!(self.draft_title.is_none(), "Enregistrez d’abord le fichier");
        let editor = self.editor.read(cx);
        ensure!(!editor.read_only(cx), storage::READ_ONLY);
        let text = editor.text(cx);
        if ending == language::LineEnding::Windows {
            let separators = text.bytes().filter(|byte| *byte == b'\n').count();
            ensure!(
                text.len().saturating_add(separators) <= storage::MAX as usize,
                "Limite de 2 Mio"
            );
        }
        Ok(match ending {
            language::LineEnding::Unix => text,
            language::LineEnding::Windows => text.replace('\n', "\r\n"),
        })
    }

    pub(super) fn semantic_server(&self) -> Option<&'static str> {
        // The companion derives the LSP document type from the real project path.
        if languages::name(self.language_path()) != languages::name(&self.path) {
            return None;
        }
        semantic::server_name(&self.path)
    }
}

impl Workspace {
    pub(super) fn select_document_option(
        &mut self,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.local_format_pending() {
            self.message("Terminez l’opération en cours", true, cx);
            return;
        }
        if let Some(selector) = self.palette.selector {
            self.dismiss(window, cx);
            if selector.kind == kind {
                return;
            }
        }
        if self.form.is_some() {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if kind == Kind::Ending {
            if tab.draft_title.is_some() {
                return self.message("Enregistrez d’abord le fichier", true, cx);
            }
            if tab.editor.read(cx).read_only(cx) {
                return self.message(storage::READ_ONLY, true, cx);
            }
        }
        self.palette.selector = Some(Selector {
            kind,
            owner: tab.editor.entity_id(),
            previous: (
                self.panel,
                self.sidebar && self.panel != Panel::Actions,
                false,
            ),
        });
        self.present(Form::ActionFilter, window, cx);
    }

    pub(super) fn choose_document_option(
        &mut self,
        choice: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selector) = self.palette.selector else {
            return;
        };
        if !matches!(self.form, Some(Form::ActionFilter))
            || self.busy
            || self.local_format_pending()
            || !self
                .action_rows(cx)
                .iter()
                .any(|(_, action)| *action == PanelAction::Choice(choice))
        {
            return;
        }
        self.dismiss(window, cx);
        if selector.kind == Kind::Ending {
            let ending = match choice {
                "LF" => language::LineEnding::Unix,
                "CRLF" => language::LineEnding::Windows,
                _ => return,
            };
            self.write_document(None, Some(ending), window, cx);
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let path = if choice.is_empty() { &tab.path } else { choice };
        let language = if language_tools::matches(path) {
            self.market.support(path).map(|s| s.language.clone())
        } else {
            match languages::load(path, cx) {
                Ok(language) => language,
                Err(error) => return self.message(format!("Langage · {error:#}"), true, cx),
            }
        };
        let registry = languages::markdown(path).then(|| self.preview.registry(cx));
        if let Err(error) = self.snippets.load(&snippets::scope(language.as_deref())) {
            self.message(format!("Extraits · {error:#}"), true, cx);
        }
        self.invalidate_language_items();
        if let Some(name) = self.tabs[self.active].semantic_server() {
            diagnostics::invalidate(self, name, cx);
        }
        let tab = &mut self.tabs[self.active];
        tab.language_override = (!choice.is_empty()).then_some(choice);
        if tab.semantic_server().is_none() {
            tab.format_on_save = false;
        }
        tab.editor.update(cx, |editor, cx| {
            editor.dismiss_menus_and_popups(true, window, cx);
            editor.invalidate_paired_hints(cx);
        });
        tab.buffer.update(cx, |buffer, cx| {
            if let Some(registry) = registry {
                buffer.set_language_registry(registry);
            }
            buffer.set_language_async(language.clone(), cx);
        });
        tab.language = language;
        cx.notify();
    }
}
