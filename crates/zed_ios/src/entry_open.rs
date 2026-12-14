use super::*;
use gpui::EntityId;
use preview::embedded::Kind;
use workspace::SplitDirection;

pub(super) const ROW_HEIGHT: f32 = 44.;

actions!(
    project_panel,
    [
        OpenPermanent,
        OpenSplitVertical,
        OpenSplitHorizontal,
        OpenMarkdownPreview,
        OpenSvgPreview,
        ScrollUp,
        ScrollDown,
        ScrollCursorTop,
        ScrollCursorCenter,
        ScrollCursorBottom
    ]
);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ios) enum Target {
    PreviewTab,
    Permanent,
    Right,
    Down,
    Markdown,
    Svg,
}

impl Target {
    fn split(self) -> Option<SplitDirection> {
        match self {
            Self::Right => Some(SplitDirection::Right),
            Self::Down => Some(SplitDirection::Down),
            _ => None,
        }
    }

    fn accepts(self, path: &str, workspace: &Workspace) -> bool {
        match self {
            Self::Markdown => languages::markdown(path),
            Self::Svg => Kind::for_path(path) == Some(Kind::Svg),
            Self::Right | Self::Down => {
                !notebook::matches(path)
                    && !picture::supported(path)
                    && workspace
                        .tabs
                        .get(workspace.active)
                        .is_some_and(|tab| tab.notebook.is_none())
            }
            Self::PreviewTab => !notebook::matches(path) && !picture::supported(path),
            Self::Permanent => true,
        }
    }
}

pub(in crate::ios) struct Request {
    owner: Option<EntityId>,
    target: Target,
}

impl Request {
    pub(in crate::ios) fn current(&self, w: &Workspace, path: &str) -> bool {
        w.form.is_none()
            && w.panel == Panel::Files
            && w.tree_selection.as_deref() == Some(path)
            && self.owner == w.tabs.get(w.active).map(|t| t.editor.entity_id())
            && self.target.accepts(path, w)
    }
}

impl Workspace {
    pub(in crate::ios) fn tree_row(&self, index: usize) -> usize {
        index + 1 + usize::from(self.tabs.is_empty() && !self.closed.is_empty())
    }

    fn half_page(&mut self, down: bool, window: &mut Window, cx: &mut Cx) {
        let Some(index) = self.tree_index() else {
            return;
        };
        // Use the capacity of the viewport. Partially intersecting rows at
        // either edge must not change the step between Ctrl-D and Ctrl-U.
        let count = (self.file_scroll.bounds().size.height / px(ROW_HEIGHT)).round() as usize;
        let distance = (count / 2).max(1);
        let target = if down {
            (index + distance).min(self.entries.len() - 1)
        } else {
            index.saturating_sub(distance)
        };
        self.select_entry(target, false, window, cx);
    }

    fn align_entry(&self, fraction: f32, cx: &mut Cx) {
        let Some(index) = self.tree_index() else {
            return;
        };
        let scroll = &self.file_scroll;
        let viewport = scroll.bounds();
        let Some(bounds) = scroll.bounds_for_item(self.tree_row(index)) else {
            return;
        };
        let target =
            viewport.top() + (viewport.size.height - bounds.size.height).max(px(0.)) * fraction;
        let mut offset = scroll.offset();
        offset.y = (target - bounds.top()).clamp(-scroll.max_offset().y.max(px(0.)), px(0.));
        scroll.set_offset(offset);
        cx.notify();
    }

    pub(in crate::ios) fn open_tree_selection(
        &mut self,
        target: Target,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        if self.busy || self.form.is_some() || self.panel != Panel::Files {
            return;
        }
        let Some(entry) = self.tree_index().and_then(|i| self.entries.get(i)) else {
            return;
        };
        if entry.folder {
            if !matches!(target, Target::Markdown | Target::Svg) {
                self.browse_directory(false, window, cx)
            }
            return;
        }
        let path = join(&self.directory, &entry.name);
        let target = if target == Target::PreviewTab && !target.accepts(&path, self) {
            Target::Permanent
        } else {
            target
        };
        if !target.accepts(&path, self) {
            if target.split().is_some() {
                self.message(
                    "Ouvrez d’abord deux documents compatibles avec les volets de texte.",
                    false,
                    cx,
                );
            }
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        self.tree_menu = false;
        self.tree_open_menu = false;
        self.tree_selection = Some(path.clone());
        if picture::supported(&path) {
            return self.choose(path, false, window, cx);
        }
        let request = Request {
            target,
            owner: self.tabs.get(self.active).map(|t| t.editor.entity_id()),
        };
        if self
            .tabs
            .iter()
            .any(|tab| tab.path == path && tab.draft_title.is_none())
        {
            self.finish_tree_open(path, None, request, window, cx);
        } else {
            self.start(
                project,
                path,
                Operation::Read,
                Some(Completion::TreeOpen(request)),
                window,
                cx,
            );
        }
    }

    fn reusable_tab(&self, id: EntityId) -> Option<usize> {
        if self.split.as_ref().is_some_and(|s| s.other == id)
            || self
                .tabs
                .iter()
                .any(|tab| tab.thread.attachments.contains(&id))
        {
            return None;
        }
        self.tabs.iter().position(|tab| {
            tab.editor.entity_id() == id
                && !tab.dirty
                && !tab.pinned
                && tab.draft_title.is_none()
                && tab.conflicts.is_none()
                && tab.thread.record.turns.is_empty()
                && tab.thread.can_replace().is_ok()
        })
    }

    pub(in crate::ios) fn finish_tree_open(
        &mut self,
        path: String,
        text: Option<PreparedText>,
        request: Request,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        // A remote read may finish after the user has selected a different row or editor.
        if !request.current(self, &path) {
            cx.notify();
            return;
        }
        let existing = self
            .tabs
            .iter()
            .position(|tab| tab.path == path && tab.draft_title.is_none());
        if existing.is_none() && text.is_none() {
            return;
        }
        let old = self.tree_preview;
        let split = request.target.split();
        if split.is_some() {
            self.split = None;
            self.sidebar = false;
            self.tree_preview = None;
            self.preview.view = None;
            self.preview.embedded = None;
        } else {
            self.preview.hide_single();
        }
        if let Some(index) = existing {
            self.activate(index, window, cx)
        } else if let Some(text) = text {
            self.open_file(path, text, window, cx)
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let active = tab.editor.entity_id();
        self.tree_selection = None;
        match request.target {
            Target::PreviewTab => {
                // Only retire a disposable tab once its replacement has opened successfully.
                if existing.is_none() {
                    if let Some(index) = old.and_then(|id| self.reusable_tab(id)) {
                        self.close(index, window, cx);
                    }
                    self.tree_preview = self.reusable_tab(active).map(|_| active);
                } else if old == Some(active) {
                    self.tree_preview = old;
                }
                if self.wide_layout(window) && self.sidebar {
                    self.compact_panel = true;
                    window.focus(&self.tree_focus, cx);
                }
            }
            Target::Markdown => self.open_markdown(preview::Mode::Single, "", window, cx),
            Target::Svg => self.open_embedded(true, preview::Mode::Single, window, cx),
            Target::Permanent => {}
            Target::Right | Target::Down => {
                if let (Some(direction), Some(owner)) = (split, request.owner) {
                    self.split_entry(direction, owner, window, cx);
                }
            }
        }
        if split.is_some() || request.target == Target::PreviewTab {
            self.dismiss_after_open(active,window,cx);
        }
        cx.notify();
    }

    pub(in crate::ios) fn dismiss_after_open(&self, active:EntityId, window:&mut Window,cx:&mut Cx) {
        // GPUI installs the focused editor's UIKit text handler during paint.
        // Dismissing before that installation would immediately reopen the keyboard.
        cx.on_next_frame(window, move |_, window, cx| {
            cx.on_next_frame(window, move |workspace, window, cx| {
                if workspace.form.is_none()
                    && workspace.tabs.get(workspace.active).is_some_and(|tab| {
                        tab.editor.entity_id() == active
                            && tab.editor.focus_handle(cx).is_focused(window)
                    })
                {
                    window.dismiss_virtual_keyboard();
                }
            });
        });
    }

    pub(super) fn tree_open_options(&self, path: &str, cx: &Cx) -> gpui::Div {
        let mut menu = div().bg(rgb(TITLE)).px_2().child(
            button(
                cx,
                "tree-open-back",
                "arrow_left",
                "Actions du fichier",
                MUTED,
                |w, _, cx| {
                    w.tree_open_menu = false;
                    cx.notify()
                },
            )
            .h(px(44.)),
        );
        for (target, id, icon, title) in [
            (
                Target::Markdown,
                "tree-md",
                "file_markdown",
                "Aperçu Markdown",
            ),
            (Target::Svg, "tree-svg", "image", "Aperçu SVG"),
            (Target::Permanent, "tree-keep", "file", "Onglet permanent"),
            (
                Target::PreviewTab,
                "tree-preview",
                "file_multiple",
                "Onglet temporaire",
            ),
            (Target::Right, "tree-right", "split", "Ouvrir à droite"),
            (Target::Down, "tree-down", "split_alt", "Ouvrir en bas"),
        ] {
            if !target.accepts(path, self) {
                continue;
            }
            let expected = path.to_owned();
            let line = row().child(
                button(cx, id, icon, title, TEXT, move |w, win, cx| {
                    if w.tree_menu
                        && w.tree_open_menu
                        && w.tree_selection.as_ref() == Some(&expected)
                    {
                        w.open_tree_selection(target, win, cx)
                    }
                })
                .h(px(44.)),
            );
            #[cfg(target_env = "sim")]
            let line = workspace_smoke::agent_diagnostics_smoke::locate(id, line);
            menu = menu.child(line)
        }
        menu
    }
}

pub(super) fn bind(list: gpui::Stateful<gpui::Div>, cx: &Cx) -> gpui::Stateful<gpui::Div> {
    list.on_action(cx.listener(|w, _: &ScrollUp, win, cx| w.half_page(false, win, cx)))
        .on_action(cx.listener(|w, _: &ScrollDown, win, cx| w.half_page(true, win, cx)))
        .on_action(cx.listener(|w, _: &ScrollCursorTop, _, cx| w.align_entry(0., cx)))
        .on_action(cx.listener(|w, _: &ScrollCursorCenter, _, cx| w.align_entry(0.5, cx)))
        .on_action(cx.listener(|w, _: &ScrollCursorBottom, _, cx| w.align_entry(1., cx)))
        .on_action(cx.listener(|w, _: &OpenPermanent, win, cx| {
            w.open_tree_selection(Target::Permanent, win, cx)
        }))
        .on_action(cx.listener(|w, _: &OpenSplitVertical, win, cx| {
            w.open_tree_selection(Target::Right, win, cx)
        }))
        .on_action(cx.listener(|w, _: &OpenSplitHorizontal, win, cx| {
            w.open_tree_selection(Target::Down, win, cx)
        }))
        .on_action(cx.listener(|w, _: &OpenMarkdownPreview, win, cx| {
            w.open_tree_selection(Target::Markdown, win, cx)
        }))
        .on_action(
            cx.listener(|w, _: &OpenSvgPreview, win, cx| {
                w.open_tree_selection(Target::Svg, win, cx)
            }),
        )
}
