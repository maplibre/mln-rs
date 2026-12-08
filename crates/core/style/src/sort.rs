//! Stable sorts that share one compiled sort algorithm.
//!
//! Each `[T]::sort_by` with its own element type or closure compiles its own
//! copy of the standard library's sort, several KiB of Wasm each. These sort
//! a list of indices through one compact bottom-up merge sort, comparing
//! through a `dyn` closure, and then move the elements into place. Sorts of up
//! to 128 elements allocate nothing.

use std::cmp::Ordering;

/// Sorts `v` in ascending order, keeping equal elements in their order.
pub fn sort<T: Ord>(v: &mut [T]) {
    sort_by(v, Ord::cmp);
}

/// Sorts `v` by `compare`, keeping equal elements in their order, as
/// `[T]::sort_by` does (module docs).
pub fn sort_by<T>(v: &mut [T], compare: impl FnMut(&T, &T) -> Ordering) {
    #[cfg(not(target_family = "wasm"))]
    {
        v.sort_by(compare);
    }
    #[cfg(target_family = "wasm")]
    {
        if v.len() < 2 {
            return;
        }
        let mut compare = compare;
        let mut order = sorted_order_dyn(v.len(), &mut |a, b| compare(&v[a], &v[b]));
        permute_bytes(v.as_mut_ptr().cast::<u8>(), size_of::<T>(), &mut order);
    }
}

#[cfg(target_family = "wasm")]
#[inline(never)]
fn sorted_order_dyn(len: usize, compare: &mut dyn FnMut(usize, usize) -> Ordering) -> Vec<usize> {
    let mut order: Vec<usize> = (0..len).collect();
    sort_indices_dyn(&mut order, compare);
    order
}

/// Applies the permutation `order` in place to a slice of `order.len()`
/// elements of `elem_size` bytes starting at `base`.
///
/// Safety invariant for callers: `base` must point to `order.len()` validly
/// initialized, exclusively owned elements of `elem_size` bytes each, and
/// `order` must be a permutation of `0..order.len()`.
#[cfg(target_family = "wasm")]
#[inline(never)]
#[expect(unsafe_code, reason = "element-size-erased in-place permutation avoids monomorphizing slice::swap per sort")]
fn permute_bytes(base: *mut u8, elem_size: usize, order: &mut [usize]) {
    if elem_size == 0 {
        return;
    }
    for start in 0..order.len() {
        let mut place = start;
        loop {
            let from = order[place];
            order[place] = place;
            if from == start {
                break;
            }
            if place != from {
                // SAFETY: `order` is a permutation of `0..order.len()`, so both
                // `place` and `from` are in-bounds distinct element indices of
                // the exclusively borrowed slice `v`.
                unsafe {
                    std::ptr::swap_nonoverlapping(base.add(place * elem_size), base.add(from * elem_size), elem_size);
                }
            }
            place = from;
        }
    }
}

/// Sorts `v` by the key `f` gives each element, keeping equal elements in
/// their order, as `[T]::sort_by_key` does (module docs).
pub fn sort_by_key<T, K: Ord>(v: &mut [T], mut f: impl FnMut(&T) -> K) {
    sort_by(v, |a, b| f(a).cmp(&f(b)));
}

/// Sorts `indices` by `compare` of the indices, keeping equal ones in their
/// order (module docs).
pub fn sort_indices_by(indices: &mut [usize], mut compare: impl FnMut(usize, usize) -> Ordering) {
    #[cfg(not(target_family = "wasm"))]
    indices.sort_by(|&a, &b| compare(a, b));
    #[cfg(target_family = "wasm")]
    sort_indices_dyn(indices, &mut compare);
}

/// [`sort_indices_by`]'s one instance of the sort: insertion sort for tiny
/// runs followed by bottom-up merge sort (guaranteed O(n log n), stable,
/// compact Wasm footprint).
#[cfg(target_family = "wasm")]
#[inline(never)]
fn sort_indices_dyn(indices: &mut [usize], compare: &mut dyn FnMut(usize, usize) -> Ordering) {
    // Insertion sort on runs of up to 16 elements.
    const RUN: usize = 16;
    let n = indices.len();
    if n < 2 {
        return;
    }
    let mut start = 0;
    while start < n {
        let end = (start + RUN).min(n);
        for i in (start + 1)..end {
            let val = indices[i];
            let mut j = i;
            while j > start && compare(indices[j - 1], val) == Ordering::Greater {
                indices[j] = indices[j - 1];
                j -= 1;
            }
            indices[j] = val;
        }
        start = end;
    }
    if n <= RUN {
        return;
    }
    let mut buf: Vec<usize> = vec![0; n];
    let mut width = RUN;
    while width < n {
        let mut left = 0;
        while left < n {
            let mid = (left + width).min(n);
            let right = (left + 2 * width).min(n);
            if mid < right {
                let (mut i, mut j, mut k) = (left, mid, left);
                while i < mid && j < right {
                    if compare(indices[i], indices[j]) == Ordering::Greater {
                        buf[k] = indices[j];
                        j += 1;
                    } else {
                        buf[k] = indices[i];
                        i += 1;
                    }
                    k += 1;
                }
                while i < mid {
                    buf[k] = indices[i];
                    i += 1;
                    k += 1;
                }
                while j < right {
                    buf[k] = indices[j];
                    j += 1;
                    k += 1;
                }
                indices[left..right].copy_from_slice(&buf[left..right]);
            }
            left += 2 * width;
        }
        width *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_by_matches_the_standard_stable_sort() {
        // Lengths on both sides of `RUN` and 128, with many equal keys.
        for len in [0, 1, 2, 7, 16, 17, 33, 128, 129, 200] {
            let v: Vec<(u32, usize)> = (0..len).map(|i| ((i as u32 * 7919) % 5, i)).collect();
            let mut expected = v.clone();
            expected.sort_by_key(|e| e.0);
            let mut sorted = v.clone();
            sort_by_key(&mut sorted, |e| e.0);
            assert_eq!(sorted, expected, "len {len}");

            let mut indices: Vec<usize> = (0..len).rev().collect();
            sort_indices_by(&mut indices, |a, b| v[a].0.cmp(&v[b].0));
            let mut expected: Vec<usize> = (0..len).rev().collect();
            expected.sort_by_key(|&i| v[i].0);
            assert_eq!(indices, expected, "len {len}");
        }
    }
}
