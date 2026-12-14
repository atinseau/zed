use super::*;
use Direction::{Down, Left, Right, Up};
use workspace::{SplitDirection as Direction, SplitMode, pane};

#[derive(Default, PartialEq)]
pub(crate) enum Menu {
    #[default]
    File,
    Git,
    Panes,
    Tabs,
    Predictions,
    Bookmarks,
    Keys,
}

pub(crate) struct Split {
    pub(crate) other: gpui::EntityId,
    pub(crate) mirror: Option<Entity<Editor>>,
    pub(crate) second: bool,
    pub(crate) columns: bool,
    pub(crate) zoom: bool,
    pub(crate) ratio: f32,
    pub(crate) drag: Option<(gpui::Point<gpui::Pixels>, f32)>,
    pub(crate) size: gpui::Size<gpui::Pixels>,
}

fn columns(direction: Direction) -> bool {
    matches!(direction, Left | Right)
}
fn second(direction: Direction) -> bool {
    matches!(direction, Right | Down)
}

// Use the actual space left after the keyboard, rail, panels and status bars.
pub(crate) fn layout(width: f32, height: f32, columns: bool) -> Option<bool> {
    let across = width >= 548. && height >= 150.;
    // In compact portrait, keep a horizontal split on the active page.
    // The user can explicitly request stacked views on a small display.
    let stacked = height >= 396. && width >= if columns { 480. } else { 320. };
    if across && (!stacked || columns && width >= height) {
        Some(true)
    } else if stacked {
        Some(false)
    } else {
        None
    }
}

impl Split {
    pub(crate) fn axis(&self) -> Option<bool> {
        if self.zoom {
            return None;
        }
        // Keep both files visible on a folded portrait screen when the
        // requested columns no longer fit. A second view of one file can hide.
        let width = f32::from(self.size.width);
        let height = f32::from(self.size.height);
        let columns = self.columns && (self.mirror.is_some() || width >= 480.);
        layout(width, height, columns)
    }
    fn towards(&self, d: Direction) -> bool {
        self.axis().unwrap_or(self.columns) == columns(d) && self.second != second(d)
    }
    fn fraction(&self, across: bool) -> f32 {
        let min = if across {
            238. / f32::from(self.size.width)
        } else {
            172. / f32::from(self.size.height)
        };
        let min = min.max(0.25).min(0.5);
        self.ratio.clamp(min, 1. - min)
    }
    pub(crate) fn other_index(&self, w: &Workspace) -> Option<usize> {
        w.tabs
            .iter()
            .position(|tab| tab.editor.entity_id() == self.other)
    }
    #[cfg(target_env = "sim")]
    pub(crate) fn mirror(&self) -> Option<&Entity<Editor>> {
        self.mirror.as_ref()
    }
}

#[derive(Clone, Copy)]
struct Grip;
impl Render for Grip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Workspace {
    // When opening a third document only the focused view is replaced.
    pub(crate) fn select_pane_tab(&mut self, index: usize, window: &mut Window, cx: &mut Cx) {
        let Some(split) = &mut self.split else { return };
        let Some(old) = self.tabs.get(self.active) else {
            self.split = None;
            return;
        };
        if self.tabs[index].editor.entity_id() == split.other {
            split.other = old.editor.entity_id();
            split.second = !split.second;
        } else if let Some(mirror) = split.mirror.take() {
            // Leave the previous file at the position of its remaining view.
            exchange(&old.editor, &mirror, window, cx);
        }
    }

    // A Git checkout or pull may replace editor entities for clean files.
    // Reconnect by path only inside the same project and checkout.
    pub(crate) fn reconnect_panes(
        &mut self,
        active: Option<&str>,
        other: Option<&str>,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        let Some(split) = &mut self.split else { return };
        let Some(tab) = self.tabs.iter().find(|t| Some(t.path.as_str()) == other) else {
            self.split = None;
            return;
        };
        if self.tabs.get(self.active).map(|t| t.path.as_str()) != active {
            self.split = None;
            return;
        }
        if split.other != tab.editor.entity_id() {
            split.other = tab.editor.entity_id();
            if split.mirror.is_some() {
                split.mirror = Some(
                    tab.editor
                        .update(cx, |e, cx| cx.new(|cx| e.clone(window, cx))),
                );
            }
        }
    }

    fn split_view(
        &mut self,
        direction: Direction,
        mode: SplitMode,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let (other, mirror) = match mode {
            SplitMode::ClonePane => {
                let mirror = tab
                    .editor
                    .update(cx, |editor, cx| cx.new(|cx| editor.clone(window, cx)));
                (tab.editor.entity_id(), Some(mirror))
            }
            SplitMode::MovePane => {
                if self.tabs.len() < 2 {
                    self.message(
                        "Ouvrez un deuxième fichier pour déplacer cet onglet",
                        false,
                        cx,
                    );
                    return;
                }
                let index = self.active.checked_sub(1).unwrap_or(1);
                (self.tabs[index].editor.entity_id(), None)
            }
            SplitMode::EmptyPane => {
                self.message("Les volets vides ne sont pas encore disponibles", false, cx);
                return;
            }
        };
        self.install_split(direction, other, mirror, window, cx);
    }

    pub(in crate::ios) fn split_entry(
        &mut self,
        direction: Direction,
        other: gpui::EntityId,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let mirror = (tab.editor.entity_id() == other).then(|| {
            tab.editor.update(cx, |editor, cx| cx.new(|cx| editor.clone(window, cx)))
        });
        self.install_split(direction, other, mirror, window, cx);
    }

    fn install_split(
        &mut self,
        direction: Direction,
        other: gpui::EntityId,
        mirror: Option<Entity<Editor>>,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        self.tree_preview = None;
        self.split = Some(Split {
            other,
            mirror,
            second: second(direction),
            columns: columns(direction),
            zoom: false,
            ratio: 0.5,
            drag: None,
            size: Default::default(),
        });
        self.focus(window, cx);
        self.remember(cx);
        cx.notify();
    }

    pub(super) fn open_peer_here(&mut self, index: usize, window: &mut Window, cx: &mut Cx) {
        let Some(split) = &self.split else { return };
        let second = split.second;
        let editor = self.tabs[index].editor.clone();
        let mirror = editor.update(cx, |editor, cx| cx.new(|cx| editor.clone(window, cx)));
        self.activate(index, window, cx);
        if let Some(split) = &mut self.split {
            split.second = second;
            split.other = editor.entity_id();
            split.mirror = Some(mirror);
            self.remember(cx);
            cx.notify();
        }
    }

    pub(super) fn next_pane(&mut self, window: &mut Window, cx: &mut Cx) {
        let Some(split) = &self.split else { return };
        let Some(index) = split.other_index(self) else {
            self.split = None;
            cx.notify();
            return;
        };
        if let Some(mirror) = split.mirror.clone() {
            self.record_location(cx);
            self.invalidate_language_items();
            exchange(&self.tabs[index].editor, &mirror, window, cx);
            let split = self.split.as_mut().unwrap();
            split.second = !split.second;
        }
        self.activate(index, window, cx);
    }

    pub(super) fn pane_options(&self) -> Vec<(&'static str, &'static str, &'static str)> {
        let mut list = Vec::new();
        if let Some(split) = &self.split {
            list.push((
                "workspace::ActivateNextPane",
                "forward_arrow",
                "Autre volet",
            ));
            list.push((
                "workspace::ToggleZoom",
                "expand_vertical",
                if split.zoom {
                    "Rétablir les volets"
                } else {
                    "Agrandir le volet"
                },
            ));
            list.push(("workspace::SwapPaneAdjacent", "split", "Permuter"));
            list.push((
                "axis",
                "split_alt",
                if split.columns {
                    "Superposer"
                } else {
                    "Côte à côte"
                },
            ));
            list.push(("workspace::ResetPaneSizes", "split", "Équilibrer"));
            list.push(("pane::JoinAll", "close", "Réunir les volets"));
        } else {
            list.push(("pane::SplitRight", "split", "Diviser à droite"));
            list.push(("pane::SplitDown", "split_alt", "Diviser en bas"));
            if self.tabs.len() > 1 {
                list.push(("pane::SplitAndMoveRight", "split", "Déplacer à droite"));
                list.push(("pane::SplitAndMoveDown", "split_alt", "Déplacer en bas"));
            }
        }
        list
    }

    pub(crate) fn pane_command(&mut self, name: &str, window: &mut Window, cx: &mut Cx) {
        match name {
            "pane::SplitRight" => return self.split_view(Right, SplitMode::ClonePane, window, cx),
            "pane::SplitDown" => return self.split_view(Down, SplitMode::ClonePane, window, cx),
            "pane::SplitAndMoveRight" => {
                return self.split_view(Right, SplitMode::MovePane, window, cx);
            }
            "pane::SplitAndMoveDown" => {
                return self.split_view(Down, SplitMode::MovePane, window, cx);
            }
            "workspace::ActivateNextPane" => return self.next_pane(window, cx),
            "pane::JoinAll" => self.split = None,
            _ => {
                if let Some(split) = &mut self.split {
                    match name {
                        "axis" => {
                            split.columns = !split.columns;
                            split.zoom = false;
                        }
                        "workspace::ToggleZoom" => split.zoom = !split.zoom,
                        "workspace::SwapPaneAdjacent" => split.second = !split.second,
                        "workspace::ResetPaneSizes" => split.ratio = 0.5,
                        _ => return,
                    }
                }
            }
        }
        self.focus(window, cx);
        self.remember(cx);
        cx.notify();
    }
}

// Save, navigation, diagnostics, draft and agent requests all reference the
// document editor. Keep that identity stable even when both views show it.
fn exchange(primary: &Entity<Editor>, mirror: &Entity<Editor>, window: &mut Window, cx: &mut Cx) {
    let snapshot = |e: &mut Editor, cx: &mut Context<Editor>| {
        let map = e.display_snapshot(cx);
        (e.selections.all_anchors(&map), e.scroll_position(cx))
    };
    let a = primary.update(cx, snapshot);
    let b = mirror.update(cx, snapshot);
    for (editor, (anchors, scroll)) in [(primary, b), (mirror, a)] {
        editor.update(cx, |e, cx| {
            e.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
                s.select_anchors(anchors.to_vec())
            });
            e.set_scroll_position(scroll, window, cx);
        });
    }
}

pub(super) fn actions(mut root: gpui::Div, cx: &Cx) -> gpui::Div {
    macro_rules! handle {
        ($ty:ty, |$w:ident,$action:ident,$window:ident,$cx:ident| $body:expr) => {
            root = root.capture_action(cx.listener(|$w, $action: &$ty, $window, $cx| {
                if $w.form.is_some() || $w.compact_panel && !$w.wide_layout($window) {
                    $cx.propagate();
                    return;
                }
                $cx.stop_propagation();
                $body
            }));
        };
    }
    handle!(pane::ActivateItem, |w, a, window, cx| w
        .activate(a.0, window, cx));
    handle!(pane::ActivatePreviousItem, |w, a, window, cx| w
        .adjacent_tab(false, a.wrap_around, window, cx));
    handle!(pane::ActivateNextItem, |w, a, window, cx| w.adjacent_tab(
        true,
        a.wrap_around,
        window,
        cx
    ));
    handle!(pane::CloseActiveItem, |w, a, window, cx| {
        if !matches!(a.save_intent, None | Some(workspace::SaveIntent::Close)) {
            w.message("Mode de fermeture non pris en charge", true, cx);
        } else if w
            .current_embedded()
            .is_some_and(|v| v.focus.contains_focused(window, cx))
        {
            w.close_preview(window, cx)
        } else if a.close_pinned {
            w.close(w.active, window, cx)
        } else {
            w.tab_command("pane::CloseActiveItem", window, cx)
        }
    });
    macro_rules! close_group {
        ($name:ident,$intent:ident) => {
            handle!(pane::$name, |w, a, window, cx| {
                if matches!(a.$intent, None | Some(workspace::SaveIntent::Close)) {
                    w.close_group(
                        concat!("pane::", stringify!($name)),
                        a.close_pinned,
                        window,
                        cx,
                    );
                } else {
                    w.message("Mode de fermeture non pris en charge", true, cx);
                }
            });
        };
        ($name:ident) => {
            handle!(pane::$name, |w, a, window, cx| w.close_group(
                concat!("pane::", stringify!($name)),
                a.close_pinned,
                window,
                cx
            ));
        };
    }
    close_group!(CloseAllItems, save_intent);
    close_group!(CloseOtherItems, save_intent);
    close_group!(CloseCleanItems);
    close_group!(CloseItemsToTheLeft);
    close_group!(CloseItemsToTheRight);
    macro_rules! item {
        ($name:ident) => {
            handle!(pane::$name, |w, _a, window, cx| w.tab_command(
                concat!("pane::", stringify!($name)),
                window,
                cx
            ));
        };
    }
    item!(ActivateLastItem);
    item!(AlternateFile);
    item!(RevealInProjectPanel);
    item!(SwapItemLeft);
    item!(SwapItemRight);
    item!(TogglePinTab);
    item!(UnpinAllTabs);
    item!(ReopenClosedItem);
    macro_rules! direction {
        ($split:ty,$mv:ty,$focus:ty,$swap:ty,$dir:expr) => {
            handle!($split, |w, a, window, cx| w
                .split_view($dir, a.mode, window, cx));
            handle!($mv, |w, _a, window, cx| w.split_view(
                $dir,
                SplitMode::MovePane,
                window,
                cx
            ));
            handle!(
                $focus,
                |w, _a, window, cx| if w.split.as_ref().is_some_and(|s| s.towards($dir)) {
                    w.next_pane(window, cx)
                }
            );
            handle!(
                $swap,
                |w, _a, window, cx| if w.split.as_ref().is_some_and(|s| s.towards($dir)) {
                    w.pane_command("workspace::SwapPaneAdjacent", window, cx)
                }
            );
        };
    }
    direction!(
        pane::SplitRight,
        pane::SplitAndMoveRight,
        workspace::ActivatePaneRight,
        workspace::SwapPaneRight,
        Right
    );
    direction!(
        pane::SplitLeft,
        pane::SplitAndMoveLeft,
        workspace::ActivatePaneLeft,
        workspace::SwapPaneLeft,
        Left
    );
    direction!(
        pane::SplitUp,
        pane::SplitAndMoveUp,
        workspace::ActivatePaneUp,
        workspace::SwapPaneUp,
        Up
    );
    direction!(
        pane::SplitDown,
        pane::SplitAndMoveDown,
        workspace::ActivatePaneDown,
        workspace::SwapPaneDown,
        Down
    );
    handle!(pane::SplitHorizontal, |w, a, window, cx| w.split_view(
        Direction::horizontal(cx),
        a.mode,
        window,
        cx
    ));
    handle!(pane::SplitVertical, |w, a, window, cx| w.split_view(
        Direction::vertical(cx),
        a.mode,
        window,
        cx
    ));
    handle!(workspace::ActivatePane, |w, a, window, cx| if a.0 <= 1
        && w.split.as_ref().is_some_and(|s| s.second != (a.0 == 1))
    {
        w.next_pane(window, cx)
    });
    handle!(workspace::ActivatePreviousPane, |w, _a, window, cx| w
        .next_pane(window, cx));
    handle!(workspace::ActivateNextPane, |w, _a, window, cx| w
        .next_pane(window, cx));
    handle!(workspace::ActivateLastPane, |w, _a, window, cx| w
        .next_pane(window, cx));
    handle!(workspace::SwapPaneAdjacent, |w, _a, window, cx| w
        .pane_command("workspace::SwapPaneAdjacent", window, cx));
    handle!(workspace::ResetPaneSizes, |w, _a, window, cx| w
        .pane_command("workspace::ResetPaneSizes", window, cx));
    handle!(workspace::ToggleZoom, |w, _a, window, cx| w.pane_command(
        "workspace::ToggleZoom",
        window,
        cx
    ));
    handle!(pane::JoinAll, |w, _a, window, cx| w.pane_command(
        "pane::JoinAll",
        window,
        cx
    ));
    handle!(pane::JoinIntoNext, |w, _a, window, cx| w.pane_command(
        "pane::JoinAll",
        window,
        cx
    ));
    root
}

impl Workspace {
    pub(super) fn pane_field(&self, field: gpui::Div, cx: &Cx) -> gpui::Div {
        let Some(split) = &self.split else {
            #[cfg(target_env = "sim")]
            let field = workspace_smoke::pane_viewport(field);
            return field;
        };
        let Some(index) = split.other_index(self) else {
            return field;
        };
        let weak = cx.weak_entity();
        let wrapper = div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .on_children_prepainted(move |bounds, window, cx| {
                if let Some(b) = bounds.first() {
                    let _ = weak.update(cx, |w, cx| {
                        if let Some(split) = &mut w.split
                            && split.size != b.size
                        {
                            split.size = b.size;
                            split.drag = None;
                            // Rebuild the pair after prepaint, even if the keyboard
                            // animation has already delivered its final frame.
                            window.on_next_frame(|window, _| window.refresh());
                            cx.notify();
                        }
                    });
                }
            });
        #[cfg(target_env = "sim")]
        let wrapper = workspace_smoke::pane_viewport(wrapper);
        let Some(across) = split.axis() else {
            return wrapper.child(div().flex().size_full().child(field));
        };
        let other = &self.tabs[index];
        let peer = split.mirror.as_ref().unwrap_or(&other.editor);
        let passive = div()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(peer.clone())
            .child(
                div()
                    .id("focus-peer")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_click(cx.listener(|w, _, window, cx| {
                        if w.form.is_none() {
                            w.next_pane(window, cx)
                        }
                    })),
            );
        #[cfg(target_env = "sim")]
        let passive = workspace_smoke::locate_peer(passive);
        let ratio = split.fraction(across);
        let cell = |content: gpui::Div, tab: &Document, first: bool| {
            let current = first != split.second;
            let tint = if current { BLUE } else { MUTED };
            div()
                .flex()
                .flex_col()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .when(first, |d| {
                    if across {
                        d.w(gpui::relative(ratio))
                    } else {
                        d.h(gpui::relative(ratio))
                    }
                })
                .when(!first, |d| d.flex_1())
                .child(
                    row()
                        .id(("pane-heading", first as usize))
                        .h(px(42.))
                        .flex_none()
                        .gap_2()
                        .px_3()
                        .text_size(px(13.))
                        .text_color(rgb(tint))
                        .bg(rgb(if current { SELECT } else { TITLE }))
                        .child(if first { "1" } else { "2" })
                        .child(file_icon(&tab.path))
                        .child(label(tab.tab_title().to_owned()))
                        .when(tab.dirty, |d| d.child("●"))
                        .when(current, |d| {
                            d.child(button(
                                cx,
                                "join-panes",
                                "close",
                                "",
                                MUTED,
                                |w, window, cx| {
                                    w.pane_command("pane::JoinAll", window, cx);
                                },
                            ))
                        })
                        .on_click(cx.listener(move |w, _, window, cx| {
                            if !current && w.form.is_none() {
                                w.next_pane(window, cx)
                            }
                        })),
                )
                .child(content)
        };
        let active = cell(field, &self.tabs[self.active], !split.second);
        let inactive = cell(passive, other, split.second);
        let (first, last) = if split.second {
            (inactive, active)
        } else {
            (active, inactive)
        };
        let owner = cx.weak_entity();
        let touch = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                #[cfg(target_env = "sim")]
                workspace_smoke::locate_grip(bounds.center());
                window.on_mouse_event(move |event: &gpui::TouchDragEvent, phase, window, cx| {
                    use gpui::TouchPhase::*;
                    if phase != gpui::DispatchPhase::Capture {
                        return;
                    }
                    let _ = owner.update(cx, |w, cx| {
                        if w.form.is_some() || w.file_menu_open || w.menu_open {
                            return;
                        }
                        let Some(split) = &mut w.split else { return };
                        if split.axis() != Some(across) {
                            return;
                        }
                        if event.phase == Started {
                            split.drag = None;
                            // Extend only the central handle to a 44pt touch target.
                            let distance = event.start_position - bounds.center();
                            let near = if across {
                                distance.y.abs()
                            } else {
                                distance.x.abs()
                            };
                            let slop = if near <= px(32.) { px(14.) } else { px(0.) };
                            if !bounds.dilate(slop).contains(&event.start_position) {
                                return;
                            }
                            split.drag = Some((event.start_position, split.fraction(across)));
                            window.prevent_default();
                        }
                        if let Some((origin, ratio)) = split.drag
                            && origin == event.start_position
                        {
                            let delta = event.position - origin;
                            split.ratio = ratio
                                + if across {
                                    delta.x / split.size.width
                                } else {
                                    delta.y / split.size.height
                                };
                            split.ratio = split.fraction(across);
                            if event.phase == Cancelled {
                                split.ratio = ratio;
                            }
                            if matches!(event.phase, Cancelled | Ended) {
                                split.drag = None;
                                w.queue_positions(cx);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .inset_0();
        let grip = div()
            .relative()
            .child(touch)
            .id("pane-grip")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .bg(rgb(LINE))
            .when(across, |d| d.w(px(16.)).h_full().cursor_col_resize())
            .when(!across, |d| d.h(px(16.)).w_full().cursor_row_resize())
            .child(
                div()
                    .rounded_full()
                    .bg(rgb(MUTED))
                    .w(px(if across { 3. } else { 36. }))
                    .h(px(if across { 36. } else { 3. })),
            )
            .on_drag(Grip, |_, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| Grip)
            });
        let pair = div();
        #[cfg(target_env = "sim")]
        let pair = workspace_smoke::measure_pair(pair);
        wrapper.child(
            pair.flex()
                .size_full()
                .when(!across, |d| d.flex_col())
                .on_drag_move(
                    cx.listener(move |w, event: &gpui::DragMoveEvent<Grip>, _, cx| {
                        if let Some(split) = &mut w.split
                            && split.axis() == Some(across)
                        {
                            let p = event.event.position - event.bounds.origin;
                            split.ratio = if across {
                                p.x / event.bounds.size.width
                            } else {
                                p.y / event.bounds.size.height
                            };
                            split.ratio = split.fraction(across);
                            w.queue_positions(cx);
                            cx.notify();
                        }
                    }),
                )
                .child(first)
                .child(grip)
                .child(last),
        )
    }
}
