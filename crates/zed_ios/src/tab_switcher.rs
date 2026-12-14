use super::*;
use fuzzy_nucleo::{StringMatchCandidate, StringMatchOptions, match_strings};
use gpui::EntityId;
use theme::ActiveTheme;

#[derive(Clone, Default, PartialEq, serde::Deserialize, schemars::JsonSchema, gpui::Action)]
#[action(namespace=tab_switcher)]
#[serde(deny_unknown_fields)]
pub(in crate::ios) struct Toggle {
    #[serde(default)]
    pub select_last: bool,
}
actions!(
    tab_switcher,
    [ToggleAll, OpenInActivePane, CloseSelectedItem]
);

#[derive(Copy, Clone, PartialEq)]
pub(in crate::ios) enum Mode {
    Current,
    All,
    Here,
}

#[derive(Clone, Copy, PartialEq)]
struct Item {
    id: EntityId,
    peer: bool,
}

pub(in crate::ios) struct Picker {
    previous: (bool, bool),
    mode: Mode,
    rows: Vec<Item>,
    selected: usize,
    held: Option<u64>,
}

impl Workspace {
    pub(in crate::ios) fn visit_tab(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let id = tab.editor.entity_id();
        self.tab_history.retain(|entry| *entry != id);
        self.tab_history.insert(0, id);
    }

    fn tab_rows(&self, mode: Mode, query: &str) -> Vec<Item> {
        let split = self
            .split
            .as_ref()
            .filter(|s| s.other_index(self).is_some());
        let mut order: Vec<_> = self.tabs.iter().enumerate().collect();
        order.sort_by_key(|(index, tab)| {
            (
                *index != self.active,
                self.tab_history
                    .iter()
                    .position(|id| *id == tab.editor.entity_id())
                    .unwrap_or(usize::MAX),
            )
        });
        let mut rows = Vec::new();
        for (index, tab) in order {
            let id = tab.editor.entity_id();
            let peer = split.is_some_and(|s| s.other == id);
            if !peer || index == self.active || mode != Mode::Current {
                rows.push(Item {
                    id,
                    peer: peer && index != self.active,
                });
            }
            if mode == Mode::All
                && peer
                && index == self.active
                && split.is_some_and(|s| s.mirror.is_some())
            {
                rows.push(Item { id, peer: true });
            }
        }
        if query.is_empty() {
            return rows;
        }
        let candidates = rows
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                let tab = self.tabs.iter().find(|t| t.editor.entity_id() == item.id)?;
                let name = tab.draft_title.as_deref().unwrap_or(&tab.path);
                Some(StringMatchCandidate::new(index, name))
            })
            .collect::<Vec<_>>();
        match_strings(
            &candidates,
            query,
            StringMatchOptions {
                max_results: fuzzy_nucleo::MaxResults::limit::<10_000>(),
                ..Default::default()
            },
        )
        .into_iter()
        .filter_map(|m| rows.get(m.candidate_id).copied())
        .collect()
    }

    pub(in crate::ios) fn filter_tabs(&mut self, cx: &mut Cx) {
        let Some(picker) = &self.tab_picker else {
            return;
        };
        let rows = self.tab_rows(picker.mode, self.input.read(cx).text(cx).trim());
        if let Some(picker) = &mut self.tab_picker {
            picker.rows = rows;
            picker.selected = 0;
            self.action_scroll.scroll_to_item(0);
            cx.notify();
        }
    }

    pub(in crate::ios) fn leave_tab_picker(&mut self) {
        if let Some(picker) = self.tab_picker.take() {
            (self.sidebar, self.compact_panel) = picker.previous;
        }
    }

    pub(in crate::ios) fn switch_tabs(
        &mut self,
        mode: Mode,
        reverse: bool,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        if self.tab_picker.is_some() {
            return self.tab_key(
                if reverse {
                    Command::Previous
                } else {
                    Command::Next
                },
                window,
                cx,
            );
        }
        if self.form.is_some() || self.busy || self.tabs.is_empty() {
            return;
        }
        let rows = self.tab_rows(mode, "");
        let last = rows.len().saturating_sub(1);
        let selected = if reverse { last } else { 1.min(last) };
        self.tab_picker = Some(Picker {
            previous: (self.sidebar, self.compact_panel),
            mode,
            rows,
            selected,
            held: None,
        });
        self.sidebar = true;
        self.compact_panel = true;
        self.present(Form::SwitchTabs, window, cx);
        self.action_scroll.scroll_to_item(selected);
    }

    pub(in crate::ios) fn native_tabs(
        &mut self,
        command: Command,
        target: u64,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        if target == 0 {
            return;
        }
        if command == Command::ReleaseTabs {
            if self
                .tab_picker
                .as_ref()
                .is_some_and(|p| p.held == Some(target))
            {
                if self.palette_target(window, cx) != 0 {
                    self.tab_key(Command::Confirm, window, cx)
                } else if let Some(picker) = self.tab_picker.as_mut() {
                    picker.held = None;
                }
            }
            return;
        }
        if self.tab_picker.is_some() {
            if self.palette_target(window, cx) != target {
                return;
            }
        } else if !self.accepts_editor_commands(window, cx)
            || self
                .tabs
                .get(self.active)
                .is_none_or(|t| t.editor.entity_id().as_u64() != target)
        {
            return;
        }
        if command == Command::CloseTab {
            self.close_selected_tab(window, cx);
        } else {
            self.switch_tabs(Mode::Current, command == Command::PreviousTab, window, cx);
            if let Some(picker) = self.tab_picker.as_mut() {
                picker.held = Some(target);
            }
        }
    }

    pub(in crate::ios) fn tab_key(&mut self, key: Command, window: &mut Window, cx: &mut Cx) {
        let Some(picker) = self.tab_picker.as_mut() else {
            return;
        };
        let count = picker.rows.len();
        if key == Command::Dismiss || count == 0 && key == Command::Confirm {
            self.dismiss(window, cx);
            return;
        }
        if count == 0 {
            return;
        }
        match key {
            Command::Confirm => {
                if let Some(item) = picker.rows.get(picker.selected).copied() {
                    self.pick_tab(item, window, cx);
                }
                return;
            }
            Command::Next => picker.selected = (picker.selected + 1) % count,
            Command::Previous => picker.selected = (picker.selected + count - 1) % count,
            _ => return,
        }
        self.action_scroll.scroll_to_item(picker.selected);
        cx.notify();
    }

    fn pick_tab(&mut self, item: Item, window: &mut Window, cx: &mut Cx) {
        let Some(picker) = &self.tab_picker else {
            return;
        };
        if !picker.rows.contains(&item) {
            return;
        }
        let mode = picker.mode;
        self.dismiss(window, cx);
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.editor.entity_id() == item.id)
        else {
            return;
        };
        if item.peer && self.split.as_ref().is_some_and(|s| s.other == item.id) {
            if mode == Mode::Here && index != self.active {
                self.open_peer_here(index, window, cx);
            } else {
                self.next_pane(window, cx);
            }
        } else {
            self.activate(index, window, cx)
        }
    }

    fn close_selected_tab(&mut self, window: &mut Window, cx: &mut Cx) {
        if let Some(item) = self
            .tab_picker
            .as_ref()
            .and_then(|p| p.rows.get(p.selected))
            .copied()
        {
            self.close_picker_item(item, window, cx)
        }
    }

    fn close_picker_item(&mut self, item: Item, window: &mut Window, cx: &mut Cx) {
        let Some(picker) = &self.tab_picker else {
            return;
        };
        if !picker.rows.contains(&item) || self.busy {
            return;
        }
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.editor.entity_id() == item.id)
        else {
            return;
        };
        let tab = &self.tabs[index];
        if tab.pinned {
            self.message("Désépinglez cet onglet pour le fermer.", false, cx);
            return;
        }
        let mode = picker.mode;
        let selected = picker.selected;
        if mode != Mode::Here
            && index == self.active
            && self.split.as_ref().is_some_and(|s| s.mirror.is_some())
        {
            self.dismiss(window, cx);
            if !item.peer {
                self.next_pane(window, cx)
            }
            self.split = None;
            self.remember(cx);
            cx.notify();
            return;
        }
        if tab.dirty || tab.thread.queue.first().is_some() || self.tabs.len() == 1 {
            self.dismiss(window, cx);
            return self.close(index, window, cx);
        }
        self.close(index, window, cx);
        self.filter_tabs(cx);
        if let Some(picker) = &mut self.tab_picker {
            picker.selected = selected.min(picker.rows.len().saturating_sub(1));
            self.action_scroll.scroll_to_item(picker.selected);
        }
    }
}

impl Workspace {
    pub(super) fn tabs_panel(&self, panel: gpui::Div, header: gpui::Div, cx: &Cx) -> gpui::Div {
        let Some(picker) = &self.tab_picker else {
            return panel;
        };
        let header = header
            .pl_1()
            .h(px(46.))
            .child(form_field(cx.theme()).child(self.input.clone()))
            .child(
                button(
                    cx,
                    "tabs-keyboard",
                    "keyboard",
                    "",
                    MUTED,
                    |_, window, _| window.dismiss_virtual_keyboard(),
                )
                .size(px(44.)),
            );
        let mut list = div()
            .id("tab-picker-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.action_scroll);
        if picker.rows.is_empty() {
            list = list.child(
                div()
                    .p_3()
                    .text_color(rgb(MUTED))
                    .child("Aucun onglet trouvé"),
            )
        }
        for (index, item) in picker.rows.iter().copied().enumerate() {
            let Some(tab) = self.tabs.iter().find(|t| t.editor.entity_id() == item.id) else {
                continue;
            };
            let title = tab
                .draft_title
                .as_deref()
                .unwrap_or_else(|| leaf(&tab.path));
            let directory = if tab.draft_title.is_some() {
                "Brouillon"
            } else if parent(&tab.path).is_empty() {
                "Racine du projet"
            } else {
                parent(&tab.path)
            };
            let detail = if item.peer {
                format!("Autre volet · {directory}")
            } else if self
                .tabs
                .get(self.active)
                .is_some_and(|t| t.editor == tab.editor)
            {
                format!("Actif · {directory}")
            } else {
                directory.to_owned()
            };
            let open = row()
                .id(("tab-picker-open", index))
                .gap_2()
                .pl_3()
                .min_h(px(50.))
                .min_w_0()
                .flex_1()
                .child(file_icon(&tab.path))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(div().truncate().child(title.to_owned()))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .child(detail),
                        ),
                )
                .when(tab.dirty, |d| {
                    d.child(div().text_color(rgb(BLUE)).child("●"))
                })
                .on_click(cx.listener(move |w, _, window, cx| w.pick_tab(item, window, cx)));
            let line = row()
                .when(index == picker.selected, |d| d.bg(rgb(SELECT)))
                .child(open)
                .when(tab.pinned, |d| {
                    d.child(row().w(px(44.)).justify_center().child(icon("pin", BLUE)))
                })
                .when(!tab.pinned, |d| {
                    d.child(
                        button(
                            cx,
                            ("tab-picker-close", index),
                            "close",
                            "",
                            MUTED,
                            move |w, window, cx| w.close_picker_item(item, window, cx),
                        )
                        .size(px(44.)),
                    )
                });
            #[cfg(target_env = "sim")]
            let line = if index == picker.selected {
                workspace_smoke::agent_diagnostics_smoke::locate("switch-tab", line)
            } else {
                line
            };
            list = list.child(line)
        }
        panel
            .track_focus(&self.tabs_focus)
            .child(header)
            .child(list)
    }

    // Render the live buffer without activating it. Escape must leave the original
    // selections, pane geometry and navigation history untouched.
    pub(super) fn switcher_preview(&self, cx: &Cx) -> Option<gpui::Div> {
        let picker = self.tab_picker.as_ref()?;
        if picker.mode == Mode::Here {
            return None;
        }
        let item = picker.rows.get(picker.selected)?;
        let tab = self.tabs.iter().find(|t| t.editor.entity_id() == item.id)?;
        let preview = if item.peer {
            self.split
                .as_ref()
                .and_then(|s| s.mirror.as_ref())
                .unwrap_or(&tab.editor)
        } else {
            &tab.editor
        };
        let name = tab.draft_title.as_deref().unwrap_or(&tab.path);
        Some(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .bg(cx.theme().colors().editor_background)
                .child(
                    row()
                        .h(px(42.))
                        .flex_none()
                        .bg(rgb(TITLE))
                        .gap_2()
                        .px_3()
                        .child(file_icon(name))
                        .child(label(name.to_owned()))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .child("Aperçu"),
                        ),
                )
                .child(preview.clone()),
        )
    }

    pub(super) fn tab_picker_title(&self) -> &'static str {
        match self.tab_picker.as_ref().map(|p| p.mode) {
            Some(Mode::All) => "Tous les onglets",
            Some(Mode::Here) => "Ouvrir dans ce volet",
            _ => "Onglets du volet",
        }
    }
}

pub(super) fn actions(root: gpui::Div, open: bool, cx: &Cx) -> gpui::Div {
    root.capture_action(cx.listener(|w, action: &Toggle, window, cx| {
        cx.stop_propagation();
        w.switch_tabs(Mode::Current, action.select_last, window, cx)
    }))
    .capture_action(cx.listener(|w, _: &ToggleAll, window, cx| {
        cx.stop_propagation();
        w.switch_tabs(Mode::All, false, window, cx)
    }))
    .capture_action(cx.listener(|w, _: &OpenInActivePane, window, cx| {
        cx.stop_propagation();
        w.switch_tabs(Mode::Here, false, window, cx)
    }))
    .when(open, |d| {
        d.key_context("TabSwitcher").capture_action(cx.listener(
            |w, _: &CloseSelectedItem, window, cx| {
                cx.stop_propagation();
                w.close_selected_tab(window, cx)
            },
        ))
    })
}

#[cfg(target_env = "sim")]
impl Workspace {
    pub(in crate::ios) fn tab_selection(&self) -> Option<(Vec<&str>, usize)> {
        let picker = self.tab_picker.as_ref()?;
        let rows = picker
            .rows
            .iter()
            .filter_map(|item| {
                self.tabs
                    .iter()
                    .find(|t| t.editor.entity_id() == item.id)
                    .map(|t| t.path.as_str())
            })
            .collect();
        Some((rows, picker.selected))
    }
}
