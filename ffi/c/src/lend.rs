//! Memory that the library lends to its caller: the text, bytes and arrays
//! that a C value it returns points to.
//!
//! An encoder builds the C value and copies what it points to into a
//! [`Memory`], whose buffers stay where they are however the `Memory` moves,
//! and keeps the handles of the objects that it holds there.
//! Whoever lends the value keeps the `Memory` for as long as the header says
//! the value stays valid: a completion until its callback returns
//! (`completion::Lending`), and a method's result until the same thread's
//! next call of the same function on the same handle, or until the handle is
//! retired (`handles::lend_result`).

use core::any::Any;

use crate::buffer::LentText;
use crate::generated::types::mln_buffer_view;
use crate::handles::{self, CObject};

/// The buffers that a lent C value points to.
#[derive(Default)]
pub(crate) struct Memory(Vec<Box<dyn Any>>);

// SAFETY: a `Memory` only owns its buffers, which no one reads or writes
// through it after they're lent, and frees them on the thread that drops it.
// The raw pointers that the buffers of C structs hold point into its own
// buffers, never to memory of a thread.
unsafe impl Send for Memory {}
// SAFETY: as for `Send`: nothing reads a buffer through a shared `Memory`.
unsafe impl Sync for Memory {}

impl Memory {
    /// A view of a copy of `text`, which ends before a NUL, as text that the
    /// library lends always does.
    pub(crate) fn text(&mut self, text: &str) -> mln_buffer_view {
        let text = LentText::new(text);
        let view = text.view();
        self.0.push(Box::new(text));
        view
    }

    /// A view of a copy of `text`, or of empty text for none.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the generated exports of values that hold memory call it, as the surface's functions migrate"
        )
    )]
    pub(crate) fn optional_text(&mut self, text: Option<&str>) -> mln_buffer_view {
        text.map_or(LentText::empty_view(), |text| self.text(text))
    }

    /// The handle of `object` that a lent value holds, which stays valid
    /// while the memory does: the handle that names the object already, or
    /// a new one that the memory retires as it drops.
    #[expect(
        dead_code,
        reason = "the generated exports of values that hold objects call it, as the surface's functions migrate"
    )]
    pub(crate) fn handle<T: CObject + PartialEq>(&mut self, object: &T) -> u64 {
        let lent = handles::lend(object);
        let handle = lent.get();
        self.0.push(Box::new(lent));
        handle
    }

    /// `items` and their count: null with a count of zero when empty.
    pub(crate) fn items<T: 'static>(&mut self, items: Vec<T>) -> (*const T, usize) {
        if items.is_empty() {
            return (core::ptr::null(), 0);
        }
        let lent = (items.as_ptr(), items.len());
        self.0.push(Box::new(items));
        lent
    }

    /// The items that `encode` turns `values` into, copying what each points
    /// to into the memory it's given, and their count, as [`Memory::items`].
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the generated exports of values that hold memory call it, as the surface's functions migrate"
        )
    )]
    pub(crate) fn list<V, T: 'static>(
        &mut self,
        values: Vec<V>,
        mut encode: impl FnMut(V, &mut Self) -> T,
    ) -> (*const T, usize) {
        let items = values.into_iter().map(|value| encode(value, self)).collect();
        self.items(items)
    }
}

/// The C value that `encode` builds, with the memory it copies what the
/// value points to into.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the generated exports of values that hold memory call it, as the surface's functions migrate"
    )
)]
pub(crate) fn encode<T>(encode: impl FnOnce(&mut Memory) -> T) -> (T, Memory) {
    let mut memory = Memory::default();
    let value = encode(&mut memory);
    (value, memory)
}

/// A list that the library lends a callback, with the memory that its items
/// point to: valid while the `LentList` is, however it moves.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the generated callbacks that take a list call it, as the surface's callbacks migrate")
)]
pub(crate) struct LentList<T> {
    items: *const T,
    count: usize,
    _memory: Memory,
}

// SAFETY: as for `Memory`, which owns the items and what they point to.
unsafe impl<T> Send for LentList<T> {}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the generated callbacks that take a list call it, as the surface's callbacks migrate")
)]
impl<T: 'static> LentList<T> {
    /// The items that `encode` turns `values` into, as [`Memory::list`].
    pub(crate) fn new<V>(values: Vec<V>, encode: impl FnMut(V, &mut Memory) -> T) -> Self {
        let mut memory = Memory::default();
        let (items, count) = memory.list(values, encode);
        Self { items, count, _memory: memory }
    }

    /// The first item, or null for none.
    pub(crate) const fn items(&self) -> *const T {
        self.items
    }

    /// How many items there are.
    pub(crate) const fn count(&self) -> usize {
        self.count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lent_memory_stays_where_it_was_as_its_owner_moves() {
        let mut memory = Memory::default();
        let text = memory.text("tile");
        let (items, count) = memory.items(vec![3_u32, 4]);
        let (none, none_count) = memory.items(Vec::<u32>::new());
        let moved = Box::new(memory);
        // SAFETY: views into `moved`'s buffers, which it still holds.
        let (text, items) = unsafe {
            (
                core::slice::from_raw_parts(text.data.cast::<u8>(), text.size + 1),
                core::slice::from_raw_parts(items, count),
            )
        };
        assert_eq!((text, items), (&b"tile\0"[..], &[3, 4][..]));
        assert_eq!((none, none_count), (core::ptr::null(), 0));
        drop(moved);
    }

    #[test]
    fn a_list_holds_its_items_and_what_they_point_to() {
        let (list, memory) = encode(|memory| memory.list(vec!["a", "bc"], |text, memory| memory.text(text)));
        // SAFETY: views into `memory`'s buffers, which it still holds.
        let sizes: Vec<usize> =
            unsafe { core::slice::from_raw_parts(list.0, list.1) }.iter().map(|view| view.size).collect();
        assert_eq!(sizes, [1, 2]);
        drop(memory);
    }

    #[test]
    fn a_lent_list_holds_its_items_as_it_moves() {
        let list = Box::new(LentList::new(vec!["a", "bc"], |text, memory| memory.text(text)));
        // SAFETY: views into the list's memory, which it still holds.
        let views = unsafe { core::slice::from_raw_parts(list.items(), list.count()) };
        let texts: Vec<&[u8]> = views
            .iter()
            // SAFETY: as for the views themselves.
            .map(|view| unsafe { core::slice::from_raw_parts(view.data.cast::<u8>(), view.size) })
            .collect();
        assert_eq!(texts, [&b"a"[..], &b"bc"[..]]);
    }

    #[test]
    fn optional_text_lends_empty_text_for_none() {
        let mut memory = Memory::default();
        let none = memory.optional_text(None);
        assert_eq!(none.size, 0);
        assert!(!none.data.is_null());
        assert_eq!(memory.optional_text(Some("a")).size, 1);
    }
}
