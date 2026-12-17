//! The back button of iOS windows and the back gesture.
//!
//! iOS apps have no window controls or menu bar, so without a back button a window that Zed
//! opens over the workspace, such as the settings, could not be left. The button closes what
//! the window shows over its content, then the docks and the threads sidebar from the last
//! opened, goes back in the active pane or in the window, or closes the window. iOS shows it in
//! the navigation bar of the window, which the vertical bar holds on the side of an iPhone
//! Duo. The swipe from the leading edge of the screen does the same.

use collections::HashMap;
use futures::{StreamExt as _, channel::mpsc};
use gpui::{AnyWindowHandle, App, Entity, Global, Subscription, Window, WindowId};
use gpui_platform_ios::ios::{NavigationBarItem, set_leading_navigation_bar_item};
use util::ResultExt as _;
use workspace::{BackNavigation, GoBack, MultiWorkspace, OpenedPanel, WindowContent};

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
        |content, window, cx| {
            let action = BackAction::for_window(content, window, cx);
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
            selected: false,
            on_press: Box::new(move || {
                presses.unbounded_send(window_handle).ok();
            }),
            menu: Vec::new(),
        }),
    )
    .log_err();
}

fn go_back(window: &mut Window, cx: &mut App) {
    let action = match multi_workspace_in(window) {
        Some(multi_workspace) => {
            let (workspace, sidebar) = multi_workspace.read_with(cx, |multi_workspace, cx| {
                (
                    multi_workspace.workspace().clone(),
                    multi_workspace.threads_sidebar(cx),
                )
            });
            let content = WindowContent::Workspace {
                workspace: &workspace,
                sidebar,
            };
            BackAction::for_window(content, window, cx)
        }
        // Other windows tell whether they can go back when they render.
        None => cx
            .global::<BackButtons>()
            .shown
            .get(&window.window_handle().window_id())
            .copied()
            .unwrap_or(BackAction::CloseWindow),
    };
    action.perform(window, cx);
}

fn multi_workspace_in(window: &Window) -> Option<Entity<MultiWorkspace>> {
    window.root::<MultiWorkspace>().flatten()
}

/// What the back button does in a window, which decides its symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackAction {
    CloseWindow,
    CloseModal,
    /// Closes the dock or the threads sidebar that opened last.
    ClosePanel(OpenedPanel),
    GoBack {
        enabled: bool,
    },
    /// Goes back in a window that is not a workspace, such as from a page of the settings.
    GoBackInWindow,
}

impl BackAction {
    /// What the button does in `window`, which shows `content`. The root view of a window
    /// can't be read while the window renders, so its content is given separately.
    fn for_window(content: WindowContent<'_>, window: &mut Window, cx: &mut App) -> Self {
        let (workspace, sidebar) = match content {
            WindowContent::Workspace { workspace, sidebar } => (workspace, sidebar),
            WindowContent::View { can_go_back: true } => return BackAction::GoBackInWindow,
            WindowContent::View { can_go_back: false } => return BackAction::CloseWindow,
        };
        let sidebar_open = sidebar.is_some_and(|sidebar| sidebar.open);
        workspace.update(cx, |workspace, cx| {
            if workspace.has_active_modal(window, cx) {
                return BackAction::CloseModal;
            }
            if let Some(panel) = workspace.last_opened_panel(sidebar_open, cx) {
                return BackAction::ClosePanel(panel);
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
                if let Some(multi_workspace) = multi_workspace_in(window) {
                    let workspace = multi_workspace.read(cx).workspace().clone();
                    workspace.update(cx, |workspace, cx| {
                        workspace.hide_modal(window, cx);
                    });
                }
            }
            BackAction::ClosePanel(panel) => {
                if let Some(multi_workspace) = multi_workspace_in(window) {
                    multi_workspace.update(cx, |multi_workspace, cx| {
                        multi_workspace.close_panel(panel, window, cx);
                    });
                }
            }
            BackAction::GoBack { enabled } => {
                if enabled {
                    window.dispatch_action(Box::new(GoBack), cx);
                }
            }
            BackAction::GoBackInWindow => window.dispatch_action(Box::new(GoBack), cx),
        }
    }

    fn symbol_name(self) -> &'static str {
        match self {
            BackAction::CloseWindow | BackAction::CloseModal | BackAction::ClosePanel(_) => "xmark",
            BackAction::GoBack { .. } | BackAction::GoBackInWindow => "chevron.backward",
        }
    }

    fn title(self) -> &'static str {
        match self {
            BackAction::CloseWindow | BackAction::CloseModal | BackAction::ClosePanel(_) => "Close",
            BackAction::GoBack { .. } | BackAction::GoBackInWindow => "Back",
        }
    }

    fn enabled(self) -> bool {
        match self {
            BackAction::GoBack { enabled } => enabled,
            BackAction::CloseWindow
            | BackAction::CloseModal
            | BackAction::ClosePanel(_)
            | BackAction::GoBackInWindow => true,
        }
    }
}
