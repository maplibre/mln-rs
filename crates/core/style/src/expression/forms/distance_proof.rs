use super::*;

/// Any range of indices of a slice, including an invalid one that ends
/// before it starts.
fn any_range() -> IndexRange {
    let range: IndexRange = kani::any();
    kani::assume(range.1 < isize::MAX as usize);
    range
}

/// A range of points splits into two that are each smaller, sizes within one
/// of each other, and that together hold each of its points once. One of a
/// single point stays whole, and an invalid one splits into nothing.
#[kani::proof]
fn split_range_of_points_halves_it() {
    let range = any_range();
    match split_range(&range, false) {
        (None, None) => assert!(range.0 > range.1),
        (Some(whole), None) => assert!(whole == range && range.0 == range.1),
        (Some(a), Some(b)) => {
            let size = range.1 - range.0 + 1;
            assert!(a.0 == range.0 && a.0 <= a.1 && a.1 + 1 == b.0 && b.0 <= b.1 && b.1 == range.1);
            let (size_a, size_b) = (a.1 - a.0 + 1, b.1 - b.0 + 1);
            assert!(size_a < size && size_b < size && size_a.abs_diff(size_b) <= 1);
        }
        (None, Some(_)) => unreachable!(),
    }
}

/// A line's range of points splits into two that are each smaller, sizes
/// within one of each other, and that share the point where they meet, so
/// that each segment of the line is in one of them. A line of one segment
/// stays whole, and an invalid range splits into nothing.
#[kani::proof]
fn split_range_of_a_line_halves_it_at_a_shared_point() {
    let range = any_range();
    // A line has at least one segment.
    kani::assume(range.0 > range.1 || range.0 < range.1);
    match split_range(&range, true) {
        (None, None) => assert!(range.0 > range.1),
        (Some(whole), None) => assert!(whole == range && range.0 + 1 == range.1),
        (Some(a), Some(b)) => {
            let size = range.1 - range.0 + 1;
            assert!(a.0 == range.0 && a.0 < a.1 && a.1 == b.0 && b.0 < b.1 && b.1 == range.1);
            let (size_a, size_b) = (a.1 - a.0 + 1, b.1 - b.0 + 1);
            assert!(size_a < size && size_b < size && size_a.abs_diff(size_b) <= 1);
        }
        (None, Some(_)) => unreachable!(),
    }
}
