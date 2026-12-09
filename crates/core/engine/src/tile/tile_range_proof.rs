use mln_style::geometry::Point;
use mln_style::range::Range;
use mln_style::tile_id::CanonicalTileID;

use super::TileRange;

/// Any range of the pyramid down to zoom 32: its corners are tiles at its
/// deepest zoom, its rows run down, and its columns run east or, across
/// the antimeridian, wrap.
fn any_range() -> TileRange {
    let (min_zoom, max_zoom): (u8, u8) = kani::any();
    kani::assume(min_zoom <= max_zoom && max_zoom <= 32);
    let (min_x, min_y, max_x, max_y): (u32, u32, u32, u32) = kani::any();
    let dim = 1u64 << max_zoom;
    kani::assume(u64::from(min_x) < dim && u64::from(max_x) < dim);
    kani::assume(u64::from(min_y) <= u64::from(max_y) && u64::from(max_y) < dim);
    TileRange {
        range: Range::new(Point::new(min_x, min_y), Point::new(max_x, max_y)),
        zoom_range: Range::new(min_zoom, max_zoom),
    }
}

/// Any tile of the pyramid down to zoom 32.
fn any_tile() -> CanonicalTileID {
    let (z, x, y): (u8, u32, u32) = kani::any();
    kani::assume(z <= 32 && u64::from(x) < (1u64 << z) && u64::from(y) < (1u64 << z));
    CanonicalTileID::new(z, x, y)
}

/// `contains` holds a tile when the spans that `for_each_at_zoom` and
/// `count_at_zoom` go through at its zoom do, and the two column spans of
/// a wrapped range don't overlap.
#[kani::proof]
fn contains_agrees_with_the_spans_at_each_zoom() {
    let range = any_range();
    let tile = any_tile();
    let in_spans = range.spans_at_zoom(tile.z).is_some_and(|spans| {
        if let [Some(east), Some(west)] = &spans.cols {
            assert!(west.end() < east.start());
        }
        spans.cols.iter().flatten().any(|cols| cols.contains(&tile.x)) && spans.rows.contains(&tile.y)
    });
    assert!(range.contains(&tile) == in_spans);
}

/// A range that holds a tile holds its parent, down to its shallowest
/// zoom.
#[kani::proof]
fn a_range_holds_the_parents_of_its_tiles() {
    let range = any_range();
    let tile = any_tile();
    kani::assume(tile.z > range.zoom_range.min && range.contains(&tile));
    assert!(range.contains(&tile.scaled_to(tile.z - 1)));
}
