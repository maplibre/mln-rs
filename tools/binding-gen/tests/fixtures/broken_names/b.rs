//! The second module.

/// Another record of the first module's name.
#[ffi::record]
pub struct Twin {
    pub b: u32,
}

/// Resets the second module, which [`a::reset`] doesn't.
#[ffi::export]
pub fn reset() {}

/// Resets the first module in C.
#[ffi::export]
#[ffi(c_name = "a_reset")]
pub fn reset_first() {}
