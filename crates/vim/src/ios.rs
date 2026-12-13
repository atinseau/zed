//! UIKit delivers printable keys through UITextInput, including normal-mode
//! commands. Feed them through the desktop keymap without simulating a second
//! text insertion for unmatched keys.
use super::*;
use gpui::{KeyDownEvent, Keystroke, Modifiers, PlatformInput};

/// Compact label for the attached modal editor, including a pending operator.
pub fn ios_mode(editor: &Editor, cx: &App) -> Option<&'static str> {
    let vim = editor.addon::<VimAddon>()?.entity.read(cx);
    Some(if vim.active_operator().is_some() {
        "…"
    } else {
        match vim.mode {
            Mode::Normal | Mode::HelixNormal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Replace => "REPLACE",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "V-LINE",
            Mode::VisualBlock => "V-BLOCK",
            Mode::HelixSelect => "SELECT",
        }
    })
}

impl Vim {
    pub(super) fn dispatch_ios_command(
        &self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.expects_character_input() || self.mode == Mode::Replace {
            return false;
        }
        let mut chars = text.chars();
        let Some(ch) = chars.next() else {
            return true;
        };
        // Don't interpret a paste, a completion, or a dictation result as a macro.
        if chars.next().is_some() {
            return true;
        }
        let key = match ch {
            '\n' | '\r' => "enter".to_owned(),
            ' ' => "space".to_owned(),
            '\t' => "tab".to_owned(),
            '\u{1b}' => "escape".to_owned(),
            _ if ch.is_ascii_graphic() => ch.to_ascii_lowercase().to_string(),
            _ => return true,
        };
        let keystroke = Keystroke {
            key,
            key_char: None,
            modifiers: Modifiers {
                shift: ch.is_ascii_uppercase(),
                ..Default::default()
            },
        };
        let vim = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let Some(vim) = vim.upgrade() else { return };
            let Some(editor) = vim.read(cx).editor.upgrade() else {
                return;
            };
            if !editor.read(cx).is_focused(window)
                || editor
                    .read(cx)
                    .addon::<VimAddon>()
                    .is_none_or(|a| a.entity != vim)
            {
                return;
            }
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
        });
        true
    }
}

/// Consume the prefix just as the workspace tab actions do on the desktop.
pub fn ios_tab_count(cx: &mut App) -> Option<usize> {
    let count = Vim::take_count(cx);
    Vim::take_forced_motion(cx);
    count
}
