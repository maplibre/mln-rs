//! Broken items.

use std::sync::Arc as Shared;

/// An enum without its ABI values.
#[ffi::enumeration]
#[repr(u32)]
pub enum Values {
    A,
}

/// Options whose zoom has no bit.
#[ffi::options]
pub struct Settings {
    pub zoom: Option<f64>,
}

#[ffi::record]
pub struct Undocumented {
    pub a: u32,
}

/// A size, as `logical_size` gives it, unlike
/// [`physical_size`](Self::physical_size).
#[ffi::record]
pub struct Sizes {
    pub logical_size: u32,
    /// Twice `logical_size`.
    pub physical_size: u32,
}
