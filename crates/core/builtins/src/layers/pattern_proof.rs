use super::{pixels, split};

/// A tile's corner, `tiles` tiles of its zoom from the origin, is that many
/// tiles of 2^9 pixels at its own zoom, doubled for each zoom past it: here
/// for any tile of the pyramid in any world copy (`|tiles| < 2^48`), seen
/// at any zoom up to 32.
#[kani::proof]
fn a_tiles_corner_in_pixels_is_exact() {
    let (tiles, z, int_zoom): (i64, u8, u8) = kani::any();
    kani::assume(z <= 32 && int_zoom <= 32);
    kani::assume(tiles.unsigned_abs() < 1 << 48);
    let expected = if u32::from(int_zoom) + 9 < u32::from(z) {
        // Less than a pixel a tile.
        0
    } else {
        (i128::from(tiles) << (9 + int_zoom)) >> z
    };
    let pixels = pixels(tiles, z, int_zoom);
    if let Ok(expected) = i64::try_from(expected) {
        assert!(pixels == expected);
    } else {
        assert!(pixels == if tiles < 0 { i64::MIN } else { i64::MAX });
    }
}

/// Pixels split into a `lower` part in `[0, 2^16)` and an `upper` one that
/// join back to them exactly in `f32`s, within 2^40 pixels of the origin.
#[kani::proof]
fn a_split_joins_back_to_its_pixels() {
    let pixels: i64 = kani::any();
    let (upper, lower) = split(pixels);
    assert!((0.0..65536.0).contains(&lower));
    if pixels.unsigned_abs() < 1 << 40 {
        assert!(i128::from(upper as i64) * 65536 + i128::from(lower as i64) == i128::from(pixels));
    }
}
