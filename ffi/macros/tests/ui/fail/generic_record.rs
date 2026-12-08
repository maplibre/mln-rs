//! A record can't be generic: every language binds a concrete type.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// A pair.
#[ffi::record]
pub struct Pair<T> {
    pub first: T,
    pub second: T,
}

fn main() {}
