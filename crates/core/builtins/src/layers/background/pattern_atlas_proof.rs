use etagere::size2;

use super::grown;

/// Growing an atlas that a bin doesn't fit makes it strictly larger, never
/// smaller on a side, and long enough on each side for the bin, or gives up:
/// so the loop that grows it until the bin fits ends. For atlases and bins
/// whose sides are under `u16::MAX`, as an atlas that `grown` made and a
/// padded image are.
#[kani::proof]
fn a_grown_atlas_is_larger_and_fits_the_bin() {
    let (width, height, w, h): (i32, i32, i32, i32) = kani::any();
    kani::assume((1..i32::from(u16::MAX)).contains(&width) && (1..i32::from(u16::MAX)).contains(&height));
    kani::assume((1..=i32::from(u16::MAX)).contains(&w) && (1..=i32::from(u16::MAX)).contains(&h));
    let Some(grown) = grown(size2(width, height), w, h) else { return };
    assert!(grown.width >= width && grown.height >= height);
    assert!(grown.width > width || grown.height > height);
    assert!(grown.width >= w && grown.height >= h);
    assert!(grown.width < i32::from(u16::MAX) && grown.height < i32::from(u16::MAX));
}
