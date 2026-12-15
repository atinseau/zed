use std::{cell::RefCell, rc::Rc};

use gpui::{
    Anchor, AnyElement, App, Bounds, DismissEvent, DispatchPhase, Element, ElementId, Entity,
    Focusable as _, GlobalElementId, Hitbox, HitboxBehavior, InteractiveElement, IntoElement,
    LayoutId, LongPressEvent, ManagedView, MouseButton, MouseDownEvent, ParentElement, Pixels,
    Point, TouchPhase, Window, anchored, deferred, div, px,
};

pub struct RightClickMenu<M: ManagedView> {
    id: ElementId,
    child_builder: Option<Box<dyn FnOnce(bool, &mut Window, &mut App) -> AnyElement + 'static>>,
    menu_builder: Option<Rc<dyn Fn(&mut Window, &mut App) -> Option<Entity<M>> + 'static>>,
    anchor: Option<Anchor>,
    attach: Option<Anchor>,
}

impl<M: ManagedView> RightClickMenu<M> {
    pub fn menu(mut self, f: impl Fn(&mut Window, &mut App) -> Entity<M> + 'static) -> Self {
        self.menu_builder = Some(Rc::new(move |window, cx| Some(f(window, cx))));
        self
    }

    pub fn maybe_menu(
        mut self,
        f: impl Fn(&mut Window, &mut App) -> Option<Entity<M>> + 'static,
    ) -> Self {
        self.menu_builder = Some(Rc::new(f));
        self
    }

    pub fn trigger<F, E>(mut self, e: F) -> Self
    where
        F: FnOnce(bool, &mut Window, &mut App) -> E + 'static,
        E: IntoElement + 'static,
    {
        self.child_builder = Some(Box::new(move |is_menu_active, window, cx| {
            e(is_menu_active, window, cx).into_any_element()
        }));
        self
    }

    /// anchor defines which corner of the menu to anchor to the attachment point
    /// (by default the cursor position, but see attach)
    pub fn anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = Some(anchor);
        self
    }

    /// attach defines which corner of the handle to attach the menu's anchor to
    pub fn attach(mut self, attach: Anchor) -> Self {
        self.attach = Some(attach);
        self
    }

    fn with_element_state<R>(
        &mut self,
        global_id: &GlobalElementId,
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(&mut Self, &mut MenuHandleElementState<M>, &mut Window, &mut App) -> R,
    ) -> R {
        window.with_optional_element_state::<MenuHandleElementState<M>, _>(
            Some(global_id),
            |element_state, window| {
                let mut element_state = element_state.unwrap().unwrap_or_default();
                let result = f(self, &mut element_state, window, cx);
                (result, Some(element_state))
            },
        )
    }
}

/// Creates a [`RightClickMenu`]
pub fn right_click_menu<M: ManagedView>(id: impl Into<ElementId>) -> RightClickMenu<M> {
    RightClickMenu {
        id: id.into(),
        child_builder: None,
        menu_builder: None,
        anchor: None,
        attach: None,
    }
}

pub struct MenuHandleElementState<M> {
    menu: Rc<RefCell<Option<Entity<M>>>>,
    position: Rc<RefCell<Point<Pixels>>>,
}

impl<M> Clone for MenuHandleElementState<M> {
    fn clone(&self) -> Self {
        Self {
            menu: Rc::clone(&self.menu),
            position: Rc::clone(&self.position),
        }
    }
}

impl<M> Default for MenuHandleElementState<M> {
    fn default() -> Self {
        Self {
            menu: Rc::default(),
            position: Rc::default(),
        }
    }
}

pub struct RequestLayoutState {
    child_layout_id: Option<LayoutId>,
    child_element: Option<AnyElement>,
    menu_element: Option<AnyElement>,
}

pub struct PrepaintState {
    hitbox: Hitbox,
    child_bounds: Option<Bounds<Pixels>>,
}

impl<M: ManagedView> Element for RightClickMenu<M> {
    type RequestLayoutState = RequestLayoutState;
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        self.with_element_state(
            id.unwrap(),
            window,
            cx,
            |this, element_state, window, cx| {
                let mut menu_layout_id = None;

                let menu_element = element_state.menu.borrow_mut().as_mut().map(|menu| {
                    let mut anchored = anchored().snap_to_window_with_margin(px(8.));
                    if let Some(anchor) = this.anchor {
                        anchored = anchored.anchor(anchor);
                    }
                    anchored = anchored.position(*element_state.position.borrow());

                    let mut element = deferred(anchored.child(div().occlude().child(menu.clone())))
                        .with_priority(1)
                        .into_any();

                    menu_layout_id = Some(element.request_layout(window, cx));
                    element
                });

                let mut child_element = this.child_builder.take().map(|child_builder| {
                    (child_builder)(element_state.menu.borrow().is_some(), window, cx)
                });

                let child_layout_id = child_element
                    .as_mut()
                    .map(|child_element| child_element.request_layout(window, cx));

                let layout_id = window.request_layout(
                    gpui::Style::default(),
                    menu_layout_id.into_iter().chain(child_layout_id),
                    cx,
                );

                (
                    layout_id,
                    RequestLayoutState {
                        child_element,
                        child_layout_id,
                        menu_element,
                    },
                )
            },
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> PrepaintState {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);

        if let Some(child) = request_layout.child_element.as_mut() {
            child.prepaint(window, cx);
        }

        if let Some(menu) = request_layout.menu_element.as_mut() {
            menu.prepaint(window, cx);
        }

        PrepaintState {
            hitbox,
            child_bounds: request_layout
                .child_layout_id
                .map(|layout_id| window.layout_bounds(layout_id)),
        }
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<gpui::Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint_state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.with_element_state(
            id.unwrap(),
            window,
            cx,
            |this, element_state, window, cx| {
                if let Some(mut child) = request_layout.child_element.take() {
                    child.paint(window, cx);
                }

                if let Some(mut menu) = request_layout.menu_element.take() {
                    menu.paint(window, cx);
                }

                let Some(builder) = this.menu_builder.take() else {
                    return;
                };

                let attach = this.attach;
                let menu = element_state.menu.clone();
                let position = element_state.position.clone();
                let child_bounds = prepaint_state.child_bounds;

                // A long press that goes on to drag the element closes the menu it opened, as
                // on iPadOS, see `Window::drag_with_long_press`.
                window.on_mouse_event({
                    let menu = menu.clone();
                    move |event: &LongPressEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture
                            && event.phase == TouchPhase::Moved
                            && cx.has_active_drag()
                        {
                            let open_menu = menu.borrow().clone();
                            if let Some(open_menu) = open_menu {
                                open_menu.update(cx, |_, cx| cx.emit(DismissEvent));
                            }
                        }
                    }
                });

                let deploy_menu = Rc::new(
                    move |pointer_position: Point<Pixels>, window: &mut Window, cx: &mut App| {
                        let Some(new_menu) = (builder)(window, cx) else {
                            return;
                        };
                        let menu2 = menu.clone();
                        let previous_focus_handle = window.focused(cx);

                        window
                            .subscribe(&new_menu, cx, move |modal, _: &DismissEvent, window, cx| {
                                if modal.focus_handle(cx).contains_focused(window, cx)
                                    && let Some(previous_focus_handle) =
                                        previous_focus_handle.as_ref()
                                {
                                    window.focus(previous_focus_handle, cx);
                                }
                                *menu2.borrow_mut() = None;
                                window.refresh();
                            })
                            .detach();

                        // Since menus are rendered in a deferred fashion, their focus handles are
                        // not linked in the dispatch tree until after the deferred draw callback
                        // runs. We need to wait for that to happen before focusing it, so that
                        // calling `contains_focused` on the parent's focus handle returns `true`
                        // when the menu is focused. This prevents the pane's tab bar buttons from
                        // flickering when opening menus.
                        let focus_handle = new_menu.focus_handle(cx);
                        window.on_next_frame(move |window, _cx| {
                            window.on_next_frame(move |window, cx| {
                                window.focus(&focus_handle, cx);
                            });
                        });
                        *menu.borrow_mut() = Some(new_menu);
                        *position.borrow_mut() = match (child_bounds, attach) {
                            (Some(child_bounds), Some(attach)) => child_bounds.corner(attach),
                            _ => pointer_position,
                        };
                        window.refresh();
                    },
                );

                let hitbox_id = prepaint_state.hitbox.id;
                window.on_mouse_event({
                    let deploy_menu = deploy_menu.clone();
                    move |event: &MouseDownEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble
                            && event.button == MouseButton::Right
                            && hitbox_id.is_hovered(window)
                        {
                            cx.stop_propagation();
                            window.prevent_default();
                            deploy_menu(window.mouse_position(), window, cx);
                        }
                    }
                });

                // A long press opens the menu on touch screens, where there is no right click.
                window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.phase == TouchPhase::Started
                        && !window.default_prevented()
                        && hitbox_id.is_hovered(window)
                    {
                        // Claims the touch, so that lifting the finger does not tap.
                        cx.stop_propagation();
                        window.prevent_default();
                        deploy_menu(event.start_position, window, cx);
                    }
                });
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        AppContext as _, Context, EventEmitter, FocusHandle, Focusable, Render,
        StatefulInteractiveElement as _, Styled as _, TestAppContext, VisualTestContext, point,
        size,
    };

    use super::*;

    struct TestMenu {
        focus_handle: FocusHandle,
    }

    impl EventEmitter<DismissEvent> for TestMenu {}

    impl Focusable for TestMenu {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.focus_handle.clone()
        }
    }

    impl Render for TestMenu {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .track_focus(&self.focus_handle)
                .debug_selector(|| "MENU".into())
                .w(px(200.))
                .h(px(100.))
        }
    }

    struct RightClickMenuTestView;

    impl Render for RightClickMenuTestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                right_click_menu("menu")
                    .trigger(|_, _, _| div().w(px(100.)).h(px(40.)))
                    .menu(|_, cx| {
                        cx.new(|cx| TestMenu {
                            focus_handle: cx.focus_handle(),
                        })
                    }),
            )
        }
    }

    struct DraggedTrigger;

    impl Render for DraggedTrigger {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size(px(10.))
        }
    }

    struct DraggableRightClickMenuTestView;

    impl Render for DraggableRightClickMenuTestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                right_click_menu("menu")
                    .trigger(|_, _, _| {
                        div()
                            .id("trigger")
                            .w(px(100.))
                            .h(px(40.))
                            .on_drag((), |_, _, _, cx| cx.new(|_| DraggedTrigger))
                    })
                    .menu(|_, cx| {
                        cx.new(|cx| TestMenu {
                            focus_handle: cx.focus_handle(),
                        })
                    }),
            )
        }
    }

    #[gpui::test]
    fn dragging_from_a_long_press_closes_its_menu(cx: &mut TestAppContext) {
        let window = cx.open_window(size(px(800.), px(600.)), |_, _| {
            DraggableRightClickMenuTestView
        });
        cx.run_until_parked();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let start = point(px(30.), px(20.));
        let long_press = |cx: &mut VisualTestContext, phase, position| {
            cx.simulate_event(LongPressEvent {
                phase,
                start_position: start,
                position,
            });
            for _ in 0..3 {
                cx.update(|window, cx| window.draw(cx).clear(cx));
            }
        };
        long_press(&mut cx, TouchPhase::Started, start);
        assert!(
            cx.debug_bounds("MENU").is_some(),
            "the long press opens the menu"
        );

        long_press(&mut cx, TouchPhase::Moved, point(px(60.), px(20.)));
        long_press(&mut cx, TouchPhase::Moved, point(px(90.), px(20.)));
        assert!(cx.update(|_, cx| cx.has_active_drag()));
        assert!(
            cx.debug_bounds("MENU").is_none(),
            "dragging closes the menu"
        );
    }

    #[gpui::test]
    fn long_press_opens_the_menu_where_the_touch_started(cx: &mut TestAppContext) {
        let window = cx.open_window(size(px(800.), px(600.)), |_, _| RightClickMenuTestView);
        cx.run_until_parked();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let outside = point(px(300.), px(300.));
        cx.simulate_event(LongPressEvent {
            phase: TouchPhase::Started,
            start_position: outside,
            position: outside,
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("MENU").is_none());

        let inside = point(px(30.), px(20.));
        cx.simulate_event(LongPressEvent {
            phase: TouchPhase::Started,
            start_position: inside,
            position: inside,
        });
        for _ in 0..3 {
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
        let menu = cx.debug_bounds("MENU").expect("menu bounds");
        assert_eq!(menu.origin, inside);
    }
}
