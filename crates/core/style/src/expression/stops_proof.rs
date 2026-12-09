use super::*;

/// Up to four keys in strictly ascending order, as `Stops` holds them: a
/// single key may be NaN.
fn any_keys() -> ([f64; 4], usize) {
    let keys: [f64; 4] = kani::any();
    let len: usize = kani::any();
    kani::assume(1 <= len && len <= keys.len());
    let mut i = 1;
    while i < len {
        kani::assume(keys[i - 1] < keys[i]);
        i += 1;
    }
    (keys, len)
}

/// The covering range runs from the last key at or below `lower` to the
/// first at or above `upper`, or the key at the end where there is none, for
/// any `lower` and `upper` that aren't NaN.
#[kani::proof]
#[kani::unwind(5)]
fn covering_keys_are_the_nearest_outside_the_interval() {
    let (keys, len) = any_keys();
    let keys = &keys[..len];
    let (lower, upper): (f64, f64) = kani::any();
    kani::assume(!lower.is_nan() && !upper.is_nan());
    let range = covering_keys(keys, lower, upper);

    let mut min = keys[0];
    let mut max = keys[len - 1];
    let mut found_max = false;
    let mut i = 0;
    while i < len {
        if keys[i] <= lower {
            min = keys[i];
        }
        if !found_max && keys[i] >= upper {
            max = keys[i];
            found_max = true;
        }
        i += 1;
    }
    assert!(range.min.to_bits() == min.to_bits() && range.max.to_bits() == max.to_bits());
}
