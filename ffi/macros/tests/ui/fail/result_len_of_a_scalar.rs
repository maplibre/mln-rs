//! `result_len` names a list parameter whose length the returned list has.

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
    /// Measures each of `count` regions.
    #[ffi(result_len = count, c_result = "sizes")]
    pub fn measure(&self, count: u32) -> Vec<u64> {
        Vec::new()
    }
}

fn main() {}
