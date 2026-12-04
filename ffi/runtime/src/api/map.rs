//! Maps, the types that describe their camera and view, and offline regions.

use crate::ffi;

/// A size in logical pixels, which the map's scale factor turns into pixels.
#[ffi::remote(mln_style::size::Size)]
pub struct LogicalSize {
    pub width: u32,
    pub height: u32,
}
