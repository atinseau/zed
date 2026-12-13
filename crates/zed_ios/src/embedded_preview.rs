use super::*;
use svg_preview::svg_preview_view::SvgPreviewView;
use tabular_data_preview::{self as grid, TabularDataPreviewPane, TabularFormat};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ios) enum Kind {
    Svg,
    Grid(TabularFormat),
}

impl Kind {
    pub(in crate::ios) fn for_path(path: &str) -> Option<Self> {
        if SvgPreviewView::is_svg_path(std::path::Path::new(path)) {
            Some(Self::Svg)
        } else {
            TabularFormat::from_extension(languages::suffix(path)).map(Self::Grid)
        }
    }
    pub(in crate::ios) fn context(self) -> &'static str {
        match self {
            Self::Svg => "DuoSvg",
            Self::Grid(_) => "DuoGrid",
        }
    }
}

pub(in crate::ios) enum Content {
    Svg(Entity<SvgPreviewView>),
    Grid(Entity<TabularDataPreviewPane>),
}

pub(in crate::ios) struct Embedded {
    pub(in crate::ios) id: gpui::EntityId,
    pub(in crate::ios) focus: gpui::FocusHandle,
    pub(in crate::ios) mode: Mode,
    pub(in crate::ios) viewport: gpui::Size<gpui::Pixels>,
    pub(in crate::ios) content: Content,
    kind: Kind,
    _observer: gpui::Subscription,
}

impl Workspace {
    pub(in crate::ios) fn current_embedded(&self) -> Option<&Embedded> {
        let tab = self.tabs.get(self.active)?;
        self.preview
            .embedded
            .as_ref()
            .filter(|v| v.id == tab.editor.entity_id() && Some(v.kind) == Kind::for_path(&tab.path))
    }

    pub(in crate::ios) fn embedded_kind(&self) -> Option<Kind> {
        Kind::for_path(&self.tabs.get(self.active)?.path)
    }

    fn attach_embedded(&mut self, kind: Kind, mode: Mode, window: &Window, cx: &mut Cx) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let id = tab.editor.entity_id();
        let (content, focus, observer) = match kind {
            Kind::Svg => {
                let view = SvgPreviewView::for_buffer(
                    tab.buffer.clone(),
                    crate::vector::render,
                    window,
                    cx,
                );
                let focus = view.focus_handle(cx);
                let observer = cx.observe(&view, |_, _, cx| cx.notify());
                (Content::Svg(view), focus, observer)
            }
            Kind::Grid(format) => {
                let view =
                    TabularDataPreviewPane::for_editor(&tab.editor, Some(format), window, cx);
                let focus = view.focus_handle(cx);
                let observer = cx.observe(&view, |_, _, cx| cx.notify());
                (Content::Grid(view), focus, observer)
            }
        };
        self.preview.view = None;
        self.preview.embedded = Some(Embedded {
            id,
            mode,
            focus,
            content,
            kind,
            viewport: Default::default(),
            _observer: observer,
        });
    }

    pub(in crate::ios) fn open_embedded(
        &mut self,
        svg: bool,
        mode: Mode,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        let Some(kind) = self.embedded_kind() else {
            return;
        };
        if self.busy
            || self.form.is_some()
            || (kind == Kind::Svg) != svg
            || (!svg && mode == Mode::Follow)
        {
            return;
        }
        self.menu_open = false;
        self.file_menu_open = false;
        self.compact_panel = false;
        if self.current_embedded().is_some() {
            if let Some(v) = &mut self.preview.embedded {
                v.mode = mode;
            }
        } else {
            self.attach_embedded(kind, mode, window, cx);
        }
        if let Some(v) = self.current_embedded() {
            window.focus(&v.focus, cx);
            window.dismiss_virtual_keyboard();
        }
        cx.notify();
    }

    pub(in crate::ios) fn reconcile_embedded(&mut self, window: &Window, cx: &mut Cx) {
        let Some(v) = self.preview.embedded.as_ref() else {
            return;
        };
        if self.current_embedded().is_some() {
            return;
        }
        if v.mode == Mode::Follow && self.embedded_kind() == Some(Kind::Svg) {
            self.attach_embedded(Kind::Svg, Mode::Follow, window, cx);
        } else if v.mode != Mode::Follow
            || !self
                .tabs
                .iter()
                .any(|t| t.editor.entity_id() == v.id && Kind::for_path(&t.path) == Some(v.kind))
        {
            self.preview.embedded = None;
        }
    }

    fn copy_grid(&mut self, cx: &mut Cx) {
        if let Some(text) = self.current_embedded().and_then(|v| v.selection(cx)) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.message("Sélection copiée", false, cx);
        }
    }
}

impl Embedded {
    pub(in crate::ios) fn selection(&self, cx: &App) -> Option<String> {
        let Content::Grid(grid) = &self.content else {
            return None;
        };
        let view = grid.read(cx);
        if view.parse_error().is_some() || view.is_parsing() {
            return None;
        }
        view.table().read(cx).selected_text()
    }

    pub(super) fn panel(&self, cx: &Cx) -> gpui::Div {
        let tight = split_axis(self.viewport).is_none();
        let grid = matches!(self.content, Content::Grid(_));
        let mut selected = false;
        let title = match &self.content {
            Content::Svg(_) if self.mode == Mode::Follow => "Suivi SVG".to_owned(),
            Content::Svg(_) => "Aperçu SVG".to_owned(),
            Content::Grid(pane) => {
                let pane = pane.read(cx);
                if pane.is_parsing() || pane.parse_error().is_some() {
                    "Tableau".into()
                } else {
                    selected = pane.table().read(cx).has_selection();
                    let (rows, cols) = pane.table().read(cx).dimensions();
                    format!("Tableau · {rows} × {cols}")
                }
            }
        };
        let header = row()
            .h(px(44.))
            .flex_none()
            .pl_2()
            .gap_1()
            .bg(rgb(PANEL))
            .text_color(rgb(TEXT))
            .child(icon(if grid { "table" } else { "image" }, BLUE))
            .child(label(title))
            .when(grid, |h| {
                h.child(
                    button(
                        cx,
                        "grid-copy",
                        "copy",
                        "",
                        if selected { BLUE } else { MUTED },
                        |w, _, cx| w.copy_grid(cx),
                    )
                    .size(px(44.)),
                )
            })
            .child(
                button(
                    cx,
                    "preview-layout",
                    if tight {
                        "code"
                    } else if self.mode == Mode::Single {
                        "split"
                    } else {
                        "eye"
                    },
                    "",
                    BLUE,
                    |w, window, cx| {
                        if let Some(v) = w.preview.embedded.as_mut() {
                            if split_axis(v.viewport).is_none() {
                                if v.mode == Mode::Single {
                                    v.mode = Mode::Side;
                                }
                                w.focus(window, cx);
                            } else {
                                v.mode = if v.mode == Mode::Single {
                                    Mode::Side
                                } else {
                                    Mode::Single
                                };
                                window.focus(&v.focus, cx);
                                window.dismiss_virtual_keyboard();
                            }
                            cx.notify();
                        }
                    },
                )
                .size(px(44.)),
            )
            .child(
                button(cx, "preview-close", "close", "", TEXT, |w, window, cx| {
                    w.close_preview(window, cx)
                })
                .size(px(44.)),
            );
        let body = match &self.content {
            Content::Svg(svg) => svg.clone().into_any_element(),
            Content::Grid(pane) => pane.clone().into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .key_context("DuoPreview")
            .on_action(cx.listener(|w, _: &editor::actions::Copy, _, cx| w.copy_grid(cx)))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(body),
            )
    }
}

pub(in crate::ios) fn bind(cx: &mut App) {
    use grid::{MoveUnit::*, NavigationDirection::*};
    cx.bind_keys([
        KeyBinding::new(
            "cmd-shift-v",
            svg_preview::OpenPreview,
            Some("DuoSvg > Editor"),
        ),
        KeyBinding::new(
            "cmd-k v",
            svg_preview::OpenPreviewToTheSide,
            Some("DuoSvg > Editor"),
        ),
        KeyBinding::new("cmd-shift-v", grid::OpenPreview, Some("DuoGrid > Editor")),
        KeyBinding::new(
            "cmd-k v",
            grid::OpenPreviewToTheSide,
            Some("DuoGrid > Editor"),
        ),
        KeyBinding::new(
            "cmd-w",
            workspace::pane::CloseActiveItem::default(),
            Some("DuoPreview"),
        ),
        KeyBinding::new(
            "cmd-shift-v",
            workspace::pane::CloseActiveItem::default(),
            Some("DuoPreview"),
        ),
        KeyBinding::new(
            "escape",
            workspace::pane::CloseActiveItem::default(),
            Some("SvgPreview"),
        ),
        KeyBinding::new("escape", grid::ClearSelection, Some("TableView")),
        KeyBinding::new("cmd-c", editor::actions::Copy, Some("TableView")),
    ]);
    for (key, extend, direction, unit) in [
        ("up", "shift-up", Up, Cell),
        ("down", "shift-down", Down, Cell),
        ("left", "shift-left", Left, Cell),
        ("right", "shift-right", Right, Cell),
        ("pageup", "shift-pageup", Up, Page),
        ("pagedown", "shift-pagedown", Down, Page),
        ("home", "shift-home", Left, Edge),
        ("end", "shift-end", Right, Edge),
        ("cmd-up", "shift-cmd-up", Up, Edge),
        ("cmd-down", "shift-cmd-down", Down, Edge),
        ("cmd-left", "shift-cmd-left", Left, Edge),
        ("cmd-right", "shift-cmd-right", Right, Edge),
    ] {
        cx.bind_keys([
            KeyBinding::new(
                key,
                grid::MoveFocusedCell { direction, unit },
                Some("TableView"),
            ),
            KeyBinding::new(
                extend,
                grid::ExtendSelection { direction, unit },
                Some("TableView"),
            ),
        ]);
    }
}
