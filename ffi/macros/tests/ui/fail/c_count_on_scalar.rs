//! Only a list or bytes have a C count.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// A size.
#[ffi::record]
pub struct Size {
    #[ffi(c_count = "width_count")]
    pub width: u32,
}

fn main() {}
