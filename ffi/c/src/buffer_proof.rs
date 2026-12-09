use super::*;

/// The most bytes of text and of a caller's buffer here.
const N: usize = 8;

/// Any ASCII text of up to `N` bytes, in `bytes`.
fn any_text(bytes: &mut [u8; N]) -> &str {
    *bytes = kani::any();
    let length: usize = kani::any();
    kani::assume(length <= N && bytes[..length].is_ascii());
    // SAFETY: ASCII.
    unsafe { core::str::from_utf8_unchecked(&bytes[..length]) }
}

/// Writing text to a caller's buffer of any capacity, null or not, reports
/// the text's full length, and writes the text and a NUL only when both fit
/// in the capacity, leaving every other byte as it was. A null length
/// output, or a null buffer with a capacity, is an error that writes
/// nothing.
#[kani::proof]
#[kani::unwind(10)]
fn text_out_fits_its_capacity_and_reports_its_length() {
    let mut text = [0; N];
    let text = any_text(&mut text);
    let mut out: [u8; N + 1] = kani::any();
    let before = out;
    let capacity: usize = kani::any();
    let null_out: bool = kani::any();
    kani::assume(capacity <= out.len() || null_out);
    let out_pointer = if null_out { core::ptr::null_mut() } else { out.as_mut_ptr().cast() };
    let mut length: usize = kani::any();
    let length_before = length;
    let null_length: bool = kani::any();
    let length_pointer = if null_length { core::ptr::null_mut() } else { &raw mut length };

    // SAFETY: each pointer is null, or to `capacity` bytes or a `usize`.
    let written = unsafe { write_text(text, out_pointer, capacity, length_pointer, ("out", "out_length")) };

    let fails = null_length || (null_out && capacity != 0);
    assert_eq!(written.is_err(), fails);
    assert_eq!(length, if fails { length_before } else { text.len() });
    let fits = !fails && capacity > text.len();
    for (i, byte) in out.into_iter().enumerate() {
        let expected = if fits && i < text.len() {
            text.as_bytes()[i]
        } else if fits && i == text.len() {
            0
        } else {
            before[i]
        };
        assert_eq!(byte, expected);
    }
}
