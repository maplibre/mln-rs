use mln_style::range::Range;

use super::zooms_between;

/// The zooms between any two zoom levels, of any tileset's zoom range, are
/// those that lie in both: none when either range is empty or they don't
/// meet.
#[kani::proof]
fn the_zooms_between_two_levels_are_those_of_the_tileset_there() {
    let (min_z, max_z, tileset_min, tileset_max, z): (i32, i32, u8, u8, u8) = kani::any();
    let zooms = zooms_between(min_z, max_z, Range::new(tileset_min, tileset_max));
    let z_wide = i32::from(z);
    let in_both = min_z <= z_wide && z_wide <= max_z && tileset_min <= z && z <= tileset_max;
    assert!((zooms.min <= z && z <= zooms.max) == in_both);
}
