use super::*;
use editor::{Bias, SelectionEffects, ToOffset, scroll::ScrollAnchor};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(super) enum LoadedTab {
    Existing,
    New(PreparedText),
    Skipped,
}

pub(super) fn read_batch(
    project: &Project,
    pin: Option<String>,
    paths: Vec<String>,
    open: std::collections::HashSet<String>,
) -> Result<Vec<(String, LoadedTab)>> {
    let readable = |path: &str| !path.is_empty() && storage::validate(path).is_ok();
    let pending = paths
        .iter()
        .filter(|p| !open.contains(*p) && readable(p))
        .cloned()
        .collect::<Vec<_>>();
    let mut docs = match project {
        Project::Server(server) if !pending.is_empty() => {
            let count = pending.len();
            let operation = Operation::ReadTabs {
                root: server.root_id().context("Dossier SSH non vérifié")?,
                paths: pending,
            };
            let Reply::Tabs(docs) = storage::perform(project, "", &operation, pin)? else {
                anyhow::bail!("Connexion SSH non vérifiée")
            };
            ensure!(docs.len() == count, "Lecture SSH incomplète");
            docs.into_iter()
        }
        _ => Vec::new().into_iter(),
    };
    Ok(paths
        .into_iter()
        .map(|path| {
            if open.contains(&path) {
                return (path, LoadedTab::Existing);
            }
            if !readable(&path) {
                return (path, LoadedTab::Skipped);
            }
            let doc = match project {
                Project::Local(_) => match storage::perform(project, &path, &Operation::Read, None)
                {
                    Ok(Reply::Document(text, parent, read_only)) => Some(storage::RemoteDocument {
                        text,
                        parent,
                        read_only,
                    }),
                    _ => None,
                },
                Project::Server(_) => docs.next().flatten(),
            };
            let tab = if let Some(doc) = doc {
                prepare_document(&path, &Operation::Read);
                LoadedTab::New(PreparedText::from_file(doc.text, doc.parent, doc.read_only))
            } else {
                LoadedTab::Skipped
            };
            (path, tab)
        })
        .collect())
}

const MAX_SELECTIONS: usize = 64;
type Point = (u32, u32);

#[derive(Clone, Serialize, Deserialize)]
struct Position {
    ranges: Vec<(Point, Point)>,
    top: Point,
    offset: (f64, f64),
}

impl Position {
    fn capture(tab: &Document, editor: &Entity<Editor>, cx: &App) -> Self {
        let e = editor.read(cx);
        let multi = e.buffer().read(cx).read(cx);
        let text = tab.buffer.read(cx).text_snapshot();
        let point = |anchor: &editor::Anchor| {
            let p = text.offset_to_point(anchor.to_offset(&multi).0);
            (p.row, p.column)
        };
        let newest = e.selections.newest_anchor();
        let mut selections = e
            .selections
            .disjoint_anchors()
            .iter()
            .filter(|s| s.id != newest.id)
            .take(MAX_SELECTIONS - 1)
            .collect::<Vec<_>>();
        selections.sort_unstable_by_key(|s| s.id);
        selections.push(newest);
        let ranges = selections
            .into_iter()
            .map(|s| {
                let (start, end) = (point(&s.start), point(&s.end));
                if s.reversed {
                    (end, start)
                } else {
                    (start, end)
                }
            })
            .collect();
        let scroll = e.scroll_manager.shared_scroll_anchor(cx).scroll_anchor;
        Self {
            ranges,
            top: point(&scroll.anchor),
            offset: (scroll.offset.x, scroll.offset.y),
        }
    }

    fn apply(&self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Workspace>) {
        editor.update(cx, |e, cx| {
            let snapshot = e.buffer().read(cx).snapshot(cx);
            let clip =
                |(row, column)| snapshot.clip_point(language::Point::new(row, column), Bias::Left);
            // Recreate anchors against the newly read text, even if another
            // application truncated or rewrote the file while Zed was closed.
            if !self.ranges.is_empty() && self.ranges.len() <= MAX_SELECTIONS {
                e.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
                    s.select_ranges(self.ranges.iter().map(|&(a, b)| clip(a)..clip(b)))
                });
            }
            let (x, y) = self.offset;
            if x.is_finite() && y.is_finite() {
                e.set_scroll_anchor(
                    ScrollAnchor {
                        anchor: snapshot.anchor_before(clip(self.top)),
                        offset: gpui::point(x.clamp(0., 1_000_000.), y.clamp(-1000., 1000.)),
                    },
                    window,
                    cx,
                );
            }
        });
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Tab {
    pinned: bool,
    position: Position,
}

#[derive(Clone, Serialize, Deserialize)]
struct Pair {
    other: String,
    second: bool,
    columns: bool,
    ratio: f32,
    zoom: bool,
    mirror: Option<Position>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Layout {
    pub(super) project: String,
    pub(super) active: String,
    tabs: BTreeMap<String, Tab>,
    pair: Option<Pair>,
}

// An unreadable optional layout must not disable profile and trust settings.
pub(crate) fn read_layout<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Layout>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).ok())
}

impl Workspace {
    pub(super) fn layout_snapshot(
        &self,
        project: &str,
        paths: &[String],
        cx: &App,
    ) -> Option<Layout> {
        let active = self
            .tabs
            .get(self.active)
            .map(|t| &t.path)
            .filter(|path| paths.contains(path))
            .or_else(|| paths.first())?;
        let tabs = self
            .tabs
            .iter()
            .filter(|t| paths.contains(&t.path))
            .map(|t| {
                (
                    t.path.clone(),
                    Tab {
                        pinned: t.pinned,
                        position: Position::capture(t, &t.editor, cx),
                    },
                )
            })
            .collect();
        let pair = self.split.as_ref().and_then(|s| {
            let peer = self.tabs.get(s.other_index(self)?)?;
            if !paths.contains(&peer.path) || *active != self.tabs[self.active].path {
                return None;
            }
            Some(Pair {
                other: peer.path.clone(),
                columns: s.columns,
                second: s.second,
                ratio: s.ratio,
                zoom: s.zoom,
                mirror: s.mirror.as_ref().map(|e| Position::capture(peer, e, cx)),
            })
        });
        Some(Layout {
            project: project.into(),
            active: active.clone(),
            tabs,
            pair,
        })
    }

    pub(super) fn restore_layout(
        &mut self,
        active: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let layout = match &self.project {
            Some(Project::Local(project)) => self.settings.local_layout(&project.name),
            Some(Project::Server(remote)) => self
                .settings
                .remote_session(remote)
                .filter(|s| remote.root_id().as_ref() == Some(&s.root))
                .map(|s| &s.layout),
            None => None,
        };
        let Some(layout) = layout.filter(|l| l.active == active) else {
            return;
        };
        for tab in &mut self.tabs {
            if let Some(saved) = layout.tabs.get(&tab.path) {
                tab.pinned = saved.pinned;
                saved.position.apply(&tab.editor, window, cx);
            }
        }
        let current = self.tabs.get(self.active).map(|t| t.editor.entity_id());
        self.tabs.sort_by_key(|t| !t.pinned);
        self.active = self
            .tabs
            .iter()
            .position(|t| Some(t.editor.entity_id()) == current)
            .unwrap_or_default();
        let Some(pair) = &layout.pair else { return };
        if !self.tabs.get(self.active).is_some_and(|t| t.path == active) {
            return;
        }
        let Some(peer) = self.tabs.iter().find(|t| t.path == pair.other) else {
            return;
        };
        if pair.mirror.is_some() != (pair.other == active) || !pair.ratio.is_finite() {
            return;
        }
        let mirror = pair.mirror.as_ref().map(|position| {
            let editor = peer
                .editor
                .update(cx, |e, cx| cx.new(|cx| e.clone(window, cx)));
            position.apply(&editor, window, cx);
            editor
        });
        self.split = Some(view::panes::Split {
            other: peer.editor.entity_id(),
            mirror,
            columns: pair.columns,
            second: pair.second,
            ratio: pair.ratio.clamp(0.25, 0.75),
            zoom: pair.zoom,
            size: Default::default(),
            drag: None,
        });
    }

    pub(super) fn queue_positions(&mut self, cx: &mut Context<Self>) {
        let saved = match &self.project {
            Some(Project::Local(local)) => self
                .settings
                .recent
                .as_ref()
                .filter(|(p, _)| *p == local.name)
                .map(|(_, active)| active),
            Some(Project::Server(remote)) => self
                .settings
                .remote_session(remote)
                .map(|s| &s.layout.active),
            None => None,
        };
        if !self.settings.readable
            || !self
                .tabs
                .get(self.active)
                .is_some_and(|t| Some(&t.path) == saved)
        {
            return;
        }
        self.position_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            let _ = view.update(cx, |w, cx| w.remember(cx));
        }));
    }
}

pub(super) struct Closed {
    index: usize,
    path: String,
    position: Position,
}

impl Workspace {
    pub(super) fn rename_closed(&mut self, change: &entry_rename::Change<'_>) {
        self.closed.retain(|p| !change.occupied(&p.path));
        for p in &mut self.closed {
            change.rebase(&mut p.path);
        }
    }
    pub(super) fn forget_closed(&mut self, path: &str) {
        self.closed.retain(|e| e.path != path);
    }
    pub(super) fn note_closed(&mut self, index: usize, cx: &App) {
        let tab = &self.tabs[index];
        if tab.draft_title.is_some() {
            return;
        }
        self.closed.retain(|entry| entry.path != tab.path);
        self.closed.push_front(Closed {
            index,
            path: tab.path.clone(),
            position: Position::capture(tab, &tab.editor, cx),
        });
        self.closed.truncate(100);
    }

    pub(super) fn reopen_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.form.is_some() {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        if let Some(item) = self.closed.pop_front() {
            self.start(
                project,
                item.path.clone(),
                Operation::Read,
                Some(Completion::Reopen(Box::new(item))),
                window,
                cx,
            );
        }
    }

    pub(super) fn reopened(&mut self, closed: Closed, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).filter(|t| t.path == closed.path) else {
            return;
        };
        closed.position.apply(&tab.editor, window, cx);
        let boundary = self.tabs.partition_point(|t| t.pinned);
        let index = closed.index.max(boundary).min(self.tabs.len() - 1);
        let tab = self.tabs.remove(self.active);
        self.tabs.insert(index, tab);
        self.active = index;
        self.tab_scroll.scroll_to_item(index);
        self.remember(cx);
        cx.notify();
    }

    pub(super) fn toggle_pin(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy || index >= self.tabs.len() {
            return;
        }
        let focus = self.tabs[self.active].editor.entity_id();
        let mut tab = self.tabs.remove(index);
        tab.pinned = !tab.pinned;
        if self.tree_preview == Some(tab.editor.entity_id()) {
            self.tree_preview = None;
        }
        let destination = self.tabs.partition_point(|t| t.pinned);
        self.tabs.insert(destination, tab);
        self.active = self
            .tabs
            .iter()
            .position(|t| t.editor.entity_id() == focus)
            .unwrap_or_default();
        self.tab_scroll.scroll_to_item(self.active);
        self.remember(cx);
        cx.notify();
    }

    pub(super) fn tab_options(&self) -> Vec<(&'static str, &'static str, &'static str)> {
        let mut items = Vec::new();
        let Some(tab) = self.tabs.get(self.active) else {
            return items;
        };
        items.push(("tab_switcher::Toggle", "search", "Rechercher un onglet"));
        if self.split.is_some() {
            items.push(("tab_switcher::ToggleAll", "search", "Tous les onglets"));
            items.push((
                "tab_switcher::OpenInActivePane",
                "arrow_right_left",
                "Ouvrir dans ce volet",
            ));
        }
        if self.project.is_some() && tab.draft_title.is_none() {
            items.push(("pane::RevealInProjectPanel", "folder", "Voir dans Fichiers"));
        }
        if self.alternate_index().is_some() {
            items.push((
                "pane::AlternateFile",
                "arrow_right_left",
                "Dernier fichier actif",
            ));
        }
        if tab.pinned {
            items.push(("pane::TogglePinTab", "unpin", "Désépingler"));
        } else {
            items.push(("pane::TogglePinTab", "pin", "Épingler"));
        }
        if self.tabs.len() > 1 {
            items.push((
                "pane::ActivatePreviousItem",
                "arrow_left",
                "Onglet précédent",
            ));
            items.push(("pane::ActivateNextItem", "arrow_right", "Onglet suivant"));
            items.push(("pane::ActivateLastItem", "forward_arrow", "Dernier onglet"));
            if self.can_swap(-1) {
                items.push(("pane::SwapItemLeft", "arrow_left", "Décaler à gauche"))
            }
            if self.can_swap(1) {
                items.push(("pane::SwapItemRight", "arrow_right", "Décaler à droite"))
            }
        }
        if self.tabs.iter().any(|t| t.pinned) {
            items.push(("pane::UnpinAllTabs", "unpin", "Tout désépingler"))
        }
        if !self.closed.is_empty() {
            items.push(("pane::ReopenClosedItem", "clock", "Rouvrir le dernier"))
        }
        if !tab.pinned {
            items.push(("pane::CloseActiveItem", "close", "Fermer l’onglet"))
        }
        if self.tabs.len() > 1 && self.tabs.iter().any(|t| !t.pinned) {
            if self.tabs[..self.active].iter().any(|t| !t.pinned) {
                items.push(("pane::CloseItemsToTheLeft", "arrow_left", "Fermer à gauche"))
            }
            if self.tabs[self.active + 1..].iter().any(|t| !t.pinned) {
                items.push((
                    "pane::CloseItemsToTheRight",
                    "arrow_right",
                    "Fermer à droite",
                ))
            }
            if self
                .tabs
                .iter()
                .enumerate()
                .any(|(i, t)| i != self.active && !t.pinned)
            {
                items.push(("pane::CloseOtherItems", "close", "Fermer les autres"));
            }
            if self.tabs.iter().any(|t| !t.pinned && !t.dirty) {
                items.push(("pane::CloseCleanItems", "check", "Fermer les non modifiés"));
            }
            items.push(("pane::CloseAllItems", "close", "Tout fermer"));
        }
        items
    }

    fn alternate_index(&self) -> Option<usize> {
        let id = self.alternate?;
        self.tabs
            .iter()
            .position(|t| t.editor.entity_id() == id)
            .filter(|i| *i != self.active)
    }
    fn can_swap(&self, delta: isize) -> bool {
        self.active
            .checked_add_signed(delta)
            .and_then(|i| self.tabs.get(i))
            .is_some_and(|t| t.pinned == self.tabs[self.active].pinned)
    }

    pub(super) fn adjacent_tab(
        &mut self,
        next: bool,
        wrap: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.is_empty() {
            return;
        }
        let last = self.tabs.len() - 1;
        let i = match (next, self.active) {
            (true, i) if i < last => i + 1,
            (false, i) if i > 0 => i - 1,
            _ if !wrap => return,
            (true, _) => 0,
            _ => last,
        };
        self.activate(i, window, cx);
    }

    pub(super) fn tab_command(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        match name {
            "tab_switcher::Toggle"
            | "tab_switcher::ToggleAll"
            | "tab_switcher::OpenInActivePane" => {
                use view::tab_switcher::Mode;
                let mode = match name {
                    "tab_switcher::ToggleAll" => Mode::All,
                    "tab_switcher::OpenInActivePane" => Mode::Here,
                    _ => Mode::Current,
                };
                self.switch_tabs(mode, false, window, cx);
                if self.tab_picker.is_some() {
                    window.focus(&self.tabs_focus, cx);
                    window.dismiss_virtual_keyboard();
                }
            }
            "pane::AlternateFile" => {
                if let Some(i) = self.alternate_index() {
                    self.activate(i, window, cx)
                }
            }
            "pane::RevealInProjectPanel" => {
                if let (Some(project), Some(t)) = (
                    self.project.clone(),
                    self.tabs
                        .get(self.active)
                        .filter(|tab| tab.draft_title.is_none()),
                ) {
                    self.start(
                        project,
                        parent(&t.path).to_owned(),
                        Operation::List,
                        Some(Completion::RevealTab(t.editor.entity_id())),
                        window,
                        cx,
                    );
                }
            }
            "pane::CloseItemsToTheLeft"
            | "pane::CloseItemsToTheRight"
            | "pane::CloseOtherItems"
            | "pane::CloseCleanItems"
            | "pane::CloseAllItems" => self.close_group(name, false, window, cx),
            "pane::ActivatePreviousItem" => self.adjacent_tab(false, true, window, cx),
            "pane::ActivateNextItem" => self.adjacent_tab(true, true, window, cx),
            "pane::ActivateLastItem" => {
                self.activate(self.tabs.len().saturating_sub(1), window, cx)
            }
            "pane::ReopenClosedItem" => self.reopen_tab(window, cx),
            "pane::TogglePinTab" => self.toggle_pin(self.active, cx),
            "pane::UnpinAllTabs" if !self.busy => {
                for t in &mut self.tabs {
                    t.pinned = false
                }
                self.remember(cx);
                cx.notify();
            }
            "pane::CloseActiveItem" => {
                if self.tabs.get(self.active).is_some_and(|t| t.pinned) {
                    if let Some(i) = self.tabs.iter().position(|t| !t.pinned) {
                        self.activate(i, window, cx)
                    }
                } else {
                    self.close(self.active, window, cx)
                }
            }
            "pane::SwapItemLeft" | "pane::SwapItemRight" if !self.busy => {
                let delta = if name == "pane::SwapItemLeft" { -1 } else { 1 };
                if self.can_swap(delta) {
                    let i = self.active.saturating_add_signed(delta);
                    self.tabs.swap(i, self.active);
                    self.active = i;
                    self.tab_scroll.scroll_to_item(i);
                    self.remember(cx);
                    cx.notify();
                }
            }
            _ => {}
        }
    }
}

#[cfg(target_env = "sim")]
pub(super) fn restart(
    stage: String,
    id: uuid::Uuid,
    w: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    ensure!(
        w.settings.readable
            && w.settings
                .recent
                .as_ref()
                .is_some_and(|(project, _)| *project == format!("QA-{id}"))
    );
    w.restore(window, cx);
    cx.spawn_in(window, async move |view, cx| {
        for _ in 0..250 {
            if view.read_with(cx, |w, _| !w.busy).unwrap_or(false) {
                break;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(20))
                .await;
        }
        let result = view
            .update_in(cx, |w, window, cx| -> Result<()> {
                ensure!(!w.busy && !w.tabs.is_empty() && w.tabs.iter().all(|t| !t.dirty));
                let active = &w.tabs[w.active];
                match stage.as_str() {
                    "layout-seed" => {
                        ensure!(
                            w.tabs.len() == 3 && active.path == "focus.txt" && w.split.is_none()
                        );
                        w.toggle_pin(2, cx);
                        w.pane_command("pane::SplitDown", window, cx);
                        let split = w.split.as_mut().context("Missing split")?;
                        split.ratio = 0.62;
                        let mirror = split.mirror.as_ref().context("Missing clone")?;
                        mirror.update(cx, |e, cx| e.set_selected_text_range(0..2, window, cx));
                        let tab = &w.tabs[w.active];
                        tab.editor.update(cx, |e, cx| {
                            e.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
                                s.select_ranges([
                                    language::Point::new(0, 5)..language::Point::new(0, 9),
                                    language::Point::new(22, 4)..language::Point::new(22, 1),
                                ])
                            });
                            e.set_scroll_position(gpui::point(0., 18.), window, cx);
                        });
                        w.pane_command("workspace::ToggleZoom", window, cx);
                    }
                    "layout-mirror" => {
                        let s = w.split.as_ref().context("Missing saved split")?;
                        ensure!(
                            w.tabs[0].pinned
                                && w.tabs[0].path == "pin.txt"
                                && active.path == "focus.txt"
                        );
                        ensure!(s.zoom && s.second && !s.columns && (s.ratio - 0.62).abs() < 0.001);
                        let a = Position::capture(active, &active.editor, cx);
                        let b = Position::capture(
                            active,
                            s.mirror.as_ref().context("Missing mirror")?,
                            cx,
                        );
                        ensure!(
                            a.ranges == [((0, 5), (0, 9)), ((22, 4), (22, 1))] && a.top.0 == 18,
                            "Cursor or scroll {:?} {:?}",
                            a.ranges,
                            a.top
                        );
                        ensure!(b.ranges == [((0, 0), (0, 4))], "Mirror {:?}", b.ranges);
                        w.pane_command("workspace::ToggleZoom", window, cx);
                        w.activate(1, window, cx);
                        w.pane_command("workspace::SwapPaneAdjacent", window, cx);
                        w.tabs[1]
                            .editor
                            .update(cx, |e, cx| e.set_selected_text_range(1..5, window, cx));
                    }
                    "layout-pair" => {
                        let s = w.split.as_ref().context("Missing pair")?;
                        ensure!(w.active == 1 && active.path == "duo.txt" && w.tabs[0].pinned);
                        ensure!(
                            s.mirror.is_none()
                                && !s.zoom
                                && !s.second
                                && !s.columns
                                && s.other_index(w) == Some(2)
                        );
                        ensure!(
                            Position::capture(active, &active.editor, cx).ranges
                                == [((0, 1), (0, 5))]
                        );
                        let peer = &w.tabs[2];
                        ensure!(
                            Position::capture(peer, &peer.editor, cx).ranges == [((0, 0), (0, 4))]
                        );
                    }
                    "layout-shrunk" => {
                        ensure!(
                            w.tabs.len() == 2
                                && active.path == "duo.txt"
                                && w.skipped == ["focus.txt"]
                                && w.split.is_none()
                        );
                        ensure!(
                            Position::capture(active, &active.editor, cx).ranges
                                == [((0, 0), (0, 4))]
                        );
                    }
                    "layout-invalid" => {
                        ensure!(
                            w.settings.layout.is_none()
                                && w.split.is_none()
                                && w.tabs.iter().all(|t| !t.pinned)
                        );
                    }
                    _ => anyhow::bail!("Unknown layout stage"),
                }
                Ok(())
            })
            .and_then(|r| r);
        let marker = match result {
            Ok(()) => "ok".to_owned(),
            Err(e) => format!("{e:#}"),
        };
        let _ = storage::atomic(
            &storage::data().join(format!("qa-{stage}-{id}.ok")),
            marker.as_bytes(),
        );
    })
    .detach();
    Ok(())
}

// Keep the continuation on the confirmation and its in-flight save. Cancelling
// the prompt or failing a save drops the rest, including after a conflict.
#[derive(Clone, Default)]
pub(super) struct Batch {
    pending: VecDeque<gpui::EntityId>,
    keep: Option<gpui::EntityId>,
    include_pinned: bool,
    clean_only: bool,
}

impl Workspace {
    pub(super) fn close_group(
        &mut self,
        action: &str,
        include_pinned: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        let mut batch = Batch {
            include_pinned,
            clean_only: action == "pane::CloseCleanItems",
            ..Default::default()
        };
        let mut clean = Vec::new();
        for (i, t) in self.tabs.iter().enumerate() {
            let targeted = (include_pinned || !t.pinned)
                && match action {
                    "pane::CloseOtherItems" => i != self.active,
                    "pane::CloseItemsToTheLeft" => i < self.active,
                    "pane::CloseItemsToTheRight" => i > self.active,
                    "pane::CloseCleanItems" => !t.dirty,
                    "pane::CloseAllItems" => true,
                    _ => false,
                };
            if targeted {
                if t.dirty {
                    batch.pending.push_back(t.editor.entity_id())
                } else {
                    clean.push(t.editor.entity_id())
                }
            } else if i == self.active {
                batch.keep = Some(t.editor.entity_id())
            }
        }
        // Ask about modified files before removing any clean tabs.
        batch.pending.extend(clean);
        self.continue_close(batch, window, cx);
    }

    pub(super) fn continue_close(
        &mut self,
        mut batch: Batch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        while let Some(id) = batch.pending.pop_front() {
            let Some(i) = self.tabs.iter().position(|t| t.editor.entity_id() == id) else {
                continue;
            };
            let t = &self.tabs[i];
            if t.pinned && !batch.include_pinned || t.dirty && batch.clean_only {
                continue;
            }
            self.close(i, window, cx);
            if let Some(Form::Close(_, _, remaining)) = &mut self.form {
                *remaining = batch;
                return;
            }
        }
        if let Some(id) = batch.keep
            && let Some(i) = self.tabs.iter().position(|t| t.editor.entity_id() == id)
            && i != self.active
        {
            self.activate(i, window, cx)
        }
    }
}
