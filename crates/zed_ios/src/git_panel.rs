use super::*;
use crate::git_listing::{Group, Move, Preferences, Row, Sort};

actions!(
    git_panel,
    [
        SetGroupByNone,
        SetGroupByStatus,
        SetGroupByStaging,
        SetSortByPath,
        SetSortByName,
        ToggleTreeView,
        FirstEntry,
        LastEntry,
        PreviousEntry,
        NextEntry,
        CollapseSelectedEntry,
        ExpandSelectedEntry,
    ]
);

pub(super) fn listen(panel: gpui::Div, cx: &Cx) -> gpui::Div {
    macro_rules! layout {
        ($name:ident, $change:expr) => {
            cx.listener(|w, _: &$name, window, cx| w.git_layout($change, window, cx))
        };
    }
    macro_rules! navigate {
        ($name:ident, $direction:ident) => {
            cx.listener(|w, _: &$name, _, cx| w.navigate_git(Move::$direction, cx))
        };
    }
    panel
        .on_action(layout!(SetGroupByNone, |p| p.group_by = Group::None))
        .on_action(layout!(SetGroupByStaging, |p| p.group_by = Group::Staging))
        .on_action(layout!(SetGroupByStatus, |p| p.group_by = Group::Status))
        .on_action(layout!(SetSortByPath, |p| p.sort_by = Sort::Path))
        .on_action(layout!(SetSortByName, |p| p.sort_by = Sort::Name))
        .on_action(layout!(ToggleTreeView, |p| p.tree_view = !p.tree_view))
        .on_action(navigate!(FirstEntry, First))
        .on_action(navigate!(LastEntry, Last))
        .on_action(navigate!(PreviousEntry, Previous))
        .on_action(navigate!(NextEntry, Next))
        .on_action(navigate!(CollapseSelectedEntry, Collapse))
        .on_action(navigate!(ExpandSelectedEntry, Expand))
        .on_key_down(cx.listener(|w, event: &gpui::KeyDownEvent, window, cx| {
            if event.keystroke.modifiers != gpui::Modifiers::default() {
                return;
            }
            match event.keystroke.key.as_str() {
                "enter" if !w.git_options => w.open_git_entry(window, cx),
                "escape" if w.git_options => {
                    w.git_options = false;
                    cx.notify();
                }
                _ => return,
            }
            cx.stop_propagation();
        }))
}

fn segment<A: gpui::Action + Clone + 'static>(
    id: &'static str,
    text: &'static str,
    selected: bool,
    action: A,
) -> gpui::Stateful<gpui::Div> {
    let cell = row().child(text);
    #[cfg(target_env = "sim")]
    let cell = workspace_smoke::git_documents_smoke::layout_control(cell, id);
    cell.id(id)
        .flex_1()
        .min_w_0()
        .h(px(44.))
        .rounded_md()
        .justify_center()
        .text_size(px(13.))
        .text_color(rgb(if selected { BLUE } else { TEXT }))
        .when(selected, |cell| cell.bg(rgb(SELECT)))
        .on_click(move |_, window, cx| {
            if !selected {
                window.dispatch_action(Box::new(action.clone()), cx);
            }
        })
}

pub(super) fn layout_options(p: Preferences) -> gpui::Div {
    let controls = row()
        .gap_1()
        .child(segment(
            "by-staging",
            "Index",
            p.group_by == Group::Staging,
            SetGroupByStaging,
        ))
        .child(segment(
            "by-status",
            "Statut",
            p.group_by == Group::Status,
            SetGroupByStatus,
        ))
        .child(segment(
            "no-group",
            "Aucun",
            p.group_by == Group::None,
            SetGroupByNone,
        ));
    let mode = row()
        .gap_1()
        .child(segment("flat", "Liste", !p.tree_view, ToggleTreeView))
        .child(segment("tree", "Arbre", p.tree_view, ToggleTreeView));
    let caption = |text: &'static str| {
        div()
            .pt_2()
            .pl_2()
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .child(text)
    };
    div()
        .px_2()
        .pb_2()
        .border_b_1()
        .border_color(rgb(LINE))
        .child(caption("Regrouper par"))
        .child(controls)
        .child(caption("Affichage"))
        .child(mode)
        .when(!p.tree_view, |d| {
            d.child(caption("Trier par")).child(
                row()
                    .gap_1()
                    .child(segment(
                        "by-path",
                        "Chemin",
                        p.sort_by == Sort::Path,
                        SetSortByPath,
                    ))
                    .child(segment(
                        "by-name",
                        "Nom",
                        p.sort_by == Sort::Name,
                        SetSortByName,
                    )),
            )
        })
}

impl Workspace {
    pub(in crate::ios) fn git_changes_visible(&self) -> bool {
        self.git_report.as_ref().is_some_and(|report| {
            report.initialized
                && report.diff.is_none()
                && report.log.is_none()
                && report.sync.is_none()
                && report.comparison.is_none()
                && report.stashes.is_none()
                && report.picker.is_none()
        })
    }

    fn git_layout(
        &mut self,
        change: impl FnOnce(&mut Preferences),
        window: &mut Window,
        cx: &mut Cx,
    ) {
        if self.busy || !self.git_changes_visible() || self.form.is_some() {
            return;
        }
        if let Err(error) = self.settings.require_readable() {
            return self.message(error.to_string(), true, cx);
        }
        let before = self.settings.git_panel;
        change(&mut self.settings.git_panel);
        if self.settings.git_panel.group_by != before.group_by {
            self.git_selection = Default::default();
        } else if !self.settings.git_panel.tree_view {
            self.git_selection.current = self
                .git_selection
                .current
                .take()
                .filter(|key| !key.directory);
        }
        self.settings.checkpoint(cx);
        self.git_options = false;
        self.git_scroll.scroll_to_item(0);
        window.focus(&self.git_focus, cx);
        cx.notify();
    }

    fn navigate_git(&mut self, direction: Move, cx: &mut Cx) {
        if self.busy || self.git_options {
            return;
        }
        let Some(report) = &self.git_report else {
            return;
        };
        let rows = self
            .settings
            .git_panel
            .rows(&report.files, &self.git_selection);
        if let Some(position) = self.git_selection.navigate(&rows, direction) {
            // The first scroll child holds branch, history and repository notices.
            self.git_scroll.scroll_to_item(1 + position);
            cx.notify();
        }
    }

    fn open_git_entry(&mut self, window: &mut Window, cx: &mut Cx) {
        if self.busy {
            return;
        }
        let (Some(report), Some(selected)) = (&self.git_report, &self.git_selection.current) else {
            return;
        };
        let rows = self
            .settings
            .git_panel
            .rows(&report.files, &self.git_selection);
        match rows.into_iter().find(|row| row.key() == Some(selected)) {
            Some(Row::Directory(key)) => {
                self.git_selection.toggle(key);
                cx.notify();
            }
            Some(Row::File { key, index, .. }) => {
                let Some(file) = report.files.get(index) else {
                    return;
                };
                if file.kind == "!" {
                    self.open_conflict(key.path, window, cx);
                } else {
                    self.run_git(
                        GitCommand::Diff {
                            path: key.path,
                            staged: file.staged,
                        },
                        cx,
                    );
                }
            }
            _ => {}
        }
    }
}
