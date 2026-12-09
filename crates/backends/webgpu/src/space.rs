//! Which bytes of a buffer that small buffers share are free.

use std::ops::Range;

/// The free bytes of a buffer of `size` bytes, which slots take and give
/// back: those from `tail` on, and the holes before it that given-back slots
/// left. The bytes that aligning a slot skips are free again once every slot
/// is given back.
#[derive(Debug)]
pub(crate) struct Space {
    size: u64,
    /// The holes, in order, neither overlapping nor touching nor reaching
    /// `tail`.
    holes: Vec<Range<u64>>,
    tail: u64,
    /// How many slots are taken.
    taken: usize,
}

impl Space {
    /// The bytes of an empty buffer of `size` bytes.
    pub(crate) const fn new(size: u64) -> Space {
        Space { size, holes: Vec::new(), tail: 0, taken: 0 }
    }

    /// Whether no slot is taken.
    pub(crate) const fn is_empty(&self) -> bool {
        self.taken == 0
    }

    /// `size` bytes at a multiple of `alignment` after `tail`, if they fit.
    pub(crate) fn take_tail(&mut self, size: u64, alignment: u64) -> Option<u64> {
        let start = self.tail.next_multiple_of(alignment);
        if start + size > self.size {
            return None;
        }
        self.tail = start + size;
        Some(self.took(start))
    }

    /// `size` bytes at a multiple of `alignment` in the first hole they fit
    /// in, if there is one.
    pub(crate) fn take_hole(&mut self, size: u64, alignment: u64) -> Option<u64> {
        let (i, start) = self.holes.iter().enumerate().find_map(|(i, range)| {
            let start = range.start.next_multiple_of(alignment);
            (start + size <= range.end).then_some((i, start))
        })?;
        let Range { start: before, end: after } = self.holes[i].clone();
        let end = start + size;
        match (before < start, end < after) {
            (false, false) => drop(self.holes.remove(i)),
            (true, false) => self.holes[i] = before..start,
            (false, true) => self.holes[i] = end..after,
            (true, true) => {
                self.holes[i] = before..start;
                self.holes.insert(i + 1, end..after);
            }
        }
        Some(self.took(start))
    }

    fn took(&mut self, start: u64) -> u64 {
        self.taken += 1;
        start
    }

    /// Frees `range`, which a slot took.
    pub(crate) fn give_back(&mut self, range: Range<u64>) {
        self.taken = self.taken.saturating_sub(1);
        if self.taken == 0 {
            self.holes.clear();
            self.tail = 0;
            return;
        }
        if range.end == self.tail {
            self.tail = range.start;
            if let Some(last) = self.holes.last()
                && last.end == self.tail
            {
                self.tail = last.start;
                self.holes.pop();
            }
            return;
        }
        let i = self.holes.partition_point(|hole| hole.start < range.start);
        let joins_before = i > 0 && self.holes[i - 1].end == range.start;
        let joins_after = self.holes.get(i).is_some_and(|hole| hole.start == range.end);
        match (joins_before, joins_after) {
            (true, true) => {
                self.holes[i - 1].end = self.holes[i].end;
                self.holes.remove(i);
            }
            (true, false) => self.holes[i - 1].end = range.end,
            (false, true) => self.holes[i].start = range.start,
            (false, false) => self.holes.insert(i, range),
        }
    }
}

#[cfg(kani)]
#[path = "space_proof.rs"]
mod proofs;
