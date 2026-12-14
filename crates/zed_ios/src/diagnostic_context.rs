//! Explicit, read-only snapshots. Never send or replace an attachment on refresh.
use super::*;
use crate::agent_context::{DiagnosticAttachment, DiagnosticSet, Excerpt, Issue, Levels};
use uuid::Uuid;

#[derive(Default)]
pub(super) enum Picker {
    #[default]
    Idle,
    Loading(Uuid),
    Error(String),
    Choices {
        set: DiagnosticSet,
        preview: Option<DiagnosticAttachment>,
        error: Option<String>,
    },
}

pub(super) fn check_local(
    set: &mut DiagnosticSet,
    path: String,
    toml: bool,
    text: String,
) -> Result<()> {
    ensure!(!path.contains(char::is_control), "Chemin invalide");
    let problems = if toml {
        crate::toml_tools::request(&text, false)?.problems
    } else {
        language_tools::request("check", &text, 0)?
            .items
            .into_iter()
            .map(|item| crate::toml_tools::Problem {
                start: item.start,
                end: item.end,
                label: item.label,
            })
            .collect()
    };
    let lines: Vec<_> = text.split('\n').collect();
    let mut offset = 0;
    let starts: Vec<_> = lines
        .iter()
        .map(|line| {
            let start = offset;
            offset += line.encode_utf16().count() + 1;
            start
        })
        .collect();
    for problem in problems {
        if set.issues.len() >= 300 {
            set.partial = true;
            break;
        }
        ensure!(
            problem.start <= problem.end && problem.end < offset,
            "Position locale invalide"
        );
        let row = starts.partition_point(|i| *i <= problem.start) - 1;
        let end = starts.partition_point(|i| *i <= problem.end);
        let first = row.saturating_sub(2);
        let context = &lines[first..(end + 2).min(lines.len())];
        if context.iter().map(|l| l.len() + 1).sum::<usize>() > 32769 {
            set.partial = true;
            continue;
        }
        set.issues.push(Issue {
            path: path.clone(),
            language: if toml { "toml" } else { "html" }.into(),
            line: row as u32 + 1,
            excerpt: Excerpt {
                first: first as u32 + 1,
                text: context.join("\n"),
            },
            message: problem.label,
            warning: false,
        });
    }
    Ok(())
}

impl Workspace {
    fn local_diagnostics(&self, t: &Document) -> bool {
        t.draft_title.is_none()
            && language_tools::matches(t.language_path())
            && self.market.support(t.language_path()).is_some()
    }

    pub(super) fn has_diagnostic_context(&self) -> bool {
        self.paired_diagnostics() || self.tabs.iter().any(|t| self.local_diagnostics(t))
    }

    pub(super) fn diagnostic_context_stamp(&self, cx: &App) -> Result<[u8; 32]> {
        let paired = self.paired_diagnostics();
        let mut buffers: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| {
                self.local_diagnostics(t) || (paired && semantic::server_name(&t.path).is_some())
            })
            .map(|t| {
                (
                    &t.path,
                    t.language_path(),
                    self.local_diagnostics(t),
                    crate::project_search::hash(&t.editor.read(cx).text(cx)),
                )
            })
            .collect();
        buffers.sort_unstable();
        let scope = (
            self.agent_scope()?,
            paired,
            toolchains::selection(&self.project, &self.settings, "basedpyright"),
            buffers,
        );
        Ok(crate::project_search::hash(&serde_json::to_string(&scope)?))
    }

    pub(super) fn change_diagnostic_level(
        &mut self,
        levels: Option<Levels>,
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = self.composer.as_mut()
            && let Picker::Choices {
                set,
                preview,
                error,
            } = &mut session.diagnostic_picker
        {
            *preview = None;
            *error = None;
            if let Some(levels) = levels {
                match set.attachment(levels) {
                    Ok(snapshot) => *preview = Some(snapshot),
                    Err(e) => *error = Some(e.to_string()),
                }
            }
            cx.notify()
        }
    }

    pub(super) fn attach_diagnostics(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.composer.as_ref().filter(|s| s.picking) else {
            return;
        };
        let Picker::Choices {
            preview: Some(snapshot),
            ..
        } = &s.diagnostic_picker
        else {
            return;
        };
        let mut sources = s.sources.clone();
        sources.diagnostics = Some(snapshot.clone());
        let validation = self.resolve_sources(self.active, s.edit, &sources, cx);
        if let Some(s) = self.composer.as_mut() {
            if let Err(e) = validation {
                if let Picker::Choices { error, .. } = &mut s.diagnostic_picker {
                    *error = Some(e.to_string())
                }
            } else {
                s.sources = sources;
                s.diagnostic_picker = Picker::Idle;
            }
            cx.notify();
        }
    }

    pub(super) fn load_diagnostic_context(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if !self.picking_context() || !self.has_diagnostic_context() {
            return;
        }
        let stamp = self.diagnostic_context_stamp(cx);
        let id = Uuid::new_v4();
        if let Some(s) = self.composer.as_mut() {
            s.diagnostic_picker = Picker::Loading(id);
        }
        cx.notify();
        let paired = match &self.project {
            Some(Project::Server(remote)) if self.paired_diagnostics() => {
                Some((remote.clone(), self.diagnostic_request(true, cx)))
            }
            _ => None,
        };
        let local: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| self.local_diagnostics(t))
            .map(|t| {
                (
                    t.path.clone(),
                    languages::is_toml(t.language_path()),
                    t.editor.read(cx).text(cx),
                )
            })
            .collect();
        let job = cx.background_spawn(async move {
            let mut set = DiagnosticSet {
                stamp: stamp?,
                ..Default::default()
            };
            if let Some((remote, request)) = paired {
                let Reply::Navigation(report) =
                    storage::paired_request(&remote, ssh::PairedRequest::Navigation(request))?
                else {
                    anyhow::bail!("Connexion Ce Mac non vérifiée")
                };
                diagnostics::agent_issues(report, &mut set)?;
            }
            for (path, toml, text) in local {
                if check_local(&mut set, path, toml, text).is_err() {
                    set.partial = true;
                }
            }
            set.issues
                .sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
            anyhow::Ok(set)
        });
        cx.spawn_in(win, async move |view, cx| {
            let result = job.await;
            if let Err(err) = view.update_in(cx, |w, _, cx| {
                if !w.composer.as_ref().is_some_and(|s| {
                    s.picking && matches!(s.diagnostic_picker,Picker::Loading(key) if key==id)
                }) {
                    return;
                }
                let result = result.and_then(|set| {
                    ensure!(
                        w.diagnostic_context_stamp(cx)? == set.stamp,
                        "Contexte modifié · relancez l’analyse"
                    );
                    Ok(set)
                });
                if let Some(s) = w.composer.as_mut() {
                    s.diagnostic_picker = match result {
                        Ok(set) => Picker::Choices {
                            set,
                            preview: None,
                            error: None,
                        },
                        Err(e) => Picker::Error(e.to_string()),
                    };
                    cx.notify()
                }
            }) {
                eprintln!("Diagnostic context dismissed: {err}");
            }
        })
        .detach()
    }
}
