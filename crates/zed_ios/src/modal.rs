use super::*;
use vim_mode_setting::{HelixModeSetting, VimModeSetting};

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EditingMode {
    Vim,
    Helix,
    #[default]
    #[serde(other)]
    Standard,
}

pub(super) fn configure(mode: EditingMode, cx: &mut App) {
    settings::SettingsStore::update_global(cx, |store, _| {
        store.override_global(VimModeSetting(mode == EditingMode::Vim));
        store.override_global(HelixModeSetting(mode == EditingMode::Helix));
    });
    bind_editor_keys(mode != EditingMode::Standard, cx);
}

impl Workspace {
    pub(super) fn modal_options(&self) -> Vec<(&'static str, &'static str, &'static str)> {
        let mode = self.settings.editing_mode;
        let icon = |which| if mode == which { "check" } else { "code" };
        vec![
            (
                "workspace::ToggleVimMode",
                icon(EditingMode::Vim),
                if mode == EditingMode::Vim {
                    "Désactiver Vim"
                } else {
                    "Activer Vim"
                },
            ),
            (
                "workspace::ToggleHelixMode",
                icon(EditingMode::Helix),
                if mode == EditingMode::Helix {
                    "Désactiver Helix"
                } else {
                    "Activer Helix"
                },
            ),
        ]
    }
    pub(super) fn toggle_modal(
        &mut self,
        mode: EditingMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.is_some() || self.tabs.is_empty() {
            return;
        }
        if let Err(error) = self.settings.require_readable() {
            self.message(error.to_string(), true, cx);
            return;
        }
        if self.tabs.iter().any(|t| {
            t.editor
                .update(cx, |e, cx| e.marked_text_range(window, cx))
                .is_some()
        }) {
            self.message("Terminez la saisie avant de changer de mode", true, cx);
            return;
        }
        let mode = if mode == self.settings.editing_mode {
            EditingMode::Standard
        } else {
            mode
        };
        configure(mode, cx);
        self.settings.editing_mode = mode;
        self.settings.checkpoint(cx);
        self.focus(window, cx);
        window.refresh();
        cx.notify();
    }

    pub(super) fn modal_tab(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.accepts_editor_commands(window, cx) || self.tabs.is_empty() {
            cx.propagate();
            return;
        }
        if let Some(count) = vim::ios_tab_count(cx) {
            let count_tabs = self.tabs.len();
            let index = if next {
                count.saturating_sub(1)
            } else {
                (self.active + count_tabs - count % count_tabs) % count_tabs
            };
            self.activate(index, window, cx);
        } else {
            self.adjacent_tab(next, true, window, cx);
        }
    }

    pub(super) fn modal_key(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if self.form.is_some() || vim::ios_mode(tab.editor.read(cx), cx).is_none() {
            return;
        }
        let focus = tab.editor.focus_handle(cx);
        window.focus(&focus, cx);
        window.request_virtual_keyboard();
        window.defer(cx, move |window, cx| {
            if focus.is_focused(window) {
                window.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx);
            }
        });
    }
}
