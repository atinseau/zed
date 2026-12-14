use super::*;
use source_control::branches::{Page, Scope};
actions!(
    branch_picker,
    [
        ShowLocalBranches,
        ShowRemoteBranches,
        ShowAllBranches,
        CycleBranchFilter
    ]
);

impl Workspace {
    pub(in crate::ios) fn branch_scope(&mut self, scope: Option<Scope>, cx: &mut Cx) {
        let Some(page) = self.git_report.as_ref().and_then(|r| r.picker.as_ref()) else {
            return;
        };
        let mut query = page.query.clone();
        query.scope = scope.unwrap_or_else(|| match query.scope {
            Scope::All => Scope::Local,
            Scope::Local => Scope::Remote,
            Scope::Remote => Scope::All,
        });
        query.page = 0;
        self.run_git(GitCommand::Branches(query), cx);
    }

    pub(super) fn branch_panel(
        &self,
        panel: gpui::Div,
        header: gpui::Div,
        page: &Page,
        branch: &str,
        cx: &Cx,
    ) -> gpui::Div {
        let header = header
            .pl_1()
            .child(
                button(cx, "back-git", "arrow_left", "", BLUE, |w, _, cx| {
                    if !w.busy
                        && let Some(r) = &mut w.git_report
                    {
                        r.picker = None;
                        cx.notify()
                    }
                })
                .h(px(44.)),
            )
            .child(label(if page.query.compare {
                "Comparer avec…"
            } else {
                "Branches"
            }))
            .child(
                button(cx, "branch-search", "filter", "", BLUE, |w, window, cx| {
                    w.present(Form::BranchFilter, window, cx)
                })
                .h(px(44.)),
            )
            .when(!page.query.compare, |h| {
                h.child(
                    button(
                        cx,
                        "branch-create",
                        "git_branch_plus",
                        "",
                        BLUE,
                        |w, window, cx| w.present(Form::Branch, window, cx),
                    )
                    .h(px(44.)),
                )
            });
        let mut tabs = row().px_1().gap_1();
        for (i, (scope, title)) in [
            (Scope::All, "Toutes"),
            (Scope::Local, "Locales"),
            (Scope::Remote, "Distantes"),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = page.query.scope == scope;
            tabs = tabs.child(
                button(
                    cx,
                    ("branch-tab", i),
                    "",
                    title,
                    if selected { BLUE } else { MUTED },
                    move |w, _, cx| w.branch_scope(Some(scope.clone()), cx),
                )
                .h(px(44.))
                .when(selected, |d| d.bg(rgb(SELECT))),
            );
        }
        let mut list = div()
            .id(("branches", page.query.page))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if !page.query.filter.is_empty() {
            let mut query = page.query.clone();
            query.page = 0;
            query.filter.clear();
            list = list.child(
                row()
                    .pl_3()
                    .child(label(page.query.filter.clone()))
                    .child(button(
                        cx,
                        "branches-clear",
                        "close",
                        "Effacer",
                        BLUE,
                        move |w, _, cx| w.run_git(GitCommand::Branches(query.clone()), cx),
                    )),
            );
        }
        if page.entries.is_empty() {
            list = list.child(note("Aucune branche dans cette vue", MUTED));
        }
        let mut remote_header = false;
        for (i, b) in page.entries.iter().enumerate() {
            let current = !b.remote && b.name == branch;
            if b.remote && !remote_header {
                remote_header = true;
                list = list.child(note("Suivi distant · dernières références locales", MUTED));
            }
            let detail = format!(
                "{}  {}",
                b.tip.chars().take(7).collect::<String>(),
                b.subject
            );
            let mut entry = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .truncate()
                        .child(b.name.clone())
                        .text_color(rgb(if current { GREEN } else { TEXT })),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child(detail),
                );
            if let Some(upstream) = &b.upstream {
                entry = entry.child(
                    div()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(rgb(BLUE))
                        .child(format!("↑ {upstream}")),
                );
            }
            let mut line = row()
                .gap_2()
                .px_2()
                .py_2()
                .border_b_1()
                .border_color(rgb(LINE));
            let name = b.name.clone();
            let tip = b.tip.clone();
            let main = row()
                .flex_1()
                .min_w_0()
                .min_h(px(48.))
                .gap_2()
                .child(icon(
                    if current {
                        "check"
                    } else if b.remote {
                        "server"
                    } else {
                        "git_branch"
                    },
                    if current { GREEN } else { MUTED },
                ))
                .child(entry);
            if page.query.compare {
                let base = source_control::comparison::Base::Branch {
                    name: name.clone(),
                    remote: b.remote,
                    tip,
                };
                let cell = div().flex_1().min_w_0().child(main);
                #[cfg(target_env = "sim")]
                let cell = workspace_smoke::locate_branch(cell, &name);
                list = list.child(
                    line.child(
                        cell.id(("compare-branch", i))
                            .hover(|d| d.bg(rgb(SELECT)))
                            .on_click(
                                cx.listener(move |w, _, _, cx| w.load_comparison(base.clone(), cx)),
                            ),
                    ),
                );
                continue;
            }
            if current || b.remote {
                line = line.child(main);
            } else {
                let cell = div().flex_1().min_w_0().child(main);
                #[cfg(target_env = "sim")]
                let cell = workspace_smoke::locate_branch(cell, &name);
                line = line.child(
                    cell.id(("branch-switch", i))
                        .hover(|d| d.bg(rgb(SELECT)))
                        .on_click(cx.listener(move |w, _, window, cx| {
                            w.switch_branch(name.clone(), tip.clone(), window, cx)
                        })),
                );
            }
            if b.remote {
                let name = b.name.clone();
                let tip = b.tip.clone();
                line = line.child(
                    button(
                        cx,
                        ("branch-track", i),
                        "git_branch_plus",
                        "",
                        BLUE,
                        move |w, window, cx| {
                            w.present(Form::TrackBranch(name.clone(), tip.clone()), window, cx)
                        },
                    )
                    .h(px(44.)),
                );
            } else {
                let name = b.name.clone();
                let tip = b.tip.clone();
                line = line.child(
                    button(
                        cx,
                        ("branch-rename", i),
                        "pencil",
                        "",
                        MUTED,
                        move |w, window, cx| {
                            w.present(Form::RenameBranch(name.clone(), tip.clone()), window, cx)
                        },
                    )
                    .h(px(44.)),
                );
            }
            let name = b.name.clone();
            list = list.child(
                line.child(
                    button(
                        cx,
                        ("branch-copy", i),
                        "copy",
                        "",
                        MUTED,
                        move |w, _, cx| w.copy_branch(name.clone(), cx),
                    )
                    .h(px(44.)),
                ),
            );
        }
        if page.query.page > 0 || page.more {
            let mut pages = row().justify_between().px_2();
            if page.query.page > 0 {
                let mut q = page.query.clone();
                q.page -= 1;
                pages = pages.child(button(
                    cx,
                    "prev-branches",
                    "arrow_left",
                    "",
                    BLUE,
                    move |w, _, cx| w.run_git(GitCommand::Branches(q.clone()), cx),
                ));
            }
            pages = pages.child(note(format!("Page {}", page.query.page + 1), TEXT));
            if page.more {
                let mut q = page.query.clone();
                q.page += 1;
                pages = pages.child(button(
                    cx,
                    "next-branches",
                    "arrow_right",
                    "",
                    BLUE,
                    move |w, _, cx| w.run_git(GitCommand::Branches(q.clone()), cx),
                ));
            }
            list = list.child(pages);
        }
        panel.child(header).child(tabs).child(list)
    }
}
