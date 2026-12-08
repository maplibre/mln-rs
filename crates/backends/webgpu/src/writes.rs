//! Small buffer writes, copied into place ahead of the next frame's commands.
//! A frame writes many small runs (uniforms, symbol vertices), and on Metal
//! wgpu's `Queue::write_buffer` makes a staging buffer for every call, a trip
//! into the kernel each.
//!
//! Natively each write goes straight into a staging belt's mapped memory, and
//! a write that continues the previous one, in both its buffer and the belt,
//! joins its copy. In the browser, where mapping waits for the event loop,
//! the writes are gathered, merged where they touch or overlap in one buffer
//! (the later write's bytes winning), and uploaded with one
//! `Queue::write_buffer` into a staging buffer that is kept while it's big
//! enough. Bytes that are still in a JS array (`write_buffer_from_host`) go to
//! `GPUQueue.writeBuffer` from there instead, without a copy in wasm
//! memory.

#[cfg(any(target_arch = "wasm32", test))]
use std::cmp::Ordering;
#[cfg(any(target_arch = "wasm32", test))]
use std::ops::Range;

/// In-place heapsort shared across the browser write planner's sorts so
/// `wasm32` builds do not monomorphize `core::slice::sort`.
#[cfg(any(target_arch = "wasm32", test))]
#[inline(never)]
fn sort_usize_by(s: &mut [usize], cmp: &mut dyn FnMut(usize, usize) -> Ordering) {
    let n = s.len();
    if n < 2 {
        return;
    }
    let sift_down = |s: &mut [usize], mut root: usize, end: usize, cmp: &mut dyn FnMut(usize, usize) -> Ordering| {
        loop {
            let mut child = 2 * root + 1;
            if child >= end {
                break;
            }
            if child + 1 < end && cmp(s[child], s[child + 1]) == Ordering::Less {
                child += 1;
            }
            if cmp(s[root], s[child]) == Ordering::Less {
                s.swap(root, child);
                root = child;
            } else {
                break;
            }
        }
    };
    for start in (0..n / 2).rev() {
        sift_down(s, start, n, cmp);
    }
    for end in (1..n).rev() {
        s.swap(0, end);
        sift_down(s, 0, end, cmp);
    }
}

/// Writes up to this size are gathered; larger ones go to the queue.
pub(crate) const GATHERED: usize = 64 << 10;

#[cfg(any(target_arch = "wasm32", test))]
/// A gathered write: `len` bytes at `offset` in `buffer`, from `at` in the
/// gathered data. Generic over the buffer only for the tests.
#[derive(Clone, Debug)]
struct Write<B> {
    buffer: B,
    offset: u32,
    at: u32,
    len: u32,
}

#[cfg(any(target_arch = "wasm32", test))]
/// One copy into place: `len` bytes at `offset` in the buffer of its writes,
/// from `at` in the upload, made of the writes `order[writes]`.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    pub(crate) offset: u32,
    pub(crate) at: u32,
    pub(crate) len: u32,
    writes: Range<usize>,
    /// Whether its writes overlap, so must land in the order they came.
    overlapping: bool,
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Debug)]
pub(crate) struct Pending<B> {
    data: Vec<u8>,
    writes: Vec<Write<B>>,
    /// The writes' indices by buffer and offset, and the runs they merge
    /// into: kept for their allocations.
    order: Vec<usize>,
    pub(crate) runs: Vec<Run>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl<B> Default for Pending<B> {
    fn default() -> Self {
        Self { data: Vec::new(), writes: Vec::new(), order: Vec::new(), runs: Vec::new() }
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl<B: Ord> Pending<B> {
    /// Gathers `data` and the zeros after it up to `padded` bytes.
    pub(crate) fn gather(&mut self, buffer: B, offset: u64, data: &[u8], padded: u64) {
        let at = self.data.len();
        self.data.extend_from_slice(data);
        self.data.resize(at + padded as usize, 0);
        self.writes.push(Write { buffer, offset: offset as u32, at: at as u32, len: padded as u32 });
    }

    #[cfg(target_arch = "wasm32")]
    /// Whether a gathered write touches `len` bytes at `offset` of `buffer`:
    /// a write that goes to the queue directly would land before it.
    pub(crate) fn overlaps(&self, buffer: &B, offset: u64, len: u64) -> bool {
        let (off, end) = (offset as u32, (offset + len) as u32);
        self.writes.iter().any(|w| w.buffer == *buffer && w.offset < end && off < w.offset + w.len)
    }

    /// The buffer that `run` copies into.
    pub(crate) fn target(&self, run: &Run) -> &B {
        &self.writes[self.order[run.writes.start]].buffer
    }

    /// Merges the writes into runs and returns the upload's size.
    pub(crate) fn plan(&mut self) -> u64 {
        let Self { writes, order, runs, .. } = self;
        order.clear();
        for i in 0..writes.len() {
            order.push(i);
        }
        sort_usize_by(order, &mut |a, b| {
            (&writes[a].buffer, writes[a].offset, a).cmp(&(&writes[b].buffer, writes[b].offset, b))
        });
        runs.clear();
        let mut size = 0u32;
        for (n, &i) in order.iter().enumerate() {
            let w = &writes[i];
            if let Some(run) = runs.last_mut()
                && writes[order[run.writes.start]].buffer == w.buffer
                && w.offset <= run.offset + run.len
            {
                let end = run.offset + run.len;
                run.overlapping |= w.offset < end;
                let grown = (w.offset + w.len).saturating_sub(end);
                run.len += grown;
                run.writes.end = n + 1;
                size += grown;
            } else {
                runs.push(Run { offset: w.offset, at: size, len: w.len, writes: n..n + 1, overlapping: false });
                size += w.len;
            }
        }
        u64::from(size)
    }

    /// Lays the planned runs out in the upload, `plan`'s size long: `put`
    /// writes bytes at an offset in it.
    pub(crate) fn fill(&mut self, mut put: impl FnMut(usize, &[u8])) {
        let Self { data, writes, order, runs } = self;
        for run in runs.iter() {
            let members = &mut order[run.writes.clone()];
            if run.overlapping {
                // Gathered order, so later writes land over earlier ones.
                sort_usize_by(members, &mut |a, b| a.cmp(&b));
            }
            for &i in members.iter() {
                let w = &writes[i];
                let (at, len) = (w.at as usize, w.len as usize);
                put((run.at + w.offset - run.offset) as usize, &data[at..at + len]);
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn is_empty(&self) -> bool {
        self.writes.is_empty()
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn clear(&mut self) {
        self.data.clear();
        self.writes.clear();
        self.runs.clear();
    }
}

/// The buffer writes made since the last submission, and the staging
/// memory that uploads them.
#[cfg(not(target_family = "wasm"))]
#[derive(Debug, Default)]
pub(crate) struct Writes {
    belt: Option<wgpu::util::StagingBelt>,
    copies: Vec<Copy>,
    /// Whether direct `Queue::write_buffer` / `Queue::write_texture` writes
    /// have been queued since the last submission.
    queue_writes: bool,
}

/// A copy from the belt into place.
#[cfg(not(target_family = "wasm"))]
#[derive(Debug)]
struct Copy {
    staging: wgpu::Buffer,
    at: u64,
    target: wgpu::Buffer,
    offset: u64,
    len: u64,
}

#[cfg(not(target_family = "wasm"))]
impl Writes {
    /// Writes `data` at `offset` in `buffer` ahead of the commands submitted
    /// after the next [`encode`](Self::encode)'s, as `Queue::write_buffer`
    /// does ahead of the next submission's. The bytes after `data` up to
    /// `padded` bytes from `offset` already hold zeros: those may be written
    /// too, so that the copy can join the next write's.
    pub(crate) fn write_padded(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        buffer: &wgpu::Buffer,
        offset: u64,
        data: &[u8],
        padded: u64,
    ) {
        debug_assert!(padded >= data.len() as u64);
        if data.is_empty() {
            return;
        }
        // Copies take 4-byte offsets and sizes: the queue reports an
        // unaligned write.
        let len = data.len() as u64;
        let aligned =
            offset.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT) && len.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT);
        let padded = if padded.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT) { padded } else { len };
        if aligned
            && (data.len() <= GATHERED || self.overlaps(buffer, offset, len))
            && self.gather(device, buffer, offset, data, padded)
        {
            return;
        }
        queue.write_buffer(buffer, offset, data);
        self.queue_writes = true;
    }

    /// Copies `data` and the zeros after it up to `padded` bytes into the
    /// belt, to land at `offset` in `buffer`; false if the belt's slice isn't
    /// mapped.
    fn gather(&mut self, device: &wgpu::Device, buffer: &wgpu::Buffer, offset: u64, data: &[u8], padded: u64) -> bool {
        let Some(size) = wgpu::BufferSize::new(padded) else {
            return true;
        };
        let belt = self.belt.get_or_insert_with(|| wgpu::util::StagingBelt::new(device.clone(), GATHERED as u64));
        let slice = belt.allocate(size, wgpu::BufferSize::MIN);
        let Ok(mut view) = slice.get_mapped_range_mut() else {
            return false;
        };
        view.slice(0..data.len()).copy_from_slice(data);
        view.slice(data.len()..padded as usize).fill(0);
        drop(view);
        let (staging, at, len) = (slice.buffer().clone(), slice.offset(), size.get());
        if let Some(last) = self.copies.last_mut()
            && last.staging == staging
            && last.target == *buffer
            && last.at + last.len == at
            && last.offset + last.len == offset
        {
            last.len += len;
        } else {
            self.copies.push(Copy { staging, at, target: buffer.clone(), offset, len });
        }
        true
    }

    /// Whether a write made since the last submission touches `len` bytes at
    /// `offset` of `buffer`: a write that goes to the queue directly would
    /// land before it.
    fn overlaps(&self, buffer: &wgpu::Buffer, offset: u64, len: u64) -> bool {
        self.copies.iter().any(|c| c.target == *buffer && c.offset < offset + len && offset < c.offset + c.len)
    }

    /// Records a direct write made on the wgpu queue outside this buffer
    /// uploader, so a nonblocking flush still submits it.
    pub(crate) fn note_queue_write(&mut self) {
        self.queue_writes = true;
    }

    /// Marks any direct queue writes as submitted.
    pub(crate) fn submitted(&mut self) {
        self.queue_writes = false;
    }

    /// Whether there are no pending writes to encode or submit.
    pub(crate) fn is_empty(&self) -> bool {
        !self.queue_writes && self.copies.is_empty()
    }

    /// Returns the commands that copy the writes into place, to submit ahead
    /// of the rest, or `None` when there are none.
    pub(crate) fn encode(&mut self, device: &wgpu::Device, _queue: &wgpu::Queue) -> Option<wgpu::CommandBuffer> {
        if self.copies.is_empty() {
            return None;
        }
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("Buffer writes") });
        for c in self.copies.drain(..) {
            encoder.copy_buffer_to_buffer(&c.staging, c.at, &c.target, c.offset, c.len);
        }
        if let Some(belt) = &mut self.belt {
            belt.finish_and_recall_on_submit(&encoder);
        }
        Some(encoder.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upload(writes: &[(u32, u64, &[u8])]) -> (Vec<(u32, u64, Vec<u8>)>, u64) {
        let padded: Vec<_> = writes.iter().map(|&(b, o, d)| (b, o, d, d.len() as u64)).collect();
        upload_padded(&padded)
    }

    fn upload_padded(writes: &[(u32, u64, &[u8], u64)]) -> (Vec<(u32, u64, Vec<u8>)>, u64) {
        let mut pending = Pending::default();
        for &(b, o, d, padded) in writes {
            pending.gather(b, o, d, padded);
        }
        let size = pending.plan();
        let mut bytes = vec![0; size as usize];
        pending.fill(|to, b| bytes[to..to + b.len()].copy_from_slice(b));
        let runs = pending
            .runs
            .iter()
            .map(|r| {
                let at = r.at as usize;
                (*pending.target(r), u64::from(r.offset), bytes[at..at + r.len as usize].to_vec())
            })
            .collect();
        (runs, size)
    }

    #[test]
    fn merges_touching_writes_into_one_copy() {
        let (runs, size) = upload(&[
            (1, 8, &[3, 3, 3, 3]),
            (0, 0, &[1, 1, 1, 1]),
            (1, 0, &[2, 2, 2, 2, 2, 2, 2, 2]),
            (0, 8, &[4, 4, 4, 4]),
        ]);
        assert_eq!(
            runs,
            [(0, 0, vec![1, 1, 1, 1]), (0, 8, vec![4, 4, 4, 4]), (1, 0, vec![2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3])]
        );
        assert_eq!(size, 20);
    }

    #[test]
    fn later_writes_win_where_they_overlap() {
        let (runs, _) = upload(&[
            (0, 4, &[1, 1, 1, 1, 1, 1, 1, 1]),
            (0, 0, &[2, 2, 2, 2, 2, 2, 2, 2]),
            (0, 8, &[3, 3, 3, 3]),
            (0, 4, &[4, 4, 4, 4]),
        ]);
        assert_eq!(runs, [(0, 0, vec![2, 2, 2, 2, 4, 4, 4, 4, 3, 3, 3, 3])]);
    }

    #[test]
    fn padding_joins_writes_to_neighboring_slots() {
        let (runs, size) = upload_padded(&[(0, 0, &[1, 1, 1, 1], 8), (0, 8, &[2, 2, 2, 2], 8)]);
        assert_eq!(runs, [(0, 0, vec![1, 1, 1, 1, 0, 0, 0, 0, 2, 2, 2, 2, 0, 0, 0, 0])]);
        assert_eq!(size, 16);
    }
}
