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
