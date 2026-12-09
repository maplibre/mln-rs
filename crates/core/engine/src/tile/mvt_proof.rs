use super::zigzag;

/// Every `i32` reads back from its zigzag encoding, `2n` for `n >= 0` and
/// `-2n - 1` for `n < 0`.
#[kani::proof]
fn zigzag_reads_back_every_i32() {
    let n: i32 = kani::any();
    let encoded = if n >= 0 { 2 * i64::from(n) } else { -2 * i64::from(n) - 1 };
    assert!(zigzag(encoded as u32) == n);
}
