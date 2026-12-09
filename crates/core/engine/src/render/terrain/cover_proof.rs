use mln_style::range::Range;

use super::dem_zoom;

/// A tile reads the DEM a zoom coarser than its own, or at the DEM's
/// nearest zoom to that, but never a DEM tile deeper than itself or out of
/// the DEM's zooms, and reads one wherever such a zoom exists.
#[kani::proof]
fn a_tile_reads_the_dem_at_the_nearest_zoom_above_it() {
    let (z, min, max): (u8, u8, u8) = kani::any();
    let wanted = i32::from(z) - 1;
    match dem_zoom(z, Range::new(min, max)) {
        Some(zoom) => {
            assert!(min <= zoom && zoom <= max && zoom <= z);
            // No zoom of the DEM's, at most the tile's, is nearer `wanted`.
            let distance = |at: u8| (i32::from(at) - wanted.max(0)).abs();
            let other: u8 = kani::any();
            kani::assume(min <= other && other <= max && other <= z);
            assert!(distance(zoom) <= distance(other));
        }
        None => assert!(min > max || min > z),
    }
}
