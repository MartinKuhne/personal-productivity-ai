//! Unit tests for [`sticky_scroll`](super) — pure scrollbar geometry clamping,
//! thumb drag math, and vertical sticky positioning when the bottom of a wide
//! table extends below the viewport.

use super::*;
use iced::{Point, Rectangle, Size};

#[test]
fn test_scrollbar_geometry_returns_none_when_content_fits() {
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(400.0, 300.0));
    let viewport = Rectangle::new(Point::ORIGIN, Size::new(400.0, 300.0));
    assert!(scrollbar_geometry(bounds, 400.0, 0.0, viewport).is_none());
    assert!(scrollbar_geometry(bounds, 350.0, 0.0, viewport).is_none());
}

#[test]
fn test_scrollbar_geometry_docks_at_bottom_when_table_fits_vertically() {
    let bounds = Rectangle::new(Point::new(10.0, 20.0), Size::new(400.0, 200.0));
    let viewport = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));

    let geom = scrollbar_geometry(bounds, 800.0, 0.0, viewport).expect("overflowing width");
    assert_eq!(geom.track.x, 10.0);
    assert_eq!(geom.track.width, 400.0);
    assert_eq!(geom.track.height, SCROLLBAR_HEIGHT);
    assert_eq!(
        geom.track.y,
        20.0 + 200.0 - SCROLLBAR_HEIGHT,
        "when bottom of table is visible, track docks at bottom of table bounds"
    );
    assert_eq!(
        geom.thumb.x,
        10.0 + SCROLLBAR_THUMB_INSET,
        "offset 0 places thumb at left edge"
    );
}

#[test]
fn test_scrollbar_geometry_sticks_to_viewport_bottom_when_table_bottom_is_offscreen() {
    // Table spans y = 50..850 (800px tall), viewport shows y = 0..300.
    let bounds = Rectangle::new(Point::new(20.0, 50.0), Size::new(400.0, 800.0));
    let viewport = Rectangle::new(Point::ORIGIN, Size::new(500.0, 300.0));

    let geom = scrollbar_geometry(bounds, 900.0, 0.0, viewport).expect("sticky scrollbar");
    assert_eq!(
        geom.track.y,
        300.0 - SCROLLBAR_HEIGHT,
        "track must pin to bottom of visible viewport when table bottom is below fold"
    );

    // As user scrolls vertically down to y = 400..700 (still above table bottom 850):
    let scrolled_vp = Rectangle::new(Point::new(0.0, 400.0), Size::new(500.0, 300.0));
    let mid = scrollbar_geometry(bounds, 900.0, 0.0, scrolled_vp).expect("sticky mid-scroll");
    assert_eq!(mid.track.y, 700.0 - SCROLLBAR_HEIGHT);

    // Once user scrolls to the bottom (y = 600..900, past table bottom 850):
    let bottom_vp = Rectangle::new(Point::new(0.0, 600.0), Size::new(500.0, 300.0));
    let docked = scrollbar_geometry(bounds, 900.0, 0.0, bottom_vp).expect("docked at bottom");
    assert_eq!(docked.track.y, 850.0 - SCROLLBAR_HEIGHT);
}

#[test]
fn test_scrollbar_geometry_returns_none_when_table_is_completely_offscreen() {
    let bounds = Rectangle::new(Point::new(0.0, 600.0), Size::new(400.0, 300.0));
    let viewport = Rectangle::new(Point::ORIGIN, Size::new(400.0, 500.0));
    assert!(scrollbar_geometry(bounds, 800.0, 0.0, viewport).is_none());
}

#[test]
fn test_scrollbar_geometry_enforces_minimum_thumb_width() {
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(300.0, 200.0));
    let viewport = bounds;
    // Extreme 100x overflow would otherwise shrink thumb below 3px.
    let geom = scrollbar_geometry(bounds, 30_000.0, 0.0, viewport).expect("extreme overflow");
    assert_eq!(geom.thumb.width, SCROLLBAR_MIN_THUMB_WIDTH);
}

#[test]
fn test_offset_for_thumb_drag_round_trips_and_clamps() {
    let bounds = Rectangle::new(Point::new(10.0, 0.0), Size::new(400.0, 200.0));
    let content_width = 1000.0;
    let max_offset = content_width - bounds.width;

    // Start at offset 0.
    let g0 = scrollbar_geometry(bounds, content_width, 0.0, bounds).unwrap();
    let at_start = offset_for_thumb_drag(g0.thumb.x, 0.0, g0.track, g0.thumb.width, content_width);
    assert!((at_start - 0.0).abs() < 1e-4);

    // Halfway offset.
    let g_mid = scrollbar_geometry(bounds, content_width, max_offset / 2.0, bounds).unwrap();
    let at_mid = offset_for_thumb_drag(
        g_mid.thumb.x,
        0.0,
        g_mid.track,
        g_mid.thumb.width,
        content_width,
    );
    assert!((at_mid - max_offset / 2.0).abs() < 1e-3);

    // Dragging past right edge clamps to max_offset.
    let past_right = offset_for_thumb_drag(9999.0, 0.0, g0.track, g0.thumb.width, content_width);
    assert!((past_right - max_offset).abs() < 1e-4);

    // Dragging past left edge clamps to 0.0.
    let past_left = offset_for_thumb_drag(-500.0, 0.0, g0.track, g0.thumb.width, content_width);
    assert_eq!(past_left, 0.0);
}

#[test]
fn test_clamped_offset_sanitises_non_finite_and_negative_inputs() {
    assert_eq!(clamped_offset(f32::NAN, 400.0, 800.0), 0.0);
    assert_eq!(clamped_offset(f32::INFINITY, 400.0, 800.0), 0.0);
    assert_eq!(clamped_offset(-50.0, 400.0, 800.0), 0.0);
    assert_eq!(clamped_offset(600.0, 400.0, 800.0), 400.0);
    assert_eq!(clamped_offset(100.0, 800.0, 400.0), 0.0);
}
