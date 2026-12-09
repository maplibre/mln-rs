use super::*;

/// A doubled position halves back, as the shaders' `floor(v * 0.5)` does,
/// to its coordinate clamped to the 15 bits it holds, and keeps its flag in
/// the low bit.
#[kani::proof]
fn a_doubled_position_halves_back_to_its_coordinate_and_flag() {
    let (coordinate, flag): (i16, bool) = kani::any();
    let doubled = i32::from(doubled_with_flag(coordinate, flag));
    assert!(doubled.div_euclid(2) == i32::from(coordinate).clamp(-(1 << 14), (1 << 14) - 1));
    assert!((doubled.rem_euclid(2) == 1) == flag);
}
