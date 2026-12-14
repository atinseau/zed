use anyhow::{Result, ensure};
use block2::{Block, RcBlock};
use gpui::{App, Window};
use objc2::{Message, rc::Retained};
use objc2_ui_kit::UIView;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Command {
    Save = 1,
    Undo = 2,
    Redo = 3,
    Palette = 4,
    Previous = 5,
    Next = 6,
    Confirm = 7,
    Dismiss = 8,
    FindProject = 9,
    QuickOpen = 10,
    GoToLine = 11,
    ReplaceProject = 12,
    Back = 13,
    Forward = 14,
    Outline = 15,
    ProjectSymbols = 16,
    Definition = 17,
    References = 18,
    TypeDefinition = 19,
    Implementation = 20,
    Rename = 21,
    SaveAll = 22,
    SaveAs = 23,
    NextDiagnostic = 24,
    PreviousDiagnostic = 25,
    Completions = 26,
    WordCompletions = 27,
    NextPlaceholder = 28,
    PreviousPlaceholder = 29,
    SignatureHelp = 30,
    CodeActions = 31,
    InlayHints = 32,
    Format = 33,
    NextTab = 34,
    PreviousTab = 35,
    CloseTab = 36,
    ReleaseTabs = 37,
    FinderNext = 38,
    FinderPrevious = 39,
    FinderStay = 40,
    FinderMulti = 41,
    FinderMark = 42,
    FinderIgnored = 43,
    FinderMenu = 44,
    FinderLeft = 45,
    FinderRight = 46,
    FinderUp = 47,
    FinderDown = 48,
    ReleaseFinder = 49,
}

unsafe extern "C" {
    fn zed_install_editor_commands(
        view: &UIView,
        perform: &Block<dyn Fn(u8, u64) + 'static>,
    ) -> bool;
    fn zed_image_pinch(view: &UIView, callback: Option<&Block<dyn Fn(f64, f64, f64)>>);
    #[cfg(target_env = "sim")]
    fn zed_simulate_image_pinch(view: &UIView, scale: f64, x: f64, y: f64) -> bool;
    fn zed_update_editor_commands(
        view: &UIView,
        editor_id: u64,
        palette_id: u64,
        can_undo: bool,
        can_redo: bool,
        in_snippet: bool,
        signatures: u8,
        switching: bool,
        finder: bool,
    );

    #[cfg(target_env = "sim")]
    fn zed_check_editor_commands(view: &UIView, enabled: bool) -> bool;
    #[cfg(target_env = "sim")]
    fn zed_editor_responder_target(view: &UIView) -> u64;
    #[cfg(target_env = "sim")]
    fn zed_send_editor_command(view: &UIView, command: u8) -> bool;
    #[cfg(target_env = "sim")]
    fn zed_insert_editor_text(view: &UIView, utf8: *const std::ffi::c_char) -> bool;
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
    pub(super) fn install(&self, perform: impl Fn(Command, u64) + 'static) -> Result<()> {
        let callback = command_callback(perform);
        // SAFETY: The container copies the block, and invokes and releases it
        // on the main thread. No borrowed GPUI state crosses the boundary.
        ensure!(
            unsafe { zed_install_editor_commands(&self.0, &callback) },
            "Unexpected UIKit root controller"
        );
        Ok(())
    }

    pub(super) fn pinch(&self, callback: impl Fn(f64, f64, f64) + 'static) {
        let block = RcBlock::new(callback);
        // SAFETY: UIKit copies the callback and calls it only on the main thread.
        unsafe { zed_image_pinch(&self.0, Some(&block)) }
    }

    pub(super) fn end_pinch(&self) {
        // SAFETY: The controller detaches its recognizer on the main thread.
        unsafe { zed_image_pinch(&self.0, None) }
    }

    #[cfg(target_env = "sim")]
    pub(super) fn simulate_pinch(&self, scale: f64, x: f64, y: f64) -> bool {
        // SAFETY: Called by the simulator on its main thread outside a GPUI update.
        unsafe { zed_simulate_image_pinch(&self.0, scale, x, y) }
    }

    pub(super) fn update(
        &self,
        document: Option<&super::Document>,
        palette_id: u64,
        switching: bool,
        finder: bool,
        cx: &App,
    ) {
        // UIKit can validate commands during a GPUI update. Publish the buffer's
        // history at paint time so validation never has to reenter GPUI.
        let (editor_id, can_undo, can_redo, in_snippet) = if let Some(tab) = document {
            let writable = !tab.editor.read(cx).read_only(cx);
            let buffer = tab.buffer.read(cx);
            (
                tab.editor.entity_id().as_non_zero_u64().get(),
                writable && buffer.peek_undo_stack().is_some(),
                writable && buffer.peek_redo_stack().is_some(),
                writable && tab.editor.read(cx).in_snippet(),
            )
        } else {
            (0, false, false, false)
        };
        let escape_only = document.is_some_and(|tab| {
            !tab.editor.read(cx).context_menu_visible()
                && vim::ios_mode(tab.editor.read(cx), cx).is_some()
        });
        let signatures = document
            .filter(|tab| !tab.editor.read(cx).context_menu_visible())
            .and_then(|tab| tab.editor.read(cx).signature_help_popover())
            .map_or(u8::from(escape_only), |p| p.signatures.len().min(2) as u8);
        // SAFETY: Only scalar values are copied to the retained view's container.
        unsafe {
            zed_update_editor_commands(
                &self.0, editor_id, palette_id, can_undo, can_redo, in_snippet, signatures,
                switching, finder,
            )
        }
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
    pub(super) fn responder_ready(&self, editor_id: gpui::EntityId) -> bool {
        // SAFETY: Read the responder and its registered editor on the main thread.
        unsafe { zed_editor_responder_target(&self.0) == editor_id.as_u64() }
    }

    #[cfg(target_env = "sim")]
    pub(super) fn insert_text(&self, text: &str) -> Result<()> {
        let utf8 = std::ffi::CString::new(text)?;
        // SAFETY: UIKit copies the UTF-8 bytes synchronously on the main thread.
        ensure!(
            unsafe { zed_insert_editor_text(&self.0, utf8.as_ptr()) },
            "No UIKit text responder"
        );
        Ok(())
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

fn command_callback(perform: impl Fn(Command, u64) + 'static) -> RcBlock<dyn Fn(u8, u64)> {
    RcBlock::new(move |value: u8, editor_id: u64| match value {
        1 => perform(Command::Save, editor_id),
        2 => perform(Command::Undo, editor_id),
        3 => perform(Command::Redo, editor_id),
        4 => perform(Command::Palette, editor_id),
        5 => perform(Command::Previous, editor_id),
        6 => perform(Command::Next, editor_id),
        7 => perform(Command::Confirm, editor_id),
        8 => perform(Command::Dismiss, editor_id),
        9 => perform(Command::FindProject, editor_id),
        10 => perform(Command::QuickOpen, editor_id),
        11 => perform(Command::GoToLine, editor_id),
        12 => perform(Command::ReplaceProject, editor_id),
        13 => perform(Command::Back, editor_id),
        14 => perform(Command::Forward, editor_id),
        15 => perform(Command::Outline, editor_id),
        16 => perform(Command::ProjectSymbols, editor_id),
        17 => perform(Command::Definition, editor_id),
        18 => perform(Command::References, editor_id),
        19 => perform(Command::TypeDefinition, editor_id),
        20 => perform(Command::Implementation, editor_id),
        21 => perform(Command::Rename, editor_id),
        22 => perform(Command::SaveAll, editor_id),
        23 => perform(Command::SaveAs, editor_id),
        24 => perform(Command::NextDiagnostic, editor_id),
        25 => perform(Command::PreviousDiagnostic, editor_id),
        26 => perform(Command::Completions, editor_id),
        27 => perform(Command::WordCompletions, editor_id),
        28 => perform(Command::NextPlaceholder, editor_id),
        29 => perform(Command::PreviousPlaceholder, editor_id),
        30 => perform(Command::SignatureHelp, editor_id),
        31 => perform(Command::CodeActions, editor_id),
        32 => perform(Command::InlayHints, editor_id),
        33 => perform(Command::Format, editor_id),
        34 => perform(Command::NextTab, editor_id),
        35 => perform(Command::PreviousTab, editor_id),
        36 => perform(Command::CloseTab, editor_id),
        37 => perform(Command::ReleaseTabs, editor_id),
        38 => perform(Command::FinderNext, editor_id),
        39 => perform(Command::FinderPrevious, editor_id),
        40 => perform(Command::FinderStay, editor_id),
        41 => perform(Command::FinderMulti, editor_id),
        42 => perform(Command::FinderMark, editor_id),
        43 => perform(Command::FinderIgnored, editor_id),
        44 => perform(Command::FinderMenu, editor_id),
        45 => perform(Command::FinderLeft, editor_id),
        46 => perform(Command::FinderRight, editor_id),
        47 => perform(Command::FinderUp, editor_id),
        48 => perform(Command::FinderDown, editor_id),
        49 => perform(Command::ReleaseFinder, editor_id),
        _ => eprintln!("Unknown UIKit editor command: {value}"),
    })
}

#[test]
fn copied_block_dispatches_each_editor_command_once() {
    use std::{cell::RefCell, rc::Rc};

    let received = Rc::new(RefCell::new(Vec::new()));
    let callback = {
        let received = received.clone();
        let original =
            command_callback(move |command, id| received.borrow_mut().push((command, id)));
        original.copy()
    };
    for value in [
        1, 2, 0, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
        25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47,
        48, 49, 255,
    ] {
        callback.call((value, u64::MAX - u64::from(value)));
    }
    assert_eq!(
        *received.borrow(),
        [
            (Command::Save, u64::MAX - 1),
            (Command::Undo, u64::MAX - 2),
            (Command::Redo, u64::MAX - 3),
            (Command::Palette, u64::MAX - 4),
            (Command::Previous, u64::MAX - 5),
            (Command::Next, u64::MAX - 6),
            (Command::Confirm, u64::MAX - 7),
            (Command::Dismiss, u64::MAX - 8),
            (Command::FindProject, u64::MAX - 9),
            (Command::QuickOpen, u64::MAX - 10),
            (Command::GoToLine, u64::MAX - 11),
            (Command::ReplaceProject, u64::MAX - 12),
            (Command::Back, u64::MAX - 13),
            (Command::Forward, u64::MAX - 14),
            (Command::Outline, u64::MAX - 15),
            (Command::ProjectSymbols, u64::MAX - 16),
            (Command::Definition, u64::MAX - 17),
            (Command::References, u64::MAX - 18),
            (Command::TypeDefinition, u64::MAX - 19),
            (Command::Implementation, u64::MAX - 20),
            (Command::Rename, u64::MAX - 21),
            (Command::SaveAll, u64::MAX - 22),
            (Command::SaveAs, u64::MAX - 23),
            (Command::NextDiagnostic, u64::MAX - 24),
            (Command::PreviousDiagnostic, u64::MAX - 25),
            (Command::Completions, u64::MAX - 26),
            (Command::WordCompletions, u64::MAX - 27),
            (Command::NextPlaceholder, u64::MAX - 28),
            (Command::PreviousPlaceholder, u64::MAX - 29),
            (Command::SignatureHelp, u64::MAX - 30),
            (Command::CodeActions, u64::MAX - 31),
            (Command::InlayHints, u64::MAX - 32),
            (Command::Format, u64::MAX - 33),
            (Command::NextTab, u64::MAX - 34),
            (Command::PreviousTab, u64::MAX - 35),
            (Command::CloseTab, u64::MAX - 36),
            (Command::ReleaseTabs, u64::MAX - 37),
            (Command::FinderNext, u64::MAX - 38),
            (Command::FinderPrevious, u64::MAX - 39),
            (Command::FinderStay, u64::MAX - 40),
            (Command::FinderMulti, u64::MAX - 41),
            (Command::FinderMark, u64::MAX - 42),
            (Command::FinderIgnored, u64::MAX - 43),
            (Command::FinderMenu, u64::MAX - 44),
            (Command::FinderLeft, u64::MAX - 45),
            (Command::FinderRight, u64::MAX - 46),
            (Command::FinderUp, u64::MAX - 47),
            (Command::FinderDown, u64::MAX - 48),
            (Command::ReleaseFinder, u64::MAX - 49),
        ]
    );
}
