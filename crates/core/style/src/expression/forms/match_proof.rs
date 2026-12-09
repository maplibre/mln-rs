use super::*;

/// A number selects an integer label only when it is that integer exactly:
/// not one that it rounds or saturates to.
#[kani::proof]
fn a_number_selects_only_the_integer_it_equals() {
    let numeric: f64 = kani::any();
    if let Some(label) = int_label(numeric) {
        // Exact in `i128`, where `i64::MAX` doesn't round to 2^63.
        assert!(numeric as i128 == i128::from(label) && numeric.fract() == 0.0);
    }
}

/// Every integer label that a number can equal exactly, the safe integers
/// that parsing accepts among them, is selected by that number.
#[kani::proof]
fn an_integer_label_is_selected_by_its_number() {
    let label: i64 = kani::any();
    kani::assume((label as f64) as i128 == i128::from(label));
    assert!(int_label(label as f64) == Some(label));
}
