use super::*;
#[path = "call_hierarchy.rs"]
pub(super) mod calls;
#[path = "completion.rs"]
pub(super) mod completion;
#[path = "diagnostics.rs"]
pub(super) mod diagnostics;
#[path = "formatting.rs"]
pub(super) mod formatting;
#[path = "rename.rs"]
pub(super) mod rename;
use editor::ToOffset;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Method {
    Definition,
    References,
    IncomingCalls,
    OutgoingCalls,
    TypeDefinition,
    Implementation,
    Hover,
    Rename,
    Diagnostics,
    ProjectDiagnostics,
    Completion,
    SignatureHelp,
    CodeAction,
    InlayHint,
    Formatting,
    RangeFormatting,
}

impl Method {
    pub fn hierarchy(self) -> bool {
        matches!(self, Self::IncomingCalls | Self::OutgoingCalls)
    }
    pub const ALL: [Self; 15] = [
        Self::Completion,
        Self::SignatureHelp,
        Self::CodeAction,
        Self::InlayHint,
        Self::Formatting,
        Self::RangeFormatting,
        Self::Diagnostics,
        Self::Definition,
        Self::References,
        Self::IncomingCalls,
        Self::OutgoingCalls,
        Self::TypeDefinition,
        Self::Implementation,
        Self::Hover,
        Self::Rename,
    ];
    pub fn diagnostic(self) -> bool {
        matches!(self, Self::Diagnostics | Self::ProjectDiagnostics)
    }
    pub fn command(self) -> &'static str {
        match self {
            Self::Definition => "editor::GoToDefinition",
            Self::IncomingCalls => "call_hierarchy::ShowIncomingCalls",
            Self::OutgoingCalls => "call_hierarchy::ShowOutgoingCalls",
            Self::References => "editor::FindAllReferences",
            Self::TypeDefinition => "editor::GoToTypeDefinition",
            Self::Implementation => "editor::GoToImplementation",
            Self::Hover => "editor::Hover",
            Self::ProjectDiagnostics => "diagnostics::Deploy",
            Self::Diagnostics => "diagnostics::DeployCurrentFile",
            Self::Completion => "editor::ShowCompletions",
            Self::SignatureHelp => "editor::ShowSignatureHelp",
            Self::CodeAction => "editor::ToggleCodeActions",
            Self::InlayHint => "editor::ToggleInlayHints",
            Self::Rename => "editor::Rename",
            Self::Formatting => "editor::Format",
            Self::RangeFormatting => "editor::FormatSelections",
        }
    }
    pub fn caption(self) -> &'static str {
        match self {
            Self::Definition => "Aller à la définition",
            Self::IncomingCalls => "Appels entrants",
            Self::OutgoingCalls => "Appels sortants",
            Self::References => "Trouver les références",
            Self::TypeDefinition => "Définition du type",
            Self::Implementation => "Implémentations",
            Self::Hover => "Documentation",
            Self::ProjectDiagnostics => "Diagnostics du projet",
            Self::Diagnostics => "Diagnostics du fichier",
            Self::Completion => "Compléter le code",
            Self::SignatureHelp => "Signature de la fonction",
            Self::CodeAction => "Corrections rapides",
            Self::InlayHint => "Indices de type et de paramètre",
            Self::Rename => "Renommer le symbole…",
            Self::Formatting => "Formater le fichier",
            Self::RangeFormatting => "Formater les sélections",
        }
    }
    pub fn shortcut(self) -> &'static str {
        match self {
            Self::Definition => "F12",
            Self::IncomingCalls => "⌘K ⌘H",
            Self::OutgoingCalls => "",
            Self::References => "⌥⇧F12",
            Self::TypeDefinition => "⌘F12",
            Self::Implementation => "⇧F12",
            Self::Hover => "⌘K ⌘I",
            Self::ProjectDiagnostics => "⇧⌘M",
            Self::Diagnostics => "F8",
            Self::Completion => "⌃Espace",
            Self::SignatureHelp => "⌘I",
            Self::CodeAction => "⌘.",
            Self::InlayHint => "⌃:",
            Self::Rename => "F2",
            Self::Formatting => "⇧⌘I",
            Self::RangeFormatting => "",
        }
    }
    pub fn from_command(command: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .chain([Self::ProjectDiagnostics])
            .find(|m| m.command() == command)
    }
}

#[derive(Serialize)]
pub(crate) struct Request {
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_excerpts: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    call_root: Option<calls::Node>,
    #[serde(skip_serializing_if = "Option::is_none")]
    toolchain: Option<toolchains::Selection>,
    path: String,
    method: Method,
    offset: usize,
    buffers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    change: Option<rename::Change>,
    #[serde(skip_serializing_if = "Option::is_none")]
    formatting: Option<formatting::Options>,
}

#[derive(Deserialize)]
struct Hit {
    call: Option<calls::Edge>,
    excerpt: Option<crate::agent_context::Excerpt>,
    path: String,
    start: usize,
    end: usize,
    hash: [u8; 32],
    line: u32,
    preview: String,
    edit: Option<crate::project_search::Edit>,
    diagnostic: Option<diagnostics::Problem>,
}

#[derive(Deserialize)]
pub(crate) struct Report {
    root: Option<calls::Node>,
    pub server: String,
    pub partial: bool,
    pub description: String,
    #[serde(default)]
    pub checked: BTreeMap<String, usize>,
    hits: Vec<Hit>,
    #[serde(default)]
    suggestions: Vec<completion::Suggestion>,
    #[serde(rename = "signatureHelp", default)]
    signature_help: Option<lsp::SignatureHelp>,
    #[serde(default)]
    fixes: Vec<completion::Fix>,
    #[serde(default)]
    hints: Vec<lsp::InlayHint>,
    #[serde(default)]
    formatted: Option<formatting::Output>,
}

pub(super) struct Lookup {
    pub method: Method,
    pub report: Option<Report>,
    pub calls: Option<calls::Trail>,
}

impl Lookup {
    pub fn destination(&self, id: usize) -> Option<project_find::Destination> {
        let hit = self.report.as_ref()?.hits.get(id)?;
        let end = if self.method == Method::References || self.method.diagnostic() {
            hit.end
        } else {
            hit.start
        };
        Some(project_find::Destination {
            path: hit.path.clone(),
            range: hit.start..end,
            hash: hit.hash,
        })
    }

    pub fn rows(&self, filter: &str, include_warnings: bool) -> Vec<symbols::Row> {
        let Some(report) = &self.report else {
            return Vec::new();
        };
        let query = filter.to_lowercase();
        report
            .hits
            .iter()
            .enumerate()
            .filter(|(_, hit)| {
                if !include_warnings
                    && hit
                        .diagnostic
                        .as_ref()
                        .is_some_and(|p| p.severity == lsp::DiagnosticSeverity::WARNING)
                {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                let mut haystack = format!("{} {}", hit.path, hit.preview);
                if let Some(edge) = &hit.call {
                    haystack.push_str(&format!(" {} {}", edge.name, edge.node.path));
                }
                if let Some(problem) = &hit.diagnostic {
                    haystack.push_str(&format!(" {} {}", problem.label(), problem.message));
                }
                let haystack = haystack.to_lowercase();
                query.split_whitespace().all(|word| haystack.contains(word))
            })
            .map(|(id, hit)| symbols::Row {
                label: if let Some(edge) = &hit.call {
                    edge.caption().into()
                } else {
                    hit.diagnostic
                        .as_ref()
                        .map(|d| d.label().into())
                        .unwrap_or_else(|| hit.preview.clone().into())
                },
                path: hit.path.as_str().into(),
                line: hit.line,
                depth: 0,
                ancestor: false,
                id,
            })
            .collect()
    }
}

pub(super) fn server_name(path: &str) -> Option<&'static str> {
    match languages::name(path) {
        "TypeScript" | "JavaScript" | "TSX" => Some("vtsls"),
        "Rust" => Some("rust-analyzer"),
        "Python" if !path.ends_with(".mpy") => Some("basedpyright"),
        _ => None,
    }
}

fn cursor(tab: &Document, cx: &App) -> usize {
    let editor = tab.editor.read(cx);
    editor
        .selections
        .newest_anchor()
        .head()
        .to_offset(&editor.buffer().read(cx).read(cx))
        .0
}

impl Workspace {
    pub(super) fn navigation_server(&self) -> Option<&'static str> {
        if !matches!(&self.project,Some(Project::Server(remote)) if remote.is_paired()) {
            return None;
        }
        self.tabs.get(self.active)?.semantic_server()
    }

    fn navigation_request(&self, method: Method, name: &str, offset: usize, cx: &App) -> Request {
        Request {
            call_root: None,
            agent_excerpts: None,
            toolchain: toolchains::selection(&self.project, &self.settings, name),
            change: None,
            formatting: None,
            path: self.tabs[self.active].path.clone(),
            method,
            offset,
            buffers: self
                .tabs
                .iter()
                .filter(|doc| server_name(&doc.path) == Some(name))
                .map(|doc| (doc.path.clone(), doc.editor.read(cx).text(cx)))
                .collect(),
        }
    }

    pub(super) fn capture_navigation(
        &mut self,
        method: Method,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.navigation_server().is_none() || !self.accepts_editor_commands(window, cx) {
            cx.propagate();
            return;
        }
        cx.stop_propagation();
        self.navigate_symbol(method, window, cx);
    }

    pub(super) fn navigate_symbol(
        &mut self,
        method: Method,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        if method == Method::ProjectDiagnostics {
            self.open_project_diagnostics(window, cx);
            return;
        }
        if matches!(method, Method::Formatting | Method::RangeFormatting) {
            if method == Method::Formatting && self.local_tools_active() {
                self.local_language_command("format", window, cx);
            } else {
                self.format_documents(method, formatting::After::Manual, window, cx);
            }
            return;
        }
        if method == Method::Completion {
            self.show_completions(false, window, cx);
            return;
        }
        let Some(name) = self.navigation_server() else {
            self.message(
                "Ouvrez un fichier Rust, Python, JavaScript ou TypeScript sur Ce Mac",
                false,
                cx,
            );
            return;
        };
        let Some(Project::Server(remote)) = self.project.clone() else {
            return;
        };
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if method == Method::InlayHint {
            self.focus(window, cx);
            tab.editor.update(cx, |editor, cx| {
                editor.toggle_inlay_hints(&editor::actions::ToggleInlayHints, window, cx)
            });
            return;
        }
        if method == Method::CodeAction {
            self.focus(window, cx);
            tab.editor.update(cx, |editor, cx| {
                editor.toggle_code_actions(&Default::default(), window, cx)
            });
            return;
        }
        if method == Method::SignatureHelp {
            self.focus(window, cx);
            tab.editor.update(cx, |editor, cx| {
                editor.show_signature_help(&editor::actions::ShowSignatureHelp, window, cx)
            });
            return;
        }
        let editor_id = tab.editor.entity_id();
        let offset = cursor(tab, cx);
        let request = self.navigation_request(method, name, offset, cx);
        if method.hierarchy() {
            self.begin_hierarchy(request, window, cx);
            return;
        }
        let digest = crate::project_search::hash(&tab.editor.read(cx).text(cx));
        let inputs = (method == Method::Diagnostics).then(|| diagnostics::inputs(self, name, cx));
        if method == Method::Rename {
            if tab.editor.read(cx).read_only(cx) {
                self.message(storage::READ_ONLY, true, cx);
                return;
            }
            self.open_rename(remote, request, editor_id, digest, window, cx);
            return;
        }
        self.symbols = Some(symbols::Picker::lookup(
            (self.sidebar, self.compact_panel),
            method,
        ));
        self.sidebar = true;
        self.compact_panel = true;
        self.present(Form::Symbols, window, cx);
        let owner = self.input.entity_id();
        let job = cx.background_spawn(async move {
            let Reply::Navigation(report) =
                storage::paired_request(&remote, ssh::PairedRequest::Navigation(request))?
            else {
                anyhow::bail!("Connexion Ce Mac non vérifiée")
            };
            ensure!(
                report.server == name && report.hits.len() <= 300,
                "Réponse inattendue du serveur de langage"
            );
            for hit in &report.hits {
                storage::validate(&hit.path)?;
                ensure!(
                    server_name(&hit.path) == Some(name) && hit.line > 0 && hit.start <= hit.end,
                    "Position invalide"
                );
            }
            anyhow::Ok(report)
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update_in(cx, |w, window, cx| {
                if !matches!(w.form, Some(Form::Symbols)) || w.input.entity_id() != owner {
                    return;
                }
                let stale = inputs
                    .as_ref()
                    .is_some_and(|inputs| *inputs != diagnostics::inputs(w, name, cx));
                let Some(state) = w.symbols.as_mut() else {
                    return;
                };
                let Some(lookup) = state.lookup.as_mut() else {
                    return;
                };
                state.pending = false;
                cx.notify();
                if stale
                    || !w.tabs.get(w.active).is_some_and(|tab| {
                        tab.editor.entity_id() == editor_id
                            && cursor(tab, cx) == offset
                            && crate::project_search::hash(&tab.editor.read(cx).text(cx)) == digest
                    })
                {
                    state.message = "Le document a changé · Relancez la recherche".into();
                    return;
                }
                match result {
                    Err(error) => state.message = error.to_string(),
                    Ok(report) => {
                        if method == Method::Diagnostics
                            && let Err(error) = diagnostics::install(&w.tabs[w.active], &report, cx)
                        {
                            state.message = error.to_string();
                            return;
                        }
                        let jump = !matches!(method, Method::References | Method::Diagnostics)
                            && !report.partial
                            && report.hits.len() == 1
                            && w.input.read(cx).text(cx).is_empty();
                        lookup.report = Some(report);
                        w.filter_symbols(cx);
                        if jump {
                            w.symbol_key(Command::Confirm, window, cx)
                        }
                    }
                }
            }) {
                eprintln!("Navigation: {error}");
            }
        })
        .detach();
    }
}
