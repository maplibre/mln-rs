//! A method's returned primitive crosses C through an out parameter, which
//! the primitive's type can't name.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use std::sync::Arc;

use mln_ffi_macros as ffi;

/// A session.
#[ffi::object]
#[derive(Clone)]
pub struct Session(Arc<u32>);

#[ffi::export]
impl Session {
    /// Reads the zoom.
    pub fn zoom(&self) -> f64 {
        0.0
    }
}

fn main() {}
