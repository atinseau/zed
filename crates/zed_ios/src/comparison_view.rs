use super::*;
use source_control::comparison::{Base, Comparison, PAGE, Query};
use storage::GitDiffBase;
#[path = "comparison_review.rs"]
mod review;
pub(in crate::ios) use review::{Review, listen};

actions!(
    git,
    [
        Diff,
        DiffHead,
        CompareWithBranch,
        ToggleDiffBase,
        Add,
        ReviewDiff
    ]
);

#[derive(
    Clone, Debug, Default, PartialEq, serde::Deserialize, schemars::JsonSchema, gpui::Action,
)]
#[action(namespace=git, deprecated_aliases=["git::BranchDiff"])]
pub struct DiffBranch;

pub(in crate::ios) const ACTIONS: &[(&str, &str)] = &[
    ("git::Diff", "Comparer les modifications du projet"),
    ("git::DiffHead", "Comparer avec HEAD"),
    ("git::DiffBranch", "Comparer avec la branche par défaut"),
    ("git::CompareWithBranch", "Comparer avec une branche…"),
    ("git::ViewStagedChanges", "Voir les fichiers indexés"),
    ("git::ViewUnstagedChanges", "Voir les fichiers hors index"),
    ("git::ToggleDiffBase", "Changer la base du diff Git"),
];

impl Workspace {
    pub(in crate::ios) fn dispatch_comparison(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        if self.form.is_some() {
            cx.propagate();
            return;
        }
        cx.stop_propagation();
        self.project_diff(command, window, cx);
    }

    pub(in crate::ios) fn load_comparison(&mut self, base: Base, cx: &mut Cx) {
        self.run_git(
            GitCommand::Compare(Query {
                base,
                ..Default::default()
            }),
            cx,
        );
    }

    pub(in crate::ios) fn project_diff(&mut self, command: &str, window: &mut Window, cx: &mut Cx) {
        if self.busy || self.form.is_some() || !self.git_supported() {
            return;
        }
        if command == "git::ToggleDiffBase" {
            if let Err(error) = self.settings.require_readable() {
                return self.message(error.to_string(), true, cx);
            }
            self.settings.git_diff_base = match self.settings.git_diff_base {
                GitDiffBase::Head => GitDiffBase::DefaultBranch,
                GitDiffBase::DefaultBranch => GitDiffBase::Head,
            };
            self.settings.checkpoint(cx);
            self.message(
                match self.settings.git_diff_base {
                    GitDiffBase::Head => "Base du diff · HEAD",
                    GitDiffBase::DefaultBranch => "Base du diff · branche par défaut",
                },
                false,
                cx,
            );
            cx.notify();
            return;
        }
        let base = match command {
            "git::CompareWithBranch" => {
                self.reveal_git(window, cx);
                self.run_git(
                    GitCommand::Branches(source_control::branches::Query {
                        compare: true,
                        ..Default::default()
                    }),
                    cx,
                );
                return;
            }
            "git::Diff" if self.settings.git_diff_base == GitDiffBase::DefaultBranch => {
                Base::DefaultBranch
            }
            "git::DiffBranch" => Base::DefaultBranch,
            "git::DiffHead" | "git::Diff" => Base::Head,
            "git::ViewStagedChanges" => Base::Staged,
            "git::ViewUnstagedChanges" => Base::Unstaged,
            _ => return,
        };
        self.reveal_git(window, cx);
        self.load_comparison(base, cx);
    }

    fn review_caption(
        &self,
        page: &Comparison,
        report: &source_control::Report,
        cx: &Cx,
    ) -> gpui::Div {
        let mut body = div().flex_none();
        let caption = match &page.query.base {
            Base::Staged => "HEAD → index".to_owned(),
            Base::Unstaged => "Index → fichiers enregistrés".to_owned(),
            Base::Head if page.ancestor.is_none() => {
                "Premier commit · fichiers enregistrés".to_owned()
            }
            Base::Head => format!("{} · HEAD → fichiers enregistrés", report.branch),
            _ => format!(
                "{} → {} · ancêtre {}",
                page.label,
                report.branch,
                page.ancestor
                    .as_deref()
                    .unwrap_or_default()
                    .chars()
                    .take(8)
                    .collect::<String>()
            ),
        };
        body = body.child(note(caption, BLUE));
        if matches!(page.query.base, Base::Branch { .. } | Base::DefaultBranch) && page.total > 0 {
            let item = div().child(
                button(
                    cx,
                    "branch-review",
                    "zed_agent",
                    "Revoir avec l’Agent",
                    BLUE,
                    |_, window, cx| {
                        window.dispatch_action(Box::new(ReviewDiff), cx);
                    },
                )
                .h(px(44.)),
            );
            #[cfg(target_env = "sim")]
            let item = workspace_smoke::agent_diagnostics_smoke::locate("branch-review", item);
            body = body.child(item);
        }
        if self.tabs.iter().any(|t| t.dirty) {
            body = body.child(note("Les brouillons non enregistrés sont exclus.", ORANGE));
        }
        body
    }

    fn review_controls(
        &self,
        page: &Comparison,
        report: &source_control::Report,
        path: &str,
        cx: &Cx,
    ) -> gpui::Div {
        let mut controls = row()
            .px_1()
            .h(px(44.))
            .flex_none()
            .bg(rgb(SELECT))
            .gap_1()
            .pl_3()
            .child(icon("file", BLUE))
            .child(label(path.to_owned()));
        if matches!(page.query.base, Base::Staged | Base::Unstaged) {
            let show_index = page.query.base == Base::Unstaged;
            if report
                .files
                .iter()
                .any(|file| file.path == path && file.staged == show_index && file.kind != "!")
            {
                let control = div().child(
                    button(
                        cx,
                        "diff-side",
                        "arrow_right_left",
                        if show_index { "Index" } else { "Hors index" },
                        BLUE,
                        move |_, window, cx| {
                            if show_index {
                                window.dispatch_action(Box::new(git_tabs::ViewStagedChanges), cx);
                            } else {
                                window.dispatch_action(Box::new(git_tabs::ViewUnstagedChanges), cx);
                            }
                        },
                    )
                    .h(px(44.)),
                );
                #[cfg(target_env = "sim")]
                let control = workspace_smoke::git_tabs_smoke::side(control);
                controls = controls.child(control);
            }
        }
        for side in report
            .files
            .iter()
            .filter(|f| f.path == path && f.kind != "!")
        {
            let staged = side.staged;
            if (page.query.base == Base::Staged && !staged)
                || (page.query.base == Base::Unstaged && staged)
            {
                continue;
            }
            let target = path.to_owned();
            let revision = report.revision.clone();
            controls = controls.child(
                button(
                    cx,
                    if staged { "diff-unstage" } else { "diff-stage" },
                    if staged {
                        "square_minus"
                    } else {
                        "square_plus"
                    },
                    if staged { "Retirer" } else { "Indexer" },
                    BLUE,
                    move |w, _, cx| {
                        if !w.git_report.as_ref().is_some_and(|r| {
                            r.revision == revision
                                && git_documents::selected_file(r, false) == Some(target.as_str())
                        }) {
                            return;
                        }
                        w.run_git(
                            if staged {
                                GitCommand::Unstage(target.clone())
                            } else {
                                GitCommand::Stage(target.clone())
                            },
                            cx,
                        )
                    },
                )
                .h(px(44.)),
            );
        }
        controls
    }

    pub(super) fn comparison_panel(
        &self,
        wide: bool,
        panel: gpui::Div,
        header: gpui::Div,
        page: &Comparison,
        report: &source_control::Report,
        cx: &Cx,
    ) -> gpui::Div {
        if !wide && page.patch.is_some() {
            return panel.child(self.review_body(page, report, false, cx));
        }
        let base = page.query.base.clone();
        let header = header
            .pl_1()
            .child(
                button(cx, "diff-back", "arrow_left", "Git", BLUE, |w, _, cx| {
                    if !w.busy
                        && let Some(report) = &mut w.git_report
                    {
                        report.comparison = None;
                        w.review.received(None);
                        cx.notify();
                    }
                })
                .h(px(44.)),
            )
            .child(label("Comparaison"))
            .child(
                button(
                    cx,
                    "diff-refresh",
                    "refresh_title",
                    "",
                    TEXT,
                    move |w, _, cx| w.load_comparison(base.clone(), cx),
                )
                .h(px(44.)),
            );
        let mut panel = panel.child(header);
        let mut intro = self.review_caption(page, report, cx);
        let mut choices = row().px_1();
        for (i, (caption, target)) in [
            ("HEAD", Base::Head),
            ("Index", Base::Staged),
            ("Hors index", Base::Unstaged),
        ]
        .into_iter()
        .enumerate()
        {
            let active = page.query.base == target;
            choices = choices.child(
                button(
                    cx,
                    ("diff-scope", i),
                    "",
                    caption,
                    if active { BLUE } else { TEXT },
                    move |w, _, cx| w.load_comparison(target.clone(), cx),
                )
                .h(px(44.))
                .when(active, |b| b.bg(rgb(SELECT))),
            );
        }
        panel = panel.child(choices);
        intro = intro.child(
            row()
                .px_1()
                .child(
                    button(
                        cx,
                        "compare-default",
                        "git_branch",
                        "Par défaut",
                        BLUE,
                        |w, _, cx| w.load_comparison(Base::DefaultBranch, cx),
                    )
                    .h(px(44.)),
                )
                .child(
                    button(
                        cx,
                        "compare-choose",
                        "",
                        "Choisir…",
                        BLUE,
                        |w, win, cx| w.project_diff("git::CompareWithBranch", win, cx),
                    )
                    .h(px(44.)),
                ),
        );
        intro = intro.child(note(
            match page.total {
                0 => "Aucune différence".into(),
                1 => "1 fichier".into(),
                n => format!("{n} fichiers"),
            },
            MUTED,
        ));
        let mut body = div()
            .id("compare-paths")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.review.list)
            .child(intro);
        for (index, file) in page.files.iter().enumerate() {
            let target = page.query.page * PAGE + index;
            let item = row()
                .when(page.query.file.as_ref() == Some(&file.path), |r| {
                    r.bg(rgb(SELECT))
                })
                .px_3()
                .gap_2()
                .min_h(px(44.))
                .border_b_1()
                .border_color(rgb(LINE))
                .child(
                    div()
                        .text_color(rgb(match file.kind.as_str() {
                            "A" => GREEN,
                            "D" => 0xffb3ae,
                            _ => ORANGE,
                        }))
                        .child(file.kind.clone()),
                )
                .child(label(file.path.clone()));
            #[cfg(target_env = "sim")]
            let item = workspace_smoke::comparison_smoke::locate(item, &file.path);
            body = body.child(
                item.id(("compare-file", index))
                    .hover(|d| d.bg(rgb(SELECT)))
                    .on_click(cx.listener(move |w, _, _, cx| w.select_review(target, true, cx))),
            );
        }
        if page.total > PAGE {
            let mut nav = row().px_1().child(label(format!(
                "{} / {}",
                page.query.page + 1,
                page.total.div_ceil(PAGE)
            )));
            for (next, icon) in [(false, "arrow_left"), (true, "arrow_right")] {
                if next && (page.query.page + 1) * PAGE >= page.total
                    || !next && page.query.page == 0
                {
                    continue;
                }
                let mut query = page.query.clone();
                query.file = None;
                query.page = if next { query.page + 1 } else { query.page - 1 };
                nav = nav.child(
                    button(
                        cx,
                        if next { "compare-next" } else { "compare-prev" },
                        icon,
                        "",
                        BLUE,
                        move |w, _, cx| w.run_git(GitCommand::Compare(query.clone()), cx),
                    )
                    .size(px(44.)),
                );
            }
            panel = panel.child(nav);
        }
        panel.child(body)
    }
}
