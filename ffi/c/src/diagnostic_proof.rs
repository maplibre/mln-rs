use super::*;

const OFFSET: usize = core::mem::offset_of!(mln_diagnostic, message);

/// A caller's memory for a diagnostic: `N` bytes, aligned as the struct is,
/// whose first four hold the `size` it declares.
#[repr(C, align(4))]
struct Memory<const N: usize>([u8; N]);

impl<const N: usize> Memory<N> {
    /// Any bytes, with `size` in front.
    fn any(size: u32) -> Self {
        let mut bytes: [u8; N] = kani::any();
        bytes[..4].copy_from_slice(&size.to_ne_bytes());
        Self(bytes)
    }
}

/// A message of three characters of any lengths, in `bytes`, and the
/// lengths at which its characters end.
struct Message {
    bytes: [u8; 12],
    length: usize,
    ends: [usize; 3],
}

impl Message {
    fn any() -> Self {
        let mut bytes = [0; 12];
        let mut length = 0;
        let mut ends = [0; 3];
        for end in &mut ends {
            let mut encoded = [0; 4];
            let encoded = kani::any::<char>().encode_utf8(&mut encoded).as_bytes();
            for byte in encoded {
                bytes[length] = *byte;
                length += 1;
            }
            *end = length;
        }
        Self { bytes, length, ends }
    }

    fn text(&self) -> &str {
        // SAFETY: whole characters.
        unsafe { core::str::from_utf8_unchecked(&self.bytes[..self.length]) }
    }

    /// The length of the longest prefix of whole characters that fits in
    /// `room` bytes.
    fn fitting(&self, room: usize) -> usize {
        self.ends.into_iter().filter(|end| *end <= room).max().unwrap_or(0)
    }
}

/// What `write` leaves in `after`, the memory that held `before`: nothing
/// changed when `size` leaves no room for a message, and otherwise the
/// `expected` bytes of `message` and a NUL, with every other byte as it was.
fn check<const N: usize>(before: &[u8; N], after: &[u8; N], size: usize, message: &[u8], expected: usize) {
    assert!(size <= OFFSET || OFFSET + expected < size);
    for i in 0..N {
        if size <= OFFSET || i < OFFSET || i > OFFSET + expected {
            assert_eq!(after[i], before[i]);
        } else if i == OFFSET + expected {
            assert_eq!(after[i], 0);
        } else {
            assert_eq!(after[i], message[i - OFFSET]);
        }
    }
}

/// A diagnostic of any `size` up to 12 bytes past the start of its message,
/// in memory of only that many bytes, holds the longest prefix of whole
/// characters of a message of up to 12 bytes that fits before a NUL within
/// its `size`, and the bytes past them stay as they were.
#[kani::proof]
#[kani::unwind(17)]
fn a_short_diagnostic_holds_a_prefix_within_its_size() {
    const N: usize = OFFSET + 12;
    let size: u32 = kani::any();
    kani::assume(size as usize <= N);
    let mut memory = Memory::<N>::any(size);
    let before = memory.0;
    let message = Message::any();
    // SAFETY: `memory` starts with `size` and holds `size` bytes or more.
    unsafe { write(memory.0.as_mut_ptr().cast(), message.text()) };
    let room = (size as usize).saturating_sub(OFFSET + 1);
    check(&before, &memory.0, size as usize, &message.bytes, message.fitting(room));
}
