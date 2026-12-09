use super::*;

/// The size a shader reads back from a packed one, in 1/128 pixels: the
/// size rounded down to them, at most 255 pixels, and 0 for a size under
/// zero or NaN.
fn expected_packed(size: f32) -> u16 {
    if !(size > 0.0) {
        0
    } else if size >= 255.0 {
        255 * 128
    } else {
        let packed = (size * 128.0) as u16;
        // Rounded down: the packed size is the most 1/128 pixels the size holds.
        assert!(f32::from(packed) <= size * 128.0 && size * 128.0 < f32::from(packed) + 1.0);
        packed
    }
}

/// A symbol's packed sizes read back, as the shaders read them, to each
/// size in 1/128 pixels, clamped to what the 16 bits hold, and the least
/// one's SDF flag, whatever the sizes.
#[kani::proof]
fn packed_sizes_read_back_to_the_sizes_and_the_sdf_flag() {
    let (min, max, is_sdf): (f32, f32, bool) = kani::any();
    let [packed_min, packed_max] = packed_sizes(Range::new(min, max), is_sdf);
    // The shader's `floor(a.x * 0.5)`, and `a.x - 2 * floor(a.x * 0.5)`.
    assert!(packed_min / 2 == expected_packed(min));
    assert!((packed_min % 2 == 1) == is_sdf);
    assert!(packed_max == expected_packed(max));
}

/// A packed fade opacity of any opacity from 0 to 1 is a whole number that
/// an `f32` holds exactly; it reads back, as the shaders read it, to its
/// placed flag in the low bit and the opacity rounded down to 127ths above
/// it; and it is zero, which [`Buffer::has_visible_vertices`] takes for a
/// hidden symbol, only for an unplaced symbol under 1/127 opaque.
#[kani::proof]
fn a_packed_opacity_reads_back_to_its_flag_and_127ths() {
    let (placed, opacity): (bool, f32) = kani::any();
    kani::assume((0.0..=1.0).contains(&opacity));
    let [packed] = SymbolBucket::opacity_attributes(placed, opacity).a1;
    let whole = packed as u32;
    assert!(whole as f32 == packed);
    // The shader's `i32(packed) / 2`, and `packed mod 2`.
    let steps = whole / 2;
    assert!(steps <= 127);
    assert!(steps as f32 <= opacity * 127.0 && opacity * 127.0 < steps as f32 + 1.0);
    assert!((whole % 2 == 1) == placed);
    assert!((packed == 0.0) == (!placed && opacity * 127.0 < 1.0));
}
