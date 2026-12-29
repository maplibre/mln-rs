//! Reusable buffers for synchronous requests and replies.

use core::cell::Cell;
use core::ops::Deref;

// Keep small requests from borrowing the one packed geometry buffer
// during the enclosing call. Together the pools retain at most 256 KiB.
const MAX_RETAINED_SCRATCH: usize = 16 * 1024;
const MAX_RETAINED_BULK: usize = 192 * 1024;

// A guest callback may hold its input while calling the host with a request
// and receiving both a reply and a payload. Native guests can share this TLS.
thread_local! {
    static BULK: Cell<Vec<u8>> = const { Cell::new(Vec::new()) };
    static SCRATCH: [Cell<Vec<u8>>; 4] = const { [const { Cell::new(Vec::new()) }; 4] };
}

/// Reusable thread-local byte buffer returned to TLS on drop.
/// Nested calls beyond the pool's capacity use a fresh buffer.
pub struct ScratchBuf(Vec<u8>);

impl ScratchBuf {
    /// Takes a cleared scratch buffer from the current thread's pool.
    #[must_use]
    pub fn take() -> Self {
        Self(SCRATCH.with(|slots| {
            for slot in slots {
                let buf = slot.take();
                if buf.capacity() != 0 {
                    return buf;
                }
            }
            Vec::new()
        }))
    }

    /// Reuse a buffer for packed streams, falling back to ordinary scratch
    /// for smaller tiles.
    #[must_use]
    pub fn take_bulk() -> Self {
        let bytes = BULK.take();
        if bytes.capacity() == 0 { Self::take() } else { Self(bytes) }
    }

    /// Mutable access to the underlying byte vector.
    pub fn vec_mut(&mut self) -> &mut Vec<u8> {
        &mut self.0
    }
}

impl Deref for ScratchBuf {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for ScratchBuf {
    fn drop(&mut self) {
        let mut buf = core::mem::take(&mut self.0);
        if buf.capacity() == 0 || buf.capacity() > MAX_RETAINED_BULK {
            return;
        }
        buf.clear();
        if buf.capacity() > MAX_RETAINED_SCRATCH {
            BULK.set(buf);
            return;
        }
        SCRATCH.with(|slots| {
            for slot in slots {
                let prev = slot.take();
                if buf.capacity() >= prev.capacity() {
                    slot.set(buf);
                    if prev.capacity() == 0 {
                        break;
                    }
                    buf = prev;
                } else {
                    slot.set(prev);
                }
            }
        });
    }
}

/// Reply byte buffer avoiding heap allocations on hot RPC paths.
#[derive(Default)]
pub enum ReplyBytes {
    #[default]
    Empty,
    Scratch(ScratchBuf),
    Owned(Vec<u8>),
}

impl ReplyBytes {
    /// Borrows the reply bytes as a slice.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        match self {
            Self::Empty => &[],
            Self::Scratch(buf) => buf,
            Self::Owned(vec) => vec,
        }
    }
}

impl Deref for ReplyBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_buf_reuses_capacity_and_handles_nested_takes() {
        let mut a = ScratchBuf::take();
        a.vec_mut().extend_from_slice(&[1u8; 256]);
        let mut b = ScratchBuf::take();
        b.vec_mut().extend_from_slice(&[2u8; 128]);
        let mut c = ScratchBuf::take();
        c.vec_mut().extend_from_slice(&[3u8; 64]);
        drop(a);
        drop(b);
        drop(c);

        let reused = ScratchBuf::take();
        assert!(reused.is_empty());
        assert!(reused.0.capacity() >= 256);
    }

    #[test]
    fn scratch_buf_discards_oversized_buffers() {
        let mut huge = ScratchBuf::take();
        huge.vec_mut().resize(MAX_RETAINED_BULK + 1024, 0xAA);
        drop(huge);

        let next = ScratchBuf::take_bulk();
        assert!(next.0.capacity() <= MAX_RETAINED_BULK);
    }

    #[test]
    fn an_enclosing_request_leaves_the_packed_stream_buffer_available() {
        let mut tile = ScratchBuf::take_bulk();
        tile.vec_mut().resize(160 * 1024, 0);
        drop(tile);
        let request = ScratchBuf::take();
        let nested = ScratchBuf::take_bulk();
        assert!(request.0.capacity() <= MAX_RETAINED_SCRATCH);
        assert!(nested.0.capacity() >= 160 * 1024);
    }
}
