use super::{clamp_f64, fmax, fmaxf, fmin, fminf};

/// `fmin` and `fmax` give one of their operands: a number over NaN, the
/// lesser or greater of two numbers, and `a` when the two compare equal.
#[kani::proof]
fn fmin_and_fmax_skip_nan_and_keep_the_first_of_equals() {
    let (a, b): (f64, f64) = kani::any();
    let (min, max) = (fmin(a, b), fmax(a, b));
    if a.is_nan() {
        assert!(min.to_bits() == b.to_bits() && max.to_bits() == b.to_bits());
    } else if b.is_nan() || a == b {
        assert!(min.to_bits() == a.to_bits() && max.to_bits() == a.to_bits());
    } else {
        assert!(min == if a < b { a } else { b });
        assert!(max == if a < b { b } else { a });
    }
}

/// The `f32` minimum and maximum do as the `f64` ones do.
#[kani::proof]
fn fminf_and_fmaxf_agree_with_fmin_and_fmax() {
    let (a, b): (f32, f32) = kani::any();
    assert!(f64::from(fminf(a, b)).to_bits() == fmin(f64::from(a), f64::from(b)).to_bits());
    assert!(f64::from(fmaxf(a, b)).to_bits() == fmax(f64::from(a), f64::from(b)).to_bits());
}

/// A clamp to a range of numbers keeps a value in it, takes one past
/// either end to that end, and takes NaN to the top.
#[kani::proof]
fn clamp_keeps_a_value_in_the_range_and_takes_others_to_an_end() {
    let (value, min, max): (f64, f64, f64) = kani::any();
    kani::assume(min <= max);
    let clamped = clamp_f64(value, min, max);
    if value.is_nan() || value > max {
        assert!(clamped == max);
    } else if value < min {
        assert!(clamped == min);
    } else {
        assert!(clamped == value);
    }
}
