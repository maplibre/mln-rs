//! A declaration of the surface exists on every target: rustc strips an
//! item's own `#[cfg]` before the macro sees it, but not its fields'.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// A size.
#[ffi::record]
pub struct Size {
    #[cfg(unix)]
    pub width: u32,
    #[cfg(not(unix))]
    pub width: u64,
}

fn main() {}
