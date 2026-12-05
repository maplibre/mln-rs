//! Options have defaults, which a host that sets none gets.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// The settings of a new session.
#[ffi::options]
pub struct SessionOptions {
    #[ffi(bit = 0)]
    pub zoom: Option<f64>,
}

fn main() {}
