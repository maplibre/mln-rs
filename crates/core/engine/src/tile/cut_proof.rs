use mln_style::constants::EXTENT;
use mln_style::tile_id::CanonicalTileID;

use super::{Bounds, Cut};

/// Any tile of the pyramid down to zoom 32.
fn any_tile() -> CanonicalTileID {
    let (z, x, y): (u8, u32, u32) = kani::any();
    kani::assume(z <= 32 && u64::from(x) < (1u64 << z) && u64::from(y) < (1u64 << z));
    CanonicalTileID::new(z, x, y)
}

/// A tile deeper than zoom `z` is the cut's column and row among the
/// tiles its ancestor at `z` holds; a tile at `z` or above has no cut.
#[kani::proof]
fn a_cut_places_a_tile_in_its_ancestor() {
    let tile = any_tile();
    let z: u8 = kani::any();
    match Cut::of(&tile, z) {
        None => assert!(tile.z <= z),
        Some(cut) => {
            assert!(tile.z > z && cut.dz == tile.z - z);
            let side = 1u64 << cut.dz;
            assert!(u64::from(cut.x) < side && u64::from(cut.y) < side);
            let ancestor = tile.scaled_to(z);
            assert!(u64::from(tile.x) == u64::from(ancestor.x) * side + u64::from(cut.x));
            assert!(u64::from(tile.y) == u64::from(ancestor.y) * side + u64::from(cut.y));
        }
    }
}

/// A cut's reach is the least box of whole units of its ancestor that
/// holds the cut tile and `buffer` of the cut tile's units around it, for
/// a buffer up to a million tiles.
#[kani::proof]
fn a_cut_reaches_its_tile_and_buffer_in_whole_units() {
    let tile = any_tile();
    kani::assume(tile.z > 0);
    let Some(cut) = Cut::of(&tile, 0) else { unreachable!() };
    let buffer: i64 = kani::any();
    kani::assume((0..=i64::from(EXTENT) << 20).contains(&buffer));
    let Bounds { min, max } = cut.reach(buffer);
    let extent = i128::from(EXTENT);
    for (axis, at) in [cut.x, cut.y].into_iter().enumerate() {
        let start = i128::from(at) * extent - i128::from(buffer);
        let end = (i128::from(at) + 1) * extent + i128::from(buffer);
        let (min, max) = (i128::from(min[axis]), i128::from(max[axis]));
        assert!(min << cut.dz <= start && start < (min + 1) << cut.dz);
        assert!(max << cut.dz >= end && end > (max - 1) << cut.dz);
    }
}
