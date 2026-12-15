//! The back button of iOS windows and the back gesture.
//!
//! iOS apps have no window controls or menu bar, so without a back button a window that Zed
//! opens over the workspace, such as the settings, could not be left. The button closes what
//! the window shows over its content, or goes back in the active pane. iOS shows it in the
//! navigation bar of the window, which the vertical bar holds on the side of an iPhone Duo.
//! The swipe from the leading edge of the screen does the same.

use collections::HashMap;
use futures::{StreamExt as _, channel::mpsc};
use gpui::{AnyWindowHandle, App, Entity, Global, Subscription, Window, WindowId};
use gpui_platform_ios::ios::{NavigationBarItem, set_leading_navigation_bar_item};
use util::ResultExt as _;
use workspace::{BackNavigation, MultiWorkspace, Workspace, dock::DockPosition};

pub(crate) fn init(cx: &mut App) {
    // UIKit calls the button's handler outside GPUI's event dispatch, so a task handles presses.
    let (presses_tx, mut presses_rx) = mpsc::unbounded::<AnyWindowHandle>();
    cx.spawn(async move |cx| {
        while let Some(window) = presses_rx.next().await {
            window.update(cx, |_, window, cx| go_back(window, cx)).ok();
        }
    })
    .detach();

    let closed_windows = cx.on_window_closed(|cx, window_id| {
        cx.global_mut::<BackButtons>().shown.remove(&window_id);
    });
    cx.set_global(BackButtons {
        shown: HashMap::default(),
        presses: presses_tx,
        _closed_windows: closed_windows,
    });
    BackNavigation::set_global(
        |workspace, window, cx| {
            let action = BackAction::for_window(workspace, window, cx);
            show_back_button(action, window, cx);
            action.enabled()
        },
        go_back,
        cx,
    );
}

/// The back button shown in each window.
struct BackButtons {
    shown: HashMap<WindowId, BackAction>,
    presses: mpsc::UnboundedSender<AnyWindowHandle>,
    _closed_windows: Subscription,
}

impl Global for BackButtons {}

fn show_back_button(action: BackAction, window: &Window, cx: &mut App) {
    let window_handle = window.window_handle();
    let buttons = cx.global_mut::<BackButtons>();
    if buttons.shown.insert(window_handle.window_id(), action) == Some(action) {
        return;
    }
    let presses = buttons.presses.clone();
    set_leading_navigation_bar_item(
        window,
        Some(NavigationBarItem {
            system_image: action.symbol_name().to_string(),
            title: action.title().to_string(),
            enabled: action.enabled(),
            on_press: Box::new(move || {
                presses.unbounded_send(window_handle).ok();
            }),
        }),
    )
    .log_err();
}

fn go_back(window: &mut Window, cx: &mut App) {
    let workspace = workspace_in(window, cx);
    BackAction::for_window(workspace.as_ref(), window, cx).perform(window, cx);
}

fn workspace_in(window: &Window, cx: &App) -> Option<Entity<Workspace>> {
    let multi_workspace = window.root::<MultiWorkspace>().flatten()?;
    Some(multi_workspace.read(cx).workspace().clone())
}

/// What the back button does in a window, which decides its symbol.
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

    fn title(self) -> &'static str {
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
