use anyhow::{Result, ensure};
use block2::{Block, RcBlock};
use gpui::Window;
use objc2::{Message, rc::Retained};
use objc2_ui_kit::UIView;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Command {
    Save = 1,
    Undo = 2,
    Redo = 3,
}

unsafe extern "C" {
    fn zed_install_editor_commands(view: &UIView, perform: &Block<dyn Fn(u8) + 'static>) -> bool;
    fn zed_enable_editor_commands(view: &UIView, enabled: bool);

    #[cfg(target_env = "sim")]
    fn zed_check_editor_commands(view: &UIView, enabled: bool) -> bool;
    #[cfg(target_env = "sim")]
    fn zed_editor_responder_ready(view: &UIView) -> bool;
    #[cfg(target_env = "sim")]
    fn zed_send_editor_command(view: &UIView, command: u8) -> bool;
}

pub(super) struct EditorCommands(Retained<UIView>);

impl EditorCommands {
    pub(super) fn for_window(window: &Window) -> Option<Self> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::UiKit(handle) = handle.as_raw() else {
            return None;
        };
        // SAFETY: GPUI lends the Metal UIView on the main thread. Retain it so
        // installation can run after GPUI releases its window borrow.
        let view = unsafe { handle.ui_view.cast::<UIView>().as_ref() };
        Some(Self(view.retain()))
    }

    /// Call outside GPUI updates because UIKit may synchronously lay out the child.
    pub(super) fn install(&self, perform: impl Fn(Command) + 'static) -> Result<()> {
        let callback = command_callback(perform);
        // SAFETY: The container copies the block, and invokes and releases it
        // on the main thread. No borrowed GPUI state crosses the boundary.
        ensure!(
            unsafe { zed_install_editor_commands(&self.0, &callback) },
            "Unexpected UIKit root controller"
        );
        Ok(())
    }

    pub(super) fn set_enabled(&self, enabled: bool) {
        // SAFETY: Registration only changes commands on this view's container.
        unsafe { zed_enable_editor_commands(&self.0, enabled) }
    }

    #[cfg(target_env = "sim")]
    pub(super) fn check_enabled(&self, enabled: bool) -> Result<()> {
        // SAFETY: Reads UIKit registration on the retained view's main thread.
        ensure!(
            unsafe { zed_check_editor_commands(&self.0, enabled) },
            "Unexpected UIKit command registration (expected enabled={enabled})"
        );
        Ok(())
    }

    #[cfg(target_env = "sim")]
    pub(super) fn responder_ready(&self) -> bool {
        // SAFETY: Only inspect the retained view's children on the main thread.
        unsafe { zed_editor_responder_ready(&self.0) }
    }

    /// Dispatch synchronously outside GPUI updates, just like a hardware command.
    #[cfg(target_env = "sim")]
    pub(super) fn send(&self, command: Command) -> Result<()> {
        // SAFETY: UIKit dispatches through the responder chain on the main thread.
        ensure!(
            unsafe { zed_send_editor_command(&self.0, command as u8) },
            "UIKit failed to dispatch {command:?}"
        );
        Ok(())
    }
}

fn command_callback(perform: impl Fn(Command) + 'static) -> RcBlock<dyn Fn(u8)> {
    RcBlock::new(move |value: u8| match value {
        1 => perform(Command::Save),
        2 => perform(Command::Undo),
        3 => perform(Command::Redo),
        _ => eprintln!("Unknown UIKit editor command: {value}"),
    })
}

#[test]
fn copied_block_dispatches_each_editor_command_once() {
    use std::{cell::RefCell, rc::Rc};

    let received = Rc::new(RefCell::new(Vec::new()));
    let callback = {
        let received = received.clone();
        let original = command_callback(move |command| received.borrow_mut().push(command));
        original.copy()
    };
    for value in [1, 2, 0, 3, 255] {
        callback.call((value,));
    }
    assert_eq!(
        *received.borrow(),
        [Command::Save, Command::Undo, Command::Redo]
    );
}
