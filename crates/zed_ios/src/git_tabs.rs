use super::*;
use source_control::{Report, comparison::Base, history};

actions!(
    git_panel,
    [
        ActivateChangesTab,
        ActivateHistoryTab,
        ShowBranchChanges,
        ShowUncommittedChanges,
        CompareAgainstBase,
        ViewStagedChanges,
        ViewUnstagedChanges,
        Toggle,
        Close,
    ]
);

#[derive(Default)]
pub(in crate::ios) struct Tabs {
    history: Option<(String, history::Query)>,
    changes: Option<(String, GitCommand)>,
    base: Option<Base>,
}

impl Tabs {
    pub(in crate::ios) fn received(&mut self, previous: Option<&Report>, report: &Report) {
        if let Some(page) = &report.comparison {
            match &page.query.base {
                Base::Branch { .. } => self.base = Some(page.query.base.clone()),
                Base::DefaultBranch => self.base = None,
                _ => {}
            }
        }
        let Some(previous) = previous else { return };
        match (&previous.log, &report.log) {
            (None, Some(_)) => {
                self.changes = previous
                    .comparison
                    .as_ref()
                    .map(|page| GitCommand::Compare(page.query.clone()))
                    .or_else(|| {
                        previous
                            .diff_target
                            .as_ref()
                            .map(|(path, staged)| GitCommand::Diff {
                                path: path.clone(),
                                staged: *staged,
                            })
                    })
                    .map(|command| (previous.revision.clone(), command));
            }
            (Some(log), None) => {
                self.history = Some((previous.revision.clone(), log.query.clone()))
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::ios) enum Target {
    History,
    Changes,
    Working,
    Branch,
    ChooseBase,
    Index(bool),
}

pub(super) fn listen(panel: gpui::Div, cx: &Cx) -> gpui::Div {
    macro_rules! tab {
        ($name:ident, $target:expr) => {
            cx.listener(|w, _: &$name, window, cx| w.git_target($target, window, cx))
        };
    }
    panel
        .on_action(tab!(ActivateChangesTab, Target::Changes))
        .on_action(tab!(ActivateHistoryTab, Target::History))
        .on_action(tab!(ViewStagedChanges, Target::Index(true)))
        .on_action(tab!(ViewUnstagedChanges, Target::Index(false)))
        .on_action(cx.listener(|w, _: &Close, window, cx| w.close_git_panel(window, cx)))
}

pub(super) fn header(active_history: bool) -> gpui::Div {
    let tab = |history: bool, text: &'static str| {
        let active = active_history == history;
        let item = row()
            .id(if history {
                "tab-history"
            } else {
                "tab-changes"
            })
            .justify_center()
            .flex_1()
            .min_w_0()
            .h(px(44.))
            .text_size(px(13.))
            .text_color(rgb(if active { BLUE } else { TEXT }))
            .when(active, |r| r.border_b_2().border_color(rgb(BLUE)))
            .child(text)
            .on_click(move |_, window, cx| {
                if history {
                    window.dispatch_action(Box::new(ActivateHistoryTab), cx);
                } else {
                    window.dispatch_action(Box::new(ActivateChangesTab), cx);
                }
            });
        let cell = div()
            .w(px(if history { 84. } else { 64. }))
            .min_w_0()
            .child(item);
        #[cfg(target_env = "sim")]
        let cell = workspace_smoke::git_tabs_smoke::locate(cell, history);
        cell
    };
    row()
        .flex_1()
        .min_w_0()
        .child(tab(false, "Modifs"))
        .child(tab(true, "Historique"))
}

impl Workspace {
    pub(in crate::ios) fn reset_git_panel(&mut self) {
        self.git_report = None;
        self.git_error.clear();
        self.git_options = false;
        self.git_tabs = Default::default();
        self.review.received(None);
        self.graph = Default::default();
        self.stash = Default::default();
        self.git_selection = Default::default();
        self.git_scroll = Default::default();
    }

    fn git_visible(&self, window: &Window) -> bool {
        self.panel == Panel::Git
            && if self.wide_layout(window) {
                self.sidebar
            } else {
                self.compact_panel || self.tabs.is_empty()
            }
    }

    pub(super) fn close_git_panel(&mut self, window: &mut Window, cx: &mut Cx) {
        if !self.git_visible(window) || self.form.is_some() {
            return;
        }
        self.git_options = false;
        self.sidebar = false;
        self.compact_panel = false;
        if self.tabs.is_empty() {
            self.panel = Panel::Files;
            self.sidebar = true;
            window.focus(&self.tree_focus, cx);
        } else {
            self.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_git_panel(&mut self, window: &mut Window, cx: &mut Cx) {
        if self.form.is_some() || self.busy || !self.git_supported() {
            return;
        }
        if !self.git_visible(window) {
            self.toggle(Panel::Git, window, cx);
        } else if self.git_focus.is_focused(window) {
            self.close_git_panel(window, cx);
        } else {
            window.focus(&self.git_focus, cx);
            window.dismiss_virtual_keyboard();
            cx.notify();
        }
    }

    pub(in crate::ios) fn git_target(&mut self, target: Target, window: &mut Window, cx: &mut Cx) {
        if self.busy || !self.git_supported() || self.form.is_some() {
            return;
        }
        let report = self.git_report.as_ref();
        let log = report.and_then(|report| report.log.as_ref());
        let revision = report.map(|report| report.revision.as_str());
        let command = match target {
            Target::History if log.is_some() && self.git_visible(window) => return,
            Target::History => {
                let query = self
                    .git_tabs
                    .history
                    .as_ref()
                    .filter(|(saved, _)| Some(saved.as_str()) == revision)
                    .map(|(_, query)| query.clone())
                    .unwrap_or_default();
                GitCommand::History(query)
            }
            Target::Changes if log.is_none() && self.git_visible(window) => {
                self.git_options = false;
                cx.notify();
                return;
            }
            Target::Changes => self
                .git_tabs
                .changes
                .as_ref()
                .filter(|(saved, _)| Some(saved.as_str()) == revision)
                .map(|(_, command)| command.clone())
                .unwrap_or(GitCommand::Status),
            Target::Working => GitCommand::Status,
            Target::Branch => match &self.git_tabs.base {
                Some(base) => GitCommand::Compare(source_control::comparison::Query {
                    base: base.clone(),
                    ..Default::default()
                }),
                None => GitCommand::BranchChanges,
            },
            Target::ChooseBase => GitCommand::Branches(source_control::branches::Query {
                compare: true,
                ..Default::default()
            }),
            Target::Index(staged) => {
                let path = report.and_then(|r| {
                    if let Some(page) = &r.comparison {
                        page.query.file.as_ref()
                    } else if let Some((path, _)) = &r.diff_target {
                        Some(path)
                    } else if self.git_changes_visible() {
                        self.git_selection
                            .current
                            .as_ref()
                            .filter(|key| !key.directory)
                            .map(|key| &key.path)
                    } else {
                        None
                    }
                });
                if let Some(path) = path.filter(|path| {
                    report.is_some_and(|r| {
                        r.files.iter().any(|file| {
                            file.path == **path && file.staged == staged && file.kind != "!"
                        })
                    })
                }) {
                    GitCommand::CompareAt {
                        path: path.clone(),
                        staged,
                    }
                } else {
                    GitCommand::Compare(source_control::comparison::Query {
                        base: if staged { Base::Staged } else { Base::Unstaged },
                        ..Default::default()
                    })
                }
            }
        };
        self.panel = Panel::Git;
        self.menu_open = false;
        self.file_menu_open = false;
        if self.wide_layout(window) {
            self.sidebar = true;
        } else {
            self.compact_panel = true;
        }
        window.focus(&self.git_focus, cx);
        window.dismiss_virtual_keyboard();
        self.run_git(command, cx);
    }
}
