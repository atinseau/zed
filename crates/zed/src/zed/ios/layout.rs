//! Dock layout for iOS windows.
//!
//! An iOS window changes size when the device rotates and when an iPhone Duo folds or
//! unfolds, from 466 points wide folded in portrait to 951 points unfolded in landscape.
//! Docks keep the sizes the user gives them, so a narrow window leaves little room to the
//! editor. Workspaces therefore keep a minimum center size, measured in columns and lines of
//! the buffer font: docks that would leave less close when the window shrinks, and open again
//! when it grows. The panel buttons of the status bar still open any dock.

use gpui::{App, Context, Pixels, Size, size};
use settings::{Settings as _, SettingsStore};
use theme_settings::{ThemeSettings, observe_buffer_font_size_adjustment};
use workspace::Workspace;

/// Columns of the buffer font, gutter included, that docks leave to the center. With the default
/// font, about 50 columns of text.
const MIN_CENTER_COLUMNS: f32 = 60.;

/// Lines of the buffer font that the bottom dock leaves to the center.
const MIN_CENTER_LINES: f32 = 8.;

pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        if window.is_none() {
            return;
        }
        update_min_center_size(workspace, cx);
        cx.observe_global::<SettingsStore>(update_min_center_size)
            .detach();
        observe_buffer_font_size_adjustment(cx, update_min_center_size).detach();
    })
    .detach();
}

fn update_min_center_size(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    let min_size = min_center_size(cx);
    workspace.set_min_center_size(Some(min_size), cx);
}

fn min_center_size(cx: &App) -> Size<Pixels> {
    let settings = ThemeSettings::get_global(cx);
    let font_size = settings.buffer_font_size(cx);
    let text_system = cx.text_system();
    let font_id = text_system.resolve_font(&settings.buffer_font);
    let column_width = text_system
        .em_advance(font_id, font_size)
        .unwrap_or(font_size);
    let line_height = font_size * settings.line_height();
    size(
        column_width * MIN_CENTER_COLUMNS,
        line_height * MIN_CENTER_LINES,
    )
}
