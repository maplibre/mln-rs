//! An options field of a type that can't hold none itself needs a bit, which
//! only rustc can tell of a type of the surface.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// A size.
#[ffi::record]
pub struct Size {
    pub width: u32,
}

/// The settings of a new session.
#[ffi::options]
#[derive(Default)]
pub struct SessionOptions {
    pub size: Option<Size>,
}

fn main() {}
