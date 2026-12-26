//! Tests for the pictures of the tray icon.

use super::*;
use std::collections::HashSet;

/// The colour at (`x`, `y`) of a 64 x 64 picture, whatever its size is.
fn pixel(icon: &Image<'_>, x: u32, y: u32) -> [u8; 4] {
    let (x, y) = (x * icon.width() / 64, y * icon.height() / 64);
    let at = ((y * icon.width() + x) * 4) as usize;
    icon.rgba()[at..at + 4].try_into().unwrap()
}

#[test]
fn every_tray_icon_is_the_orange_forager_icon() {
    const ORANGE: [u8; 4] = [0xf5, 0x9e, 0x0b, 0xff];
    for kind in StatusKind::ALL {
        let icon = icon(kind);
        assert_eq!(icon.width(), icon.height(), "{kind:?}");
        assert_eq!(pixel(&icon, 32, 6), ORANGE, "{kind:?}: the top");
        assert_eq!(pixel(&icon, 50, 47), ORANGE, "{kind:?}: the lower right");
        assert_eq!(pixel(&icon, 1, 1)[3], 0, "{kind:?}: the corner is clear");
    }
}

#[test]
fn the_tray_icons_differ_in_shape_not_only_in_colour() {
    // Only the badge's white marks count, so this holds for someone who
    // cannot tell the colours apart.
    let marks = |kind| -> Vec<bool> {
        icon(kind).rgba().chunks(4).map(|p| p == [255, 255, 255, 255]).collect()
    };
    let shapes: HashSet<Vec<bool>> = StatusKind::ALL.into_iter().map(marks).collect();
    assert_eq!(shapes.len(), StatusKind::ALL.len());
}
