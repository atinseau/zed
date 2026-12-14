use super::*;
use project::project_settings::GoToDiagnosticSeverityFilter as Severity;
use semantic::diagnostics;
use std::{collections::BTreeSet, path::Path};

actions!(project_panel, [SelectNextGitEntry, SelectPrevGitEntry]);

#[derive(
    PartialEq, Clone, Default, Debug, serde::Deserialize, schemars::JsonSchema, gpui::Action,
)]
#[action(namespace = project_panel)]
#[serde(deny_unknown_fields)]
pub(in crate::ios) struct SelectNextDiagnostic {
    #[serde(default)]
    pub severity: Severity,
}

#[derive(
    PartialEq, Clone, Default, Debug, serde::Deserialize, schemars::JsonSchema, gpui::Action,
)]
#[action(namespace = project_panel)]
#[serde(deny_unknown_fields)]
pub(in crate::ios) struct SelectPrevDiagnostic {
    #[serde(default)]
    pub severity: Severity,
}

#[derive(Default)]
pub(in crate::ios) struct State {
    pub open: bool,
    pub caption: Option<String>,
    pub pending: Option<gpui::Task<()>>,
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Git,
    Problems(Severity),
}

#[derive(Clone, Copy)]
pub(super) struct Step {
    kind: Kind,
    next: bool,
}

impl Step {
    fn supported(self, w: &Workspace) -> bool {
        match self.kind {
            Kind::Git => w.git_supported(),
            Kind::Problems(_) => w.paired_diagnostics(),
        }
    }
}

pub(in crate::ios) const GIT: &str = "project_panel::SelectNextGitEntry";
pub(in crate::ios) const DIAGNOSTIC: &str = "project_panel::SelectNextDiagnostic";
pub(super) fn commands(w: &Workspace) -> impl Iterator<Item = (&'static str, &'static str, Step)> {
    let problems = Kind::Problems(Severity::default());
    [
        (
            GIT,
            "Fichier Git modifié suivant",
            Step {
                kind: Kind::Git,
                next: true,
            },
        ),
        (
            "project_panel::SelectPrevGitEntry",
            "Fichier Git modifié précédent",
            Step {
                kind: Kind::Git,
                next: false,
            },
        ),
        (
            DIAGNOSTIC,
            "Fichier avec diagnostic suivant",
            Step {
                kind: problems,
                next: true,
            },
        ),
        (
            "project_panel::SelectPrevDiagnostic",
            "Fichier avec diagnostic précédent",
            Step {
                kind: problems,
                next: false,
            },
        ),
    ]
    .into_iter()
    .filter(move |(_, _, step)| step.supported(w))
}

pub(super) fn bind(
    list: gpui::Stateful<gpui::Div>,
    w: &Workspace,
    cx: &Cx,
) -> gpui::Stateful<gpui::Div> {
    list.when(w.git_supported(), |list| {
        list.on_action(cx.listener(|w, _: &SelectNextGitEntry, win, cx| {
            w.navigate_tree(
                Step {
                    kind: Kind::Git,
                    next: true,
                },
                win,
                cx,
            )
        }))
        .on_action(cx.listener(|w, _: &SelectPrevGitEntry, win, cx| {
            w.navigate_tree(
                Step {
                    kind: Kind::Git,
                    next: false,
                },
                win,
                cx,
            )
        }))
    })
    .when(w.paired_diagnostics(), |list| {
        list.on_action(cx.listener(|w, a: &SelectNextDiagnostic, win, cx| {
            w.navigate_tree(
                Step {
                    kind: Kind::Problems(a.severity),
                    next: true,
                },
                win,
                cx,
            )
        }))
        .on_action(cx.listener(|w, a: &SelectPrevDiagnostic, win, cx| {
            w.navigate_tree(
                Step {
                    kind: Kind::Problems(a.severity),
                    next: false,
                },
                win,
                cx,
            )
        }))
    })
}

fn control(
    cx: &Cx,
    id: &'static str,
    glyph: &'static str,
    action: impl Fn(&mut Workspace, &mut Window, &mut Cx) + 'static,
) -> gpui::Div {
    let control = div()
        .flex_none()
        .child(button(cx, id, glyph, "", BLUE, action).size(px(44.)));
    #[cfg(target_env = "sim")]
    let control = workspace_smoke::agent_diagnostics_smoke::locate(id, control);
    control
}

pub(super) fn toggle(cx: &Cx) -> gpui::Div {
    control(cx, "tree-navigate", "chevron_down_up", |w, win, cx| {
        w.tree_nav.open = true;
        w.notice.clear();
        w.tree_menu = false;
        win.focus(&w.tree_focus, cx);
        win.dismiss_virtual_keyboard();
        cx.notify();
    })
}

pub(super) fn menu(w: &Workspace, cx: &Cx) -> gpui::Div {
    let line = |title: &'static str, kind: Kind, prev, next| {
        row()
            .h(px(44.))
            .pl_3()
            .child(label(title.to_owned()))
            .child(control(cx, prev, "arrow_up", move |w, win, cx| {
                w.navigate_tree(Step { kind, next: false }, win, cx)
            }))
            .child(control(cx, next, "arrow_down", move |w, win, cx| {
                w.navigate_tree(Step { kind, next: true }, win, cx)
            }))
    };
    div()
        .flex_none()
        .bg(rgb(TITLE))
        .border_b_1()
        .border_color(rgb(LINE))
        .child(line(
            "Modifiés",
            Kind::Git,
            "tree-git-prev",
            "tree-git-next",
        ))
        .when(w.paired_diagnostics(), |menu| {
            menu.child(line(
                "Diagnostics",
                Kind::Problems(Severity::default()),
                "tree-diag-prev",
                "tree-diag-next",
            ))
        })
}

fn changed(project: &Project) -> Result<Vec<String>> {
    let report = storage::git(
        project,
        source_control::Request {
            command: GitCommand::Status,
            revision: String::new(),
        },
    )?;
    ensure!(report.initialized, "Aucun dépôt Git dans ce projet");
    let mut files = BTreeSet::new();
    for change in &report.files {
        if matches!(change.kind.as_str(), "M" | "T") {
            storage::validate(&change.path)?;
            files.insert(change.path.clone());
        }
    }
    for change in report.files {
        if !change.staged && matches!(change.kind.as_str(), "D" | "!") {
            files.remove(&change.path);
        }
    }
    Ok(files.into_iter().collect())
}

fn choose(files: &[(String, &str)], current: Option<&str>, next: bool) -> Option<usize> {
    let current = current.map(Path::new);
    let mut before = None;
    let mut after = None;
    for (i, (p, _)) in files.iter().enumerate() {
        let path = Path::new(p);
        if current.is_some_and(|c| path == c) {
            continue;
        }
        if current.map_or(!next, |c| path < c) {
            before = Some(i);
        } else {
            after = Some(i);
            break;
        }
    }
    // Zed falls back to the closest candidate in the other direction at the boundary.
    if next {
        after.or(before)
    } else {
        before.or(after)
    }
}

struct Selection {
    folder: String,
    entries: Vec<Entry>,
    index: usize,
    notice: String,
}

fn lookup(
    project: &Project,
    step: Step,
    request: Option<semantic::Request>,
    current: Option<String>,
    pin: Option<String>,
) -> Result<Selection> {
    let (mut files, partial, title) = match (step.kind, project, request) {
        (Kind::Git, _, _) => (
            changed(project)?
                .into_iter()
                .map(|p| (p, "Git"))
                .collect::<Vec<_>>(),
            false,
            "Git",
        ),
        (Kind::Problems(filter), Project::Server(remote), Some(request)) => {
            let (problems, partial) = diagnostics::file_severities(remote, request)?;
            (
                problems
                    .into_iter()
                    .filter_map(|(path, severity)| {
                        filter.matches(severity).then_some((
                            path,
                            if severity == lsp::DiagnosticSeverity::ERROR {
                                "Erreur"
                            } else {
                                "Avertissement"
                            },
                        ))
                    })
                    .collect(),
                partial,
                "Diagnostics",
            )
        }
        _ => anyhow::bail!("Connexion Ce Mac requise"),
    };
    files.sort_unstable_by(|a, b| Path::new(&a.0).cmp(Path::new(&b.0)));
    let scope = if partial { " · partiel" } else { "" };
    let Some(i) = choose(&files, current.as_deref(), step.next) else {
        anyhow::bail!("{title}{scope} · Aucun autre fichier correspondant")
    };
    let (path, level) = &files[i];
    let folder = parent(path).to_owned();
    let Reply::Entries(entries) = storage::perform(project, &folder, &Operation::List, pin)? else {
        anyhow::bail!("Dossier inaccessible")
    };
    let index = entries
        .iter()
        .position(|e| !e.folder && e.name == leaf(path))
        .context("Fichier indisponible · actualisez le projet")?;
    Ok(Selection {
        folder,
        entries,
        index,
        notice: format!("{level}{scope} · {}/{}", i + 1, files.len()),
    })
}

impl Workspace {
    fn tree_anchor(&self) -> Option<String> {
        self.selected_entry_index()
            .map(|i| join(&self.directory, &self.entries[i].name))
    }

    pub(super) fn navigate_tree(&mut self, step: Step, win: &mut Window, cx: &mut Cx) {
        if self.busy
            || self.form.is_some()
            || self.tree_nav.pending.is_some()
            || !step.supported(self)
        {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        let pin = if let Project::Server(server) = &project {
            if let Err(e) = self
                .settings
                .require_readable()
                .and_then(|_| self.profiles.require_key_ready())
            {
                self.message(e.to_string(), true, cx);
                return;
            }
            storage::pin(server, &self.settings)
        } else {
            None
        };
        self.panel = Panel::Files;
        self.sidebar = true;
        self.compact_panel = true;
        self.tree_menu = false;
        win.focus(&self.tree_focus, cx);
        win.dismiss_virtual_keyboard();
        let directory = self.directory.clone();
        let anchor = self.tree_anchor();
        let current = anchor.clone();
        let source = project.clone();
        let diagnostic = matches!(step.kind, Kind::Problems(_));
        let request = diagnostic.then(|| self.diagnostic_request(false, cx));
        let hashes = request.as_ref().map(semantic::Request::draft_hashes);
        if self.tree_nav.open {
            self.notice.clear();
            self.error = false;
            cx.notify();
        } else {
            self.message(
                if diagnostic {
                    "Diagnostics…"
                } else {
                    "Git…"
                },
                false,
                cx,
            );
        }
        let job = cx.background_spawn(async move { lookup(&source, step, request, current, pin) });
        self.tree_nav.pending = Some(cx.spawn_in(win, async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update_in(cx, |w, win, cx| {
                w.tree_nav.pending = None;
                cx.notify();
                if w.busy
                    || w.form.is_some()
                    || w.project.as_ref() != Some(&project)
                    || w.panel != Panel::Files
                    || w.directory != directory
                    || w.tree_anchor() != anchor
                    || !w.tree_focus.is_focused(win)
                {
                    return;
                }
                if hashes.is_some_and(|h| h != diagnostics::draft_hashes(w, cx)) {
                    w.message("Brouillons modifiés · relancez les diagnostics", true, cx);
                    return;
                }
                match result {
                    Ok(target) => {
                        w.directory = target.folder;
                        w.entries = target.entries;
                        w.select_entry(target.index, false, win, cx);
                        w.remember(cx);
                        if w.tree_nav.open {
                            w.tree_nav.caption = Some(target.notice);
                        } else {
                            w.message(target.notice, false, cx);
                        }
                    }
                    Err(error) => w.message(error.to_string(), true, cx),
                }
            }) {
                eprintln!("Navigation fermée · {error}");
            }
        }));
    }
}
