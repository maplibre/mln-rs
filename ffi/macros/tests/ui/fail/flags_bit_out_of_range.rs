//! A bit of flags is less than their width.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// Overlays.
#[ffi::flags(bits(TILE_BORDERS = 32))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overlays(u32);

fn main() {}
