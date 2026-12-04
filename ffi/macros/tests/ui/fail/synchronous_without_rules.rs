//! A synchronous callback names the rule table that hosts give instead.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// Decides whether a request may go to `url`.
#[ffi::callback(synchronous)]
pub trait Filter: Send + Sync {
    fn allows(&self, url: &str) -> bool;
}

fn main() {}
