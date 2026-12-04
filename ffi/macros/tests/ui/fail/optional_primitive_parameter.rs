//! An optional primitive parameter has no none of its own.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// Sets the zoom, or none.
#[ffi::export]
pub fn set_zoom(zoom: Option<u32>) {}

fn main() {}
