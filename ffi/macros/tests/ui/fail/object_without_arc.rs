//! An object is a newtype of an `Arc`, whose identity is the object's.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// A session.
#[ffi::object]
#[derive(Clone)]
pub struct Session {
    id: u32,
}

fn main() {}
