//! The command and panel items of the navigation bar of iOS workspace windows.
//!
//! iOS reports no key events to Zed and shows no menu bar on iPhone, so the commands that
//! the desktop reaches through key bindings need items. iOS shows them in the vertical bar on
//! the side of an iPhone Duo, or at the top of the window without one. The button of the
//! threads sidebar and the buttons of the panels follow in a group of their own, in place of
//! those of the status bar and the rail, so the window has a single set of native items. iOS
//! moves the last ones without room to the overflow menu of the bar, with the application
//! menus, so the panels come in the order of their activation priority rather than dock after
//! dock.

use collections::HashMap;
use futures::{StreamExt as _, channel::mpsc};
use gpui::{Action, AnyWindowHandle, App, Global, Subscription, Window, WindowId};
use gpui_platform_ios::ios::{NavigationBarItem, set_trailing_navigation_bar_items};
use ui::IconName;
use util::ResultExt as _;
use workspace::{
    PlatformPanelButtons, RailSide, SidebarButton, ToggleFileFinder, dock::PanelButton,
};

pub(crate) fn init(cx: &mut App) {
    // UIKit calls the handlers of the items outside GPUI's event dispatch, so a task
    // dispatches the actions.
    let (presses_tx, mut presses_rx) = mpsc::unbounded::<(AnyWindowHandle, Box<dyn Action>)>();
    cx.spawn(async move |cx| {
        while let Some((window, action)) = presses_rx.next().await {
            window
                .update(cx, |_, window, cx| window.dispatch_action(action, cx))
                .ok();
        }
    })
    .detach();

    let closed_windows = cx.on_window_closed(|cx, window_id| {
        cx.global_mut::<NavigationBars>().shown.remove(&window_id);
    });
    cx.set_global(NavigationBars {
        shown: HashMap::default(),
        presses: presses_tx,
        _closed_windows: closed_windows,
    });
    PlatformPanelButtons::set_global(show_navigation_bar, cx);
}

/// The items of the threads sidebar and of the panels shown in the navigation bar of each
/// workspace window.
struct NavigationBars {
    shown: HashMap<WindowId, Vec<PanelItem>>,
    presses: mpsc::UnboundedSender<(AnyWindowHandle, Box<dyn Action>)>,
    _closed_windows: Subscription,
}

impl Global for NavigationBars {}

/// What the item of the threads sidebar or of a panel shows.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PanelItem {
    system_image: &'static str,
    title: &'static str,
    selected: bool,
}

/// Shows the commands in the navigation bar of a workspace window, followed by the buttons of
/// the threads sidebar and of the panels. Returns that the navigation bar shows these buttons,
/// which it does whether iOS shows it vertically or at the top of the window.
fn show_navigation_bar(
    sidebar: Option<&SidebarButton>,
    buttons: &[PanelButton],
    _rail_side: Option<RailSide>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    // The activation priority orders the buttons of each dock in the status bar. Across the
    // docks, it keeps the project panel, in the right dock, before the debug panel, in the
    // bottom dock, so the project panel keeps its place in the bar when the debug panel moves
    // to the overflow menu.
    let mut buttons = buttons.iter().collect::<Vec<_>>();
    buttons.sort_by_key(|button| button.panel.activation_priority(cx));
    let panel_buttons = sidebar
        .map(|sidebar| {
            let item = PanelItem {
                system_image: system_image(sidebar.icon),
                title: sidebar.title,
                selected: sidebar.is_open,
            };
            (item, &sidebar.action)
        })
        .into_iter()
        .chain(buttons.into_iter().map(|button| {
            let item = PanelItem {
                system_image: system_image(button.icon),
                title: button.title,
                selected: button.is_active,
            };
            (item, &button.action)
        }))
        .collect::<Vec<_>>();
    let panels = panel_buttons
        .iter()
        .map(|(panel, _)| panel.clone())
        .collect::<Vec<_>>();

    let window_handle = window.window_handle();
    let bars = cx.global_mut::<NavigationBars>();
    if bars.shown.get(&window_handle.window_id()) == Some(&panels) {
        return true;
    }
    bars.shown.insert(window_handle.window_id(), panels);
    let presses = bars.presses.clone();
    let item = |system_image: &str, title: &str, selected: bool, action: Box<dyn Action>| {
        let presses = presses.clone();
        NavigationBarItem {
            system_image: system_image.to_string(),
            title: title.to_string(),
            enabled: true,
            selected,
            on_press: Box::new(move || {
                presses
                    .unbounded_send((window_handle, action.boxed_clone()))
                    .ok();
            }),
        }
    };

    let commands = vec![
        item(
            "command",
            "Command Palette",
            false,
            Box::new(zed_actions::command_palette::Toggle),
        ),
        item(
            "magnifyingglass",
            "Go to File",
            false,
            Box::new(ToggleFileFinder::default()),
        ),
        item(
            "square.on.square",
            "Switch Tab",
            false,
            Box::new(tab_switcher::Toggle::default()),
        ),
    ];
    let panel_items = panel_buttons
        .iter()
        .map(|(panel, action)| {
            item(
                panel.system_image,
                panel.title,
                panel.selected,
                action.boxed_clone(),
            )
        })
        .collect::<Vec<_>>();
    let groups = if panel_items.is_empty() {
        vec![commands]
    } else {
        vec![commands, panel_items]
    };
    set_trailing_navigation_bar_items(window, groups).log_err();
    true
}

/// The SF Symbol that stands for a panel icon of Zed in the navigation bar, where items show
/// the symbols of the system. The threads sidebar shows speech bubbles rather than a sidebar,
/// which would pass for the project panel among the buttons of the panels.
fn system_image(icon: IconName) -> &'static str {
    match icon {
        IconName::ThreadsSidebarLeftClosed
        | IconName::ThreadsSidebarLeftOpen
        | IconName::ThreadsSidebarRightClosed
        | IconName::ThreadsSidebarRightOpen => "bubble.left.and.bubble.right",
        IconName::FileTree => "folder",
        IconName::GitBranch => "arrow.triangle.branch",
        IconName::Terminal | IconName::TerminalAlt => "terminal",
        IconName::ZedAssistant => "sparkles",
        IconName::Debug => "ant",
        IconName::ListTree => "list.bullet.indent",
        IconName::UserGroup => "person.2",
        _ => "square.grid.2x2",
    }
}
