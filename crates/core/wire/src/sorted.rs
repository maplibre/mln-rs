//! Hash maps and sets written in key order, so that the same
//! value always encodes to the same bytes.

use std::cmp::Ordering;

/// Shared compact heapsort over indices so `#[wire(sorted)]` doesn't
/// monomorphize std's quicksort for every map/set key type.
#[inline(never)]
pub(crate) fn sort_indices(order: &mut [usize], cmp: &mut dyn FnMut(usize, usize) -> Ordering) {
    let n = order.len();
    if n < 2 {
        return;
    }
    let sift_down = |arr: &mut [usize], mut root: usize, end: usize, cmp: &mut dyn FnMut(usize, usize) -> Ordering| {
        loop {
            let left = 2 * root + 1;
            if left >= end {
                break;
            }
            let mut largest = root;
            if cmp(arr[left], arr[largest]) == Ordering::Greater {
                largest = left;
            }
            let right = left + 1;
            if right < end && cmp(arr[right], arr[largest]) == Ordering::Greater {
                largest = right;
            }
            if largest == root {
                break;
            }
            arr.swap(root, largest);
            root = largest;
        }
    };
    for start in (0..n / 2).rev() {
        sift_down(order, start, n, cmp);
    }
    for end in (1..n).rev() {
        order.swap(0, end);
        sift_down(order, 0, end, cmp);
    }
}

/// `#[wire(with)]` for a `HashMap` with ordered keys.
pub mod map {
    use std::hash::{BuildHasher, Hash};

    use super::sort_indices;
    use crate::hash::HashMap;

    /// Writes the entries in key order.
    pub fn write<K: Ord + crate::Wire, V: crate::Wire, S>(map: &HashMap<K, V, S>, w: &mut crate::Writer<'_>) {
        let entries: Vec<(&K, &V)> = map.iter().collect();
        let mut order: Vec<usize> = (0..entries.len()).collect();
        sort_indices(&mut order, &mut |a, b| entries[a].0.cmp(entries[b].0));
        crate::Wire::write(&entries.len(), w);
        for i in order {
            let (k, v) = entries[i];
            k.write(w);
            v.write(w);
        }
    }

    pub fn read<K, V, S>(r: &mut crate::Reader<'_>) -> Option<HashMap<K, V, S>>
    where
        K: Eq + Hash + crate::Wire,
        V: crate::Wire,
        S: BuildHasher + Default,
    {
        <HashMap<K, V, S> as crate::Wire>::read(r)
    }
}

/// `#[wire(with)]` for a `HashSet` of ordered values.
pub mod set {
    use std::hash::{BuildHasher, Hash};

    use super::sort_indices;
    use crate::hash::HashSet;

    /// Writes the values in order.
    pub fn write<T: Ord + crate::Wire, S>(set: &HashSet<T, S>, w: &mut crate::Writer<'_>) {
        let values: Vec<&T> = set.iter().collect();
        let mut order: Vec<usize> = (0..values.len()).collect();
        sort_indices(&mut order, &mut |a, b| values[a].cmp(values[b]));
        crate::Wire::write(&values.len(), w);
        for i in order {
            values[i].write(w);
        }
    }

    pub fn read<T, S>(r: &mut crate::Reader<'_>) -> Option<HashSet<T, S>>
    where
        T: Eq + Hash + crate::Wire,
        S: BuildHasher + Default,
    {
        <HashSet<T, S> as crate::Wire>::read(r)
    }
}
