#[path = "agent_profiles_view.rs"]
mod agent_profiles_view;
#[path = "threads_view.rs"]
mod threads_view;
use super::*;
use crate::git_listing::{Group, Row, Section, basename};
#[path = "branch_view.rs"]
pub(super) mod branch_view;
#[path = "comparison_view.rs"]
pub(in crate::ios) mod comparison_view;
#[path = "git_graph.rs"]
pub(in crate::ios) mod git_graph;
#[path = "git_log_view.rs"]
pub(super) mod git_log_view;
#[path = "stash_view.rs"]
pub(in crate::ios) mod stash_view;
#[path = "sync_view.rs"]
mod sync_view;

pub(super) fn note(text: impl Into<SharedString>, color: u32) -> gpui::Div {
    div()
        .px_3()
        .py_1()
        .text_size(px(12.))
        .whitespace_normal()
        .text_color(rgb(color))
        .child(text.into())
}

pub(super) fn changes(diff: &str) -> gpui::Div {
    let mut body = div()
        .py_1()
        .bg(rgb(LINE))
        .font_family(".ZedMono")
        .text_size(px(12.));
    for line in diff.lines() {
        let color = match line.as_bytes().first() {
            Some(b'+') => GREEN,
            Some(b'-') => 0xffb3ae,
            Some(b'@') => BLUE,
            _ => TEXT,
        };
        body = body.child(
            div()
                .px_2()
                .text_color(rgb(color))
                .whitespace_normal()
                .child(line.to_owned()),
        );
    }
    body
}

fn indent(path: &str) -> gpui::Pixels {
    px(8. + path.matches('/').count().min(7) as f32 * 12.)
}

fn index_all(staged:bool, busy:bool, cx:&Cx) -> gpui::Div {
    let control = div().child(
        button(
            cx,
            if staged { "unstage-all" } else { "stage-all" },
            if staged {
                "square_minus"
            } else {
                "square_plus"
            },
            if staged {
                "Tout retirer"
            } else {
                "Tout indexer"
            },
            if busy { MUTED } else { BLUE },
            move |workspace, _, cx| {
                workspace.run_git(
                    if staged {
                        GitCommand::UnstageAll
                    } else {
                        GitCommand::StageAll
                    },
                    cx,
                );
            },
        )
        .h(px(44.)),
    );
    #[cfg(target_env = "sim")]
    let control = workspace_smoke::locate_index(control, staged);
    control
}

impl Workspace {
    fn git_options_list(&self, cx: &Cx) -> gpui::Stateful<gpui::Div> {
        let mut list = div().id("git-options").flex_1().min_h_0().overflow_y_scroll();
        let base = match self.settings.git_diff_base {
            storage::GitDiffBase::Head => "Utiliser la branche par défaut",
            storage::GitDiffBase::DefaultBranch => "Utiliser HEAD par défaut",
        };
        for (command, glyph, caption) in [
            ("git::OpenModifiedFiles", "file_diff", "Ouvrir les fichiers modifiés"),
            ("git::ViewStash", "archive", "Stashs"),
            ("remotes", "cloud_download", "Distants"),
            ("git_panel::ShowBranchChanges", "git_branch", "Changements de la branche"),
            ("git_panel::CompareAgainstBase", "arrow_right_left", "Choisir la base…"),
            ("git_panel::ViewStagedChanges", "square_minus", "Diff de l’index"),
            ("git_panel::ViewUnstagedChanges", "square_plus", "Diff hors index"),
            ("git::ToggleDiffBase", "diff", base),
            ("git_panel::Close", "close", "Fermer Git"),
        ] {
            let item = row()
                .id(command)
                .px_3()
                .gap_2()
                .min_h(px(44.))
                .border_b_1()
                .border_color(rgb(LINE))
                .hover(|style| style.bg(rgb(SELECT)))
                .child(icon(glyph, BLUE))
                .child(label(caption))
                .on_click(cx.listener(move |workspace, _, window, cx| {
                    if !workspace.git_options || workspace.busy {
                        return;
                    }
                    workspace.git_options = false;
                    match command {
                        "git::ViewStash" => workspace.stash_command(command, window, cx),
                        "remotes" => workspace.open_remotes(SyncMode::All, false, window, cx),
                        "git_panel::CompareAgainstBase" => window.dispatch_action(Box::new(git_tabs::CompareAgainstBase),cx),
                        "git_panel::ShowBranchChanges" => window.dispatch_action(Box::new(git_tabs::ShowBranchChanges),cx),
                        "git_panel::ViewStagedChanges" => window.dispatch_action(Box::new(git_tabs::ViewStagedChanges),cx),
                        "git_panel::ViewUnstagedChanges" => window.dispatch_action(Box::new(git_tabs::ViewUnstagedChanges),cx),
                        "git_panel::Close" => window.dispatch_action(Box::new(git_tabs::Close),cx),
                        "git::OpenModifiedFiles" => workspace.open_modified_files(window, cx),
                        _ => workspace.project_diff(command, window, cx),
                    }
                    cx.notify();
                }));
            let control = div().child(item);
            #[cfg(target_env = "sim")]
            let control = if command == "git::OpenModifiedFiles" {
                workspace_smoke::git_documents_smoke::menu_control(control, false)
            } else {
                control
            };
            list = list.child(control);
            if command == "git::OpenModifiedFiles" {
                list = list.child(git_panel::layout_options(self.settings.git_panel));
            }
        }
        list
    }

    pub(super) fn git_panel(&self, wide: bool, panel: gpui::Div, header: gpui::Div, cx: &Cx) -> gpui::Div {
        if let Some(page)=self.stash_page(){
            return self.stash_panel(panel,header,page,cx);
        }
        if let Some(report) = &self.git_report
            && let Some(comparison) = &report.comparison
        {
            return self.comparison_panel(wide,panel,header,comparison,report,cx);
        }
        if let Some(report) = &self.git_report
            && let Some(sync) = &report.sync
        {
            return self.sync_panel(panel, header, sync, report, cx);
        }
        if let Some(report) = &self.git_report
            && let Some(page) = &report.picker
        {
            return self.branch_panel(panel, header, page, &report.branch, cx);
        }
        if let Some(page) = self
            .git_report
            .as_ref()
            .and_then(|report| report.log.as_ref())
        {
            return self.git_log(panel, header, page, cx);
        }
        let header = if let Some(report) = self
            .git_report
            .as_ref()
            .filter(|report| report.diff.is_some())
        {
            let title = match &report.review {
                Some(review) if review.staged => "Index",
                Some(_) => "Modifications",
                None => "Diff",
            };
            header
                .pl_1()
                .child(
                    button(cx, "git-back", "arrow_left", "Git", BLUE, |this, _, cx| {
                        if !this.busy
                            && let Some(report) = &mut this.git_report
                        {
                            report.diff = None;
                            report.diff_target = None;
                            report.review = None;
                        }
                        cx.notify();
                    })
                    .h(px(44.)),
                )
                .child(label(title))
                .when(report.diff_target.is_some(), |h| h.child(git_documents::open_button(cx, false)))
        } else {
            if self.git_report.as_ref().is_some_and(|r|!r.history.is_empty()) {
                header.pl_1().child(git_tabs::header(false))
            } else {
                header.child(icon("git_branch", BLUE)).child(label("Git"))
            }
        };
        let header = header.child(button(
            cx,
            "git-refresh",
            "refresh_title",
            "",
            TEXT,
            |this, _, cx| this.run_git(GitCommand::Status, cx),
        ));
        let list = div()
            .id("git-files")
            .track_scroll(&self.git_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1();
        let Some(report) = &self.git_report else {
            return panel.child(header).child(note(
                if self.git_error.is_empty() {
                    "Actualisez le dépôt Git".to_owned()
                } else {
                    self.git_error.clone()
                },
                MUTED,
            ));
        };
        if !report.initialized {
            let control = div().child(
                button(cx, "git-init", "git_branch_plus", "Initialiser Git", BLUE, |_, window, cx| {
                    window.dispatch_action(Box::new(git::Init), cx);
                }).h(px(44.)),
            );
            #[cfg(target_env = "sim")]
            let control = workspace_smoke::git_documents_smoke::init_control(control);
            return panel.child(header)
                .child(note("Ce projet n’a pas encore de dépôt Git.", MUTED))
                .child(control);
        }
        let header = header.when(report.diff.is_none(), |h| {
            let more = div().flex_none().child(
                button(cx, "git-more", if self.git_options { "chevron_up" } else { "ellipsis" },
                    "", BLUE, |w, _, cx| {
                        if !w.busy {
                            w.git_options = !w.git_options;
                            cx.notify();
                        }
                    }).size(px(44.)),
            );
            #[cfg(target_env = "sim")]
            let more = workspace_smoke::git_documents_smoke::menu_control(more, true);
            h.child(button(cx, "git-compare", "diff", "", BLUE,
                |w, window, cx| w.project_diff("git::Diff", window, cx)).h(px(44.)))
                .child(more)
        });
        let mut panel = panel.child(header);
        if self.git_options && report.diff.is_none() {
            return panel.child(self.git_options_list(cx));
        }
        if let Some(diff) = &report.diff {
            let mut body = div().id("git-diff").flex_1().min_h_0().overflow_y_scroll();
            if let Some((path, staged)) = &report.diff_target {
                let both = report
                    .files
                    .iter()
                    .any(|f| f.path == *path && f.staged != *staged);
                let target = GitCommand::Diff {
                    path: path.clone(),
                    staged: !*staged,
                };
                panel = panel.child(
                    row()
                        .pl_3()
                        .gap_1()
                        .flex_none()
                        .child(label(path.clone()).text_size(px(12.)))
                        .when(both, |r| {
                            let side = div().child(
                                button(
                                    cx,
                                    "diff-side",
                                    "arrow_right_left",
                                    if *staged { "Modifications" } else { "Index" },
                                    BLUE,
                                    move |w, _, cx| w.run_git(target.clone(), cx),
                                )
                                .h(px(44.)),
                            );
                            #[cfg(target_env = "sim")]
                            let side = workspace_smoke::locate_index_side(side);
                            r.child(side)
                        }),
                );
            }
            if let Some(review) = &report.review {
                let staged = review.staged;
                let dirty = !staged
                    && self
                        .tabs
                        .iter()
                        .any(|tab| tab.path == review.path && tab.dirty);
                let count = review.blocks.len();
                if report.diff_target.is_none() {
                    panel = panel.child(note(review.path.clone(), TEXT));
                }
                if dirty {
                    panel = panel.child(note("Enregistrez avant d’indexer les blocs.", ORANGE));
                }
                for (index, block) in review.blocks.iter().enumerate() {
                    let command = GitCommand::Hunk {
                        path: review.path.clone(),
                        staged,
                        token: block.token.clone(),
                    };
                    let controls = row()
                        .px_2()
                        .min_h(px(48.))
                        .gap_1()
                        .child(label(format!("Bloc {}/{count}", index + 1)))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(GREEN))
                                .child(format!("+{}", block.added)),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(0xffb3ae))
                                .child(format!("−{}", block.removed)),
                        )
                        .when(!dirty, |line| {
                            line.child(
                                button(
                                    cx,
                                    ("git-block", index),
                                    if staged {
                                        "square_minus"
                                    } else {
                                        "square_plus"
                                    },
                                    if staged { "Retirer" } else { "Indexer" },
                                    if self.busy { MUTED } else { BLUE },
                                    move |workspace, _, cx| workspace.run_git(command.clone(), cx),
                                )
                                .h(px(44.)),
                            )
                        });
                    #[cfg(target_env = "sim")]
                    let controls = if self.touch_test && !dirty && !self.busy && index == 0 {
                        workspace_smoke::locate_block(controls, staged)
                    } else {
                        controls
                    };
                    body = body.child(controls).child(changes(&block.text));
                }
            } else {
                body = body
                    .child(note(
                        "Aperçu seul · Indexation par fichier depuis la liste.",
                        MUTED,
                    ))
                    .child(changes(diff));
            }
            return panel.child(body);
        }
        let mut summary = div();
        summary = summary.child(
            row()
                .pl_3()
                .gap_1()
                .min_h(px(40.))
                .child(icon("git_branch", MUTED))
                .child(label(report.branch.clone()))
                .when(!report.history.is_empty(), |r| {
                    r.child(button(
                        cx,
                        "git-branch",
                        "arrow_right_left",
                        "Branches",
                        BLUE,
                        |this, window, cx| {
                            this.branch_action(branch_switch::Intent::Open, window, cx)
                        },
                    ))
                }),
        );
        if self.tabs.iter().any(|tab| tab.dirty) {
            summary = summary.child(note("Git affiche les versions enregistrées.", ORANGE));
        }
        let unresolved = report.files.iter().filter(|f| f.kind == "!").count();
        let merging = report.merge_head.is_some();
        if unresolved > 0 {
            summary = summary.child(note(
                format!("Conflits · {unresolved} · touchez un fichier pour le résoudre"),
                ORANGE,
            ));
        } else if let Some(head) = &report.merge_head {
            summary = summary.child(note(
                format!(
                    "Fusion prête · {} + {}",
                    report.branch,
                    head.chars().take(8).collect::<String>()
                ),
                GREEN,
            ));
        }
        if report.files.is_empty() && !merging {
            summary = summary.child(note("Aucune modification", GREEN));
        }
        let prefs = self.settings.git_panel;
        if prefs.group_by != Group::Staging && unresolved == 0 && !merging {
            let mut bulk = row().pl_1();
            for staged in [true, false] {
                if report.files.iter().filter(|file| file.staged == staged).count() > 1 {
                    bulk = bulk.child(index_all(staged, self.busy, cx));
                }
            }
            summary = summary.child(bulk);
        }
        let mut list = list.child(summary);
        for (position, entry) in prefs.rows(&report.files, &self.git_selection).into_iter().enumerate() {
            let selected = entry.key().is_some_and(|key| self.git_selection.current.as_ref() == Some(key));
            let (key, index, partial) = match entry {
                Row::Heading(section, count) => {
                    let name = match section {
                        Section::Index => "Index",
                        Section::Working => "Modifications",
                        Section::Tracked => "Suivis",
                        Section::New => "Nouveaux",
                        Section::Conflicts => "Conflits",
                        Section::All => continue,
                    };
                    let title = format!("{name} · {count}");
                    if count > 1 && unresolved == 0 && !merging && matches!(section, Section::Index | Section::Working) {
                        list = list.child(row().pl_3().gap_1()
                            .child(label(title).text_size(px(12.)).text_color(rgb(MUTED)))
                            .child(index_all(section == Section::Index, self.busy, cx)));
                    } else {
                        list = list.child(note(title, MUTED));
                    }
                    continue;
                }
                Row::Directory(key) => {
                    let closed = self.git_selection.collapsed.contains(&key);
                    list = list.child(row().id(("git-directory", position))
                        .min_h(px(44.)).gap_1().pl(indent(&key.path))
                        .when(selected, |r| r.bg(rgb(SELECT)))
                        .child(icon(if closed { "chevron_right" } else { "chevron_down" }, MUTED))
                        .child(icon(if closed { "folder" } else { "folder_open" }, BLUE))
                        .child(label(basename(&key.path).to_owned()))
                        .on_click(cx.listener(move |w,_,window,cx| {
                            if !w.busy {
                                w.git_selection.toggle(key.clone());
                                window.focus(&w.git_focus,cx);
                                cx.notify();
                            }
                        })));
                    continue;
                }
                Row::File { key, index, partial } => (key,index,partial),
            };
            let Some(file) = report.files.get(index) else { continue };
            let staged = file.staged;
            let name = if prefs.tree_view { basename(&key.path) } else { &key.path }.to_owned();
            let padding = if prefs.tree_view { indent(&key.path) } else { px(4.) };
            let path = file.path.clone();
            if file.kind == "!" {
                let ready = self.tabs.iter().any(|t| {
                    t.path == path
                        && !t.dirty
                        && !t.editor.read(cx).read_only(cx)
                        && !source_control::merge::has_markers(&t.base)
                });
                let open = path.clone();
                let line = row();
                #[cfg(target_env = "sim")]
                let line = workspace_smoke::merge_smoke::locate(line);
                list = list.child(
                    line.pl(padding).pr_1().when(selected, |r| r.bg(rgb(SELECT)))
                        .gap_1()
                        .child(
                            row()
                                .id(("open-conflict", index))
                                .flex_1()
                                .min_w_0()
                                .min_h(px(44.))
                                .gap_2()
                                .px_2()
                                .child(div().text_color(rgb(ORANGE)).child("!"))
                                .child(label(name))
                                .on_click(cx.listener(move |w, _, window, cx| {
                                    w.open_conflict(open.clone(), window, cx)
                                })),
                        )
                        .child(button(
                            cx,
                            ("resolve", index),
                            "",
                            if ready { "Marquer résolu" } else { "Ouvrir" },
                            BLUE,
                            move |w, window, cx| {
                                if ready {
                                    w.stage_resolution(&path, cx)
                                } else {
                                    w.open_conflict(path.clone(), window, cx)
                                }
                            },
                        )),
                );
                continue;
            }
            let action = if staged {
                GitCommand::Unstage(path.clone())
            } else {
                GitCommand::Stage(path.clone())
            };
            let remove = GitCommand::Unstage(path.clone());
            let tint = match file.kind.as_str() {
                "A" => GREEN,
                "D" | "!" => 0xffb3ae,
                _ => ORANGE,
            };
            list = list.child(
                row()
                    .pl(padding).pr_1().when(selected, |r| r.bg(rgb(SELECT)))
                    .child(
                        row()
                            .id(("git-patch", index))
                            .flex_1()
                            .min_w_0()
                            .min_h(px(44.))
                            .px_2()
                            .gap_2()
                            .rounded_md()
                            .active(|style| style.bg(rgb(SELECT)))
                            .child(div().text_color(rgb(tint)).child(if partial {
                                format!("± {}", file.kind)
                            } else if prefs.group_by != Group::Staging && staged {
                                format!("✓ {}", file.kind)
                            } else { file.kind.clone() }))
                            .child(label(name))
                            .on_click(cx.listener(move |workspace, _, _, cx| {
                                workspace.git_selection.current = Some(key.clone());
                                workspace.run_git(
                                    GitCommand::Diff {
                                        path: path.clone(),
                                        staged,
                                    },
                                    cx,
                                )
                            })),
                    )
                    .when(partial && unresolved == 0 && !merging, |r| {
                        r.child(button(cx, ("git-unstage", index), "square_minus", "", BLUE,
                            move |workspace, _, cx| workspace.run_git(remove.clone(),cx)).size(px(44.)))
                    })
                    .when(unresolved == 0 && !merging, |r| {
                        r.child(button(
                            cx,
                            ("git-index", index),
                            if staged {
                                "square_minus"
                            } else {
                                "square_plus"
                            },
                            "",
                            BLUE,
                            move |workspace, _, cx| workspace.run_git(action.clone(), cx),
                        ).size(px(44.)))
                    }),
            );
        }
        if unresolved == 0 && (merging || report.files.iter().any(|file| file.staged)) {
            panel = panel.child(
                row()
                    .px_2()
                    .flex_none()
                    .gap_1()
                    .child(
                        label(report.author.clone())
                            .text_color(rgb(MUTED))
                            .text_size(px(11.)),
                    )
                    .child(button(
                        cx,
                        "git-commit",
                        "git_commit",
                        if merging { "Fusionner…" } else { "Commit…" },
                        GREEN,
                        |this, window, cx| this.prompt_commit(window, cx),
                    )),
            );
        }

        panel.child(list)
    }

    pub(super) fn agent_panel(&self, panel: gpui::Div, header: gpui::Div, cx: &Cx) -> gpui::Div {
        if let Some(session)=&self.composer && let Some(tab) = self.tabs.get(self.active) {
            // The background is inert while a message is open. Leave the last
            // exchange in view instead of showing non-interactive buttons.
            let t = &tab.thread;
            let mut preview = div().flex_1().min_h_0().overflow_hidden().py_2();
            if let Some(p) = &t.pending {
                let status = if p.permission.is_some() {
                    "Accès demandé · fermez la saisie pour répondre"
                } else if p.preview.is_empty() {
                    "Réponse en attente…"
                } else {
                    &p.preview
                };
                preview = preview.child(note(p.prompt.clone(), BLUE)).child(note(status.to_owned(), TEXT));
            } else if let Some(patch) = &session.sources.branch {
                preview = preview.child(note(format!("{} · {} octets", patch.label(), patch.text.len()), BLUE))
                    .child(note("Instantané des fichiers suivis. Ouvrez Contexte pour relire le diff avant l’envoi.",MUTED));
            } else if !session.sources.threads.is_empty() {
                for summary in &session.sources.threads{
                    preview=preview.child(note(summary.text.clone(),TEXT));
                }
            } else if session.sources.history && let Some((question, answer)) = t.record.turns.last() {
                preview = preview.child(note(question.clone(), BLUE)).child(note(answer.clone(), TEXT));
            } else {
                for other in session.sources.files.iter().skip(1) {
                    preview = preview.child(note(other.path.clone(), MUTED));
                }
            }
            return panel.child(preview);
        }
        if let Some(library) = self
            .tabs
            .get(self.active)
            .and_then(|t| t.thread.library.as_ref())
        {
            return self.threads_panel(panel, header, library, cx);
        }
        if let Some(t) = self.tabs.get(self.active).map(|t| &t.thread)
            && let Some(picker) = &t.profiles
        {
            return self.profiles_panel(panel, header, t, picker, cx);
        }
        if let Some(output) = self
            .tabs
            .get(self.active)
            .and_then(|t| t.thread.output.as_ref())
        {
            return output.panel(panel, header, &self.tabs[self.active].thread, cx);
        }
        let mut panel = panel.child(self.thread_header(header, cx));
        if let Some(t) = self.tabs.get(self.active).map(|tab| &tab.thread)
            && !matches!(self.form, Some(Form::Follow(_)))
            && t.proposal.is_none() && t.menu.is_none()
            && (t.pending.is_some() || t.queue.first().is_some())
        {
            panel = panel.child(self.queue_bar(t, cx));
            if t.queue.expanded && t.queue.first().is_some()
                && t.pending.as_ref().is_none_or(|p| p.permission.is_none())
            {
                return self.queue_list(panel, t, cx);
            }
        }
        let mut list = div()
            .id("agent-thread")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1();
        if let Some(tab) = self.tabs.get(self.active) {
            let thread = &tab.thread;
            if let Some(change) = &thread.proposal {
                return self.agent_review_panel(
                    panel,
                    change,
                    thread.record.turns.last().map(|(prompt, _)| prompt),
                    cx,
                );
            } else if thread.menu.is_some() {
                return self.thread_options(panel, thread, cx);
            } else if let Some(pending) = &thread.pending {
                let id = pending.id;
                let stop = div().child(
                    button(
                        cx,
                        "stop-agent",
                        "stop",
                        "Arrêter",
                        0xffb3ae,
                        move |w, _, cx| w.stop_agent(id, cx),
                    )
                    .h(px(44.)),
                );
                #[cfg(target_env = "sim")]
                let stop = workspace_smoke::locate_stop(stop);
                let caption = if pending.permission.is_some() {
                    "Accès demandé".to_owned()
                } else if pending.bytes == 0 {
                    "En attente…".to_owned()
                } else if pending.edit {
                    format!("Modification · {} o", pending.bytes)
                } else {
                    "Réponse en cours…".into()
                };
                let status = row()
                    .pl_3()
                    .flex_none()
                    .child(label(caption).text_color(rgb(BLUE)))
                    .child(stop);
                if let Some(permission) = &pending.permission {
                    return self.permission_panel(panel.child(status), permission, cx);
                }
                let mut body = div()
                    .id("live-agent")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .py_2()
                    .child(note(tab.path.clone(), MUTED))
                    .child(note(pending.prompt.clone(), BLUE));
                for (index, link) in thread.links.iter().enumerate().rev() {
                    let name = if let Some(hit) = &link.hit {
                        format!("{} · L{}", link.path, hit.line)
                    } else {
                        link.path.clone()
                    };
                    let owner = thread.record.id.clone();
                    let target = link.clone();
                    let entry = div().child(
                        row()
                            .id(("tool-link", index))
                            .min_h(px(44.))
                            .w_full()
                            .px_3()
                            .gap_1()
                            .child(icon("file_code", BLUE))
                            .child(label(name).text_color(rgb(BLUE)))
                            .on_click(cx.listener(move |w, _, window, cx| {
                                if w.busy
                                    || w.form.is_some()
                                    || !w.tabs.get(w.active).is_some_and(|t| {
                                        t.thread.record.id == owner && t.thread.pending.is_none()
                                    })
                                {
                                    return;
                                }
                                if let Some(hit) = &target.hit {
                                    w.open_destination(
                                        project_find::Destination {
                                            path: target.path.clone(),
                                            hash: hit.hash,
                                            range: hit.range.clone(),
                                        },
                                        window,
                                        cx,
                                    )
                                } else {
                                    w.choose(target.path.clone(), false, window, cx)
                                }
                            })),
                    );
                    #[cfg(target_env = "sim")]
                    let entry = if link.hit.is_some() {
                        workspace_smoke::locate_tool_hit(entry)
                    } else {
                        entry
                    };
                    list = list.child(entry);
                }
                for decision in &thread.activity {
                    body = body.child(note(decision.title.clone(), MUTED));
                }
                if pending.edit {
                    body = body.child(note(
                        "Le diff sera disponible une fois la réponse complète et vérifiée.",
                        MUTED,
                    ));
                } else if !pending.preview.is_empty() {
                    body = body.child(note(pending.preview.clone(), TEXT));
                }
                return panel.child(status).child(body);
            } else if thread.failed {
                let owner = tab.editor.entity_id();
                panel = panel
                    .child(note("Enregistrement impossible", ORANGE))
                    .child(button(
                        cx,
                        "retry-thread",
                        "refresh_title",
                        "Réessayer",
                        BLUE,
                        move |w, _, cx| {
                            if w.tabs.get(w.active).is_some_and(|t| {
                                t.editor.entity_id() == owner && t.thread.writing == 0
                            }) {
                                w.save_thread(owner, cx);
                                cx.notify();
                            }
                        },
                    ));
            } else if thread.record.archived {
                panel = panel.child(button(
                    cx,
                    "restore-thread",
                    "archive",
                    "Restaurer la conversation",
                    BLUE,
                    |w, window, cx| w.thread_command("thread-archive", window, cx),
                ));
            } else if thread.deferred() {
                let mut saved = div().flex().flex_col().py_2();
                if thread.writing != 0 || self.busy {
                    return panel.child(saved.child(note(
                        if self.busy {
                            "Vérification en cours…"
                        } else {
                            "Enregistrement de la revue…"
                        },
                        MUTED,
                    )));
                }
                let id = thread.record.id.clone();
                let confirm = thread.confirm_forget;
                let proposal = crate::agent_review::Checkpoint::parse(&thread.record.review);
                if confirm {
                    saved=saved.child(note("Supprimer les changements en attente ? Les brouillons et les échanges seront conservés.", ORANGE));
                } else if let Ok(p) = proposal {
                    saved=saved.child(note("Revue de côté", BLUE))
                        .child(note("La reprise vérifie les brouillons et ouvre les fichiers manquants du projet. Aucun envoi au modèle.", MUTED));
                    for path in p.paths() {
                        saved = saved.child(note(path.to_owned(), TEXT));
                    }
                } else {
                    saved = saved.child(note("Impossible de lire la revue enregistrée.", ORANGE));
                }
                let resume_id = id.clone();
                let controls = div()
                    .flex()
                    .flex_col()
                    .child(
                        button(
                            cx,
                            "review-resume",
                            if confirm { "close" } else { "file_diff" },
                            if confirm {
                                "Annuler"
                            } else {
                                "Reprendre la revue"
                            },
                            BLUE,
                            move |w, win, cx| {
                                if confirm {
                                    if let Some(t) = w
                                        .tabs
                                        .get_mut(w.active)
                                        .map(|t| &mut t.thread)
                                        .filter(|t| t.record.id == resume_id)
                                    {
                                        t.confirm_forget = false;
                                        cx.notify();
                                    }
                                } else {
                                    w.resume_review(resume_id.clone(), win, cx);
                                }
                            },
                        )
                        .h(px(44.)),
                    )
                    .child(
                        button(
                            cx,
                            if confirm {
                                "review-remove"
                            } else {
                                "review-forget"
                            },
                            "trash",
                            if confirm {
                                "Confirmer la suppression"
                            } else {
                                "Supprimer la revue…"
                            },
                            if confirm { 0xffb3ae } else { MUTED },
                            move |w, _, cx| w.forget_review(&id, confirm, cx),
                        )
                        .h(px(44.)),
                    );
                #[cfg(target_env = "sim")]
                let controls = workspace_smoke::checkpoint_smoke::mark(controls, false);
                list = list.child(saved.child(controls));
            } else if thread.writing == 0
                && thread.record.turns.len() >= crate::thread_store::MAX_TURNS
                && thread.drafts.iter().all(Option::is_none)
                && thread.attachments.is_empty()
                && thread.retry.is_none()
            {
                list=list.child(note("Limite de 100 échanges atteinte",ORANGE));
                if thread.can_continue(){
                    let next=div().flex_none().child(button(cx,"limit-summary","thread","Continuer avec un résumé",BLUE,|w,win,cx|w.thread_command("thread-summary",win,cx)).h(px(44.)));
                    #[cfg(target_env="sim")]
                    let next=workspace_smoke::agent_diagnostics_smoke::locate("limit-summary",next);
                    panel=panel.child(next);
                }else{
                    list=list.child(note("Ouvrez un nouveau fil avec +. Le fil temporaire sera fermé.",MUTED));
                }
            } else if thread.writing == 0 {
                let owner = tab.editor.entity_id();
                if thread.private {
                    list = list.child(note("Fil temporaire · Aucune sauvegarde locale", ORANGE));
                } else if !thread.record.path.is_empty() && thread.record.path != tab.path {
                    list = list.child(note(
                        format!(
                            "Fil commencé avec {}. Le prochain envoi inclura le fichier actif.",
                            thread.record.path
                        ),
                        ORANGE,
                    ));
                }
                list = list.child(note(tab.path.clone(), BLUE));
                list = list.child(self.profile_row(thread, cx));
                if self.tabs.len() > 1 {
                    list = list.child(
                        row().px_1().child(
                            button(
                                cx,
                                "agent-attach",
                                "paperclip",
                                if thread.picking {
                                    "Terminé"
                                } else {
                                    "Joindre des fichiers"
                                },
                                BLUE,
                                move |this, _, cx| {
                                    if let Some(tab) = this
                                        .tabs
                                        .get_mut(this.active)
                                        .filter(|t| t.editor.entity_id() == owner)
                                    {
                                        tab.thread.picking = !tab.thread.picking;
                                        cx.notify();
                                    }
                                },
                            )
                            .h(px(44.)),
                        ),
                    );
                    for (index, other) in self.tabs.iter().enumerate() {
                        let target = other.editor.entity_id();
                        if target == owner {
                            continue;
                        }
                        let picked = thread.attachments.contains(&target);
                        if !thread.picking && !picked {
                            continue;
                        }
                        list = list.child(
                            row()
                                .id(("agent-file", index))
                                .px_3()
                                .min_h(px(44.))
                                .gap_2()
                                .child(icon(
                                    if picked { "check" } else { "circle" },
                                    if picked { GREEN } else { MUTED },
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .whitespace_normal()
                                        .child(other.path.clone()),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_attachment(owner, target, cx)
                                })),
                        );
                    }
                }
                let catalog = self.agent_catalog();
                let profile = catalog.get(catalog.id(thread));
                panel = panel.child(
                    row()
                        .flex_none()
                        .justify_around()
                        .when(profile.is_some(), |r| {
                            r.child(button(
                                cx,
                                "agent-ask",
                                "send",
                                if thread.drafts[0].is_some() {"Reprendre"} else {"Question"},
                                BLUE,
                                |this, window, cx| this.present(Form::Prompt(false), window, cx),
                            ))
                        })
                        .when(
                            profile
                                .is_some_and(|p| agent_profiles::permits(p, agent_profiles::EDIT)),
                            |r| {
                                r.child(button(
                                    cx,
                                    "agent-edit",
                                    "pencil",
                                    if thread.drafts[1].is_some() {"Reprendre modif."} else {"Modifier"},
                                    GREEN,
                                    |this, window, cx| this.present(Form::Prompt(true), window, cx),
                                ))
                            },
                        ),
                );
            }
            list = self.tool_activity(list, thread, cx);
            if !thread.error.is_empty() {
                list = list.child(note(thread.error.clone(), ORANGE));
            }
            if let Some(id) = thread.review_target(crate::agent_review::Decision::Undo) {
                panel = panel.child(
                    button(
                        cx,
                        "agent-undo-refusal",
                        "undo",
                        "Annuler le dernier refus",
                        BLUE,
                        move |w, win, cx| {
                            w.review_action(id, crate::agent_review::Decision::Undo, win, cx)
                        },
                    )
                    .h(px(44.)),
                );
            }
            if thread.retry.is_some() {
                let retry = div().child(
                    button(
                        cx,
                        "agent-retry",
                        "refresh_title",
                        "Revoir la demande",
                        BLUE,
                        |w, window, cx| w.retry_agent(window, cx),
                    )
                    .h(px(44.)),
                );
                #[cfg(target_env = "sim")]
                let retry = workspace_smoke::locate_retry(retry);
                list = list.child(retry).child(note(
                    "Vérifiez les fichiers joints avant de renvoyer.",
                    MUTED,
                ));
            } else if thread.record.turns.is_empty() && thread.proposal.is_none() {
                let intro = "Posez une question ou demandez un changement. Relisez le diff avant de l’appliquer au brouillon.";
                let privacy = "Le serveur reçoit le fichier actif, les fichiers cochés et les derniers échanges. Les pièces jointes valent pour un seul envoi.";
                list = list.child(note(intro, TEXT)).child(note(privacy, MUTED));
                if !thread.private {
                    list=list.child(note("Échanges enregistrés sur cet iPhone. Pour un fil temporaire, ouvrez le menu ⋯.",MUTED));
                }
            }
            let shown = thread.shown.max(6);
            for (prompt, answer) in thread.record.turns.iter().rev().take(shown) {
                list = list
                    .child(note(prompt.clone(), BLUE))
                    .child(note(answer.clone(), TEXT));
            }
            if thread.record.turns.len() > shown {
                list = list.child(button(
                    cx,
                    "older-turns",
                    "chevron_down",
                    "Échanges précédents",
                    BLUE,
                    move |w, _, cx| {
                        if let Some(tab) = w.tabs.get_mut(w.active) {
                            tab.thread.shown = shown + 6;
                            cx.notify();
                        }
                    },
                ));
            }
        } else {
            list = list.child(note("Ouvrez un fichier pour commencer.", MUTED));
        }
        if self.settings.endpoint() == agent::LOCAL_ENDPOINT {
            list = list.child(note(
                if cfg!(target_env = "sim") {
                    "Simulateur · Lancez ./agent-local.sh sur le Mac."
                } else {
                    "Choisissez un serveur IA joignable depuis l’iPhone."
                },
                MUTED,
            ));
        }
        list = list
            .child(note("Serveur compatible OpenAI", MUTED))
            .child(
                row()
                    .pl_2()
                    .child(label(self.settings.endpoint().to_owned()))
                    .child(button(
                        cx,
                        "agent-server",
                        "settings",
                        "Serveur",
                        BLUE,
                        |this, window, cx| this.present(Form::Provider, window, cx),
                    )),
            )
            .child(
                row()
                    .pl_2()
                    .child(label(self.settings.model().to_owned()))
                    .child(button(
                        cx,
                        "agent-model",
                        "pencil",
                        "Modèle",
                        BLUE,
                        |this, window, cx| this.present(Form::Model, window, cx),
                    )),
            )
            .child(
                button(
                    cx,
                    "agent-stream",
                    if self.settings.agent_buffered {
                        "circle"
                    } else {
                        "check"
                    },
                    "Réponses progressives",
                    if self.settings.agent_buffered {
                        MUTED
                    } else {
                        BLUE
                    },
                    |w, _, cx| {
                        if let Err(e) = w.settings.require_readable() {
                            w.message(e.to_string(), true, cx);
                            return;
                        }
                        w.settings.agent_buffered = !w.settings.agent_buffered;
                        w.settings.checkpoint(cx);
                        cx.notify();
                    },
                )
                .h(px(44.)),
            );
        panel.child(list)
    }

    fn tool_activity(
        &self,
        list: gpui::Stateful<gpui::Div>,
        thread: &agent::Thread,
        cx: &Cx,
    ) -> gpui::Stateful<gpui::Div> {
        if thread.activity.is_empty() {
            return list;
        }
        let open = thread.show_activity;
        let toggle = div().child(
            button(
                cx,
                "tool-activity",
                if open {
                    "chevron_down"
                } else {
                    "chevron_right"
                },
                "Accès de la dernière demande",
                BLUE,
                move |w, _, cx| {
                    if let Some(t) = w.tabs.get_mut(w.active) {
                        t.thread.show_activity = !open;
                        cx.notify();
                    }
                },
            )
            .h(px(44.)),
        );
        #[cfg(target_env = "sim")]
        let toggle = workspace_smoke::locate_activity(toggle);
        let mut list = list.child(toggle);
        if open {
            for (index, link) in thread.links.iter().enumerate().rev() {
                let name = if let Some(hit) = &link.hit {
                    format!("{} · L{}", link.path, hit.line)
                } else {
                    link.path.clone()
                };
                let owner = thread.record.id.clone();
                let target = link.clone();
                let entry = div().child(
                    row()
                        .id(("tool-link", index))
                        .min_h(px(44.))
                        .w_full()
                        .px_3()
                        .gap_1()
                        .child(icon("file_code", BLUE))
                        .child(label(name).text_color(rgb(BLUE)))
                        .on_click(cx.listener(move |w, _, window, cx| {
                            if w.busy
                                || w.form.is_some()
                                || !w.tabs.get(w.active).is_some_and(|t| {
                                    t.thread.record.id == owner && t.thread.pending.is_none()
                                })
                            {
                                return;
                            }
                            if let Some(hit) = &target.hit {
                                w.open_destination(
                                    project_find::Destination {
                                        path: target.path.clone(),
                                        hash: hit.hash,
                                        range: hit.range.clone(),
                                    },
                                    window,
                                    cx,
                                )
                            } else {
                                w.choose(target.path.clone(), false, window, cx)
                            }
                        })),
                );
                #[cfg(target_env = "sim")]
                let entry = if link.hit.is_some() {
                    workspace_smoke::locate_tool_hit(entry)
                } else {
                    entry
                };
                list = list.child(entry);
            }
            for decision in &thread.activity {
                let content = note(decision.visible().into_owned(), TEXT)
                    .flex_1()
                    .min_w_0()
                    .px_0();
                list = list.child(
                    div()
                        .flex()
                        .items_start()
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .py_1()
                        .child(thread_search::disclosure(
                            cx.entity().downgrade(),
                            decision.id,
                            decision.shared.as_ref().map(|_| decision.open),
                        ))
                        .child(content),
                );
            }
        }
        list
    }

    // Only the locally generated grep envelope is formatted. File content
    // remains literal, including nested Markdown fences and apparent links.
    fn grep_preview(text: &str) -> Option<gpui::Div> {
        let (heading, sections) = crate::agent_search::grep_sections(text)?;
        let mut body = div()
            .flex()
            .flex_col()
            .flex_none()
            .child(note(heading.to_owned(), MUTED));
        for part in sections {
            body = body
                .child(note(part.path.to_owned(), BLUE))
                .child(note(part.location.to_owned(), MUTED))
                .child(
                    note(part.code, TEXT)
                        .font_family(".ZedMono")
                        .bg(rgb(LINE))
                        .py_2(),
                );
        }
        Some(body)
    }

    fn permission_panel(
        &self,
        panel: gpui::Div,
        permission: &agent_access::Permission,
        cx: &Cx,
    ) -> gpui::Div {
        use agent_access::State;
        let id = permission.id;
        let project = self.project.as_ref().map(Project::name).unwrap_or_default();
        let mut content = div()
            .id(("tool-preview", id.as_u128() as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_2()
            .child(note(permission.query.label(), TEXT))
            .child(note(format!("Projet · {project}"), MUTED))
            .child(note(
                format!("Destinataire · {}", self.settings.endpoint()),
                MUTED,
            ));
        let reject = div().child(
            button(
                cx,
                "reject-tool",
                "close",
                "Refuser",
                0xffb3ae,
                move |w, _, cx| w.decide_tool(id, false, cx),
            )
            .h(px(44.)),
        );
        #[cfg(target_env = "sim")]
        let reject = workspace_smoke::locate_reject(reject);
        let mut controls = row().px_1().justify_between().flex_none();
        match &permission.state {
            State::Waiting | State::Failed(_) => {
                if let State::Failed(reason) = &permission.state {
                    content = content.child(note(reason.clone(), ORANGE));
                }
                let hint = if matches!(&permission.query, crate::agent_tools::Query::Search(_)) {
                    "L’aperçu recherche dans le projet et tient compte des onglets ouverts pour le code. Seul le partage envoie les résultats au modèle."
                } else {
                    "L’aperçu reste sur l’iPhone. Vérifiez le contenu avant de le partager."
                };
                content = content.child(note(hint, TEXT));
                let preview = div().child(
                    button(
                        cx,
                        "preview-tool",
                        "file",
                        "Aperçu",
                        BLUE,
                        move |w, _, cx| w.preview_tool(id, cx),
                    )
                    .h(px(44.)),
                );
                #[cfg(target_env = "sim")]
                let preview = workspace_smoke::locate_preview(preview);
                content = content.child(preview);
                controls = controls.child(note("Accès unique", MUTED)).child(reject);
            }
            State::Loading => {
                controls = controls.child(note("Lecture…", MUTED)).child(reject);
            }
            State::Ready {
                content: text,
                source,
            } => {
                let rendered = if matches!(
                    &permission.query,
                    crate::agent_tools::Query::Search(crate::agent_search::Search::Grep(_))
                ) {
                    Self::grep_preview(text)
                } else {
                    None
                };
                content = content
                    .child(note(format!("{source} · {} octets", text.len()), BLUE))
                    .child(note("Le modèle pourra citer ce contenu.", ORANGE))
                    .child(rendered.unwrap_or_else(|| {
                        note(text.clone(), TEXT)
                            .font_family(".ZedMono")
                            .bg(rgb(LINE))
                            .py_2()
                    }));
                let share = div().child(
                    button(
                        cx,
                        "share-tool",
                        "check",
                        "Partager une fois",
                        GREEN,
                        move |w, _, cx| w.decide_tool(id, true, cx),
                    )
                    .h(px(44.)),
                );
                #[cfg(target_env = "sim")]
                let share = workspace_smoke::locate_share(share);
                controls = controls.child(share).child(reject);
            }
        }
        panel.child(content).child(controls)
    }

    fn agent_review_panel(
        &self,
        mut panel: gpui::Div,
        change: &agent::Proposal,
        prompt: Option<&String>,
        cx: &Cx,
    ) -> gpui::Div {
        let mut list = div()
            .id("agent-review")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1();
        if let Some(tab) = self.tabs.get(self.active) {
            list = self.tool_activity(list, &tab.thread, cx);
        }
        let id = change.id;
        let (selected, total) = change.review.counts();
        use crate::agent_review::Decision;
        let menu = self.tabs[self.active].thread.review_menu;
        let controls = row()
            .flex_none()
            .justify_around()
            .child(
                button(
                    cx,
                    "agent-review-options",
                    if menu { "close" } else { "ellipsis" },
                    "Revue",
                    BLUE,
                    move |w, _, cx| {
                        if let Some(t) = w.tabs.get_mut(w.active).map(|t| &mut t.thread)
                            && t.proposal.as_ref().is_some_and(|p| p.id == id)
                        {
                            t.review_menu = !menu;
                            cx.notify();
                        }
                    },
                )
                .h(px(44.)),
            )
            .when(change.review.can_undo(), |r| {
                r.child(
                    button(
                        cx,
                        "agent-undo-refusal",
                        "undo",
                        "",
                        BLUE,
                        move |w, win, cx| w.review_action(id, Decision::Undo, win, cx),
                    )
                    .h(px(44.))
                    .min_w(px(44.)),
                )
            })
            .child(
                button(
                    cx,
                    "agent-apply",
                    "check",
                    "Appliquer",
                    if selected > 0 { GREEN } else { MUTED },
                    move |w, win, cx| w.review_action(id, Decision::Finish, win, cx),
                )
                .h(px(44.)),
            );
        #[cfg(target_env = "sim")]
        let testing_review = self.touch_test
            || std::env::var("ZED_IOS_RECOVERY_STAGE")
                .is_ok_and(|s| s.starts_with("tree-rv-") || s.starts_with("tree-cp-"));
        #[cfg(target_env = "sim")]
        let controls = if testing_review {
            workspace_smoke::locate_agent(controls, true)
        } else {
            controls
        };
        panel = panel.child(controls);
        if total > 1 {
            let all = selected == total;
            panel = panel.child(
                row()
                    .flex_none()
                    .px_3()
                    .child(label(format!("{selected}/{total} blocs")))
                    .child(
                        button(
                            cx,
                            "agent-select",
                            "",
                            if all { "Tout retirer" } else { "Tout choisir" },
                            BLUE,
                            move |this, _, cx| this.update_review(id, |r| r.select_all(!all), cx),
                        )
                        .h(px(44.)),
                    ),
            );
        }
        if menu {
            let mut options = div()
                .id("review-menu")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll();
            for (name, title, action) in agent::REVIEWS {
                if action == Decision::Undo {
                    continue;
                }
                let keep = matches!(action, Decision::Keep | Decision::KeepAll);
                let enabled =
                    selected > 0 || matches!(action, Decision::KeepAll | Decision::RejectAll);
                let entry = div().child(
                    button(
                        cx,
                        name,
                        if keep { "check" } else { "close" },
                        title,
                        if !enabled {
                            MUTED
                        } else if keep {
                            GREEN
                        } else {
                            0xffb3ae
                        },
                        move |w, win, cx| w.review_action(id, action, win, cx),
                    )
                    .h(px(44.))
                    .justify_start()
                    .w_full(),
                );
                #[cfg(target_env = "sim")]
                let entry = if testing_review && action == Decision::Reject {
                    workspace_smoke::review_smoke::mark(entry)
                } else {
                    entry
                };
                options = options.child(entry);
            }
            if !self.tabs[self.active].thread.private {
                let defer = div().child(
                    button(
                        cx,
                        "review-defer",
                        "file_diff",
                        "Mettre de côté",
                        BLUE,
                        move |w, _, cx| w.defer_review(id, cx),
                    )
                    .h(px(44.))
                    .w_full()
                    .justify_start(),
                );
                #[cfg(target_env = "sim")]
                let defer = workspace_smoke::checkpoint_smoke::mark(defer, true);
                options = options.child(defer).child(note(
                    "Mettre de côté enregistre les changements en attente dans ce fil sur l’iPhone.",
                    MUTED,
                ));
            }
            return panel.child(options.child(note(
                "Garder modifie les brouillons. Appliquer termine la revue et refuse les blocs décochés.",
                MUTED,
            )));
        }
        if let Some(prompt) = prompt
            && prompt != &self.tabs[self.active].thread.record.title
        {
            list = list.child(note(prompt.clone(), MUTED));
        }
        let mut index = 0;
        for (file_index, file) in change.review.files.iter().enumerate() {
            let remaining = file.blocks.iter().filter(|b| b.pending()).count();
            if remaining == 0 {
                continue;
            }
            let combined = total > 1 && remaining == 1;
            if !combined {
                list = list.child(note(file.input.path.clone(), BLUE));
            }
            for (block_index, block) in file.blocks.iter().enumerate() {
                if !block.pending() {
                    continue;
                }
                if total > 1 {
                    let toggle =
                        row()
                            .id(("agent-block", index))
                            .px_3()
                            .min_h(px(44.))
                            .w_full()
                            .gap_2()
                            .child(icon(
                                if block.selected { "check" } else { "circle" },
                                if block.selected { GREEN } else { MUTED },
                            ))
                            .child(div().min_w_0().flex_1().whitespace_normal().child(
                                if combined {
                                    file.input.path.clone()
                                } else {
                                    format!("Bloc {}", block_index + 1)
                                },
                            ))
                            .child(if block.selected {
                                "Coché"
                            } else {
                                "Décoché"
                            })
                            .text_color(rgb(if block.selected { TEXT } else { MUTED }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.update_review(id, |r| r.toggle(file_index, block_index), cx)
                            }));
                    let controls = row().child(toggle);
                    #[cfg(target_env = "sim")]
                    let controls = if testing_review && index == 0 {
                        workspace_smoke::locate_agent(controls, false)
                    } else {
                        controls
                    };
                    list = list.child(controls);
                    index += 1usize;
                }
                list = list.child(changes(&block.diff));
            }
        }
        panel.child(list)
    }
}

impl Workspace {
    pub(super) fn project_find_panel(
        &self,
        panel: gpui::Div,
        header: gpui::Div,
        cx: &Cx,
    ) -> gpui::Div {
        let state = &self.project_find;
        let query = &state.query;
        let busy = state.pending.is_some();
        let mut panel = panel.child(
            header
                .child(button(
                    cx,
                    "search-back",
                    "arrow_left",
                    "",
                    MUTED,
                    |this, window, cx| this.toggle(Panel::Files, window, cx),
                ))
                .child(label(if query.directory.is_empty() {
                    "Recherche globale"
                } else {
                    "Recherche ciblée"
                }))
                .child(button(
                    cx,
                    "search-refresh",
                    if busy { "close" } else { "refresh_title" },
                    "",
                    BLUE,
                    move |this, _, cx| {
                        if busy {
                            this.project_find.cancel();
                            this.project_find.error = "Recherche annulée".into();
                            cx.notify();
                        } else {
                            this.run_project_find(cx);
                        }
                    },
                )),
        );
        let replacing = query.replacement.is_some();
        let generation = state.generation;
        if replacing && !busy {
            let selected = state.result.as_ref().map_or(0, |r| {
                r.hits
                    .iter()
                    .filter(|h| h.edit.as_ref().is_some_and(|e| e.selected))
                    .count()
            });
            let buttons = row()
                .flex_none()
                .justify_around()
                .child(
                    button(
                        cx,
                        "replace-back",
                        "close",
                        "Annuler",
                        MUTED,
                        |this, _, cx| {
                            this.project_find.query.replacement = None;
                            this.run_project_find(cx);
                        },
                    )
                    .h(px(44.)),
                )
                .child(
                    button(
                        cx,
                        "replace-apply",
                        "check",
                        "Appliquer",
                        if selected > 0 { GREEN } else { MUTED },
                        move |this, window, cx| {
                            if let Err(error) = this.replace_selected(generation, window, cx) {
                                this.message(error.to_string(), true, cx);
                            }
                        },
                    )
                    .h(px(44.)),
                )
                .child(div().pr_2().text_color(rgb(BLUE)).child(format!(
                    "{selected}/{}",
                    state.result.as_ref().map_or(0, |r| r.hits.len())
                )));
            #[cfg(target_env = "sim")]
            let buttons = if self.touch_test {
                workspace_smoke::locate_replacement(buttons)
            } else {
                buttons
            };
            panel = panel.child(buttons);
        }
        let mut list = div()
            .id(("project-results", state.generation))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        list = list.child(
            row()
                .id("edit-search")
                .mx_2()
                .mt_2()
                .px_2()
                .h(px(44.))
                .flex_none()
                .gap_2()
                .rounded_md()
                .bg(rgb(LINE))
                .child(icon("magnifying_glass", BLUE))
                .child(label(if query.text.is_empty() {
                    "Saisir une recherche".to_owned()
                } else {
                    query.text.clone()
                }))
                .on_click(cx.listener(|this, _, window, cx| this.open_project_find(window, cx))),
        );
        let mut options = row().flex_none().justify_around();
        for (index, (glyph, active)) in [
            ("case_sensitive", query.case),
            ("whole_word", query.word),
            ("regex", query.regex),
            ("filter", !query.filters.is_empty()),
        ]
        .into_iter()
        .enumerate()
        {
            options = options.child(
                button(
                    cx,
                    ("search-option", index),
                    glyph,
                    "",
                    if active { BLUE } else { MUTED },
                    move |this, window, cx| {
                        let query = &mut this.project_find.query;
                        match index {
                            0 => query.case = !query.case,
                            1 => query.word = !query.word,
                            2 => query.regex = !query.regex,
                            _ => return this.present(Form::ProjectFilter, window, cx),
                        }
                        this.run_project_find(cx);
                    },
                )
                .size(px(44.))
                .when(active, |element| element.bg(rgb(SELECT))),
            );
        }
        if !query.directory.is_empty() {
            let scope = row()
                .pl_3()
                .pr_1()
                .gap_1()
                .child(icon("folder", BLUE))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_color(rgb(BLUE))
                        .child(query.directory.clone()),
                )
                .child(
                    button(
                        cx,
                        "remove-search-directory",
                        "close",
                        "",
                        MUTED,
                        |w, _, cx| w.clear_search_directory(cx),
                    )
                    .size(px(44.)),
                );
            #[cfg(target_env = "sim")]
            let scope = workspace_smoke::locate_directory_scope(scope);
            list = list.child(scope);
        }
        list = list.child(options);
        if !query.text.is_empty() && !busy {
            list = list.child(
                row()
                    .flex_none()
                    .px_2()
                    .child(
                        button(
                            cx,
                            "replace-start",
                            "pencil",
                            if replacing {
                                "Modifier…"
                            } else {
                                "Remplacer…"
                            },
                            BLUE,
                            |this, window, cx| this.present(Form::ProjectReplace, window, cx),
                        )
                        .h(px(44.)),
                    )
                    .child(label(query.replacement.clone().unwrap_or_default())),
            );
        }
        if !query.filters.is_empty() {
            list = list.child(note(query.filters.clone(), BLUE));
        }
        if busy {
            list = list.child(note(
                if state.preparing {
                    "Vérification des fichiers…"
                } else {
                    "Recherche en cours…"
                },
                BLUE,
            ));
        } else if !state.error.is_empty() {
            list = list.child(note(state.error.clone(), ORANGE));
        } else if let Some(report) = &state.result {
            let summary = format!(
                "{} résultat{} · {} fichier{} lu{}",
                report.hits.len(),
                if report.hits.len() > 1 { "s" } else { "" },
                report.scanned,
                if report.scanned > 1 { "s" } else { "" },
                if report.scanned > 1 { "s" } else { "" }
            );
            if replacing && !report.hits.is_empty() {
                let all = report
                    .hits
                    .iter()
                    .all(|hit| hit.edit.as_ref().is_some_and(|e| e.selected));
                list = list.child(
                    row()
                        .pl_3()
                        .pr_1()
                        .child(label(format!("{} modifications", report.hits.len())))
                        .child(
                            button(
                                cx,
                                "replace-select",
                                "",
                                if all { "Tout retirer" } else { "Tout choisir" },
                                BLUE,
                                move |this, _, cx| {
                                    let state = &mut this.project_find;
                                    if state.generation == generation
                                        && state.pending.is_none()
                                        && let Some(result) = &mut state.result
                                    {
                                        for edit in result
                                            .hits
                                            .iter_mut()
                                            .filter_map(|hit| hit.edit.as_mut())
                                        {
                                            edit.selected = !all;
                                        }
                                        cx.notify();
                                    }
                                },
                            )
                            .h(px(44.)),
                        ),
                );
            } else {
                list = list.child(note(summary, MUTED));
            }
            if report.truncated {
                list = list.child(note("Résultats partiels · Précisez les filtres", ORANGE));
            }
            if report.skipped > 0 {
                list = list.child(note(
                    format!("Éléments non lus · {}", report.skipped),
                    ORANGE,
                ));
            }
            let mut last = None;

            for (index, hit) in report.hits.iter().enumerate() {
                if last != Some(&hit.path) {
                    list = list.child(note(hit.path.clone(), BLUE));
                    last = Some(&hit.path);
                }
                if let Some(edit) = &hit.edit {
                    let preview = |text: &str| {
                        if text.is_empty() {
                            "∅".to_string()
                        } else {
                            text.replace('\n', "↵")
                        }
                    };
                    list = list.child(
                        row()
                            .id(("replacement", index))
                            .gap_2()
                            .px_3()
                            .py_1()
                            .min_h(px(44.))
                            .bg(rgb(LINE))
                            .child(icon(
                                if edit.selected { "check" } else { "circle" },
                                if edit.selected { GREEN } else { MUTED },
                            ))
                            .child(
                                div()
                                    .text_color(rgb(MUTED))
                                    .text_size(px(11.))
                                    .child(format!("{}:{}", hit.line, hit.column)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .font_family(".ZedMono")
                                    .text_size(px(12.))
                                    .whitespace_normal()
                                    .child(div().text_color(rgb(0xffb3ae)).child(format!(
                                        "− {}{}{}",
                                        edit.prefix,
                                        preview(&edit.before),
                                        edit.suffix
                                    )))
                                    .child(div().text_color(rgb(GREEN)).child(format!(
                                        "+ {}{}{}",
                                        edit.prefix,
                                        preview(&edit.after),
                                        edit.suffix
                                    ))),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let state = &mut this.project_find;
                                if generation == state.generation
                                    && state.pending.is_none()
                                    && let Some(edit) = state
                                        .result
                                        .as_mut()
                                        .and_then(|r| r.hits.get_mut(index))
                                        .and_then(|hit| hit.edit.as_mut())
                                {
                                    edit.selected = !edit.selected;
                                    cx.notify();
                                }
                            })),
                    );
                    continue;
                }
                let result = row()
                    .id(("project-hit", index))
                    .px_3()
                    .gap_2()
                    .min_h(px(44.))
                    .bg(rgb(LINE))
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .text_size(px(11.))
                            .child(format!("{}:{}", hit.line, hit.column)),
                    )
                    .child(
                        label(hit.preview.clone())
                            .font_family(".ZedMono")
                            .text_size(px(12.)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_hit(generation, index, window, cx)
                    }));
                let controls = row().child(result.w_full());
                #[cfg(target_env = "sim")]
                let controls = if self.touch_test && index == 0 {
                    workspace_smoke::locate_hit(controls)
                } else {
                    controls
                };
                list = list.child(controls);
            }
        } else {
            list=list.child(note("Cherchez dans les fichiers et les brouillons du projet. Les options activent la casse, les mots entiers, les expressions régulières et les filtres de chemins.",MUTED));
        }
        panel.child(
            list.child(
                button(
                    cx,
                    "search-ignore",
                    if query.ignored { "check" } else { "circle" },
                    "Inclure les fichiers ignorés",
                    if query.ignored { BLUE } else { MUTED },
                    |this, _, cx| {
                        this.project_find.query.ignored = !this.project_find.query.ignored;
                        this.run_project_find(cx);
                    },
                )
                .h(px(44.)),
            ),
        )
    }
}

impl Workspace {
    pub(super) fn finder_panel(&self, panel: gpui::Div, header: gpui::Div, cx: &Cx) -> gpui::Div {
        use theme::ActiveTheme;
        let finder = &self.finder;
        let header = header
            .pl_1()
            .h(px(46.))
            .child(form_field(cx.theme()).child(self.input.clone()))
            .child(
                button(
                    cx,
                    "finder-keyboard",
                    "keyboard",
                    "",
                    MUTED,
                    |_, window, _| window.dismiss_virtual_keyboard(),
                )
                .size(px(44.)),
            );
        let mut list = div()
            .id("finder-results")
            .track_scroll(&self.action_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let revision = finder.revision;
        if finder.pending() {
            list = list.child(note("Recherche…", BLUE));
        } else if self.input.read(cx).text(cx).len() > 1024 {
            list = list.child(note("Recherche trop longue", ORANGE));
        } else if finder.rows.is_empty() && finder.message.is_empty() {
            list = list.child(note("Aucun fichier trouvé", MUTED));
        }
        for (index, path) in finder.rows.iter().enumerate() {
            let open = self.tabs.iter().find(|t| t.path == *path);
            let detail = if parent(path).is_empty() {
                "Racine du projet"
            } else {
                parent(path)
            };
            let item = row()
                .id(("finder-row", index))
                .gap_2()
                .px_3()
                .min_h(px(48.))
                .py_1()
                .when(index == finder.selected, |el| el.bg(rgb(SELECT)))
                .child(file_icon(path))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(div().truncate().child(leaf(path).to_owned()))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .child(detail.to_owned()),
                        ),
                )
                .when_some(open, |el, tab| {
                    el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(BLUE))
                            .child(if tab.dirty { "Modifié" } else { "Ouvert" }),
                    )
                })
                .when(open.is_none() && finder.recent(path), |el| {
                    el.child(icon("clock", MUTED))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pick_path(revision, index, window, cx)
                }));
            list = list.child(item);
        }
        if !finder.message.is_empty() {
            list = list.child(note(finder.message.clone(), ORANGE));
        }
        list = list.child(
            button(
                cx,
                "finder-ignored",
                if finder.ignored { "check" } else { "circle" },
                "Inclure les fichiers ignorés",
                if finder.ignored { BLUE } else { MUTED },
                |this, _, cx| {
                    this.finder.ignored = !this.finder.ignored;
                    this.scan_paths(cx);
                },
            )
            .h(px(44.)),
        );
        panel.child(header).child(list)
    }
}

impl Workspace {
    fn calls_bar(&self, panel: gpui::Div, state: &symbols::Picker, lookup: &semantic::Lookup, cx: &Cx) -> gpui::Div {
        use semantic::calls::Step;
        let panel = panel.track_focus(&self.diagnostic_focus).key_context("DuoCalls")
            .capture_action(cx.listener(|w, _: &zed_actions::ToggleDirection, win, cx| {
                cx.stop_propagation();
                w.call_step(Step::Reverse,win,cx);
            }))
            .capture_action(cx.listener(|w, _: &menu::SelectChild, win, cx| {
                cx.stop_propagation();
                w.call_step(Step::Child,win,cx);
            }))
            .capture_action(cx.listener(|w, _: &menu::SelectParent, win, cx| {
                cx.stop_propagation();
                w.call_step(Step::Parent,win,cx);
            }))
            .capture_action(cx.listener(|w, _: &menu::SecondaryConfirm, win, cx| {
                cx.stop_propagation();
                w.call_step(Step::Adjacent,win,cx);
            }));
        let Some(report) = &lookup.report else {return panel};
        let revision=state.revision;
        let control=|id:&'static str,icon:&'static str,step:Step,active:bool| {
            let item=div().child(button(cx,id,icon,"",if active {BLUE} else {MUTED},move |w,win,cx|{
                if active && w.symbols.as_ref().is_some_and(|s|s.revision==revision){
                    w.call_step(step,win,cx);
                }
            }).size(px(44.)));
            #[cfg(target_env = "sim")]
            let item=workspace_smoke::agent_diagnostics_smoke::locate(id,item);
            item
        };
        let controls=row().px_1().h(px(44.)).flex_none()
            .when(lookup.has_parent(),|r|r.child(control("calls-back","chevron_left",Step::Parent,!state.pending)))
            .child(label(report.description.clone()).pl_1().text_size(px(14.)))
            .child(control("calls-reverse","arrow_right_left",Step::Reverse,!state.pending));
        panel.child(controls)
    }

    pub(super) fn symbols_panel(
        &self,
        panel: gpui::Div,
        header: gpui::Div,
        state: &symbols::Picker,
        cx: &Cx,
    ) -> gpui::Div {
        let marks=state.bookmarks.is_some();
        let hierarchy=state.lookup.as_ref().is_some_and(|l|l.method.hierarchy());
        let diagnostics_view = state.lookup.as_ref().is_some_and(|l| l.method.diagnostic());
        let project = state.lookup.as_ref().is_some_and(|l| l.method == Method::ProjectDiagnostics);
        let panel = panel.when(diagnostics_view, |d| d.track_focus(&self.diagnostic_focus)
            .on_action(cx.listener(|w, _: &diagnostics::ToggleWarnings, _, cx| {
                w.include_warnings = !w.include_warnings;
                w.filter_symbols(cx);
            })))
            .when(project, |d| d.key_context("ProjectDiagnostics")
                .on_action(cx.listener(|w, _: &diagnostics::ToggleDiagnosticsRefresh, win, cx| {
                    w.toggle_diagnostic_refresh(win, cx);
                })));
        let header = header
            .pl_1()
            .h(px(46.))
            .child(form_field(cx.theme()).child(self.input.clone()))
            .child(
                button(
                    cx,
                    "symbols-keyboard",
                    "keyboard",
                    "",
                    MUTED,
                    move |w, window, cx| {
                        if w.input.focus_handle(cx).is_focused(window) {
                            if diagnostics_view || hierarchy || marks { window.focus(&w.diagnostic_focus, cx); } else { window.blur(cx); }
                            window.dismiss_virtual_keyboard();
                        } else {
                            window.focus(&w.input.focus_handle(cx), cx);
                            window.request_virtual_keyboard();
                        }
                    },
                )
                .size(px(44.)),
            );
        #[cfg(target_env = "sim")]
        let header = if self.touch_test
            && state
                .lookup
                .as_ref()
                .is_some_and(|l| l.method == Method::Diagnostics)
        {
            workspace_smoke::locate_diagnostic_filter(header)
        } else {
            header
        };
        let mut panel = if state
            .lookup
            .as_ref()
            .is_some_and(|l| l.method == Method::Hover)
        {
            panel
        } else {
            panel.child(header)
        };
        if let Some(browser)=&state.bookmarks {
            panel=panel.track_focus(&self.diagnostic_focus);
            if !state.pending && !state.rows.is_empty(){
                let preview=div().child(button(cx,"marks-preview","eye","Aperçu",if browser.preview{BLUE}else{MUTED},|w,win,cx|{
                    if let Some(b)=w.symbols.as_mut().and_then(|s|s.bookmarks.as_mut()){b.preview=!b.preview;}
                    w.follow_bookmark(win,cx);
                    cx.notify();
                }).h(px(44.)));
                #[cfg(target_env="sim")]
                let preview=workspace_smoke::agent_diagnostics_smoke::locate("marks-preview",preview);
                let count=state.rows.len();
                panel=panel.child(row().px_1().flex_none().justify_between()
                    .child(label(format!("{count} signet{}",if count>1{"s"}else{""})).pl_1().text_size(px(14.)))
                    .child(preview));
                if browser.preview && let Some(viewer)=&browser.viewer {
                    panel=panel.child(div().min_h_0().flex_1().w_full().overflow_hidden().child(viewer.clone()));
                }
            }
        }
        if let Some(lookup)=state.lookup.as_ref().filter(|l|l.method.hierarchy()){
            panel=self.calls_bar(panel,state,lookup,cx);
        }
        if diagnostics_view {
            let toggle = button(cx, "diagnostic-warnings",
                if self.include_warnings { "check" } else { "" },
                "Avertissements", if self.include_warnings { ORANGE } else { MUTED },
                |w, win, cx| {
                    win.focus(&w.diagnostic_focus,cx);
                    win.dismiss_virtual_keyboard();
                    win.dispatch_action(Box::new(diagnostics::ToggleWarnings),cx);
                }).h(px(44.));
            let toggle = div().child(toggle);
            #[cfg(target_env = "sim")]
            let toggle = workspace_smoke::project_diagnostics_smoke::locate(toggle, true);
            let mut controls = row().px_1().text_size(px(12.)).flex_none()
                .justify_between().child(toggle);
            if project {
                let refresh = div().child(button(cx, "project-refresh", "",
                    if state.pending { "Arrêter" } else { "Actualiser" }, BLUE,
                    |w, win, cx| {
                        win.focus(&w.diagnostic_focus,cx);
                        win.dismiss_virtual_keyboard();
                        win.dispatch_action(Box::new(diagnostics::ToggleDiagnosticsRefresh),cx);
                    }).h(px(44.)));
                #[cfg(target_env = "sim")]
                let refresh = workspace_smoke::project_diagnostics_smoke::locate(refresh, false);
                controls = controls.child(refresh);
            }
            panel = panel.child(controls);
        }
        if state.pending {
            return panel.child(note(
                if marks {"Lecture des signets…"} else if state.lookup.is_some() {
                    "Analyse sur le Mac…"
                } else {
                    "Analyse des symboles…"
                },
                BLUE,
            ));
        }
        if let Some(lookup) = &state.lookup {
            let Some(report) = &lookup.report else {
                return panel.child(note(state.message.clone(), ORANGE));
            };
            if report.partial {
                panel = panel.child(note("Résultats partiels · Périmètre du projet", ORANGE))
            } else if report.server == "rust-analyzer" {
                panel = panel.child(note("Modules locaux uniquement", MUTED))
            }
            if lookup.method.diagnostic() {
                if project {
                    let files = report.checked.values().sum::<usize>();
                    let (errors, warnings) = report.counts();
                    let suffix = |n| if n > 1 { "s" } else { "" };
                    let status = if self.include_warnings {
                        format!("{warnings} avertissement{}", suffix(warnings))
                    } else {
                        "Erreurs seules".to_owned()
                    };
                    panel = panel.child(note(format!("{files} fichier{} · {errors} erreur{} · {status}",
                        suffix(files), suffix(errors)), MUTED));
                    if !report.description.is_empty() {
                        panel = panel.child(note(report.description.clone(), ORANGE));
                    }
                }
                if state.rows.is_empty() {
                    return panel.child(note(
                        if !state.input.is_empty() {
                            "Aucun diagnostic pour ce filtre"
                        } else if !self.include_warnings && report.counts().1 > 0 {
                            "Avertissements masqués"
                        } else if project && report.checked.is_empty() {
                            "Aucune source Rust, Python, TypeScript ou JavaScript analysée"
                        } else if project {
                            "Aucun problème signalé dans les fichiers analysés"
                        } else {
                            "Aucun diagnostic signalé pour ce fichier"
                        },
                        MUTED,
                    ));
                }
                let revision = state.revision;
                let mut list = div()
                    .id("document-diagnostics")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.action_scroll);
                for (index, row) in state.rows.iter().enumerate() {
                    let Some(problem) = report.problem(row.id) else {
                        continue;
                    };
                    let color = match problem.severity {
                        lsp::DiagnosticSeverity::ERROR => 0xef9494,
                        lsp::DiagnosticSeverity::WARNING => ORANGE,
                        _ => BLUE,
                    };
                    let entry = div()
                        .id(("problem", index))
                        .w_full()
                        .py_1()
                        .border_b_1()
                        .border_color(rgb(LINE))
                        .when(index == state.selected, |el| el.bg(rgb(SELECT)))
                        .when(project, |el| el.child(note(row.path.to_string(), BLUE)))
                        .child(note(format!("L. {} · {}", row.line, row.label), color))
                        .child(note(problem.message.clone(), TEXT))
                        .when_some(
                            report.excerpt(row.id).filter(|s| !s.is_empty()),
                            |el, excerpt| {
                                el.child(
                                    div()
                                        .px_3()
                                        .py_1()
                                        .font_family(".ZedMono")
                                        .text_size(px(11.))
                                        .text_color(rgb(MUTED))
                                        .truncate()
                                        .child(excerpt.to_owned()),
                                )
                            },
                        )
                        .on_click(cx.listener(move |workspace, _, window, cx| {
                            workspace.pick_symbol(revision, index, window, cx)
                        }));
                    #[cfg(target_env = "sim")]
                    let entry =
                        if self.touch_test && state.selected == index && !state.input.is_empty() {
                            workspace_smoke::locate_hit(div().w_full().child(entry))
                        } else {
                            div().w_full().child(entry)
                        };
                    list = list.child(entry);
                }
                if project {
                    return panel.child(list);
                }
                return panel
                    .child(note(
                        format!(
                            "{} · {} diagnostic{}",
                            report.server,
                            state.rows.len(),
                            if state.rows.len() > 1 { "s" } else { "" }
                        ),
                        MUTED,
                    ))
                    .child(list);
            }
            if lookup.method.hierarchy(){
                if !state.message.is_empty(){
                    panel=panel.child(note(state.message.clone(),ORANGE));
                }
                if state.rows.is_empty(){
                    return panel.child(note(if !state.input.is_empty(){"Aucun appel pour ce filtre"}else if lookup.method==Method::IncomingCalls{"Aucun appel entrant"}else{"Aucun appel sortant"},MUTED));
                }
            }
            if lookup.method == Method::Hover {
                return panel.child(note(report.server.clone(), BLUE)).child(
                    div()
                        .id("hover-documentation")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(note(
                            if report.description.is_empty() {
                                "Aucune documentation".into()
                            } else {
                                report.description.clone()
                            },
                            TEXT,
                        )),
                );
            }
            panel = panel.child(note(
                format!(
                    "{} · {} résultat{}",
                    report.server,
                    state.rows.len(),
                    if state.rows.len() > 1 { "s" } else { "" }
                ),
                MUTED,
            ));
        }
        if !state.message.is_empty() && !state.lookup.as_ref().is_some_and(|l|l.method.hierarchy()) {
            panel = panel.child(note(state.message.clone(), ORANGE))
        }
        if state.input.len() > 1024 {
            return panel.child(note("Recherche trop longue", ORANGE));
        }
        if state.rows.is_empty() {
            return panel.child(note(if marks {"Aucun signet trouvé"}else{"Aucun symbole trouvé"}, MUTED));
        }
        let revision = state.revision;
        let list = gpui::uniform_list(
            "symbols-results",
            state.rows.len(),
            cx.processor(move |workspace, range: std::ops::Range<usize>, _, cx| {
                let Some(state) = workspace
                    .symbols
                    .as_ref()
                    .filter(|s| s.revision == revision)
                else {
                    return Vec::new();
                };
                range
                    .filter_map(|index| {
                        let item = state.rows.get(index)?;
                        let result = row()
                            .id(("symbol-row", index))
                            .w_full()
                            .gap_2()
                            .px_3()
                            .h(px(if state.project { 50. } else { 44. }))
                            .when(index == state.selected, |el| el.bg(rgb(SELECT)))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .pl(px(item.depth.min(6) as f32 * 12.))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(rgb(if item.ancestor {
                                                MUTED
                                            } else {
                                                TEXT
                                            }))
                                            .child(item.label.clone()),
                                    )
                                    .when(state.project, |el| {
                                        el.child(
                                            div()
                                                .truncate()
                                                .text_size(px(11.))
                                                .text_color(rgb(MUTED))
                                                .child(state.lookup.as_ref().and_then(|l|l.call_detail(item.id)).unwrap_or_else(|| item.path.to_string())),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(if index == state.selected {
                                        BLUE
                                    } else {
                                        MUTED
                                    }))
                                    .child(format!("L. {}", item.line)),
                            )
                            .on_click(cx.listener(move |workspace, _, window, cx| {
                                workspace.pick_symbol(revision, index, window, cx)
                            }));
                        let controls = if hierarchy {
                            use semantic::calls::Step;
                            let action = |name: &'static str, glyph, step| {
                                let item = div().child(button(cx,(name,index),glyph,"",BLUE,move |w,win,cx|{
                                    if let Some(s)=w.symbols.as_mut().filter(|s|!s.pending && s.revision==revision && index<s.rows.len()){
                                        s.selected=index;
                                        w.call_step(step,win,cx);
                                    }
                                }).size(px(44.)));
                                #[cfg(target_env = "sim")]
                                let item=if index==0 {workspace_smoke::agent_diagnostics_smoke::locate(name,item)}else{item};
                                item
                            };
                            row().w_full().child(result.flex_1().min_w_0().pr_1())
                                .child(action("calls-split","split",Step::Adjacent))
                                .child(action("calls-child","chevron_right",Step::Child))
                        } else {div().w_full().child(result)};
                        #[cfg(target_env = "sim")]
                        let controls = if workspace.touch_test
                            && state.project
                            && state.selected == index
                            && !state.input.is_empty()
                        {
                            workspace_smoke::locate_hit(controls)
                        } else {
                            controls
                        };
                        #[cfg(target_env = "sim")]
                        let controls=if marks && index==0 {workspace_smoke::agent_diagnostics_smoke::locate("marks-first",controls)}else{controls};
                        Some(controls)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&state.scroll)
        .w_full()
        .flex_1()
        .min_h_0();
        panel.child(list)
    }
}

impl Workspace {
    pub(super) fn rename_panel(
        &self,
        panel: gpui::Div,
        header: gpui::Div,
        state: &rename::Session,
        cx: &Cx,
    ) -> gpui::Div {
        let mut header = header
            .pl_1()
            .h(px(48.))
            .child(form_field(cx.theme()).child(self.input.clone()));
        let preview = state.preview.as_ref();
        if !state.pending && !state.old.is_empty() {
            let confirm = button(
                cx,
                "rename-confirm",
                "",
                if preview.is_some() {
                    "Renommer"
                } else {
                    "Aperçu"
                },
                BLUE,
                |w, window, cx| w.submit(window, cx),
            )
            .h(px(44.));
            let controls = div().flex_none().child(confirm);
            #[cfg(target_env = "sim")]
            let controls = if self.touch_test && preview.is_some() {
                workspace_smoke::locate_hit(controls)
            } else {
                controls
            };
            header = header.child(controls);
        }
        let mut panel = panel.child(header);
        if state.pending {
            return panel.child(note(
                if state.old.is_empty() {
                    "Identification du symbole…"
                } else if preview.is_some() {
                    "Vérification des fichiers…"
                } else {
                    "Calcul des modifications…"
                },
                BLUE,
            ));
        }
        if !state.error.is_empty() {
            panel = panel.child(note(state.error.clone(), ORANGE))
        }
        let Some(preview) = preview else {
            if !state.old.is_empty() {
                panel = panel.child(note(
                    format!(
                        "Saisissez le nouveau nom de « {} » pour examiner les modifications.",
                        state.old
                    ),
                    MUTED,
                ));
            }
            return panel;
        };
        let count: usize = preview.files.values().map(Vec::len).sum();
        let files = preview.files.len();
        let mut list = div()
            .id("rename-preview")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        list = list.child(note(
            format!(
                "{count} modification{} · {files} fichier{} · Brouillons",
                if count > 1 { "s" } else { "" },
                if files > 1 { "s" } else { "" }
            ),
            MUTED,
        ));
        if self.navigation_server() == Some("rust-analyzer") {
            list = list.child(note(
                "rust-analyzer · Modules locaux uniquement. Vérifiez les usages dans les autres crates.",
                ORANGE,
            ));
        }
        let mut index = 0usize;
        for (path, hits) in &preview.files {
            list = list.child(
                row().gap_2().px_3().py_1().child(file_icon(path)).child(
                    div()
                        .text_size(px(13.))
                        .min_w_0()
                        .flex_1()
                        .whitespace_normal()
                        .text_color(rgb(BLUE))
                        .child(path.clone()),
                ),
            );
            for hit in hits {
                let Some(edit) = &hit.edit else { continue };
                let mut lines = div()
                    .id(("rename-lines", index))
                    .flex_1()
                    .min_w_0()
                    .overflow_x_scroll()
                    .text_size(px(12.))
                    .font_family(".ZedMono")
                    .whitespace_nowrap();
                for (sign, value, color) in
                    [("−", &edit.before, 0xffb3ae), ("+", &edit.after, GREEN)]
                {
                    lines = lines.child(
                        div()
                            .text_color(rgb(color))
                            .child(format!("{sign} {}{value}{}", edit.prefix, edit.suffix)),
                    );
                }
                list = list.child(
                    row()
                        .px_3()
                        .py_1()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .child(hit.line.to_string()),
                        )
                        .child(lines),
                );
                index += 1;
            }
        }
        panel.child(list)
    }
}

impl Workspace {
    pub(super) fn recents_panel(&self, panel: gpui::Div, header: gpui::Div, cx: &Cx) -> gpui::Div {
        use theme::ActiveTheme;
        let header = header
            .pl_1()
            .h(px(46.))
            .child(form_field(cx.theme()).child(self.input.clone()))
            .child(
                button(
                    cx,
                    "recents-keyboard",
                    "keyboard",
                    "",
                    MUTED,
                    |_, window, _| window.dismiss_virtual_keyboard(),
                )
                .size(px(44.)),
            );
        let panel = panel
            .key_context("RecentProjects")
            .on_action(
                cx.listener(|w, _: &recents::ToggleActionsMenu, _, cx| w.toggle_recent_menu(cx)),
            )
            .on_action(
                cx.listener(|w, _: &recents::RemoveSelected, _, cx| w.remove_selected_recent(cx)),
            );
        let header = header.child(
            button(
                cx,
                "recent-actions",
                "ellipsis",
                "",
                if self.recents.menu.is_some() {
                    BLUE
                } else {
                    MUTED
                },
                |w, _, cx| w.toggle_recent_menu(cx),
            )
            .size(px(44.)),
        );
        if let Some(selected) = self.recents.menu {
            let mut menu = div()
                .id("recent-sources")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll();
            for (i, (glyph, title)) in [
                ("folder", "Projets sur mon iPhone"),
                ("server", "Serveurs SSH"),
            ]
            .into_iter()
            .enumerate()
            {
                menu = menu.child(
                    row()
                        .id(("recent-source", i))
                        .px_3()
                        .gap_2()
                        .h(px(48.))
                        .when(i == selected, |r| r.bg(rgb(SELECT)))
                        .child(icon(glyph, BLUE))
                        .child(label(title))
                        .child(icon("chevron_right", MUTED))
                        .on_click(
                            cx.listener(move |w, _, window, cx| w.recent_source(i, window, cx)),
                        ),
                );
            }
            return panel.child(header).child(menu);
        }
        let mut list = div()
            .id("recent-results")
            .track_scroll(&self.recents.scroll)
            .min_h_0()
            .flex_1()
            .overflow_y_scroll();
        let rows = self.recent_rows(cx);
        if rows.is_empty() {
            let message = if self.input.read(cx).text(cx).trim().is_empty() {
                "Aucun autre projet récent"
            } else {
                "Aucun projet trouvé"
            };
            list = list.child(note(message, MUTED));
        }
        let selected = self.recents.selected.min(rows.len().saturating_sub(1));
        for (index, item) in rows.into_iter().enumerate() {
            let key = item.key;
            let remove = key.clone();
            let open = row()
                .id(("recent-project", index))
                .pl_3()
                .gap_2()
                .flex_1()
                .min_w_0()
                .h(px(56.))
                .child(icon(
                    if item.remote { "server" } else { "folder" },
                    if item.available { BLUE } else { MUTED },
                ))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(div().truncate().child(item.title))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(rgb(if item.available { MUTED } else { ORANGE }))
                                .child(item.detail),
                        ),
                )
                .on_click(cx.listener(move |w, _, window, cx| w.select_recent(&key, window, cx)));
            let row = row()
                .h(px(56.))
                .when(index == selected, |r| r.bg(rgb(SELECT)))
                .child(open)
                .child(
                    button(
                        cx,
                        ("forget-recent", index),
                        "close",
                        "",
                        MUTED,
                        move |w, _, cx| w.remove_recent(&remove, cx),
                    )
                    .size(px(44.)),
                );
            #[cfg(target_env = "sim")]
            let row = if index == 0 {
                workspace_smoke::locate_recent(row)
            } else {
                row
            };
            list = list.child(row);
        }
        panel.child(header).child(list)
    }
}
