//! The third module.

/// A record that names a function of two modules, unlike [`b::reset`].
///
/// See [`reset`].
#[ffi::record]
pub struct Note {
    pub c: u32,
}
