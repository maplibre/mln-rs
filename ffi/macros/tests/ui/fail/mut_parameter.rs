//! A parameter is borrowed shared, never `&mut`.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// Fills a buffer.
#[ffi::export]
pub fn fill(buffer: &mut [u8]) {}

fn main() {}
