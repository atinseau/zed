use super::*;
use language::{
    Diagnostic, DiagnosticEntry, DiagnosticSet, DiagnosticSourceKind, LanguageServerId,
};
use lsp::{DiagnosticSeverity, NumberOrString};

actions!(diagnostics, [DeployCurrentFile]);

const PAIRED: LanguageServerId = LanguageServerId(1);

#[derive(Deserialize)]
pub(in crate::ios) struct Problem {
    pub message: String,
    pub severity: DiagnosticSeverity,
    #[serde(default)]
    unnecessary: bool,
    source: String,
    code: String,
}

impl Problem {
    pub fn label(&self) -> String {
        let level = match self.severity {
            DiagnosticSeverity::ERROR => "Erreur",
            DiagnosticSeverity::WARNING => "Avertissement",
            DiagnosticSeverity::HINT => "Suggestion",
            _ => "Information",
        };
        format!("{level} · {} {}", self.source, self.code)
            .trim_end()
            .to_owned()
    }
}

impl Report {
    pub(in crate::ios) fn excerpt(&self, id: usize) -> Option<&str> {
        Some(self.hits.get(id)?.preview.as_str())
    }

    pub(in crate::ios) fn problem(&self, id: usize) -> Option<&Problem> {
        self.hits.get(id)?.diagnostic.as_ref()
    }
}

pub(super) fn inputs(workspace: &Workspace, server: &str, cx: &App) -> BTreeMap<String, [u8; 32]> {
    workspace
        .tabs
        .iter()
        .filter(|tab| server_name(&tab.path) == Some(server))
        .map(|tab| {
            (
                tab.path.clone(),
                crate::project_search::hash(&tab.editor.read(cx).text(cx)),
            )
        })
        .collect()
}

pub(super) fn install(tab: &Document, report: &Report, cx: &mut App) -> Result<()> {
    let text = tab.editor.read(cx).text(cx);
    let digest = crate::project_search::hash(&text);
    let snapshot = tab.buffer.read(cx).text_snapshot();
    let mut entries = Vec::with_capacity(report.hits.len());
    for (group_id, hit) in report.hits.iter().enumerate() {
        let problem = hit.diagnostic.as_ref().context("Diagnostic manquant")?;
        ensure!(
            hit.path == tab.path && hit.hash == digest && text.get(hit.start..hit.end).is_some(),
            "La position de ce diagnostic a changé"
        );
        // F8 skips empty ranges. Underline the adjacent code point as the desktop
        // does, while keeping the original LSP insertion point in the picker.
        let mut start = hit.start;
        let mut end = hit.end;
        if start == end || text.get(start..end) == Some("\n") {
            end = start;
            if let Some(ch) = text[start..].chars().next().filter(|ch| *ch != '\n') {
                end += ch.len_utf8();
            } else if let Some(ch) = text[..start].chars().next_back().filter(|ch| *ch != '\n') {
                start -= ch.len_utf8();
            }
        }
        let range = snapshot.offset_to_point_utf16(start)..snapshot.offset_to_point_utf16(end);
        entries.push(DiagnosticEntry::new(
            range,
            Diagnostic {
                group_id,
                is_primary: true,
                severity: problem.severity,
                is_unnecessary: problem.unnecessary,
                source: Some(problem.source.clone()),
                code: (!problem.code.is_empty())
                    .then(|| NumberOrString::String(problem.code.clone())),
                message: problem.message.clone().into(),
                source_kind: if report.server == "basedpyright" {
                    DiagnosticSourceKind::Pushed
                } else {
                    DiagnosticSourceKind::Pulled
                },
                ..Default::default()
            },
        ));
    }
    let diagnostics = DiagnosticSet::new(entries, &snapshot);
    tab.buffer.update(cx, |buffer, cx| {
        buffer.update_diagnostics(PAIRED, diagnostics, cx)
    });
    Ok(())
}

pub(in crate::ios) fn invalidate(workspace: &Workspace, server: &str, cx: &mut App) {
    // An edited dependency can also change the type of a caller in a different tab.
    for tab in &workspace.tabs {
        if server_name(&tab.path) == Some(server)
            && !tab
                .buffer
                .read(cx)
                .buffer_diagnostics(Some(PAIRED))
                .is_empty()
        {
            tab.buffer.update(cx, |buffer, cx| {
                buffer.update_diagnostics(PAIRED, DiagnosticSet::new([], buffer), cx);
            });
        }
    }
}

impl Workspace {
    pub(in crate::ios) fn step_diagnostic(
        &mut self,
        previous: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if tab
            .buffer
            .read(cx)
            .buffer_diagnostics(Some(PAIRED))
            .is_empty()
        {
            self.navigate_symbol(Method::Diagnostics, window, cx);
            return;
        }
        tab.editor.update(cx, |editor, cx| {
            if previous {
                editor.go_to_prev_diagnostic(&Default::default(), window, cx);
            } else {
                editor.go_to_diagnostic(&Default::default(), window, cx);
            }
        });
        let offset = cursor(tab, cx);
        let buffer = tab.buffer.read(cx);
        let message = buffer
            .buffer_diagnostics(Some(PAIRED))
            .into_iter()
            .find(|entry| buffer.offset_for_anchor(&entry.range.start) == offset)
            .map(|entry| entry.diagnostic.message.as_str().to_owned());
        if let Some(message) = message {
            self.message(message, false, cx);
        }
    }
}
