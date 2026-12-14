use super::*;
use source_control::stash::{Entry, Key, Kind, Operation as StashOperation, Page, Query, Scope};

actions!(git_picker, [ActivateBranchesTab, ActivateStashTab]);
actions!(stash_picker, [ShowStashItem, DropStashItem]);
actions!(git, [ApplyCurrentStash, PopCurrentStash, DropCurrentStash]);

pub(in crate::ios) const ACTIONS: &[(&str, &str)] = &[
    ("git::ViewStash", "Git · Voir les stashs"),
    ("git::StashAll", "Stash · Tout mettre de côté"),
    ("git::StashTracked", "Stash · Fichiers suivis"),
    ("git::StashStaged", "Stash · Changements indexés"),
    ("git::StashApply", "Stash · Appliquer le dernier"),
    ("git::StashPop", "Stash · Appliquer et retirer le dernier"),
];

#[derive(Default)]
pub(in crate::ios) struct State {
    pub cursor: usize,
    scroll: gpui::ScrollHandle,
    pub creating: bool,
    pub pending: Option<StashOperation>,
}

pub(in crate::ios) fn title(kind: Kind) -> &'static str {
    match kind {
        Kind::All => "Tout",
        Kind::Tracked => "Suivis",
        Kind::Staged => "Index",
    }
}

pub(in crate::ios) fn bind(root: gpui::Div, cx: &Cx) -> gpui::Div {
    macro_rules! command {
        ($ty:ty,$name:literal) => {
            cx.listener(|w, _: &$ty, win, cx| {
                if w.form.is_some() {
                    cx.propagate();
                    return;
                }
                cx.stop_propagation();
                w.stash_command($name, win, cx)
            })
        };
    }
    root.capture_action(command!(zed_actions::git::ViewStash, "git::ViewStash"))
        .capture_action(command!(git::StashAll, "git::StashAll"))
        .capture_action(command!(git::StashTracked, "git::StashTracked"))
        .capture_action(command!(git::StashStaged, "git::StashStaged"))
        .capture_action(command!(git::StashApply, "git::StashApply"))
        .capture_action(command!(git::StashPop, "git::StashPop"))
}

pub(in crate::ios) fn tabs(stashes: bool) -> gpui::Div {
    let tab = |stash: bool, caption: &'static str| {
        let active = stash == stashes;
        let item = row()
            .id(if stash { "tab-stashes" } else { "tab-branches" })
            .justify_center()
            .text_size(px(13.))
            .h(px(44.))
            .when(active, |r| {
                r.border_b_2().border_color(rgb(BLUE)).text_color(rgb(BLUE))
            })
            .child(caption)
            .on_click(move |_, win, cx| {
                if stash {
                    win.dispatch_action(Box::new(ActivateStashTab), cx);
                } else {
                    win.dispatch_action(Box::new(ActivateBranchesTab), cx);
                }
            });
        let cell = div().flex_1().min_w_0().child(item);
        #[cfg(target_env = "sim")]
        let cell =
            workspace_smoke::stash_smoke::locate(cell, if stash { "stashes" } else { "branches" });
        cell
    };
    row()
        .flex_1()
        .min_w_0()
        .child(tab(false, "Branches"))
        .child(tab(true, "Stashs"))
}

pub(in crate::ios) fn picker(
    panel: gpui::Div,
    stashes: bool,
    detail: bool,
    confirming: bool,
    cx: &Cx,
) -> gpui::Div {
    let panel = panel.key_context(if confirming {
        "StashConfirm"
    } else if detail {
        "GitPicker detail"
    } else if stashes {
        "GitPicker list"
    } else {
        "GitPicker branches"
    });
    let panel = panel.on_key_down(cx.listener(|w, e: &gpui::KeyDownEvent, win, cx| {
        if e.keystroke.modifiers != gpui::Modifiers::default() || w.busy || w.stash_page().is_none()
        {
            return;
        }
        let key = e.keystroke.key.as_str();
        if key == "escape" {
            w.stash_back(cx);
        } else if w.stash.pending.is_some() || w.stash.creating {
            return;
        } else if matches!(key, "up" | "down" | "enter")
            && w.stash_page().is_some_and(|p| p.query.selected.is_none())
        {
            if key == "enter" {
                w.show_stash(cx);
            } else {
                let last = w
                    .stash_page()
                    .map_or(0, |p| p.entries.len().saturating_sub(1));
                w.stash.cursor = if key == "up" {
                    w.stash.cursor.saturating_sub(1)
                } else {
                    (w.stash.cursor + 1).min(last)
                };
                w.stash.scroll.scroll_to_item(w.stash.cursor);
                cx.notify();
            }
        } else {
            return;
        }
        win.dismiss_virtual_keyboard();
        cx.stop_propagation();
    }));
    if confirming {
        return panel;
    }
    panel
        .on_action(cx.listener(move |w, _: &ActivateStashTab, win, cx| {
            if !stashes || detail {
                w.stash_command("git::ViewStash", win, cx);
            }
        }))
        .on_action(cx.listener(move |w, _: &ActivateBranchesTab, win, cx| {
            if stashes {
                w.branch_action(branch_switch::Intent::Open, win, cx);
            }
        }))
        .when(stashes && !detail, |p| {
            p.on_action(cx.listener(|w, _: &ShowStashItem, _, cx| w.show_stash(cx)))
                .on_action(cx.listener(|w, _: &DropStashItem, _, cx| w.confirm_stash(None, cx)))
        })
        .when(detail, |p| {
            p.on_action(
                cx.listener(|w, _: &ApplyCurrentStash, _, cx| w.confirm_stash(Some(false), cx)),
            )
            .on_action(cx.listener(|w, _: &PopCurrentStash, _, cx| w.confirm_stash(Some(true), cx)))
            .on_action(cx.listener(|w, _: &DropCurrentStash, _, cx| w.confirm_stash(None, cx)))
        })
}

impl Workspace {
    pub(in crate::ios) fn stash_page(&self) -> Option<&Page> {
        self.git_report.as_ref()?.stashes.as_ref()
    }

    fn stash_entry(&self) -> Option<&Entry> {
        let page = self.stash_page()?;
        if let Some(key) = &page.query.selected {
            page.entries.iter().find(|e| e.key == *key)
        } else {
            page.entries.get(self.stash.cursor)
        }
    }

    pub(in crate::ios) fn stash_command(&mut self, command: &str, win: &mut Window, cx: &mut Cx) {
        if self.busy || self.form.is_some() || !self.git_supported() {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        let name = command.to_owned();
        self.reveal_git(win, cx);
        self.stash = State::default();
        self.git_options = false;
        self.git_error.clear();
        self.busy = true;
        self.message("Lecture des stashs…", false, cx);
        let job = cx.background_spawn(async move {
            storage::git(
                &project,
                source_control::Request {
                    command: GitCommand::Stashes(Query::default()),
                    revision: String::new(),
                },
            )
        });
        cx.spawn_in(win, async move |view, cx| {
            let result = job.await;
            if let Err(error) = view.update_in(cx, |w, win, cx| {
                w.busy = false;
                w.notice.clear();
                let report = match result {
                    Ok(report) => report,
                    Err(e) => return w.message(format!("{e:#}"), true, cx),
                };
                w.git_report = Some(report);
                cx.notify();
                if w.panel != Panel::Git || w.form.is_some() {
                    return;
                }
                let kind = match name.as_str() {
                    "git::StashAll" => Kind::All,
                    "git::StashTracked" => Kind::Tracked,
                    "git::StashStaged" => Kind::Staged,
                    "git::StashApply" | "git::StashPop" => {
                        return w.confirm_stash(Some(name == "git::StashPop"), cx);
                    }
                    _ => return,
                };
                w.present(Form::Stash(kind), win, cx);
            }) {
                eprintln!("Stash: {error}");
            }
        })
        .detach();
    }

    pub(in crate::ios) fn submit_stash(
        &mut self,
        operation: StashOperation,
        win: &mut Window,
        cx: &mut Cx,
    ) {
        if self.busy || self.panel != Panel::Git || self.stash_page().is_none() {
            return;
        }
        let (Some(project), Some(report)) = (self.project.clone(), self.git_report.as_ref()) else {
            return;
        };
        let revision = report.revision.clone();
        let dirty = self
            .tabs
            .iter()
            .filter(|tab| tab.dirty || tab.buffer.read(cx).is_dirty())
            .map(|tab| tab.path.clone())
            .collect();
        self.stash.pending = None;
        self.git_error.clear();
        self.update_worktree(
            project,
            GitCommand::Stash { operation, dirty },
            revision,
            win,
            cx,
        );
    }

    fn confirm_stash(&mut self, pop: Option<bool>, cx: &mut Cx) {
        if self.busy {
            return;
        }
        let Some(entry) = self.stash_entry() else {
            return self.message("Aucun stash disponible", true, cx);
        };
        let key = entry.key.clone();
        self.stash.pending = Some(match pop {
            Some(pop) => StashOperation::Apply {
                key,
                pop,
                restore_index: false,
            },
            None => StashOperation::Drop(key),
        });
        cx.notify();
    }

    fn show_stash(&mut self, cx: &mut Cx) {
        let Some(entry) = self.stash_entry() else {
            return;
        };
        self.open_stash(entry.key.clone(), cx);
    }

    fn open_stash(&mut self, key: Key, cx: &mut Cx) {
        let Some(page) = self.stash_page() else {
            return;
        };
        let Some(i) = page.entries.iter().position(|e| e.key == key) else {
            return;
        };
        let query = Query {
            selected: Some(key),
            page: page.query.page,
            filter: page.query.filter.clone(),
            ..Default::default()
        };
        self.stash.cursor = i;
        self.run_git(GitCommand::Stashes(query), cx);
    }

    fn stash_back(&mut self, cx: &mut Cx) {
        if self.busy {
            return;
        }
        if self.stash.pending.take().is_some() || self.stash.creating {
            self.stash.creating = false;
        } else if let Some(report) = &mut self.git_report
            && let Some(page) = &mut report.stashes
        {
            if page.query.file.take().is_some() {
                page.patch = None;
            } else if page.query.selected.is_some() {
                page.query = Query {
                    page: page.query.page,
                    filter: page.query.filter.clone(),
                    ..Default::default()
                };
                page.files.clear();
                self.stash.scroll.scroll_to_item(self.stash.cursor);
            } else {
                report.stashes = None;
            }
        }
        cx.notify();
    }

    fn stash_confirmation(&self, op: &StashOperation, cx: &Cx) -> gpui::Div {
        let (key, caption, description) = match op {
            StashOperation::Drop(key) => (
                key,
                "Supprimer",
                "Le stash sera retiré de la pile sans appliquer ses changements.",
            ),
            StashOperation::Apply { key, pop: true, .. } => (
                key,
                "Appliquer et retirer",
                "Le stash sera retiré après une application réussie.",
            ),
            StashOperation::Apply { key, .. } => {
                (key, "Appliquer", "Le stash restera dans la pile.")
            }
            StashOperation::Save { .. } => return div(),
        };
        let mut content = div()
            .id("stash-confirmation")
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .child(note(
                format!("stash@{{{}}} · {:.8}", key.index, key.id),
                BLUE,
            ));
        if let Some(entry) = self.stash_entry() {
            content = content.child(note(entry.message.clone(), TEXT));
        }
        content = content.child(note(description, ORANGE));
        if let StashOperation::Apply {
            restore_index, pop, ..
        } = op
        {
            let toggle = div().child(
                button(
                    cx,
                    "restore-index",
                    if *restore_index { "check" } else { "box" },
                    "Rétablir l’index",
                    BLUE,
                    |w, _, cx| {
                        if let Some(StashOperation::Apply { restore_index, .. }) =
                            &mut w.stash.pending
                        {
                            *restore_index = !*restore_index;
                            cx.notify();
                        }
                    },
                )
                .h(px(44.)),
            );
            #[cfg(target_env = "sim")]
            let toggle = workspace_smoke::stash_smoke::locate(toggle, "index");
            content = content.child(toggle).child(note(
                if *restore_index {
                    "Récupérer aussi la version indexée."
                } else if *pop {
                    "Option requise si un fichier a deux versions distinctes dans le stash."
                } else {
                    "La répartition entre l’index et le disque ne sera pas restaurée."
                },
                MUTED,
            ));
        }
        let confirm = div().child(
            button(
                cx,
                "confirm-stash",
                "",
                caption,
                if matches!(op, StashOperation::Drop(_)) {
                    0xffb3ae
                } else {
                    BLUE
                },
                |w, win, cx| {
                    if let Some(op) = w.stash.pending.take() {
                        w.submit_stash(op, win, cx);
                    }
                },
            )
            .h(px(44.)),
        );
        #[cfg(target_env = "sim")]
        let confirm = workspace_smoke::stash_smoke::locate(confirm, "confirm");
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(content)
            .child(
                row()
                    .flex_none()
                    .px_1()
                    .child(
                        button(cx, "cancel-stash", "", "Annuler", TEXT, |w, _, cx| {
                            w.stash_back(cx)
                        })
                        .h(px(44.)),
                    )
                    .child(div().flex_1())
                    .child(confirm),
            )
    }

    pub(super) fn stash_panel(
        &self,
        panel: gpui::Div,
        header: gpui::Div,
        page: &Page,
        cx: &Cx,
    ) -> gpui::Div {
        let q = &page.query;
        let back = button(cx, "stash-back", "arrow_left", "", BLUE, |w, _, cx| {
            w.stash_back(cx)
        })
        .size(px(44.));
        let header = header.pl_1().child(back);
        if let Some(op) = &self.stash.pending {
            return panel
                .child(header.child(label("Confirmer")))
                .child(self.stash_confirmation(op, cx));
        }
        if self.stash.creating {
            let mut list = div()
                .id("stash-create")
                .overflow_y_scroll()
                .flex_1()
                .min_h_0();
            for (i, (kind, description)) in [
                (Kind::All, "Inclure les fichiers non suivis"),
                (Kind::Tracked, "Laisser les nouveaux fichiers en place"),
                (Kind::Staged, "Conserver les modifications hors index"),
            ]
            .into_iter()
            .enumerate()
            {
                let item = div().child(
                    div()
                        .id(("stash-kind", i))
                        .border_b_1()
                        .border_color(rgb(LINE))
                        .py_1()
                        .child(note(title(kind), BLUE))
                        .child(note(description, TEXT))
                        .on_click(cx.listener(move |w, _, win, cx| {
                            w.stash.creating = false;
                            w.present(Form::Stash(kind), win, cx);
                        })),
                );
                #[cfg(target_env = "sim")]
                let item = if kind == Kind::All {
                    workspace_smoke::stash_smoke::locate(item, "all")
                } else {
                    item
                };
                list = list.child(item);
            }
            return panel
                .child(header.child(label("Mettre de côté")))
                .child(list);
        }
        if let Some(key) = &q.selected {
            let header = header.child(label(format!("stash@{{{}}} · {:.8}", key.index, key.id)));
            let panel = panel.child(header);
            if let Some(patch) = &page.patch {
                return panel
                    .child(note(q.file.clone().unwrap_or_default(), BLUE))
                    .child(
                        div()
                            .id("stash-patch")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(changes(patch)),
                    );
            }
            let mut scope = row().px_1().flex_none().text_size(px(12.));
            for (i, (target, name)) in [
                (Scope::Work, "Diff"),
                (Scope::Index, "Index"),
                (Scope::Unstaged, "Hors index"),
                (Scope::Untracked, "Nouveaux"),
            ]
            .into_iter()
            .enumerate()
            {
                if target == Scope::Untracked && !page.untracked {
                    continue;
                }
                let selected = q.scope == target;
                let query = Query {
                    scope: target,
                    part: 0,
                    ..q.clone()
                };
                let choice = div().child(
                    button(
                        cx,
                        ("stash-scope", i),
                        "",
                        name,
                        if selected { BLUE } else { TEXT },
                        move |w, _, cx| w.run_git(GitCommand::Stashes(query.clone()), cx),
                    )
                    .h(px(44.))
                    .when(selected, |b| b.bg(rgb(SELECT))),
                );
                #[cfg(target_env = "sim")]
                let choice = workspace_smoke::stash_smoke::locate(choice, name);
                scope = scope.child(choice);
            }
            let mut list = div()
                .id(("stash-files", q.part))
                .min_h_0()
                .flex_1()
                .overflow_y_scroll();
            if let Some(entry) = self.stash_entry() {
                list = list.child(note(entry.message.clone(), TEXT));
            }
            list = list.child(note(
                format!(
                    "{} fichier{}",
                    page.total,
                    if page.total > 1 { "s" } else { "" }
                ),
                MUTED,
            ));
            for (i, file) in page.files.iter().enumerate() {
                let query = Query {
                    file: Some(file.path.clone()),
                    ..q.clone()
                };
                let item = div().child(
                    row()
                        .id(("stash-file", i))
                        .min_h(px(44.))
                        .px_3()
                        .gap_2()
                        .child(
                            div()
                                .text_color(rgb(match file.kind.as_str() {
                                    "A" => GREEN,
                                    "D" => 0xffb3ae,
                                    _ => ORANGE,
                                }))
                                .child(file.kind.clone()),
                        )
                        .child(label(file.path.clone()))
                        .child(icon("chevron_right", MUTED))
                        .on_click(cx.listener(move |w, _, _, cx| {
                            w.run_git(GitCommand::Stashes(query.clone()), cx)
                        })),
                );
                #[cfg(target_env = "sim")]
                let item = if i == 0 {
                    workspace_smoke::stash_smoke::locate(item, "file")
                } else {
                    item
                };
                list = list.child(item);
            }
            let mut panel = panel.child(scope).child(list);
            if q.part > 0 || (q.part + 1) * 32 < page.total {
                panel = panel.child(pages(q, (q.part + 1) * 32 < page.total, cx));
            }
            return panel.child(
                row()
                    .flex_none()
                    .justify_around()
                    .child(
                        button(cx, "stash-apply", "", "Appliquer", BLUE, |_, win, cx| {
                            win.dispatch_action(Box::new(ApplyCurrentStash), cx)
                        })
                        .h(px(44.)),
                    )
                    .child(
                        button(
                            cx,
                            "stash-pop",
                            "",
                            "Appliquer et retirer",
                            BLUE,
                            |_, win, cx| win.dispatch_action(Box::new(PopCurrentStash), cx),
                        )
                        .h(px(44.)),
                    )
                    .child(
                        button(cx, "stash-drop", "trash", "", 0xffb3ae, |_, win, cx| {
                            win.dispatch_action(Box::new(DropCurrentStash), cx)
                        })
                        .size(px(44.)),
                    ),
            );
        }
        let create = div().child(
            button(cx, "stash-create", "plus", "", BLUE, |w, _, cx| {
                w.stash.creating = true;
                cx.notify();
            })
            .size(px(44.)),
        );
        #[cfg(target_env = "sim")]
        let create = workspace_smoke::stash_smoke::locate(create, "create");
        let mut panel = panel.child(
            header
                .child(tabs(true))
                .child(
                    button(cx, "stash-filter", "filter", "", BLUE, |w, win, cx| {
                        w.present(Form::StashFilter, win, cx)
                    })
                    .h(px(44.)),
                )
                .child(create),
        );
        if !q.filter.is_empty() {
            panel = panel.child(
                row().pl_3().child(label(q.filter.clone())).child(
                    button(cx, "stash-clear", "close", "", BLUE, |w, _, cx| {
                        w.stash = State::default();
                        w.run_git(GitCommand::Stashes(Query::default()), cx)
                    })
                    .size(px(44.)),
                ),
            );
        }
        let mut list = div()
            .id("stash-entries")
            .track_scroll(&self.stash.scroll)
            .overflow_y_scroll()
            .min_h_0()
            .flex_1();
        if page.entries.is_empty() {
            list = list.child(note(
                if q.filter.is_empty() {
                    "Aucun stash. Touchez + pour mettre des modifications de côté."
                } else {
                    "Aucun résultat."
                },
                MUTED,
            ));
        }
        for (i, item) in page.entries.iter().enumerate() {
            let key = item.key.clone();
            let date = chrono::DateTime::from_timestamp(item.time, 0)
                .map(|d| d.format("%d/%m/%y").to_string())
                .unwrap_or_default();
            let control = div().child(
                div()
                    .id(("stash-entry", i))
                    .py_2()
                    .px_3()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .when(i == self.stash.cursor, |d| d.bg(rgb(SELECT)))
                    .child(
                        row()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(
                                label(format!("stash@{{{}}} · {:.8}", key.index, key.id))
                                    .text_color(rgb(BLUE)),
                            )
                            .child(date),
                    )
                    .child(
                        row()
                            .min_h(px(24.))
                            .child(label(item.message.clone()))
                            .child(icon("chevron_right", MUTED)),
                    )
                    .on_click(cx.listener(move |w, _, _, cx| w.open_stash(key.clone(), cx))),
            );
            #[cfg(target_env = "sim")]
            let control = if i == 0 {
                workspace_smoke::stash_smoke::locate(control, "first")
            } else {
                control
            };
            list = list.child(control);
        }
        panel = panel.child(list);
        if q.page > 0 || page.more {
            panel = panel.child(pages(q, page.more, cx));
        }
        panel
    }
}

fn pages(q: &Query, more: bool, cx: &Cx) -> gpui::Div {
    let n = if q.selected.is_some() { q.part } else { q.page };
    let mut bar = row()
        .px_2()
        .flex_none()
        .child(label(format!("Page {}", n + 1)));
    for (forward, glyph) in [(false, "arrow_left"), (true, "arrow_right")] {
        if forward && !more || !forward && n == 0 {
            continue;
        }
        let mut query = q.clone();
        let number = if forward { n + 1 } else { n - 1 };
        if query.selected.is_some() {
            query.part = number
        } else {
            query.page = number
        }
        bar = bar.child(
            button(
                cx,
                if forward { "stash-next" } else { "stash-prev" },
                glyph,
                "",
                BLUE,
                move |w, _, cx| {
                    if query.selected.is_none() {
                        w.stash = State::default();
                    }
                    w.run_git(GitCommand::Stashes(query.clone()), cx);
                },
            )
            .size(px(44.)),
        );
    }
    bar
}
