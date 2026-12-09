use super::{OverscaledTileID, UnwrappedTileID};

/// A column and row at any distance from the pyramid make an id in it,
/// without a panic: the row clamps to the pyramid's rows.
#[kani::proof]
fn an_unwrapped_id_is_in_the_pyramid_for_any_column_and_row() {
    let (z, x, y): (u8, i64, i64) = kani::any();
    kani::assume(z <= 32);
    let dim = 1i64 << z;
    let id = UnwrappedTileID::new(z, x, y);
    assert!(id.canonical.z == z);
    assert!(i64::from(id.canonical.x) < dim);
    assert!(i64::from(id.canonical.y) == y.clamp(0, dim - 1));
}

/// A column within the worlds that `wrap` can number splits into its world
/// and its column there.
#[kani::proof]
fn an_unwrapped_id_splits_the_column_into_its_world_and_column() {
    let (z, x): (u8, i64) = kani::any();
    kani::assume(z <= 32);
    let dim = 1i64 << z;
    kani::assume(x >= i64::from(i16::MIN) * dim && x < (i64::from(i16::MAX) + 1) * dim);
    let id = UnwrappedTileID::new(z, x, 0);
    assert!(i64::from(id.wrap) * dim + i64::from(id.canonical.x) == x);
}

/// The overscale factor is two to the number of zoom levels a tile is
/// overscaled by.
#[kani::proof]
fn the_overscale_factor_is_a_power_of_two() {
    let (overscaled_z, z): (u8, u8) = kani::any();
    kani::assume(z <= overscaled_z && overscaled_z - z < 32);
    let id =
        OverscaledTileID { overscaled_z, wrap: 0, canonical: mln_style::tile_id::CanonicalTileID { z, x: 0, y: 0 } };
    assert!(u64::from(id.overscale_factor()) == 1u64 << (overscaled_z - z));
}

/// Any id of a source whose deepest zoom is `max_z`, down to zoom 32: a
/// tile of the pyramid at its overscaled zoom or, past `max_z`, the tile at
/// `max_z` that holds it, in any world copy.
fn any_overscaled(max_z: u8) -> OverscaledTileID {
    let (overscaled_z, x, y, wrap): (u8, u32, u32, i16) = kani::any();
    kani::assume(overscaled_z <= 32);
    let z = overscaled_z.min(max_z);
    kani::assume(u64::from(x) < (1u64 << z) && u64::from(y) < (1u64 << z));
    OverscaledTileID::new(overscaled_z, wrap, mln_style::tile_id::CanonicalTileID::new(z, x, y))
}

/// Scaling an id to a shallower zoom gives an id of the same source that it
/// is a child of, in its world copy; scaling it to a deeper one overscales
/// it, the tile staying the same past its own zoom.
#[kani::proof]
fn an_overscaled_id_scales_to_its_ancestors_and_overscales() {
    let max_z: u8 = kani::any();
    let id = any_overscaled(max_z);
    let z: u8 = kani::any();
    kani::assume(z <= 32);
    let scaled = id.scaled_to(z);
    assert!(scaled.overscaled_z == z && scaled.wrap == id.wrap);
    assert!(scaled.canonical.z == z.min(id.canonical.z));
    if z < id.overscaled_z {
        assert!(id.is_child_of(&scaled));
    } else {
        assert!(scaled.canonical == id.canonical);
    }
}

/// Among the ids of one source, an id is a child of another when it is in
/// the same world copy, deeper, and scales to it.
#[kani::proof]
fn an_overscaled_id_is_a_child_of_what_it_scales_to() {
    let max_z: u8 = kani::any();
    let (child, parent) = (any_overscaled(max_z), any_overscaled(max_z));
    let scales_to = child.wrap == parent.wrap
        && parent.overscaled_z < child.overscaled_z
        && child.scaled_to(parent.overscaled_z) == parent;
    assert!(child.is_child_of(&parent) == scales_to);
}
