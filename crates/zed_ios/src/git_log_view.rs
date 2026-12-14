use super::*;
use gpui::{PathBuilder, canvas, point};
use source_control::history::{GraphRow, Page, Query};

actions!(git_graph, [Open, CopyCommitSha, FocusSearch]);

fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

fn lines(row: &GraphRow, cols: usize) -> gpui::Div {
    let (lane, incoming, through, outgoing) = (
        row.lane,
        row.incoming,
        row.through.clone(),
        row.outgoing.clone(),
    );
    let tint = |i: usize| [BLUE, GREEN, ORANGE, 0xc9a4ff, 0xe68c9e, 0x71d2ce][i % 6];
    div()
        .relative()
        .flex_none()
        .w(px(10. + cols as f32 * 10.))
        .h(px(64.))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let pos = |n: usize, y: f32| {
                        point(
                            bounds.left() + px(10. + n as f32 * 10.),
                            bounds.top() + px(y),
                        )
                    };
                    let mut draw = |a, from, b, to| {
                        let mut line = PathBuilder::stroke(px(1.6));
                        line.move_to(pos(a, from));
                        line.line_to(pos(b, to));
                        if let Ok(path) = line.build() {
                            window.paint_path(path, rgb(tint(b)));
                        }
                    };
                    for i in through {
                        draw(i, 0., i, 64.);
                    }
                    if incoming {
                        draw(lane, 0., lane, 32.);
                    }
                    for i in outgoing {
                        draw(lane, 32., i, 64.);
                    }
                },
            )
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .top(px(28.))
                .left(px(6. + 10. * lane as f32))
                .size(px(8.))
                .rounded_full()
                .bg(rgb(tint(lane))),
        )
}

fn pages(query: &Query, more: bool, cx: &Cx) -> gpui::Div {
    let files = query.selected.is_some();
    let n = if files { query.part } else { query.page };
    let mut bar = row().px_1();
    if n > 0 {
        let mut prev = query.clone();
        if files {
            prev.part -= 1;
        } else {
            prev.page -= 1;
            prev.cursor = None;
        }
        bar = bar.child(
            button(cx, "git-newer", "arrow_left", "", BLUE, move |w, _, cx| {
                w.run_git(GitCommand::History(prev.clone()), cx)
            })
            .size(px(44.)),
        );
    }
    bar = bar.child(
        label(format!("Page {}", n + 1))
            .text_center()
            .text_color(rgb(MUTED))
            .text_size(px(12.)),
    );
    if more {
        let mut next = query.clone();
        if files {
            next.part += 1;
        } else {
            next.page += 1;
            next.cursor = None;
        }
        bar = bar.child(
            button(cx, "git-older", "arrow_right", "", BLUE, move |w, _, cx| {
                w.run_git(GitCommand::History(next.clone()), cx)
            })
            .size(px(44.)),
        );
    }
    bar
}

impl Workspace {
    pub(in crate::ios) fn git_supported(&self) -> bool {
        match &self.project {
            Some(Project::Local(_)) => true,
            Some(Project::Server(remote)) => remote.is_paired(),
            None => false,
        }
    }

    pub(in crate::ios) fn open_git_history(
        &mut self,
        file: bool,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        if self.busy || !self.git_supported() {
            return;
        }
        let path = if file {
            let Some(tab) = self.tabs.get(self.active) else {
                return;
            };
            Some(tab.path.clone())
        } else {
            None
        };
        self.reveal_git(window, cx);
        self.run_git(
            GitCommand::History(Query {
                path,
                ..Default::default()
            }),
            cx,
        );
    }

    pub(in crate::ios) fn reveal_git(&mut self, window: &mut Window, cx: &mut Cx) {
        self.menu_open = false;
        self.file_menu_open = false;
        self.panel = Panel::Git;
        if self.wide_layout(window) {
            self.sidebar = true;
        } else {
            self.compact_panel = true;
        }
        window.focus(&self.git_focus, cx);
        window.dismiss_virtual_keyboard();
        self.git_report = None;
    }

    pub(in crate::ios) fn copy_git_sha(&mut self, cx: &mut Cx) {
        let Some(id) = self.graph_entry().map(|e| e.id.clone()) else {
            cx.propagate();
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(id));
        self.message("Identifiant du commit copié", false, cx);
    }

    pub(in crate::ios) fn git_log_back(&mut self, cx: &mut Cx) {
        if self.busy {
            return;
        }
        let Some(report) = &mut self.git_report else {
            return;
        };
        let Some(page) = &mut report.log else { return };
        if self.graph.picking.take().is_some() {
            cx.notify();
            return;
        }
        if let Some(detail) = &mut page.detail {
            if detail.patch.take().is_some() {
                page.query.file = None;
            } else {
                page.detail = None;
                page.query = Query {
                    path: page.query.path.clone(),
                    page: page.query.page,
                    cursor: page.query.cursor,
                    all_refs: page.query.all_refs,
                    filter: page.query.filter.clone(),
                    ..Default::default()
                };
                self.graph
                    .list
                    .scroll_to_item(page.query.cursor.unwrap_or(0));
            }
        } else {
            report.log = None;
        }
        cx.notify();
    }

    pub(super) fn git_log(
        &self,
        panel: gpui::Div,
        header: gpui::Div,
        page: &Page,
        cx: &Cx,
    ) -> gpui::Div {
        let q = &page.query;
        if self.graph.picking.is_some()
            && let Some(entry) = self.graph_entry()
        {
            return panel.child(self.graph.picker(entry, cx));
        }
        let title = if q.file.is_some() {
            "Diff du commit"
        } else if q.selected.is_some() {
            "Commit"
        } else if q.path.is_some() {
            "Historique du fichier"
        } else {
            "Historique Git"
        };
        let mut panel = panel.child(
            header
                .pl_1()
                .when(q.selected.is_some(), |h| {
                    h.child(
                        button(cx, "log-back", "arrow_left", "", BLUE, |w, _, cx| {
                            w.git_log_back(cx)
                        })
                        .size(px(44.)),
                    )
                    .child(label(title))
                })
                .when(q.selected.is_none(), |h| h.child(git_tabs::header(true)))
                .when(q.selected.is_none(), |h| {
                    h.child(
                        button(
                            cx,
                            "log-search",
                            "magnifying_glass",
                            "",
                            BLUE,
                            |w, window, cx| w.present(Form::GitFilter, window, cx),
                        )
                        .size(px(44.)),
                    )
                })
                .when(q.selected.is_some(), |h| {
                    h.child(
                        button(cx, "log-copy", "copy", "SHA", BLUE, |w, _, cx| {
                            w.copy_git_sha(cx)
                        })
                        .h(px(44.)),
                    )
                }),
        );
        if let Some(detail) = &page.detail {
            let Some(item) = page
                .entries
                .iter()
                .find(|e| Some(&e.id) == q.selected.as_ref())
            else {
                return panel;
            };
            if let Some(diff) = &detail.patch {
                return panel
                    .child(
                        row()
                            .pl_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .child(format!(
                                        "{} · {}",
                                        short(&item.id),
                                        q.file.as_deref().unwrap_or_default()
                                    ))
                                    .text_color(rgb(BLUE))
                                    .text_size(px(12.)),
                            )
                            .child(git_documents::open_button(cx, true)),
                    )
                    .child(
                        div()
                            .id("log-patch")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(changes(diff)),
                    );
            }
            let sha = item.id.clone();
            let graph = div().child(
                button(
                    cx,
                    "log-graph",
                    "git_graph",
                    "Graphe",
                    BLUE,
                    move |_, window, cx| {
                        window.dispatch_action(
                            Box::new(git_graph::OpenAtCommit { sha: sha.clone() }),
                            cx,
                        );
                    },
                )
                .h(px(44.)),
            );
            #[cfg(target_env = "sim")]
            let graph = workspace_smoke::git_graph_smoke::locate(graph, "graph");
            let mut actions = row().px_1().child(graph);
            if let Some(first) = item.tags.first() {
                let name = if item.tags.len() > 1 {
                    format!("{} tags", item.tags.len())
                } else {
                    first.clone()
                };
                let copy = div().min_w_0().flex_1().child(
                    row()
                        .id("log-tag")
                        .h(px(44.))
                        .gap_1()
                        .px_2()
                        .child(icon("copy", BLUE))
                        .child(label(name).text_color(rgb(BLUE)))
                        .on_click(|_, win, cx| {
                            win.dispatch_action(Box::new(git_graph::CopyCommitTag), cx)
                        }),
                );
                #[cfg(target_env = "sim")]
                let copy = workspace_smoke::git_graph_smoke::locate(copy, "copy");
                actions = actions.child(copy);
            }
            panel = panel.child(actions.flex_none());
            let mut list = div()
                .id(("log-detail", q.part))
                .track_scroll(&self.graph.detail)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(note(format!("{} · {}", short(&item.id), item.author), BLUE))
                .child(note(detail.message.clone(), TEXT));
            if item.parents.len() > 1 {
                list = list.child(note("Comparer avec", MUTED));
                for (i, id) in item.parents.iter().enumerate() {
                    let next = Query {
                        parent: i,
                        part: 0,
                        ..q.clone()
                    };
                    list = list.child(
                        row()
                            .id(("log-parent", i))
                            .px_3()
                            .gap_1()
                            .h(px(44.))
                            .child(icon(
                                if q.parent == i { "check" } else { "git_commit" },
                                BLUE,
                            ))
                            .child(label(format!("Parent {} · {}", i + 1, short(id))))
                            .on_click(cx.listener(move |w, _, _, cx| {
                                w.run_git(GitCommand::History(next.clone()), cx)
                            })),
                    );
                }
            } else {
                list = list.child(note(
                    item.parents.first().map_or_else(
                        || "Commit initial".to_owned(),
                        |id| format!("Parent · {}", short(id)),
                    ),
                    MUTED,
                ));
            }
            let toggle = div().child(
                button(
                    cx,
                    "log-files-layout",
                    "list_tree",
                    if self.graph.tree { "Liste" } else { "Arbre" },
                    BLUE,
                    |_, win, cx| {
                        win.dispatch_action(Box::new(git_graph::ToggleChangedFilesView), cx)
                    },
                )
                .h(px(44.)),
            );
            #[cfg(target_env = "sim")]
            let toggle = workspace_smoke::git_graph_smoke::locate(toggle, "tree");
            list = list.child(
                row()
                    .pl_3()
                    .pr_1()
                    .child(
                        label(format!("Fichiers modifiés · {}", detail.total))
                            .text_size(px(12.))
                            .text_color(rgb(BLUE)),
                    )
                    .child(toggle),
            );
            for (position, row_kind) in self.graph.rows(detail).into_iter().enumerate() {
                let i = match row_kind {
                    Row::Heading(..) => continue,
                    Row::Directory(key) => {
                        let collapsed = self.graph.folders.collapsed.contains(&key);
                        let directory = div().child(
                            row()
                                .id(("log-folder", position))
                                .h(px(44.))
                                .gap_1()
                                .pl(indent(&key.path))
                                .child(icon(
                                    if collapsed {
                                        "chevron_right"
                                    } else {
                                        "chevron_down"
                                    },
                                    MUTED,
                                ))
                                .child(icon(if collapsed { "folder" } else { "folder_open" }, BLUE))
                                .child(label(basename(&key.path).to_owned()))
                                .on_click(cx.listener(move |w, _, _, cx| {
                                    w.graph.folders.toggle(key.clone());
                                    cx.notify();
                                })),
                        );
                        #[cfg(target_env = "sim")]
                        let directory = if position == 0 {
                            workspace_smoke::git_graph_smoke::locate(directory, "folder")
                        } else {
                            directory
                        };
                        list = list.child(directory);
                        continue;
                    }
                    Row::File { index, .. } => index,
                };
                let Some(file) = detail.files.get(i) else {
                    continue;
                };
                let next = Query {
                    file: Some(file.path.clone()),
                    ..q.clone()
                };
                let selected = q.path.as_ref() == Some(&file.path);
                let control = row()
                    .id(("log-delta", i))
                    .gap_2()
                    .px_3()
                    .when(self.graph.tree, |r| r.pl(indent(&file.path) + px(20.)))
                    .min_h(px(48.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .when(selected, |d| d.bg(rgb(SELECT)))
                    .child(
                        div()
                            .text_color(rgb(match file.kind.as_str() {
                                "A" => GREEN,
                                "D" => 0xffb3ae,
                                _ => ORANGE,
                            }))
                            .child(file.kind.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .text_size(px(12.))
                            .child(if self.graph.tree {
                                basename(&file.path).to_owned()
                            } else {
                                file.path.clone()
                            }),
                    )
                    .child(icon("chevron_right", MUTED))
                    .on_click(cx.listener(move |w, _, _, cx| {
                        w.run_git(GitCommand::History(next.clone()), cx)
                    }));
                let wrapper = div().child(control);
                #[cfg(target_env = "sim")]
                let wrapper = if (self.touch_test || workspace_smoke::git_documents_smoke::active())
                    && i == 0
                {
                    workspace_smoke::locate_log(wrapper, true)
                } else {
                    wrapper
                };
                list = list.child(wrapper);
            }
            if q.part > 0 || detail.more {
                panel = panel.child(pages(q, detail.more, cx));
            }
            return panel.child(list);
        }
        let branch = self
            .git_report
            .as_ref()
            .map(|r| r.branch.as_str())
            .unwrap_or_default();
        let filtered = q.path.is_some();
        let scope = row()
            .pl_3()
            .pr_1()
            .min_h(px(44.))
            .child(
                label(
                    q.path
                        .as_deref()
                        .unwrap_or(if q.all_refs {
                            "Toutes les refs"
                        } else {
                            branch
                        })
                        .to_owned(),
                )
                .text_color(rgb(BLUE)),
            )
            .when(
                filtered
                    || self
                        .tabs
                        .get(self.active)
                        .is_some_and(|tab| tab.draft_title.is_none()),
                |r| {
                    let control = div().child(
                        button(
                            cx,
                            "log-scope",
                            "",
                            if filtered { "Dépôt" } else { "Ce fichier" },
                            BLUE,
                            move |w, win, cx| w.open_git_history(!filtered, win, cx),
                        )
                        .h(px(44.)),
                    );
                    #[cfg(target_env = "sim")]
                    let control = workspace_smoke::git_tabs_smoke::scope(control);
                    r.child(control)
                },
            );
        panel = panel.child(scope);
        if !q.filter.is_empty() {
            let query = Query {
                path: q.path.clone(),
                all_refs: q.all_refs,
                ..Default::default()
            };
            panel = panel.child(
                row().pl_3().child(label(q.filter.clone())).child(
                    button(cx, "log-clear", "", "Effacer", BLUE, move |w, _, cx| {
                        w.run_git(GitCommand::History(query.clone()), cx)
                    })
                    .h(px(44.)),
                ),
            );
        }
        let mut list = div()
            .id(("log-page", q.page))
            .track_scroll(&self.graph.list)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if page.entries.is_empty() {
            list = list.child(note("Aucun commit correspondant.", MUTED));
        }
        let cols = page
            .entries
            .iter()
            .filter_map(|e| e.graph.as_ref())
            .flat_map(|g| g.outgoing.iter().chain(&g.through).chain([&g.lane]))
            .max()
            .map_or(0, |n| n + 1);
        for (i, e) in page.entries.iter().enumerate() {
            let next = Query {
                selected: Some(e.id.clone()),
                ..q.clone()
            };
            let date = chrono::DateTime::from_timestamp(e.timestamp, 0)
                .map(|t| t.format("%d/%m/%y").to_string())
                .unwrap_or_default();
            let meta = row()
                .gap_1()
                .text_size(px(11.))
                .text_color(rgb(MUTED))
                .child(div().text_color(rgb(BLUE)).child(short(&e.id)))
                .child(
                    label(e.tags.first().cloned().unwrap_or_else(|| e.author.clone()))
                        .when(!e.tags.is_empty(), |l| l.text_color(rgb(ORANGE))),
                )
                .child(date);
            let mut entry = row()
                .id(("log-entry", i))
                .when(i == q.cursor.unwrap_or(0), |r| r.bg(rgb(SELECT)))
                .h(px(64.))
                .pr_2()
                .hover(|d| d.bg(rgb(SELECT)));
            if let Some(graph) = &e.graph {
                entry = entry.child(lines(graph, cols));
            } else {
                entry = entry.pl_2();
            }
            let control =
                entry
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .flex_1()
                            .child(div().truncate().text_size(px(13.)).child(e.subject.clone()))
                            .child(meta),
                    )
                    .child(icon("chevron_right", MUTED))
                    .on_click(cx.listener(move |w, _, _, cx| {
                        w.run_git(GitCommand::History(next.clone()), cx)
                    }));
            let wrapper = div().child(control);
            #[cfg(target_env = "sim")]
            let wrapper =
                if (self.touch_test || workspace_smoke::git_documents_smoke::active()) && i == 0 {
                    workspace_smoke::locate_log(wrapper, false)
                } else {
                    wrapper
                };
            list = list.child(wrapper);
        }
        if page.limited {
            list = list.child(note(
                "Historique limité aux 4 096 premiers commits parcourus.",
                ORANGE,
            ));
        }
        panel = panel.child(list);
        if q.page > 0 || page.more {
            panel = panel.child(pages(q, page.more, cx));
        }
        panel
    }
}
