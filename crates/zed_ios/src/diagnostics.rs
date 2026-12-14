use super::*;
use language::{
    Diagnostic, DiagnosticEntry, DiagnosticSet, DiagnosticSourceKind, LanguageServerId,
};
use lsp::{DiagnosticSeverity, NumberOrString};

actions!(
    diagnostics,
    [
        DeployCurrentFile,
        Deploy,
        ToggleWarnings,
        ToggleDiagnosticsRefresh
    ]
);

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

// Opening a closed result reads it over SSH. Carry only the target's
// annotations and revalidate the other open buffers after that read.
pub(in crate::ios) struct Pending {
    report: Report,
    server: &'static str,
    dependencies: BTreeMap<String, [u8; 32]>,
}

impl Pending {
    pub(in crate::ios) fn new(
        mut report: Report,
        path: &str,
        w: &Workspace,
        cx: &App,
    ) -> Option<Box<Self>> {
        let server = server_name(path)?;
        report.hits.retain(|h| h.path == path);
        Some(Box::new(Self {
            report,
            server,
            dependencies: inputs(w, server, cx),
        }))
    }

    pub(in crate::ios) fn apply(&self, w: &Workspace, cx: &mut App) -> Result<()> {
        let tab = w.tabs.get(w.active).context("Fichier fermé")?;
        let mut current = inputs(w, self.server, cx);
        current.remove(&tab.path);
        ensure!(
            current == self.dependencies && self.report.hits.iter().all(|h| h.path == tab.path),
            "Projet modifié · Relancez l’analyse"
        );
        install(tab, &self.report, cx)
    }
}

pub(super) fn install(tab: &Document, report: &Report, cx: &mut App) -> Result<()> {
    let text = tab.editor.read(cx).text(cx);
    let digest = crate::project_search::hash(&text);
    let snapshot = tab.buffer.read(cx).text_snapshot();
    let mut entries = Vec::with_capacity(report.hits.len());
    for (group_id, hit) in report
        .hits
        .iter()
        .filter(|h| report.server != "project" || h.path == tab.path)
        .enumerate()
    {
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
                source_kind: if server_name(&tab.path) == Some("basedpyright") {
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

fn drafts(workspace: &Workspace, cx: &App) -> BTreeMap<String, String> {
    workspace
        .tabs
        .iter()
        .filter(|tab| server_name(&tab.path).is_some())
        .map(|tab| (tab.path.clone(), tab.editor.read(cx).text(cx)))
        .collect()
}

pub(in crate::ios) fn agent_issues(
    report: Report,
    set: &mut crate::agent_context::DiagnosticSet,
) -> Result<()> {
    validate_report(&report)?;
    set.partial |= report.partial;
    for hit in report.hits {
        let Some(excerpt) = hit.excerpt else {
            set.partial = true;
            continue;
        };
        ensure!(
            excerpt.text.len() <= 32768 && !hit.path.contains(char::is_control),
            "Extrait distant invalide"
        );
        let problem = hit.diagnostic.context("Diagnostic manquant")?;
        set.issues.push(crate::agent_context::Issue {
            language: languages::name(&hit.path).to_lowercase(),
            path: hit.path,
            line: hit.line,
            excerpt,
            message: problem.message,
            warning: problem.severity == DiagnosticSeverity::WARNING,
        });
    }
    Ok(())
}

impl Request {
    pub(in crate::ios) fn draft_hashes(&self) -> BTreeMap<String, [u8; 32]> {
        self.buffers
            .iter()
            .map(|(p, s)| (p.clone(), crate::project_search::hash(s)))
            .collect()
    }
}

fn fetch_project(remote: &Remote, request: Request) -> Result<Report> {
    let Reply::Navigation(report) =
        storage::paired_request(remote, ssh::PairedRequest::Navigation(request))?
    else {
        anyhow::bail!("Connexion Ce Mac non vérifiée")
    };
    validate_report(&report)?;
    Ok(report)
}

pub(in crate::ios) fn draft_hashes(workspace: &Workspace, cx: &App) -> BTreeMap<String, [u8; 32]> {
    drafts(workspace, cx)
        .into_iter()
        .map(|(p, s)| (p, crate::project_search::hash(&s)))
        .collect()
}

pub(in crate::ios) fn file_severities(
    remote: &Remote,
    request: Request,
) -> Result<(BTreeMap<String, DiagnosticSeverity>, bool)> {
    let report = fetch_project(remote, request)?;
    let mut files = BTreeMap::<String, DiagnosticSeverity>::new();
    for hit in report.hits {
        if let Some(problem) = hit.diagnostic {
            let severity = files.entry(hit.path).or_insert(problem.severity);
            *severity = (*severity).min(problem.severity);
        }
    }
    Ok((files, report.partial))
}

fn validate_report(report: &Report) -> Result<()> {
    ensure!(
        report.server == "project" && report.hits.len() <= 300,
        "Relancez le compagnon Ce Mac mis à jour."
    );
    ensure!(
        report.checked.iter().all(|(server, n)| matches!(
            server.as_str(),
            "basedpyright" | "vtsls" | "rust-analyzer"
        ) && (1..=1000).contains(n)),
        "Périmètre des diagnostics invalide"
    );
    for hit in &report.hits {
        storage::validate(&hit.path)?;
        ensure!(
            server_name(&hit.path).is_some_and(|s| report.checked.contains_key(s))
                && hit.line > 0
                && hit.start <= hit.end
                && hit.end <= 2 * 1024 * 1024
                && hit.diagnostic.as_ref().is_some_and(|p| matches!(
                    p.severity,
                    DiagnosticSeverity::ERROR | DiagnosticSeverity::WARNING
                )),
            "Diagnostic de projet invalide"
        );
    }
    Ok(())
}

impl Report {
    pub(in crate::ios) fn counts(&self) -> (usize, usize) {
        let errors = self
            .hits
            .iter()
            .filter(|h| {
                h.diagnostic
                    .as_ref()
                    .is_some_and(|p| p.severity == DiagnosticSeverity::ERROR)
            })
            .count();
        let warnings = self
            .hits
            .iter()
            .filter(|h| {
                h.diagnostic
                    .as_ref()
                    .is_some_and(|p| p.severity == DiagnosticSeverity::WARNING)
            })
            .count();
        (errors, warnings)
    }
}

impl Workspace {
    pub(in crate::ios) fn paired_diagnostics(&self) -> bool {
        matches!(&self.project, Some(Project::Server(remote)) if remote.is_paired())
    }

    pub(in crate::ios) fn open_project_diagnostics(
        &mut self,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() || !self.paired_diagnostics() {
            return;
        }
        self.symbols = Some(symbols::Picker::lookup(
            (self.sidebar, self.compact_panel),
            Method::ProjectDiagnostics,
        ));
        self.sidebar = true;
        self.compact_panel = true;
        self.present(Form::Symbols, win, cx);
        self.refresh_diagnostics(win, cx);
    }

    pub(in crate::ios) fn toggle_diagnostic_refresh(
        &mut self,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.symbols.as_mut() else {
            return;
        };
        if state.pending {
            // The analysis already on the host may finish. Its generation
            // cannot publish over this view, even after an immediate restart.
            self.diagnostic_generation = self.diagnostic_generation.wrapping_add(1);
            state.pending = false;
            state.message = "Actualisation annulée".into();
            cx.notify();
        } else {
            self.refresh_diagnostics(win, cx)
        }
    }

    pub(in crate::ios) fn diagnostic_request(&self, agent: bool, cx: &App) -> Request {
        Request {
            method: Method::ProjectDiagnostics,
            call_root: None,
            agent_excerpts: agent.then_some(true),
            path: String::new(),
            offset: 0,
            toolchain: toolchains::selection(&self.project, &self.settings, "basedpyright"),
            buffers: drafts(self, cx),
            change: None,
            formatting: None,
        }
    }

    fn refresh_diagnostics(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        let Some(Project::Server(remote)) =
            self.project.clone().filter(|_| self.paired_diagnostics())
        else {
            return;
        };
        let Some(state) = self.symbols.as_mut() else {
            return;
        };
        let Some(lookup) = state
            .lookup
            .as_mut()
            .filter(|l| l.method == Method::ProjectDiagnostics)
        else {
            return;
        };
        state.revision = state.revision.wrapping_add(1);
        state.message.clear();
        state.rows.clear();
        state.pending = true;
        lookup.report = None;
        self.diagnostic_generation = self.diagnostic_generation.wrapping_add(1);
        let generation = self.diagnostic_generation;
        let owner = self.input.entity_id();
        let request = self.diagnostic_request(false, cx);
        let hashes = request.draft_hashes();
        cx.notify();
        let job = cx.background_spawn(async move { fetch_project(&remote, request) });
        cx.spawn_in(win, async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update_in(cx, |w, _, cx| {
                if w.input.entity_id() != owner
                    || w.diagnostic_generation != generation
                    || !matches!(w.form, Some(Form::Symbols))
                {
                    return;
                }
                let current = draft_hashes(w, cx);
                let Some(state) = w.symbols.as_mut() else {
                    return;
                };
                let Some(lookup) = state
                    .lookup
                    .as_mut()
                    .filter(|l| l.method == Method::ProjectDiagnostics)
                else {
                    return;
                };
                state.pending = false;
                cx.notify();
                if current != hashes {
                    state.message = "Brouillons modifiés · Relancez l’analyse".into();
                    return;
                }
                match result {
                    Err(e) => state.message = e.to_string(),
                    Ok(report) => {
                        for tab in &w.tabs {
                            if server_name(&tab.path)
                                .is_some_and(|s| report.checked.contains_key(s))
                                && let Err(error) = install(tab, &report, cx)
                            {
                                state.message = error.to_string();
                                return;
                            }
                        }
                        lookup.report = Some(report);
                        w.filter_symbols(cx);
                    }
                }
            }) {
                eprintln!("Diagnostics: {error}");
            }
        })
        .detach();
    }
}
