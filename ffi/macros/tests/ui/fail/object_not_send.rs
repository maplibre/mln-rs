//! An object crosses the library's threads, so it is `Send`.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use std::cell::Cell;
use std::sync::Arc;

use mln_ffi_macros as ffi;

/// A session.
#[ffi::object]
#[derive(Clone)]
pub struct Session(Arc<Cell<u32>>);

fn main() {}
