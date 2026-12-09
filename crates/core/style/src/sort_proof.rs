use super::permute;

/// The most elements the proof permutes.
const N: usize = 4;

/// Following any permutation of up to `N` elements moves the element at
/// `order[i]` to `i`, for each `i`, and leaves `order` as `0..len`.
#[kani::proof]
#[kani::unwind(5)]
fn permute_moves_each_element_to_its_place_in_the_order() {
    let len: usize = kani::any();
    kani::assume(len <= N);
    let order: [usize; N] = kani::any();
    // A permutation of `0..len`: every index in range, no two the same.
    for i in 0..len {
        kani::assume(order[i] < len);
        for j in 0..i {
            kani::assume(order[i] != order[j]);
        }
    }
    let original: [u8; N] = kani::any();
    let mut v = original;
    let mut working = order;
    permute(&mut v[..len], &mut working[..len]);
    for i in 0..len {
        assert!(v[i] == original[order[i]]);
        assert!(working[i] == i);
    }
}
