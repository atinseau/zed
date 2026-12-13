//! Viewport calculations shared by the desktop and mobile image viewers.
use gpui::{Bounds, Pixels, Point, point};

pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 20.0;
pub const ZOOM_STEP: f32 = 1.1;
pub const SCROLL_LINE_MULTIPLIER: f32 = 20.0;
pub const BASE_SQUARE_SIZE: f32 = 32.0;

/// Opening or fitting never enlarges a small image.
pub fn fit(bounds: Bounds<Pixels>, (width, height): (u32, u32)) -> f32 {
    let x = f32::from(bounds.size.width) / width as f32;
    let y = f32::from(bounds.size.height) / height as f32;
    x.min(y).min(1.0)
}

pub fn scroll_factor(delta: f32) -> f32 {
    let factor = 1.0 + delta.abs() * 0.01;
    if delta > 0.0 { factor } else { 1.0 / factor }
}

/// Preserve the point under a pinch or wheel gesture, relative to the center of the view.
pub fn zoom_at(
    old_zoom: f32,
    mut pan: Point<Pixels>,
    new_zoom: f32,
    anchor: Option<(Point<Pixels>, Bounds<Pixels>)>,
) -> (f32, Point<Pixels>) {
    let zoom = new_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    if let Some((center, bounds)) = anchor.filter(|_| old_zoom > 0.) {
        let relative = point(
            center.x - bounds.origin.x - bounds.size.width / 2.0,
            center.y - bounds.origin.y - bounds.size.height / 2.0,
        );
        pan += (relative - pan) * (1.0 - zoom / old_zoom);
    }
    (zoom, pan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{px, size};

    #[test]
    fn fit_handles_rotation_and_small_images() {
        for (w, h, expected) in [
            (340., 510., 0.34),
            (660., 212., 0.424),
            (570., 767., 0.57),
            (855., 490., 0.855),
        ] {
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(w), px(h)));
            assert_eq!(fit(bounds, (1000, 500)), expected);
            assert_eq!(fit(bounds, (64, 64)), 1.0);
        }
    }

    #[test]
    fn pinch_preserves_anchor_with_offset_and_clamps() {
        let bounds = Bounds::new(point(px(20.), px(30.)), size(px(400.), px(300.)));
        let anchor = Some((point(px(300.), px(190.)), bounds));
        let pan = point(px(10.), px(-10.));
        let (zoom, offset) = zoom_at(1., pan, 2., anchor);
        assert_eq!(offset, point(px(-60.), px(-30.)));
        assert_eq!(zoom_at(zoom, offset, 1., anchor), (1., pan));
        assert_eq!(zoom_at(1., pan, 25., None), (20., pan));
        assert_eq!(zoom_at(1., pan, 0., None), (0.1, pan));
        assert_eq!(scroll_factor(50.) * scroll_factor(-50.), 1.);
    }
}
