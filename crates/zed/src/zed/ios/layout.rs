//! Dock and pane layout for iOS windows.
//!
//! An iOS window changes size when the device rotates and when an iPhone Duo folds or
//! unfolds, from 466 points wide folded in portrait to 951 points unfolded in landscape.
//! Docks keep the sizes the user gives them, so a narrow window leaves little room to the
//! editor. Workspaces therefore keep a minimum center size, measured in columns and lines of
//! the buffer font: docks and the thread sidebar that would leave less close when the window
//! shrinks, and open again when it grows. The panel buttons of the status bar still open any
//! dock. Likewise, the center shows the active pane alone while the panes of a split do not
//! all get a minimum pane size.

use gpui::{App, Context, Pixels, size};
use settings::{Settings as _, SettingsStore};
use theme_settings::{SystemTextPreferences, ThemeSettings, observe_buffer_font_size_adjustment};
use workspace::Workspace;

/// Columns of the buffer font, gutter included, that docks leave to the center. With the default
/// font, about 50 columns of text.
const MIN_CENTER_COLUMNS: f32 = 60.;

/// Columns of the buffer font, gutter included, that each pane of a split needs to show beside
/// the others. Two panes side by side show on an unfolded iPhone Duo in landscape.
const MIN_PANE_COLUMNS: f32 = 40.;

/// Lines of the buffer font that the bottom dock leaves to the center, and that each pane of a
/// split needs.
const MIN_CENTER_LINES: f32 = 8.;

pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        if window.is_none() {
            return;
        }
        update_min_sizes(workspace, cx);
        cx.observe_global::<SettingsStore>(update_min_sizes)
            .detach();
        // The text size of the system scales the buffer font.
        cx.observe_global::<SystemTextPreferences>(update_min_sizes)
            .detach();
        observe_buffer_font_size_adjustment(cx, update_min_sizes).detach();
    })
    .detach();
}

fn update_min_sizes(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    let (column_width, line_height) = buffer_cell_size(cx);
    workspace.set_min_center_size(
        Some(size(
            column_width * MIN_CENTER_COLUMNS,
            line_height * MIN_CENTER_LINES,
        )),
        cx,
    );
    workspace.set_min_pane_size(
        Some(size(
            column_width * MIN_PANE_COLUMNS,
            line_height * MIN_CENTER_LINES,
        )),
        cx,
    );
}

/// The width of a column and the height of a line of the buffer font.
fn buffer_cell_size(cx: &App) -> (Pixels, Pixels) {
    let settings = ThemeSettings::get_global(cx);
    let font_size = settings.buffer_font_size(cx);
    let text_system = cx.text_system();
    let font_id = text_system.resolve_font(&settings.buffer_font);
    let column_width = text_system
        .em_advance(font_id, font_size)
        .unwrap_or(font_size);
    (column_width, font_size * settings.line_height())
}
