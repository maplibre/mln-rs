use mln_style::tile_id::CanonicalTileID;

use super::{Offset, neighbor};
use crate::tile::OverscaledTileID;

/// Any tile of the pyramid down to zoom 32, in any world copy, at any
/// overscaled zoom from its own.
fn any_tile() -> OverscaledTileID {
    let (z, x, y): (u8, u32, u32) = kani::any();
    kani::assume(z <= 32 && u64::from(x) < (1u64 << z) && u64::from(y) < (1u64 << z));
    let (overscaled_z, wrap): (u8, i16) = kani::any();
    kani::assume(overscaled_z >= z);
    OverscaledTileID::new(overscaled_z, wrap, CanonicalTileID::new(z, x, y))
}

/// A tile's position across the world copies: its column counted from
/// the first world's west edge, and its row.
fn position(id: &OverscaledTileID) -> (i64, i64) {
    let dim = 1i64 << id.canonical.z;
    (i64::from(id.wrap) * dim + i64::from(id.canonical.x), i64::from(id.canonical.y))
}

/// A tile's neighbour at each offset is the tile of the pyramid at its zoom
/// that lies there, across the antimeridian in the next world copy. Rows
/// past the pyramid's have none, and at zoom 0 the tile has none east or
/// west. For world copies within `i16`'s range.
#[kani::proof]
fn a_neighbour_is_the_tile_at_its_offset() {
    let id = any_tile();
    kani::assume(id.wrap > i16::MIN && id.wrap < i16::MAX);
    let offset = Offset { dx: kani::any(), dy: kani::any() };
    kani::assume(offset != Offset { dx: 0, dy: 0 } && (-1..=1).contains(&offset.dx) && (-1..=1).contains(&offset.dy));
    let dim = 1i64 << id.canonical.z;
    let (x, y) = position(&id);
    let ny = y + i64::from(offset.dy);
    let exists = (0..dim).contains(&ny) && (offset.dx == 0 || dim > 1);
    match neighbor(&id, offset) {
        Some(neighbor) => {
            assert!(exists);
            assert!(neighbor.overscaled_z == id.overscaled_z && neighbor.canonical.z == id.canonical.z);
            assert!(i64::from(neighbor.canonical.x) < dim);
            assert!(position(&neighbor) == (x + i64::from(offset.dx), ny));
        }
        None => assert!(!exists),
    }
}
