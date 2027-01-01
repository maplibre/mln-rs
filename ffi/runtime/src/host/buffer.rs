//! Borrowed byte and UTF-8 inputs.

use crate::host::error::Error;
use crate::host::types::mln_buffer_view;

/// The bytes that a caller's view names.
///
/// # Safety
///
/// `view.data` is null or points to `view.size` bytes that stay readable and
/// unchanged for `'a`.
#[cfg_attr(not(target_family = "wasm"), inline)]
pub unsafe fn bytes<'a>(view: mln_buffer_view, name: &str) -> Result<&'a [u8], Error> {
    if view.size == 0 {
        return Ok(&[]);
    }
    if view.size > isize::MAX as usize {
        return Err(Error::invalid_argument(format!("{name} is too large")));
    }
    if view.data.is_null() {
        return Err(Error::invalid_argument(format!("{name} is null with a nonzero size")));
    }
    // SAFETY: non-null, and the caller's contract.
    Ok(unsafe { core::slice::from_raw_parts(view.data.cast::<u8>(), view.size) })
}

/// The UTF-8 text that a caller's view names, which has no NUL: text ends at
/// its size, so a NUL inside it is a caller's mistake, and the C strings that
/// some of it becomes, such as paths, would end there.
///
/// # Safety
///
/// As for [`bytes`].
pub(crate) unsafe fn text<'a>(view: mln_buffer_view, name: &str) -> Result<&'a str, Error> {
    // SAFETY: the caller's contract.
    let bytes = unsafe { bytes(view, name) }?;
    if bytes.contains(&0) {
        return Err(Error::invalid_argument(format!("{name} must not contain embedded NUL")));
    }
    core::str::from_utf8(bytes).map_err(|error| Error::invalid_argument(format!("{name} is not valid UTF-8: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(bytes: &[u8]) -> mln_buffer_view {
        mln_buffer_view { data: bytes.as_ptr().cast(), size: bytes.len() }
    }

    #[test]
    fn views_become_bytes_and_text() {
        // SAFETY: each view names a live slice or nothing.
        unsafe {
            assert_eq!(text(view(b"places"), "json").unwrap(), "places");
            assert_eq!(text(mln_buffer_view { data: core::ptr::null(), size: 0 }, "json").unwrap(), "");
            let null = bytes(mln_buffer_view { data: core::ptr::null(), size: 3 }, "data").unwrap_err();
            assert_eq!(null.message(), "data is null with a nonzero size");
            let invalid = text(view(b"\xff"), "json").unwrap_err();
            assert!(invalid.message().starts_with("json is not valid UTF-8"), "{invalid}");
            let nul = text(view(b"before\0after"), "url").unwrap_err();
            assert_eq!(nul.message(), "url must not contain embedded NUL");
            assert_eq!(bytes(view(b"a\0b"), "data").unwrap(), b"a\0b");
        }
    }
}
