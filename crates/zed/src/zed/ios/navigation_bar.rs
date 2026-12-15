//! The command items of the navigation bar of iOS workspace windows.
//!
//! iOS reports no key events to Zed and shows no menu bar on iPhone, so the commands that
//! the desktop reaches through key bindings need items. iOS shows them in the vertical bar on
//! the side of an iPhone Duo, before the item that shows the application menus.

use futures::{StreamExt as _, channel::mpsc};
use gpui::{Action, AnyWindowHandle, App};
use gpui_platform_ios::ios::{NavigationBarItem, set_trailing_navigation_bar_items};
use util::ResultExt as _;
use workspace::{MultiWorkspace, ToggleFileFinder};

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

    cx.observe_new(move |_: &mut MultiWorkspace, window, _| {
        let Some(window) = window else {
            return;
        };
        let window_handle = window.window_handle();
        let commands: [(&str, &str, Box<dyn Action>); 3] = [
            (
                "command",
                "Command Palette",
                Box::new(zed_actions::command_palette::Toggle),
            ),
            (
                "magnifyingglass",
                "Go to File",
                Box::new(ToggleFileFinder::default()),
            ),
            (
                "square.on.square",
                "Switch Tab",
                Box::new(tab_switcher::Toggle::default()),
            ),
        ];
        let items = commands
            .into_iter()
            .map(|(system_image, title, action)| {
                let presses = presses_tx.clone();
                NavigationBarItem {
                    system_image: system_image.to_string(),
                    title: title.to_string(),
                    enabled: true,
                    on_press: Box::new(move || {
                        presses
                            .unbounded_send((window_handle, action.boxed_clone()))
                            .ok();
                    }),
                }
            })
            .collect();
        set_trailing_navigation_bar_items(window, items).log_err();
    })
    .detach();
}
