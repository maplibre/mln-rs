//! Only a list field holds its items inline, up to a capacity.

#![allow(dead_code)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// The most levels.
#[ffi::constant]
pub const MAX_LEVELS: u32 = 4;

/// A zoom level.
#[ffi::record]
pub struct Level {
    #[ffi(capacity = MAX_LEVELS)]
    pub zoom: u32,
}

fn main() {}
