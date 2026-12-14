use super::*;
use editor::{MultiBufferOffset, SelectionEffects, ToOffset, scroll::Autoscroll};
use gpui::{EntityId, ScrollStrategy, UniformListScrollHandle};
use std::collections::BTreeSet;
use std::sync::Arc;

actions!(
    outline_panel,
    [
        Toggle,
        ToggleFocus,
        ToggleActiveEditorPin,
        CollapseSelectedEntry,
        ExpandSelectedEntry,
        CollapseAllEntries,
        ExpandAllEntries,
        SelectParent,
        OpenSelectedEntry,
        ScrollUp,
        ScrollDown,
        ScrollCursorTop,
        ScrollCursorCenter,
        ScrollCursorBottom
    ]
);

const HEIGHT: f32 = 44.;

struct Source {
    owner: EntityId,
    buffer: EntityId,
    snapshot: language::BufferSnapshot,
}
impl Source {
    fn matches(&self, document: &Document, cx: &App) -> bool {
        let buffer = document.buffer.read(cx);
        self.owner == document.editor.entity_id()
            && self.buffer == document.buffer.entity_id()
            && self.snapshot.text.version() == buffer.text_snapshot().version()
            && self.snapshot.language().map(Arc::as_ptr) == buffer.language().map(Arc::as_ptr)
    }
}

struct Tree {
    index: symbols::Index,
    parents: Vec<Option<usize>>,
}
impl Tree {
    fn new(index: symbols::Index) -> Self {
        let items = &index.outline.items;
        let mut ancestors: Vec<usize> = Vec::new();
        let mut parents = Vec::with_capacity(items.len());
        for (id, item) in items.iter().enumerate() {
            while ancestors
                .last()
                .is_some_and(|&a| items[a].depth >= item.depth)
            {
                ancestors.pop();
            }
            parents.push(ancestors.last().copied());
            ancestors.push(id);
        }
        Self { index, parents }
    }
    fn has_children(&self, id: usize) -> bool {
        self.parents.get(id + 1) == Some(&Some(id))
    }
    fn start(&self, id: usize) -> usize {
        self.index.outline.items[id].range.start
    }
    fn at(&self, offset: usize) -> Option<usize> {
        let items = &self.index.outline.items;
        let mut id = items
            .partition_point(|item| item.range.start <= offset)
            .checked_sub(1)?;
        while !items[id].range.contains(&offset) {
            id = self.parents[id]?;
        }
        Some(id)
    }
}

pub(in crate::ios) struct State {
    pub(in crate::ios) focus: gpui::FocusHandle,
    pub(in crate::ios) field: Entity<Editor>,
    _subscription: gpui::Subscription,
    source: Option<Source>,
    pub(in crate::ios) pinned: Option<EntityId>,
    tree: Option<Arc<Tree>>,
    folded: BTreeSet<usize>,
    rows: Vec<usize>,
    selected: Option<usize>,
    cursor: Option<usize>,
    query: String,
    generation: usize,
    task: Option<gpui::Task<()>>,
    pub(in crate::ios) scroll: UniformListScrollHandle,
}

impl State {
    pub(super) fn editing(&self, win: &Window, cx: &App) -> bool {
        self.field.focus_handle(cx).is_focused(win)
    }
    pub(in crate::ios) fn new(win: &mut Window, cx: &mut Cx) -> Self {
        let field = cx.new(|cx| {
            let mut field = Editor::single_line(win, cx);
            field.set_placeholder_text("Filtrer les symboles", win, cx);
            field
        });
        let subscription =
            cx.subscribe_in(
                &field,
                win,
                |w, _, event: &EditorEvent, win, cx| match event {
                    EditorEvent::BufferEdited => cx.notify(),
                    EditorEvent::InputIgnored { text } if matches!(text.as_ref(), "\n" | "\r") => {
                        w.outline_command(Command::Open, win, cx)
                    }
                    _ => {}
                },
            );
        Self {
            focus: cx.focus_handle(),
            field,
            _subscription: subscription,
            source: None,
            pinned: None,
            tree: None,
            folded: BTreeSet::new(),
            rows: Vec::new(),
            selected: None,
            cursor: None,
            query: String::new(),
            generation: 0,
            task: None,
            scroll: UniformListScrollHandle::new(),
        }
    }

    fn rebuild(&mut self, preferred: Option<usize>) {
        let Some(tree) = self.tree.as_ref() else {
            return;
        };
        self.rows.clear();
        let mut hidden_below = None;
        for (id, item) in tree.index.outline.items.iter().enumerate() {
            if hidden_below.is_some_and(|depth| item.depth > depth) {
                continue;
            }
            self.rows.push(id);
            hidden_below = self
                .folded
                .contains(&item.range.start)
                .then_some(item.depth);
        }
        self.select(preferred.or_else(|| self.rows.first().copied()));
    }

    fn select(&mut self, mut id: Option<usize>) {
        while let Some(item) = id {
            if let Ok(position) = self.rows.binary_search(&item) {
                self.scroll
                    .scroll_to_item(position, ScrollStrategy::Nearest);
                self.selected = Some(item);
                return;
            }
            id = self
                .tree
                .as_ref()
                .and_then(|tree| tree.parents.get(item))
                .copied()
                .flatten();
        }
        self.selected = None;
    }

    #[cfg(target_env = "sim")]
    pub(in crate::ios) fn visible(&self) -> Vec<String> {
        self.tree
            .as_ref()
            .map(|tree| {
                self.rows
                    .iter()
                    .map(|&id| tree.index.outline.items[id].text.to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(in crate::ios) fn position(&self) -> Option<usize> {
        self.rows.binary_search(&self.selected?).ok()
    }

    fn filter(&mut self, cx: &mut Cx) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.task = None;
        self.selected = None;
        self.rows.clear();
        if self.query.is_empty() {
            self.rebuild(self.cursor.and_then(|offset| tree.at(offset)));
        } else if self.query.len() <= 1024 {
            let input = self.query.clone();
            let executor = cx.background_executor().clone();
            let job = cx.background_spawn(async move {
                let hits = tree.index.outline.search(&input, executor).await;
                let mut best = None;
                let mut rows = Vec::with_capacity(hits.len());
                for hit in hits {
                    let id = hit.candidate_id();
                    if let Some(item) = hit.as_match()
                        && best.is_none_or(|(score, _)| item.score > score)
                    {
                        best = Some((item.score, id));
                    }
                    rows.push(id);
                }
                rows.sort_unstable();
                rows.dedup();
                (rows, best.map(|(_, id)| id))
            });
            self.task = Some(cx.spawn(async move |view, cx| {
                let (rows, best) = job.await;
                if let Err(error) = view.update(cx, |w, cx| {
                    let state = &mut w.outline;
                    if state.generation == generation {
                        state.task = None;
                        state.rows = rows;
                        state.select(best);
                        cx.notify();
                    }
                }) {
                    eprintln!("Filtre du plan fermé · {error}");
                }
            }));
        }
    }

    fn refresh(&mut self, doc: &Document, cx: &mut Cx) {
        let editor = doc.editor.read(cx);
        let offset = editor
            .selections
            .newest_anchor()
            .head()
            .to_offset(&editor.buffer().read(cx).read(cx))
            .0;
        let cursor_changed = self.cursor.replace(offset) != Some(offset);
        let input = self.field.read(cx).text(cx);
        let query = input.trim();
        let query_changed = query != self.query;
        if query_changed {
            self.query = query.to_owned();
        }
        if self.source.as_ref().is_some_and(|s| s.matches(doc, cx)) {
            if query_changed {
                self.filter(cx);
            } else if cursor_changed
                && self.query.is_empty()
                && let Some(tree) = &self.tree
            {
                self.select(tree.at(offset));
            }
            return;
        }
        let buffer = doc.buffer.clone();
        let next = Source {
            owner: doc.editor.entity_id(),
            buffer: buffer.entity_id(),
            snapshot: buffer.read(cx).snapshot(),
        };
        // Anchor folded declarations in the previous revision so inserting lines
        // above a class does not fold an unrelated symbol at its former offset.
        if let Some(previous) = self.source.take().filter(|s| s.buffer == next.buffer) {
            self.folded = self
                .folded
                .iter()
                .map(|&offset| {
                    let anchor = previous.snapshot.text.anchor_after(offset);
                    next.snapshot.text.offset_for_anchor(&anchor)
                })
                .collect();
        } else {
            self.folded.clear();
            self.scroll = UniformListScrollHandle::new();
        }
        self.source = Some(next);
        self.tree = None;
        self.rows.clear();
        self.selected = None;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let path = doc.path.clone();
        let ready = buffer.read(cx).parsing_idle();
        self.task = Some(cx.spawn(async move |view, cx| {
            ready.await;
            let snapshot = buffer.read_with(cx, |buffer, _| buffer.snapshot());
            let tree = cx
                .background_executor()
                .spawn(async move { Arc::new(Tree::new(symbols::Index::document(path, snapshot))) })
                .await;
            if let Err(error) = view.update(cx, |w, cx| {
                let state = &mut w.outline;
                if state.generation != generation {
                    return;
                }
                state.task = None;
                if !state
                    .source
                    .as_ref()
                    .is_some_and(|source| w.tabs.iter().any(|d| source.matches(d, cx)))
                {
                    cx.notify();
                    return;
                }
                state.folded.retain(|start| {
                    let items = &tree.index.outline.items;
                    items
                        .binary_search_by_key(start, |i| i.range.start)
                        .is_ok_and(|id| tree.has_children(id))
                });
                state.tree = Some(tree);
                state.filter(cx);
                cx.notify();
            }) {
                eprintln!("Plan fermé · {error}");
            }
        }));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ios) enum Command {
    Toggle,
    Focus,
    Pin,
    Previous,
    Next,
    First,
    Last,
    Up,
    Down,
    Align(ScrollStrategy),
    Parent,
    Collapse,
    Expand,
    CollapseAll,
    ExpandAll,
    Open,
}

pub(in crate::ios) const COMMANDS: [(&str, &str, Command); 14] = [
    (
        "outline_panel::ToggleFocus",
        "Activer le panneau du plan",
        Command::Focus,
    ),
    (
        "outline_panel::Toggle",
        "Afficher ou masquer le panneau du plan",
        Command::Toggle,
    ),
    (
        "outline_panel::ToggleActiveEditorPin",
        "Plan · Épingler ou détacher le fichier",
        Command::Pin,
    ),
    (
        "outline_panel::SelectParent",
        "Plan · Symbole parent",
        Command::Parent,
    ),
    (
        "outline_panel::OpenSelectedEntry",
        "Plan · Ouvrir la déclaration",
        Command::Open,
    ),
    (
        "outline_panel::CollapseSelectedEntry",
        "Plan · Replier la déclaration",
        Command::Collapse,
    ),
    (
        "outline_panel::ExpandSelectedEntry",
        "Plan · Déplier la déclaration",
        Command::Expand,
    ),
    (
        "outline_panel::CollapseAllEntries",
        "Plan · Tout replier",
        Command::CollapseAll,
    ),
    (
        "outline_panel::ExpandAllEntries",
        "Plan · Tout déplier",
        Command::ExpandAll,
    ),
    (
        "outline_panel::ScrollDown",
        "Plan · Descendre d’une demi-page",
        Command::Down,
    ),
    (
        "outline_panel::ScrollUp",
        "Plan · Remonter d’une demi-page",
        Command::Up,
    ),
    (
        "outline_panel::ScrollCursorTop",
        "Plan · Sélection en haut",
        Command::Align(ScrollStrategy::Top),
    ),
    (
        "outline_panel::ScrollCursorCenter",
        "Plan · Centrer la sélection",
        Command::Align(ScrollStrategy::Center),
    ),
    (
        "outline_panel::ScrollCursorBottom",
        "Plan · Sélection en bas",
        Command::Align(ScrollStrategy::Bottom),
    ),
];

pub(in crate::ios) fn bind(cx: &mut App) {
    let list = Some("DuoOutline");
    let vim = Some("DuoOutlineVim");
    cx.bind_keys([
        KeyBinding::new("cmd-shift-b", ToggleFocus, None),
        KeyBinding::new("left", CollapseSelectedEntry, list),
        KeyBinding::new("right", ExpandSelectedEntry, list),
        KeyBinding::new("space", OpenSelectedEntry, list),
        KeyBinding::new("pageup", ScrollUp, list),
        KeyBinding::new("pagedown", ScrollDown, list),
        KeyBinding::new("h", CollapseSelectedEntry, vim),
        KeyBinding::new("l", ExpandSelectedEntry, vim),
        KeyBinding::new("-", SelectParent, vim),
        KeyBinding::new("ctrl-u", ScrollUp, vim),
        KeyBinding::new("ctrl-d", ScrollDown, vim),
        KeyBinding::new("z t", ScrollCursorTop, vim),
        KeyBinding::new("z z", ScrollCursorCenter, vim),
        KeyBinding::new("z c", ScrollCursorCenter, vim),
        KeyBinding::new("z b", ScrollCursorBottom, vim),
    ]);
}

impl Workspace {
    fn outline_target(&self) -> Option<usize> {
        self.outline
            .pinned
            .and_then(|owner| {
                self.tabs
                    .iter()
                    .position(|tab| tab.editor.entity_id() == owner)
            })
            .or_else(|| self.tabs.get(self.active).map(|_| self.active))
    }

    pub(super) fn sync_outline(&mut self, visible: bool, win: &mut Window, cx: &mut Cx) {
        let state = &mut self.outline;
        if state
            .pinned
            .is_some_and(|id| !self.tabs.iter().any(|tab| tab.editor.entity_id() == id))
        {
            state.pinned = None;
        }
        if state.source.as_ref().is_some_and(|source| {
            !self
                .tabs
                .iter()
                .any(|tab| tab.editor.entity_id() == source.owner)
        }) {
            state.source = None;
            state.tree = None;
            state.task = None;
            state.generation = state.generation.wrapping_add(1);
            state.folded.clear();
            state.rows.clear();
            state.selected = None;
            state
                .field
                .update(cx, |field, cx| field.set_text("", win, cx));
        }
        if !visible || self.form.is_some() || self.panel != Panel::Outline {
            return;
        }
        if !self.wide_layout(win) && !self.outline.focus.contains_focused(win, cx) {
            win.focus(&self.outline.focus, cx);
            win.dismiss_virtual_keyboard();
        }
        if let Some(index) = self.outline_target() {
            self.outline.refresh(&self.tabs[index], cx);
        }
    }

    fn leave_outline(&mut self, hide: bool, win: &mut Window, cx: &mut Cx) {
        self.compact_panel = false;
        self.sidebar = !hide && self.wide_layout(win);
        self.focus(win, cx);
        cx.notify();
    }

    pub(super) fn outline_command(&mut self, command: Command, win: &mut Window, cx: &mut Cx) {
        if self.form.is_some() || self.busy || self.tabs.is_empty() {
            return;
        }
        let wide = self.wide_layout(win);
        let visible = self.panel == Panel::Outline
            && if wide {
                self.sidebar
            } else {
                self.compact_panel
            };
        if visible
            && (command == Command::Toggle
                || (command == Command::Focus && self.outline.focus.contains_focused(win, cx)))
        {
            return self.leave_outline(command == Command::Toggle, win, cx);
        }
        self.menu_open = false;
        self.file_menu_open = false;
        self.panel = Panel::Outline;
        self.sidebar = true;
        self.compact_panel = true;
        if !self.outline.field.focus_handle(cx).is_focused(win) || !visible {
            win.focus(&self.outline.focus, cx);
            win.dismiss_virtual_keyboard();
        }
        cx.notify();
        if matches!(command, Command::Toggle | Command::Focus) {
            return;
        }
        if command == Command::Pin {
            self.outline.pinned = if self.outline.pinned.is_some() {
                None
            } else {
                Some(self.tabs[self.active].editor.entity_id())
            };
            return;
        }
        let Some(index) = self.outline_target() else {
            return;
        };
        let state = &mut self.outline;
        if !state
            .source
            .as_ref()
            .is_some_and(|s| s.matches(&self.tabs[index], cx))
            || state.query != state.field.read(cx).text(cx).trim()
            || state.task.is_some()
        {
            return;
        }
        let Some(tree) = state.tree.as_ref() else {
            return;
        };
        let count = state.rows.len();
        if count == 0 {
            return;
        }
        let at = state.position().unwrap_or(0);
        let id = state.rows[at];
        let position = match command {
            Command::Open => return self.go_outline(index, id, true, win, cx),
            Command::Align(strategy) => {
                state.scroll.scroll_to_item_strict(at, strategy);
                return;
            }
            Command::Parent => {
                if let Some(parent) = tree.parents[id] {
                    state.select(Some(parent));
                }
                return;
            }
            Command::Collapse | Command::Expand | Command::CollapseAll | Command::ExpandAll => {
                if !state.query.is_empty() {
                    return self.message("Effacez le filtre pour modifier les replis.", false, cx);
                }
                match command {
                    Command::CollapseAll => {
                        state.folded = (0..tree.parents.len())
                            .filter(|&i| tree.has_children(i))
                            .map(|i| tree.start(i))
                            .collect();
                    }
                    Command::ExpandAll => state.folded.clear(),
                    Command::Collapse => {
                        if !tree.has_children(id) || !state.folded.insert(tree.start(id)) {
                            if let Some(parent) = tree.parents[id] {
                                state.select(Some(parent));
                            }
                            return;
                        }
                    }
                    Command::Expand => {
                        if !state.folded.remove(&tree.start(id)) && tree.has_children(id) {
                            state.select(Some(id + 1));
                            return;
                        }
                    }
                    _ => return,
                }
                state.rebuild(Some(id));
                return;
            }
            Command::Next => state.position().map_or(0, |i| (i + 1) % count),
            Command::Previous => state
                .position()
                .map_or(count - 1, |i| (i + count - 1) % count),
            Command::First => 0,
            Command::Last => count - 1,
            Command::Up | Command::Down => {
                let height = state.scroll.0.borrow().base_handle.bounds().size.height;
                let half = ((height / px(HEIGHT)).round() as usize / 2).max(1);
                if command == Command::Up {
                    at.saturating_sub(half)
                } else {
                    (at + half).min(count - 1)
                }
            }
            _ => return,
        };
        let target = state.rows[position];
        state.select(Some(target));
        if wide {
            self.go_outline(index, target, false, win, cx);
        }
    }

    pub(in crate::ios) fn go_outline(
        &mut self,
        index: usize,
        id: usize,
        focus: bool,
        win: &mut Window,
        cx: &mut Cx,
    ) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let state = &self.outline;
        if self.busy
            || self.form.is_some()
            || self.panel != Panel::Outline
            || self.outline_target() != Some(index)
            || !state.source.as_ref().is_some_and(|s| s.matches(tab, cx))
            || state.task.is_some()
            || state.query != state.field.read(cx).text(cx).trim()
            || state.rows.binary_search(&id).is_err()
        {
            return;
        }
        let Some(tree) = &state.tree else {
            return;
        };
        let start = tree.start(id);
        let offset = MultiBufferOffset(start);
        let keep_filter = !focus && state.field.focus_handle(cx).is_focused(win);
        if index == self.active {
            if focus {
                self.record_location(cx);
            }
        } else {
            self.activate(index, win, cx);
        }
        if self.preview.single_focus(&self.tabs[index]).is_some() {
            self.preview.hide_single();
        }
        self.tabs[index].editor.update(cx, |editor, cx| {
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::center())
                    .from_search(true)
                    .unfold(),
                win,
                cx,
                |selections| selections.select_ranges([offset..offset]),
            );
        });
        self.outline.select(Some(id));
        self.outline.cursor = Some(start);
        if focus {
            self.leave_outline(false, win, cx);
        } else if keep_filter {
            win.focus(&self.outline.field.focus_handle(cx), cx);
        } else {
            win.focus(&self.outline.focus, cx);
            win.dismiss_virtual_keyboard();
        }
        cx.notify();
    }
}

fn marked(key: &'static str, item: gpui::Div) -> gpui::Div {
    #[cfg(target_env = "sim")]
    let item = workspace_smoke::agent_diagnostics_smoke::locate(key, item);
    #[cfg(not(target_env = "sim"))]
    let _ = key;
    item
}

impl Workspace {
    fn outline_key(&mut self, event: &gpui::KeyDownEvent, win: &mut Window, cx: &mut Cx) {
        let key = &event.keystroke;
        let editing = self.outline.field.focus_handle(cx).is_focused(win);
        let vim = !editing && self.settings.editing_mode == modal::EditingMode::Vim;
        let m = key.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return;
        }
        let op = match key.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                if editing {
                    win.focus(&self.outline.focus, cx);
                    win.dismiss_virtual_keyboard();
                } else if !self.outline.query.is_empty() {
                    self.outline
                        .field
                        .update(cx, |field, cx| field.set_text("", win, cx));
                } else {
                    self.leave_outline(false, win, cx);
                }
                return;
            }
            "/" if !editing => {
                cx.stop_propagation();
                win.focus(&self.outline.field.focus_handle(cx), cx);
                win.request_virtual_keyboard();
                return;
            }
            "enter" => Command::Open,
            "up" => Command::Previous,
            "down" => Command::Next,
            "k" if vim => Command::Previous,
            "j" if vim => Command::Next,
            "g" if vim && m.shift => Command::Last,
            "home" if !editing => Command::First,
            "end" if !editing => Command::Last,
            _ => return,
        };
        cx.stop_propagation();
        self.outline_command(op, win, cx);
    }

    pub(super) fn outline_panel(
        &self,
        panel: gpui::Div,
        header: gpui::Div,
        editing: bool,
        cx: &Cx,
    ) -> gpui::Div {
        let state = &self.outline;
        let pinned = state.pinned.is_some();
        let folds = state.query.is_empty()
            && state
                .tree
                .as_ref()
                .is_some_and(|t| t.parents.iter().any(Option::is_some));
        let expand = !state.folded.is_empty();
        let mut header = header
            .px_1()
            .gap_0()
            .child(
                button(cx, "outline-files", "file_tree", "", MUTED, |w, win, cx| {
                    w.toggle(Panel::Files, win, cx)
                })
                .size(px(44.)),
            )
            .child(label("Plan"));
        if folds {
            header = header.child(marked(
                "outline-folds",
                div().child(
                    button(
                        cx,
                        "outline-folds",
                        if expand {
                            "expand_vertical"
                        } else {
                            "list_collapse"
                        },
                        "",
                        TEXT,
                        move |w, win, cx| {
                            w.outline_command(
                                if expand {
                                    Command::ExpandAll
                                } else {
                                    Command::CollapseAll
                                },
                                win,
                                cx,
                            )
                        },
                    )
                    .size(px(44.)),
                ),
            ));
        }
        let header = header
            .child(marked(
                "outline-pin",
                div().child(
                    button(
                        cx,
                        "outline-pin",
                        if pinned { "unpin" } else { "pin" },
                        "",
                        if pinned { BLUE } else { MUTED },
                        |w, win, cx| w.outline_command(Command::Pin, win, cx),
                    )
                    .size(px(44.)),
                ),
            ))
            .child(
                button(cx, "outline-close", "close", "", MUTED, |w, win, cx| {
                    w.leave_outline(true, win, cx)
                })
                .size(px(44.)),
            );
        macro_rules! act {
            ($name:ident,$op:expr) => {
                cx.listener(|w, _: &$name, win, cx| w.outline_command($op, win, cx))
            };
        }
        let panel = panel
            .track_focus(&state.focus)
            .key_context(if editing {
                "DuoOutlineFilter"
            } else if self.settings.editing_mode == modal::EditingMode::Vim {
                "DuoOutline DuoOutlineVim"
            } else {
                "DuoOutline"
            })
            .capture_key_down(cx.listener(|w, event, win, cx| w.outline_key(event, win, cx)))
            .on_action(act!(CollapseSelectedEntry, Command::Collapse))
            .on_action(act!(ExpandSelectedEntry, Command::Expand))
            .on_action(act!(CollapseAllEntries, Command::CollapseAll))
            .on_action(act!(ExpandAllEntries, Command::ExpandAll))
            .on_action(act!(SelectParent, Command::Parent))
            .on_action(act!(OpenSelectedEntry, Command::Open))
            .on_action(act!(ToggleActiveEditorPin, Command::Pin))
            .on_action(act!(ScrollUp, Command::Up))
            .on_action(act!(ScrollDown, Command::Down))
            .on_action(act!(ScrollCursorTop, Command::Align(ScrollStrategy::Top)))
            .on_action(act!(
                ScrollCursorCenter,
                Command::Align(ScrollStrategy::Center)
            ))
            .on_action(act!(
                ScrollCursorBottom,
                Command::Align(ScrollStrategy::Bottom)
            ))
            .child(header);
        let Some(doc) = self.outline_target().and_then(|i| self.tabs.get(i)) else {
            return panel.child(tools_view::note(
                "Ouvrez un fichier pour afficher son plan.",
                MUTED,
            ));
        };
        let path = if pinned {
            format!("Épinglé · {}", doc.path)
        } else {
            doc.path.clone()
        };
        let mut panel = panel
            .child(
                row()
                    .pl_3()
                    .pr_2()
                    .h(px(32.))
                    .flex_none()
                    .child(
                        label(path)
                            .text_color(rgb(if pinned { BLUE } else { MUTED }))
                            .text_size(px(12.)),
                    )
                    .child(
                        label(format!("{}", state.rows.len()))
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED)),
                    ),
            )
            .child(
                row()
                    .px_2()
                    .mb_1()
                    .h(px(44.))
                    .flex_none()
                    .child(form_field(cx.theme()).child(state.field.clone()))
                    .when(!state.query.is_empty(), |r| {
                        r.child(
                            button(cx, "outline-clear", "close", "", BLUE, |w, win, cx| {
                                w.outline
                                    .field
                                    .update(cx, |field, cx| field.set_text("", win, cx));
                                win.focus(&w.outline.focus, cx);
                                win.dismiss_virtual_keyboard();
                            })
                            .size(px(44.)),
                        )
                    }),
            );
        if state.task.is_some() {
            return panel.child(tools_view::note("Analyse…", MUTED));
        }
        let Some(tree) = &state.tree else {
            return panel;
        };
        if tree.index.partial {
            panel = panel.child(tools_view::note(
                "Plan partiel · limite d’analyse atteinte",
                ORANGE,
            ));
        }
        if state.rows.is_empty() {
            return panel.child(tools_view::note(
                if state.query.len() > 1024 {
                    "Filtre trop long"
                } else if state.query.is_empty() {
                    "Aucune déclaration dans ce fichier"
                } else {
                    "Aucun symbole trouvé"
                },
                MUTED,
            ));
        }
        let generation = state.generation;
        let list = gpui::uniform_list(
            "outline-rows",
            state.rows.len(),
            cx.processor(move |w, range: std::ops::Range<usize>, _, cx| {
                let state = &w.outline;
                let Some(tree) = state
                    .tree
                    .as_ref()
                    .filter(|_| state.generation == generation)
                else {
                    return Vec::new();
                };
                range
                    .filter_map(|position| {
                        let id = *state.rows.get(position)?;
                        let item = &tree.index.outline.items[id];
                        let selected = state.selected == Some(id);
                        let mut line = row()
                            .w_full()
                            .h(px(HEIGHT))
                            .pl(px(item.depth.min(6) as f32 * 12.))
                            .when(selected, |r| r.bg(rgb(SELECT)));
                        if state.query.is_empty() && tree.has_children(id) {
                            let closed = state.folded.contains(&item.range.start);
                            let fold = button(
                                cx,
                                ("symbol-fold", id),
                                if closed {
                                    "chevron_right"
                                } else {
                                    "chevron_down"
                                },
                                "",
                                MUTED,
                                move |w, win, cx| {
                                    if w.outline.generation == generation
                                        && w.outline.rows.get(position) == Some(&id)
                                    {
                                        w.outline.select(Some(id));
                                        w.outline_command(
                                            if closed {
                                                Command::Expand
                                            } else {
                                                Command::Collapse
                                            },
                                            win,
                                            cx,
                                        );
                                    }
                                },
                            )
                            .size(px(44.));
                            let fold = div().flex_none().child(fold);
                            line = line.child(if position == 0 {
                                marked("outline-fold", fold)
                            } else {
                                fold
                            });
                        } else {
                            line = line.child(div().flex_none().w(px(44.)));
                        }
                        let target = row()
                            .id(("outline-entry", id))
                            .h(px(HEIGHT))
                            .w_full()
                            .pr_2()
                            .gap_2()
                            .child(label(item.text.clone()).text_color(rgb(if selected {
                                BLUE
                            } else {
                                TEXT
                            })))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED))
                                    .child(tree.index.line(id).to_string()),
                            )
                            .on_click(cx.listener(move |w, event: &gpui::ClickEvent, win, cx| {
                                if w.outline.generation == generation
                                    && w.outline.rows.get(position) == Some(&id)
                                    && let Some(index) = w.outline_target()
                                {
                                    w.go_outline(
                                        index,
                                        id,
                                        !w.wide_layout(win) || event.click_count() > 1,
                                        win,
                                        cx,
                                    );
                                }
                            }));
                        let target = div().flex_1().min_w_0().child(target);
                        Some(line.child(if position == 1 {
                            marked("outline-second", target)
                        } else {
                            target
                        }))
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
