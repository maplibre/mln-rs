use std::cmp::Ordering;

use super::compare_sort_keys;

/// The order of sort keys is a total order, with NaN first and the zeros
/// equal, that orders the other keys by their values.
#[kani::proof]
fn sort_keys_are_totally_ordered_with_nan_first() {
    let (a, b, c): (f32, f32, f32) = kani::any();
    assert!(compare_sort_keys(a, b) == compare_sort_keys(b, a).reverse());
    if compare_sort_keys(a, b) != Ordering::Greater && compare_sort_keys(b, c) != Ordering::Greater {
        assert!(compare_sort_keys(a, c) != Ordering::Greater);
    }
    let expected = match (a.is_nan(), b.is_nan()) {
        (true, true) => Some(Ordering::Equal),
        (true, false) => Some(Ordering::Less),
        (false, true) => Some(Ordering::Greater),
        (false, false) => a.partial_cmp(&b),
    };
    assert!(Some(compare_sort_keys(a, b)) == expected);
}
