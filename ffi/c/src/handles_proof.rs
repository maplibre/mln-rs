use super::*;

fn any_kind() -> HandleKind {
    let index: usize = kani::any();
    kani::assume(index < HandleKind::ALL.len());
    HandleKind::ALL[index]
}

/// A handle of any kind, index and generation reads back each of them, and
/// no handle has a kind unless its top byte is that kind's.
#[kani::proof]
fn a_handle_reads_back_its_kind_index_and_generation() {
    let kind = any_kind();
    let (index, generation): (u64, u64) = kani::any();
    kani::assume(index <= MAX_INDEX && generation <= MAX_GENERATION);
    let handle = encode(kind, index, generation);
    assert_eq!(HandleKind::of(handle), Some(kind));
    assert_eq!(index_of(handle) as u64, index);
    assert_eq!(generation_of(handle), generation);

    let any: u64 = kani::any();
    if let Some(kind) = HandleKind::of(any) {
        assert_eq!(any >> 56, kind as u64);
    }
    assert_eq!(HandleKind::of(NULL), None);
}

/// A table whose one slot holds object 0 at any generation, and the handle
/// it was issued under.
fn any_table() -> (Slots<u8>, u64) {
    let generation: u64 = kani::any();
    kani::assume(generation >= 1 && generation <= MAX_GENERATION);
    let mut slots = Slots { slots: Vec::with_capacity(2), free: Vec::with_capacity(1) };
    slots.slots.push(Slot { generation, object: Some(Arc::new(0)) });
    (slots, encode(HandleKind::Map, 0, generation))
}

/// Removing a handle of any kind, index and generation from a table whose
/// one slot holds an object at any generation takes the object exactly when
/// the handle is the one it was issued under, which from then on names no
/// object and reads as issued.
#[kani::proof]
fn only_an_objects_own_handle_removes_it() {
    let (mut slots, issued) = any_table();
    let (index, generation): (u64, u64) = kani::any();
    kani::assume(index <= MAX_INDEX && generation <= MAX_GENERATION);
    let handle = encode(any_kind(), index, generation);
    let removed = slots.remove(HandleKind::Map, handle);
    assert!(removed.is_some() == (handle == issued));
    assert!(slots.live(HandleKind::Map, issued).is_some() == (handle != issued));
    assert!(slots.issued(HandleKind::Map, issued) == (handle == issued));
}
