//! The space's invariant holds for an empty space and after any take or
//! give-back from any state where it holds, so it holds for every space that
//! takes and gives back slots, as far as the states the proofs make up
//! reach: up to two holes and two slots taken, anywhere in a space of up to
//! `1 << 20` bytes.

use std::ops::Range;

use super::Space;

/// The alignment of the slots the proofs take: a constant, so that the
/// solver doesn't build a divider for `next_multiple_of`.
const ALIGNMENT: u64 = 4;

/// Whether `a` and `b` share a byte.
fn overlap(a: &Range<u64>, b: &Range<u64>) -> bool {
    a.start < b.end && b.start < a.end
}

fn any_range() -> Range<u64> {
    let (start, end): (u64, u64) = kani::any();
    start..end
}

/// Whether `space`, whose slots `live` holds, keeps its invariant: the
/// holes are in order, neither touching each other nor reaching the tail;
/// the slots lie before the tail, apart from each other and from the holes;
/// and a space without slots is whole.
fn holds<const SLOTS: usize>(space: &Space, live: &[Option<Range<u64>>; SLOTS]) -> bool {
    let mut ok = space.tail <= space.size;
    let mut i = 0;
    while i < space.holes.len() {
        let hole = &space.holes[i];
        let next = space.holes.get(i + 1).map_or(space.tail, |next| next.start);
        ok &= hole.start < hole.end && hole.end < next;
        i += 1;
    }
    let mut taken = 0;
    let mut n = 0;
    while n < SLOTS {
        if let Some(slot) = &live[n] {
            taken += 1;
            ok &= slot.start < slot.end && slot.end <= space.tail;
            ok &= space.holes.iter().all(|hole| !overlap(hole, slot));
            ok &= live[n + 1..].iter().flatten().all(|other| !overlap(other, slot));
        }
        n += 1;
    }
    ok &= space.taken == taken;
    ok && (taken > 0 || (space.tail == 0 && space.holes.is_empty()))
}

/// Any space of up to `1 << 20` bytes with `HOLES` holes that keeps the
/// invariant, and its slots.
fn any_space<const HOLES: usize, const SLOTS: usize>() -> (Space, [Option<Range<u64>>; SLOTS]) {
    let size: u64 = kani::any();
    kani::assume(size <= 1 << 20);
    let mut holes = Vec::with_capacity(HOLES + 1);
    holes.extend(std::array::from_fn::<_, HOLES, _>(|_| any_range()));
    let mut space = Space { size, holes, tail: kani::any(), taken: kani::any() };
    let live = std::array::from_fn(|_| if kani::any() { Some(any_range()) } else { None });
    kani::assume(holds(&space, &live));
    (space, live)
}

/// An empty space keeps the invariant.
#[kani::proof]
fn an_empty_space_keeps_the_invariant() {
    let size: u64 = kani::any();
    assert!(holds(&Space::new(size), &[const { None }; 3]));
}

/// A slot taken from the tail or a hole of a space with `HOLES` holes and
/// up to `SLOTS` slots starts at its alignment, lies in bytes that are
/// free, and keeps the invariant.
///
/// For slots of at least a byte, as `Pages::allocate` takes them.
fn a_take_keeps_the_invariant<const HOLES: usize, const SLOTS: usize>() {
    let (mut space, mut live) = any_space::<HOLES, SLOTS>();
    let n = live.iter().position(Option::is_none);
    kani::assume(n.is_some());
    let (len, hole): (u64, bool) = kani::any();
    kani::assume(len >= 1 && len <= space.size);
    let taken = if hole { space.take_hole(len, ALIGNMENT) } else { space.take_tail(len, ALIGNMENT) };
    if let (Some(start), Some(n)) = (taken, n) {
        assert!(start.is_multiple_of(ALIGNMENT));
        live[n] = Some(start..start + len);
    }
    assert!(holds(&space, &live));
}

/// Giving back a slot of a space with `HOLES` holes and up to `SLOTS`
/// slots keeps the invariant.
fn a_give_back_keeps_the_invariant<const HOLES: usize, const SLOTS: usize>() {
    let (mut space, mut live) = any_space::<HOLES, SLOTS>();
    let n = kani::any::<usize>();
    kani::assume(n < SLOTS);
    let Some(slot) = live[n].take() else { return };
    space.give_back(slot);
    assert!(holds(&space, &live));
}

#[kani::proof]
#[kani::unwind(4)]
fn a_take_with_no_holes_keeps_the_invariant() {
    a_take_keeps_the_invariant::<0, 2>();
}

#[kani::proof]
#[kani::unwind(4)]
fn a_take_with_one_hole_keeps_the_invariant() {
    a_take_keeps_the_invariant::<1, 2>();
}

#[kani::proof]
#[kani::unwind(4)]
fn a_take_with_two_holes_keeps_the_invariant() {
    a_take_keeps_the_invariant::<2, 2>();
}

#[kani::proof]
#[kani::unwind(4)]
fn a_give_back_with_no_holes_keeps_the_invariant() {
    a_give_back_keeps_the_invariant::<0, 2>();
}

#[kani::proof]
#[kani::unwind(4)]
fn a_give_back_with_one_hole_keeps_the_invariant() {
    a_give_back_keeps_the_invariant::<1, 2>();
}

#[kani::proof]
#[kani::unwind(4)]
fn a_give_back_with_two_holes_keeps_the_invariant() {
    a_give_back_keeps_the_invariant::<2, 2>();
}
