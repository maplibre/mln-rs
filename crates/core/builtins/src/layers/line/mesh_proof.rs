use super::*;

/// A distance reads back from its two bytes, as the shaders read it,
/// `floor(low / 4) + high * 64`, clamped to the 14 bits they hold.
#[kani::proof]
fn a_packed_distance_reads_back_clamped_to_its_bits() {
    let distance: u32 = kani::any();
    let [low, high] = packed_distance(distance);
    assert!(u32::from(low) / 4 + u32::from(high) * 64 == distance.min((1 << 14) - 1));
}
