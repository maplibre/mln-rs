//! A record's field of a type that can't hold none itself needs a bit, as an
//! options field does, which only rustc can tell of a type of the surface.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// A size.
#[ffi::record]
pub struct Size {
    pub width: u32,
}

/// A view.
#[ffi::record]
pub struct View {
    pub size: Option<Size>,
}

fn main() {}
