use super::*;
use gpui::{
    Bounds, FocusHandle, Pixels, Point, RenderImage, ScrollDelta, checkerboard, img, point,
};
use image_viewer::{self as action, viewport};
use std::sync::Arc;

pub(in crate::ios) fn supported(path: &str) -> bool {
    matches!(
        languages::suffix(path).to_ascii_lowercase().as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "tiff"
            | "tif"
            | "ico"
            | "pnm"
            | "pbm"
            | "pam"
            | "pgm"
            | "ppm"
    )
}

// A read-only viewer has no text buffer, recovery journal or save target.
pub(in crate::ios) struct Picture {
    pub(in crate::ios) path: String,
    pub(in crate::ios) data: Arc<RenderImage>,
    pub(in crate::ios) dimensions: (u32, u32),
    pub(in crate::ios) bounds: Option<Bounds<Pixels>>,
    pub(in crate::ios) zoom: f32,
    pub(in crate::ios) pan: Point<Pixels>,
    pub(in crate::ios) fitting: bool,
    touch_pan: bool,
    drag: Option<Point<Pixels>>,
    focus: FocusHandle,
    details: String,
}

impl Workspace {
    pub(in crate::ios) fn show_picture(
        &mut self,
        path: String,
        image: crate::raster::Raster,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        let data = Arc::new(RenderImage::new(image.frames));
        let id = data.id;
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        window.dismiss_virtual_keyboard();
        let (width, height) = image.dimensions;
        let size = if image.bytes < 1024 {
            format!("{} o", image.bytes)
        } else if image.bytes < 1024 * 1024 {
            format!("{:.1} Kio", image.bytes as f32 / 1024.)
        } else {
            format!("{:.1} Mio", image.bytes as f32 / (1024. * 1024.))
        };
        let details = format!("{}  ·  {width} × {height}  ·  {size}", image.format);
        if let Some(previous) = self.picture.take() {
            let _ = window.drop_image(previous.data);
        }
        self.picture = Some(Picture {
            path,
            data,
            details,
            focus,
            dimensions: image.dimensions,
            bounds: None,
            zoom: 1.,
            pan: Point::default(),
            touch_pan: false,
            drag: None,
            fitting: true,
        });
        if let Some(commands) = EditorCommands::for_window(window) {
            let owner = cx.weak_entity();
            let context = window.to_async(cx);
            commands.pinch(move |scale, x, y| {
                let _ = owner.update_in(&mut context.clone(), |w, _, cx| {
                    if let Some(image) = &mut w.picture
                        && image.data.id == id
                    {
                        image.magnify(scale as f32, Some(point(px(x as f32), px(y as f32))));
                        cx.notify();
                    }
                });
            });
        }
        cx.notify();
    }

    fn close_picture(&mut self, window: &mut Window, cx: &mut Cx) {
        if let Some(image) = self.picture.take() {
            if let Some(commands) = EditorCommands::for_window(window) {
                commands.end_pinch();
            }
            let _ = window.drop_image(image.data);
            if self.compact_panel && !self.wide_layout(window) && self.panel == Panel::Files {
                window.focus(&self.tree_focus, cx);
            } else {
                self.focus(window, cx);
            }
            cx.notify();
        }
    }

    fn transform(&mut self, cx: &mut Cx, change: impl FnOnce(&mut Picture)) {
        if let Some(image) = self.picture.as_mut() {
            change(image);
            cx.notify();
        }
    }
}

const BAR: f32 = 48.;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ios) enum Controls {
    Rail,
    Top,
    Inline,
    Bottom,
}

pub(in crate::ios) fn layout(
    size: gpui::Size<Pixels>,
    safe: gpui::Edges<Pixels>,
) -> (Controls, Bounds<Pixels>) {
    let width = (size.width - safe.left - safe.right).max(px(1.));
    let height = size.height - safe.top - safe.bottom;
    let controls = if safe.left.max(safe.right) >= px(70.) && height >= px(440.) {
        Controls::Rail
    } else if safe.top >= px(60.) && width >= px(535.) {
        Controls::Top
    } else if width >= px(580.) {
        Controls::Inline
    } else {
        Controls::Bottom
    };
    let used = if controls == Controls::Bottom {
        2. * BAR
    } else {
        BAR
    };
    (
        controls,
        Bounds::new(
            point(safe.left, safe.top + px(BAR)),
            gpui::size(width, (height - px(used)).max(px(1.))),
        ),
    )
}

impl Picture {
    fn center(&mut self, fit: bool) {
        self.touch_pan = false;
        self.drag = None;
        self.fitting = fit;
        self.pan = Point::default();
        self.zoom = if fit {
            self.bounds
                .map(|b| viewport::fit(b, self.dimensions))
                .unwrap_or(1.)
        } else {
            1.
        };
    }

    fn magnify(&mut self, factor: f32, anchor: Option<Point<Pixels>>) {
        if !factor.is_finite() || factor <= 0. {
            return;
        }
        self.touch_pan = false;
        self.fitting = false;
        (self.zoom, self.pan) = viewport::zoom_at(
            self.zoom,
            self.pan,
            self.zoom * factor,
            anchor.zip(self.bounds),
        );
    }

    fn scroll(&mut self, e: &gpui::ScrollEvent) {
        // GPUI continues a pan after finger-up. Do not let an earlier fling
        // move the image again after the user chose Fit or Actual Size.
        if e.source == gpui::ScrollSource::Touch {
            if e.touch_phase == gpui::TouchPhase::Started {
                self.touch_pan = true;
            } else if !self.touch_pan {
                return;
            }
        }
        let delta = match e.delta {
            ScrollDelta::Pixels(p) => p,
            ScrollDelta::Lines(l) => l.map(|d| px(d * viewport::SCROLL_LINE_MULTIPLIER)),
        };
        if e.modifiers.platform || e.modifiers.control {
            self.magnify(viewport::scroll_factor(delta.y.into()), Some(e.position));
        } else {
            self.fitting = false;
            self.pan += delta;
        }
    }

    fn canvas(&self, cx: &Cx) -> gpui::Div {
        let id = self.data.id;
        let mut layer = div().size_full().relative().overflow_hidden();
        if let Some(bounds) = self.bounds {
            let width = px(self.dimensions.0 as f32 * self.zoom);
            let height = px(self.dimensions.1 as f32 * self.zoom);
            layer = layer.child(
                div()
                    .absolute()
                    .left((bounds.size.width - width) / 2. + self.pan.x)
                    .top((bounds.size.height - height) / 2. + self.pan.y)
                    .w(width)
                    .h(height)
                    .bg(checkerboard(
                        cx.theme().colors().panel_background,
                        viewport::BASE_SQUARE_SIZE * self.zoom,
                    ))
                    .child(img(self.data.clone()).id(("duo-raster", id.0)).size_full()),
            );
        }
        let frame = div().flex_1().min_h_0().min_w_0().overflow_hidden();
        #[cfg(target_env = "sim")]
        let frame = workspace_smoke::locate_picture(frame);
        frame
            .on_scroll(cx.listener(|w, e, _, cx| w.transform(cx, |p| p.scroll(e))))
            .on_pinch(cx.listener(|w, e: &gpui::PinchEvent, _, cx| {
                w.transform(cx, |p| p.magnify(1. + e.delta, Some(e.position)))
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|w, e: &gpui::MouseDownEvent, _, cx| {
                    w.transform(cx, |p| p.drag = Some(e.position))
                }),
            )
            .on_mouse_move(cx.listener(|w, e: &gpui::MouseMoveEvent, _, cx| {
                if let Some(p) = w.picture.as_mut()
                    && let Some(last) = p.drag
                {
                    if e.pressed_button == Some(MouseButton::Left) {
                        p.pan += e.position - last;
                        p.fitting = false;
                        p.drag = Some(e.position);
                        cx.notify();
                    } else {
                        p.drag = None;
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|w, _, _, cx| w.transform(cx, |p| p.drag = None)),
            )
            .child(layer)
    }

    pub(super) fn render(&mut self, window: &Window, cx: &Cx) -> gpui::Div {
        let safe = window.insets().safe_area;
        // Compute before painting. Invalidations triggered during prepaint may
        // otherwise leave a static image blank until the next interaction.
        let (controls, bounds) = layout(window.viewport_size(), safe);
        let rail = controls == Controls::Rail;
        let top = controls == Controls::Top;
        let inline = controls == Controls::Inline;
        if self.bounds != Some(bounds) {
            self.bounds = Some(bounds);
            if self.fitting {
                self.center(true);
            }
        }
        let percent = format!("{:.0} %", self.zoom * 100.);
        let header = row()
            .h(px(BAR))
            .flex_none()
            .bg(rgb(TITLE))
            .px_2()
            .gap_2()
            .child(icon("image", BLUE))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(leaf(&self.path).to_owned()))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(self.details.clone()),
                    ),
            )
            .child(button(
                cx,
                "picture-close",
                "close",
                "",
                TEXT,
                |w, window, cx| w.close_picture(window, cx),
            ));
        let bar = row()
            .when(rail, |bar| {
                bar.flex_col()
                    .w(safe.left.max(safe.right))
                    .pt(px(162.))
                    .pb(px(10.))
            })
            .when(!rail, |bar| bar.h(px(BAR)))
            .when(top, |bar| bar.w(px(310.)))
            .flex_none()
            .justify_center()
            .gap_1()
            .bg(rgb(PANEL))
            .child(button(
                cx,
                "picture-minus",
                "square_minus",
                "",
                TEXT,
                |_, window, cx| window.dispatch_action(Box::new(action::ZoomOut), cx),
            ))
            .child(
                row()
                    .id("picture-percent")
                    .h(px(40.))
                    .w(px(70.))
                    .justify_center()
                    .rounded_md()
                    .active(|s| s.bg(rgb(SELECT)))
                    .child(percent)
                    .on_click(cx.listener(|_, _, window, cx| {
                        window.dispatch_action(Box::new(action::ResetZoom), cx)
                    })),
            )
            .child(button(
                cx,
                "picture-plus",
                "square_plus",
                "",
                TEXT,
                |_, window, cx| window.dispatch_action(Box::new(action::ZoomIn), cx),
            ))
            .child(
                div()
                    .bg(rgb(TITLE))
                    .when(rail, |d| d.w(px(30.)).h(px(1.)).my_1())
                    .when(!rail, |d| d.w(px(1.)).h(px(18.)).mx_1()),
            )
            .child(button(
                cx,
                "picture-fit",
                "",
                "Ajuster",
                if self.fitting { BLUE } else { TEXT },
                |_, window, cx| window.dispatch_action(Box::new(action::FitToView), cx),
            ));
        #[cfg(target_env = "sim")]
        let bar = workspace_smoke::locate_picture_bar(bar);
        let content = div().flex().flex_col().min_h_0().min_w_0().flex_1();
        let body = if rail {
            let main = content.child(header).child(self.canvas(cx));
            let row = div().size_full().flex();
            if safe.left > safe.right {
                row.pr(safe.right).child(bar).child(main)
            } else {
                row.pl(safe.left).child(main).child(bar)
            }
        } else if top {
            content
                .child(row().h(safe.top).flex_none().pl_4().child(bar))
                .child(header)
                .child(self.canvas(cx))
        } else if inline {
            content
                .child(
                    row()
                        .flex_none()
                        .bg(rgb(PANEL))
                        .child(header.flex_1().min_w_0())
                        .child(bar),
                )
                .child(self.canvas(cx))
        } else {
            content.child(header).child(self.canvas(cx)).child(bar)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(!rail, |root| root.pl(safe.left).pr(safe.right))
            .when(!top, |root| root.pt(safe.top))
            .pb(safe.bottom)
            .bg(rgb(LINE))
            .text_color(rgb(TEXT))
            .text_size(px(14.))
            .track_focus(&self.focus)
            .key_context("ImageViewer")
            .on_action(cx.listener(|w, _: &action::ZoomIn, _, cx| {
                w.transform(cx, |p| p.magnify(viewport::ZOOM_STEP, None))
            }))
            .on_action(cx.listener(|w, _: &action::ZoomOut, _, cx| {
                w.transform(cx, |p| p.magnify(1. / viewport::ZOOM_STEP, None))
            }))
            .on_action(
                cx.listener(|w, _: &action::FitToView, _, cx| w.transform(cx, |p| p.center(true))),
            )
            .on_action(
                cx.listener(|w, _: &action::ResetZoom, _, cx| w.transform(cx, |p| p.center(false))),
            )
            .on_action(cx.listener(|w, _: &action::ZoomToActualSize, _, cx| {
                w.transform(cx, |p| p.center(false))
            }))
            .on_action(
                cx.listener(|w, _: &workspace::pane::CloseActiveItem, window, cx| {
                    w.close_picture(window, cx)
                }),
            )
            .on_back_gesture(cx.listener(|w, _, window, cx| w.close_picture(window, cx)))
            .child(body)
    }
}
