use super::*;
use crate::git_listing::{Preferences, Selection};
use source_control::history::{Entry, PAGE, Page, Query};

actions!(
    git_graph,
    [
        OpenCommitView,
        ScrollUp,
        ScrollDown,
        ToggleChangedFilesView,
        CopyCommitTag,
        FocusNextTabStop,
        FocusPreviousTabStop,
    ]
);

#[derive(Clone, PartialEq, serde::Deserialize, schemars::JsonSchema, gpui::Action)]
#[action(namespace = git_graph)]
pub struct OpenAtCommit {
    pub sha: String,
}

#[derive(Default)]
pub(in crate::ios) struct Graph {
    pub list: gpui::ScrollHandle,
    pub detail: gpui::ScrollHandle,
    pub tree: bool,
    pub folders: Selection,
    pub picking: Option<usize>,
    tag_scroll: gpui::ScrollHandle,
    filter_draft: Option<String>,
}

impl Graph {
    pub(in crate::ios) fn received(&mut self, page: Option<&Page>) {
        self.picking = None;
        self.filter_draft = None;
        self.detail = Default::default();
        self.folders = Default::default();
        self.list = Default::default();
        if let Some(page) = page {
            self.list.scroll_to_item(page.query.cursor.unwrap_or(0));
        }
    }

    pub(in crate::ios) fn step(&self) -> usize {
        ((f32::from(self.list.bounds().size.height) / 64.) as usize / 2).clamp(1, PAGE - 1)
    }

    pub fn rows(&self, detail: &source_control::history::Detail) -> Vec<Row> {
        let changes = detail
            .files
            .iter()
            .map(|file| source_control::Change {
                path: file.path.clone(),
                kind: file.kind.clone(),
                staged: false,
            })
            .collect::<Vec<_>>();
        Preferences {
            group_by: Group::None,
            tree_view: self.tree,
            ..Default::default()
        }
        .rows(&changes, &self.folders)
    }

    pub fn picker(&self, entry: &Entry, cx: &Cx) -> gpui::Div {
        let mut list = div()
            .id("tag-picker")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.tag_scroll);
        for (i, name) in entry.tags.iter().enumerate() {
            list = list.child(
                row()
                    .id(("graph-tag", i))
                    .px_3()
                    .gap_2()
                    .min_h(px(44.))
                    .when(self.picking == Some(i), |r| r.bg(rgb(SELECT)))
                    .child(icon("git_commit", BLUE))
                    .child(label(name.clone()))
                    .child(icon("copy", MUTED))
                    .on_click(cx.listener(move |w, _, _, cx| w.copy_graph_tag(i, cx))),
            );
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                row().pl_3().child(label("Copier un tag")).child(
                    button(cx, "cancel-tags", "close", "", BLUE, |w, _, cx| {
                        w.graph.picking = None;
                        cx.notify();
                    })
                    .size(px(44.)),
                ),
            )
            .child(list)
    }
}

pub(in crate::ios) fn search_keys(panel: gpui::Div, cx: &Cx) -> gpui::Div {
    panel
        .key_context("GitGraphSearchBar")
        .capture_action(
            cx.listener(|w, _: &FocusPreviousTabStop, win, cx| w.switch_graph_focus(win, cx)),
        )
        .capture_action(
            cx.listener(|w, _: &FocusNextTabStop, win, cx| w.switch_graph_focus(win, cx)),
        )
}

pub(in crate::ios) fn listen(panel: gpui::Div, page: &Page, picking: bool, cx: &Cx) -> gpui::Div {
    let list = page.detail.is_none();
    panel
        .key_context(if picking {
            "DuoGit tagPicker"
        } else if list {
            "DuoGit graph"
        } else {
            "DuoGit commit"
        })
        .when(!picking && list, |panel| {
            panel
                .on_action(
                    cx.listener(|w, _: &FocusNextTabStop, win, cx| w.switch_graph_focus(win, cx)),
                )
                .on_action(
                    cx.listener(|w, _: &FocusPreviousTabStop, win, cx| {
                        w.switch_graph_focus(win, cx)
                    }),
                )
                .on_action(cx.listener(|w, _: &OpenCommitView, _, cx| w.open_graph_selection(cx)))
                .on_action(
                    cx.listener(|w, _: &ScrollUp, _, cx| w.move_graph(false, w.graph.step(), cx)),
                )
                .on_action(
                    cx.listener(|w, _: &ScrollDown, _, cx| w.move_graph(true, w.graph.step(), cx)),
                )
                .on_action(
                    cx.listener(|w, _: &git_log_view::CopyCommitSha, _, cx| w.copy_git_sha(cx)),
                )
        })
        .when(!picking && !list && page.query.file.is_none(), |panel| {
            panel.on_action(cx.listener(|w, _: &ToggleChangedFilesView, _, cx| {
                w.graph.tree = !w.graph.tree;
                w.graph.detail.scroll_to_top_of_item(0);
                cx.notify();
            }))
        })
        .when(!picking, |panel| {
            panel.on_action(cx.listener(|w, _: &CopyCommitTag, _, cx| w.choose_graph_tag(cx)))
        })
        .on_key_down(cx.listener(|w, e: &gpui::KeyDownEvent, _, cx| {
            if e.keystroke.modifiers != gpui::Modifiers::default() || w.busy {
                return;
            }
            let key = e.keystroke.key.as_str();
            let Some(page) = w.git_report.as_ref().and_then(|r| r.log.as_ref()) else {
                return;
            };
            if let Some(i) = w.graph.picking {
                match key {
                    "escape" => w.graph.picking = None,
                    "enter" => w.copy_graph_tag(i, cx),
                    "up" | "down" => {
                        let Some(entry) = w.graph_entry() else { return };
                        let j = if key == "up" {
                            i.saturating_sub(1)
                        } else {
                            (i + 1).min(entry.tags.len().saturating_sub(1))
                        };
                        w.graph.picking = Some(j);
                        w.graph.tag_scroll.scroll_to_item(j);
                    }
                    _ => return,
                }
            } else if key == "escape" && page.detail.is_some() {
                w.git_log_back(cx);
            } else if page.detail.is_none() && matches!(key, "up" | "down") {
                w.move_graph(key == "down", 1, cx);
            } else {
                return;
            }
            cx.stop_propagation();
            cx.notify();
        }))
}

impl Workspace {
    pub(in crate::ios) fn graph_entry(&self) -> Option<&Entry> {
        let page = self.git_report.as_ref()?.log.as_ref()?;
        if let Some(id) = &page.query.selected {
            return page.entries.iter().find(|e| e.id == *id);
        }
        page.entries.get(page.query.cursor.unwrap_or(0))
    }

    fn switch_graph_focus(&mut self, window: &mut Window, cx: &mut Cx) {
        cx.stop_propagation();
        if matches!(self.form, Some(Form::GitFilter)) {
            self.graph.filter_draft = Some(self.input.read(cx).text(cx));
            self.dismiss(window, cx);
        } else if self.form.is_none() && !self.busy {
            self.present(Form::GitFilter, window, cx);
            let draft = self.graph.filter_draft.take();
            self.input.update(cx, |field, cx| {
                if let Some(text) = draft {
                    field.set_text(text, window, cx);
                }
                field.select_all(&Default::default(), window, cx);
            });
        }
    }

    pub(in crate::ios) fn graph_at(&mut self, sha: String, window: &mut Window, cx: &mut Cx) {
        if self.busy || !self.git_supported() || self.form.is_some() {
            return;
        }
        if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return self.message("Identifiant de commit invalide", true, cx);
        }
        if self.panel != Panel::Git || self.git_report.is_none() {
            self.reveal_git(window, cx);
        } else {
            if self.wide_layout(window) {
                self.sidebar = true;
            } else {
                self.compact_panel = true;
            }
            window.focus(&self.git_focus, cx);
            window.dismiss_virtual_keyboard();
        }
        self.run_git(
            GitCommand::History(Query {
                anchor: Some(sha),
                ..Default::default()
            }),
            cx,
        );
    }

    fn move_graph(&mut self, down: bool, step: usize, cx: &mut Cx) {
        if self.busy {
            return;
        }
        let Some(page) = self.git_report.as_mut().and_then(|r| r.log.as_mut()) else {
            return;
        };
        if page.entries.is_empty() || page.detail.is_some() {
            return;
        }
        let start = page.query.page * PAGE;
        let old = start + page.query.cursor.unwrap_or(0);
        let target = if down {
            if page.more {
                old + step
            } else {
                (old + step).min(start + page.entries.len() - 1)
            }
        } else {
            old.saturating_sub(step)
        };
        let cursor = target % PAGE;
        if target / PAGE == page.query.page {
            page.query.cursor = Some(cursor);
            self.graph.list.scroll_to_item(cursor);
            cx.notify();
        } else {
            let query = Query {
                page: target / PAGE,
                cursor: Some(cursor),
                ..page.query.clone()
            };
            self.run_git(GitCommand::History(query), cx);
        }
    }

    fn open_graph_selection(&mut self, cx: &mut Cx) {
        let Some(page) = self.git_report.as_ref().and_then(|r| r.log.as_ref()) else {
            return;
        };
        let Some(entry) = self.graph_entry() else {
            return;
        };
        let query = Query {
            selected: Some(entry.id.clone()),
            ..page.query.clone()
        };
        self.run_git(GitCommand::History(query), cx);
    }

    fn choose_graph_tag(&mut self, cx: &mut Cx) {
        if self.busy {
            return;
        }
        let Some(entry) = self.graph_entry() else {
            return;
        };
        match entry.tags.len() {
            0 => return,
            1 => self.copy_graph_tag(0, cx),
            _ => {
                self.graph.picking = Some(0);
                self.graph.tag_scroll.scroll_to_top_of_item(0);
                cx.notify();
            }
        }
    }

    fn copy_graph_tag(&mut self, index: usize, cx: &mut Cx) {
        let Some(name) = self
            .graph_entry()
            .and_then(|entry| entry.tags.get(index))
            .cloned()
        else {
            return;
        };
        self.graph.picking = None;
        cx.write_to_clipboard(ClipboardItem::new_string(name));
        self.message("Tag copié", false, cx);
        cx.notify();
    }
}
