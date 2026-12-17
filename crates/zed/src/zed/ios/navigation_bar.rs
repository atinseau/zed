//! The command and panel items of the navigation bar of iOS workspace windows.
//!
//! iOS reports no key events to Zed and shows no menu bar on iPhone, so the commands that
//! the desktop reaches through key bindings need items. iOS shows them in the vertical bar on
//! the side of an iPhone Duo, or at the top of the window without one. The button of the
//! threads sidebar and the buttons of the panels follow in a group of their own, in place of
//! those of the status bar and the rail, so the window has a single set of native items. iOS
//! moves the last ones without room to the overflow menu of the bar, with the application
//! menus, so the panels come in the order of their activation priority rather than dock after
//! dock. A long press on the button of a panel or of the threads sidebar shows the menu that a
//! right click on its button in the status bar shows on the desktop.

use collections::HashMap;
use futures::{StreamExt as _, channel::mpsc};
use gpui::{Action, AnyWindowHandle, App, Global, SharedString, Subscription, Window, WindowId};
use gpui_platform_ios::ios::{
    NavigationBarItem, NavigationBarMenuItem, set_trailing_navigation_bar_items,
};
use std::rc::Rc;
use ui::IconName;
use util::ResultExt as _;
use workspace::{
    PlatformPanelButtons, RailSide, SidebarButton, ToggleFileFinder,
    dock::{PanelButton, PanelMenuEntry},
};

/// What pressing an item or picking an entry of its menu does in its window.
type Press = Rc<dyn Fn(&mut Window, &mut App)>;

pub(crate) fn init(cx: &mut App) {
    // UIKit calls the handlers of the items outside GPUI's event dispatch, so a task performs
    // the presses.
    let (presses_tx, mut presses_rx) = mpsc::unbounded::<(AnyWindowHandle, Press)>();
    cx.spawn(async move |cx| {
        while let Some((window, press)) = presses_rx.next().await {
            window.update(cx, |_, window, cx| press(window, cx)).ok();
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
    presses: mpsc::UnboundedSender<(AnyWindowHandle, Press)>,
    _closed_windows: Subscription,
}

impl Global for NavigationBars {}

/// What the item of the threads sidebar or of a panel shows, its menu included.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PanelItem {
    system_image: &'static str,
    title: &'static str,
    selected: bool,
    /// The labels of the entries of the menu, and whether they are checked.
    menu: Vec<Vec<(SharedString, bool)>>,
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
            (
                system_image(sidebar.icon),
                sidebar.title,
                sidebar.is_open,
                &sidebar.action,
                sidebar.menu(cx),
            )
        })
        .into_iter()
        .chain(buttons.into_iter().map(|button| {
            (
                system_image(button.icon),
                button.title,
                button.is_active,
                &button.action,
                button.menu(window, cx),
            )
        }))
        .collect::<Vec<_>>();
    let panels = panel_buttons
        .iter()
        .map(|(system_image, title, selected, _, menu)| PanelItem {
            system_image,
            title,
            selected: *selected,
            menu: menu
                .iter()
                .map(|group| {
                    group
                        .iter()
                        .map(|entry| (entry.label.clone(), entry.checked))
                        .collect()
                })
                .collect(),
        })
        .collect::<Vec<_>>();

    let window_handle = window.window_handle();
    let bars = cx.global_mut::<NavigationBars>();
    if bars.shown.get(&window_handle.window_id()) == Some(&panels) {
        return true;
    }
    bars.shown.insert(window_handle.window_id(), panels);
    let presses = bars.presses.clone();
    let send = move |press: Press| {
        let presses = presses.clone();
        move || {
            presses.unbounded_send((window_handle, press.clone())).ok();
        }
    };
    let item = |system_image: &str,
                title: &str,
                selected: bool,
                action: Box<dyn Action>,
                menu: Vec<Vec<PanelMenuEntry>>| {
        let press: Press =
            Rc::new(move |window, cx| window.dispatch_action(action.boxed_clone(), cx));
        NavigationBarItem {
            system_image: system_image.to_string(),
            title: title.to_string(),
            enabled: true,
            selected,
            on_press: Box::new(send(press)),
            menu: menu
                .into_iter()
                .map(|group| {
                    group
                        .into_iter()
                        .map(|entry| NavigationBarMenuItem {
                            title: entry.label.to_string(),
                            checked: entry.checked,
                            on_select: Box::new(send(entry.handler)),
                        })
                        .collect()
                })
                .collect(),
        }
    };

    let commands = vec![
        item(
            "command",
            "Command Palette",
            false,
            Box::new(zed_actions::command_palette::Toggle),
            Vec::new(),
        ),
        item(
            "magnifyingglass",
            "Go to File",
            false,
            Box::new(ToggleFileFinder::default()),
            Vec::new(),
        ),
        item(
            "square.on.square",
            "Switch Tab",
            false,
            Box::new(tab_switcher::Toggle::default()),
            Vec::new(),
        ),
    ];
    let panel_items = panel_buttons
        .into_iter()
        .map(|(system_image, title, selected, action, menu)| {
            item(system_image, title, selected, action.boxed_clone(), menu)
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
