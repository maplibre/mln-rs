use mln_style::tile_id::CanonicalTileID;

use super::{TILE_BOUNDS, overlaps};
use crate::tile::UnwrappedTileID;

/// Any tile of the pyramid, in any world copy.
fn any_tile() -> UnwrappedTileID {
    let (wrap, z, x, y): (i16, u8, u32, u32) = kani::any();
    kani::assume(z <= 32);
    kani::assume(u64::from(x) < (1u64 << z));
    kani::assume(u64::from(y) < (1u64 << z));
    UnwrappedTileID::with_wrap(wrap, CanonicalTileID::new(z, x, y))
}

/// A whole tile overlaps itself, its ancestors and its descendants, in its
/// own world copy, and no other tile: tiles of the pyramid nest or are
/// apart.
#[kani::proof]
fn a_whole_tile_overlaps_the_tiles_it_nests_with() {
    let (tile, other) = (any_tile(), any_tile());
    let nested = tile == other || tile.is_child_of(&other) || other.is_child_of(&tile);
    assert!(overlaps(&tile, TILE_BOUNDS, &other) == nested);
}

/// A box of any size, in a tile of any zoom, is or isn't over any other
/// tile, without overflowing.
#[kani::proof]
fn any_box_overlaps_or_not_without_overflow() {
    let (tile, other) = (any_tile(), any_tile());
    let bounds: [i32; 4] = kani::any();
    let _ = overlaps(&tile, bounds, &other);
}
