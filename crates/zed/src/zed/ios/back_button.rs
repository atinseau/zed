//! A native back button at the head of the rail of iOS windows, and the back gesture.
//!
//! iOS apps have no window controls or menu bar, so without a button a window that Zed
//! opens over the workspace, such as the settings, could not be left. The button closes
//! what the window shows over its content, or goes back in the active pane. The swipe from
//! the leading edge of the screen does the same.

use std::{cell::Cell, ptr::NonNull};

use block2::RcBlock;
use collections::HashMap;
use futures::{StreamExt as _, channel::mpsc};
use gpui::{
    AnyElement, App, Entity, Global, IntoElement as _, NativeView, ParentElement as _, Styled as _,
    Subscription, Task, Window, WindowId, div, px,
};
use objc2::{MainThreadMarker, rc::Retained};
use objc2_foundation::NSString;
use objc2_ui_kit::{
    NSObjectUIAccessibility as _, UIAction, UIButton, UIButtonType, UIControl, UIControlState,
    UIImage, UIImageSymbolConfiguration, UIImageSymbolWeight,
};
use theme::ActiveTheme as _;
use workspace::{BackNavigation, MultiWorkspace, RailLeadingItem, Workspace, dock::DockPosition};

/// The size of the touch target, as recommended by Apple's Human Interface Guidelines.
const BUTTON_SIZE: f32 = 48.;

pub(crate) fn init(cx: &mut App) {
    let closed_windows = cx.on_window_closed(|cx, window_id| {
        if let Some(buttons) = cx.try_global::<BackButtons>()
            && buttons.buttons.contains_key(&window_id)
        {
            cx.global_mut::<BackButtons>().buttons.remove(&window_id);
        }
    });
    cx.set_global(BackButtons {
        buttons: HashMap::default(),
        _closed_windows: closed_windows,
    });
    RailLeadingItem::set_global(render_back_button, cx);
    BackNavigation::set_global(
        |workspace, window, cx| BackAction::for_window(workspace, window, cx).enabled(),
        go_back,
        cx,
    );
}

fn go_back(window: &mut Window, cx: &mut App) {
    let workspace = workspace_in(window, cx);
    BackAction::for_window(workspace.as_ref(), window, cx).perform(window, cx);
}

struct BackButtons {
    buttons: HashMap<WindowId, BackButton>,
    _closed_windows: Subscription,
}

impl Global for BackButtons {}

struct BackButton {
    native_view: NativeView,
    button: Retained<UIButton>,
    main_thread: MainThreadMarker,
    action: Cell<Option<BackAction>>,
    _presses: Task<()>,
}

/// What the button does in a window, which decides its symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackAction {
    CloseWindow,
    CloseModal,
    CloseDock(DockPosition),
    GoBack { enabled: bool },
}

impl BackAction {
    /// What the button does in `window`, whose workspace is `workspace`. The root view of
    /// a window can't be read while the window renders, so it is given separately.
    fn for_window(
        workspace: Option<&Entity<Workspace>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let Some(workspace) = workspace else {
            return BackAction::CloseWindow;
        };
        workspace.update(cx, |workspace, cx| {
            if workspace.has_active_modal(window, cx) {
                return BackAction::CloseModal;
            }
            if let Some(position) = workspace.focused_dock_position(window, cx) {
                return BackAction::CloseDock(position);
            }
            BackAction::GoBack {
                enabled: workspace.active_pane().read(cx).can_navigate_backward(),
            }
        })
    }

    fn perform(self, window: &mut Window, cx: &mut App) {
        match self {
            BackAction::CloseWindow => window.remove_window(),
            BackAction::CloseModal => {
                if let Some(workspace) = workspace_in(window, cx) {
                    workspace.update(cx, |workspace, cx| {
                        workspace.hide_modal(window, cx);
                    });
                }
            }
            BackAction::CloseDock(position) => {
                if let Some(workspace) = workspace_in(window, cx) {
                    let dock = workspace.read(cx).dock_at_position(position).clone();
                    dock.update(cx, |dock, cx| dock.set_open(false, window, cx));
                }
            }
            BackAction::GoBack { enabled } => {
                if enabled {
                    window.dispatch_action(Box::new(workspace::GoBack), cx);
                }
            }
        }
    }

    fn symbol_name(self) -> &'static str {
        match self {
            BackAction::CloseWindow | BackAction::CloseModal | BackAction::CloseDock(_) => "xmark",
            BackAction::GoBack { .. } => "chevron.backward",
        }
    }

    fn accessibility_label(self) -> &'static str {
        match self {
            BackAction::CloseWindow | BackAction::CloseModal | BackAction::CloseDock(_) => "Close",
            BackAction::GoBack { .. } => "Back",
        }
    }

    fn enabled(self) -> bool {
        match self {
            BackAction::GoBack { enabled } => enabled,
            BackAction::CloseWindow | BackAction::CloseModal | BackAction::CloseDock(_) => true,
        }
    }
}

fn workspace_in(window: &Window, cx: &App) -> Option<Entity<Workspace>> {
    let multi_workspace = window.root::<MultiWorkspace>().flatten()?;
    Some(multi_workspace.read(cx).workspace().clone())
}

fn render_back_button(
    workspace: Option<&Entity<Workspace>>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let window_id = window.window_handle().window_id();
    let has_button = cx
        .try_global::<BackButtons>()
        .is_some_and(|buttons| buttons.buttons.contains_key(&window_id));
    if !has_button {
        match BackButton::new(window, cx) {
            Ok(button) => {
                cx.global_mut::<BackButtons>()
                    .buttons
                    .insert(window_id, button);
            }
            Err(error) => {
                log::error!("failed to create the back button: {error:#}");
                return div().into_any_element();
            }
        }
    }

    let action = BackAction::for_window(workspace, window, cx);
    let background = cx.theme().colors().title_bar_background;
    let Some(button) = cx.global::<BackButtons>().buttons.get(&window_id) else {
        return div().into_any_element();
    };
    button.update(action);
    let native_view = button.native_view.clone();
    native_view.set_background(background, cx);
    div()
        .size(px(BUTTON_SIZE))
        .child(native_view)
        .into_any_element()
}

impl BackButton {
    fn new(window: &mut Window, cx: &mut App) -> anyhow::Result<Self> {
        let main_thread =
            MainThreadMarker::new().ok_or_else(|| anyhow::anyhow!("not on the main thread"))?;
        // UIKit calls the handler while GPUI may be updating the app, so the press is
        // handled by a task.
        let (presses_tx, mut presses_rx) = mpsc::unbounded::<()>();
        let handler = RcBlock::new(move |_: NonNull<UIAction>| {
            presses_tx.unbounded_send(()).ok();
        });
        // SAFETY: The handler is a live block, which UIKit copies.
        let action = unsafe { UIAction::actionWithHandler(RcBlock::as_ptr(&handler), main_thread) };
        let button = UIButton::buttonWithType_primaryAction(
            UIButtonType::System,
            Some(&action),
            main_thread,
        );
        button.setPreferredSymbolConfiguration_forImageInState(
            Some(
                &UIImageSymbolConfiguration::configurationWithPointSize_weight(
                    22.,
                    UIImageSymbolWeight::Semibold,
                ),
            ),
            UIControlState::Normal,
        );

        // SAFETY: The button is a live `UIView` outside any view hierarchy.
        let native_view = unsafe { NativeView::new(NonNull::from(&*button).cast(), window, cx)? };

        let window_handle = window.window_handle();
        let presses = cx.spawn(async move |cx| {
            while presses_rx.next().await.is_some() {
                window_handle
                    .update(cx, |_, window, cx| go_back(window, cx))
                    .ok();
            }
        });

        Ok(Self {
            native_view,
            button,
            main_thread,
            action: Cell::new(None),
            _presses: presses,
        })
    }

    fn update(&self, action: BackAction) {
        if self.action.replace(Some(action)) == Some(action) {
            return;
        }
        let image = UIImage::systemImageNamed(&NSString::from_str(action.symbol_name()));
        self.button
            .setImage_forState(image.as_deref(), UIControlState::Normal);
        let control: &UIControl = &self.button;
        control.setEnabled(action.enabled());
        self.button.setAccessibilityLabel(
            Some(&NSString::from_str(action.accessibility_label())),
            self.main_thread,
        );
    }
}
