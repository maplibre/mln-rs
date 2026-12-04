//! A synchronous callback's rule table implements the callback.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// Decides whether a request may go to `url`.
#[ffi::callback(synchronous, rules = FilterRules)]
pub trait Filter: Send + Sync {
    fn allows(&self, url: &str) -> bool;
}

/// The hosts that requests may go to.
#[ffi::record]
pub struct FilterRules {
    pub hosts: Vec<String>,
}

fn main() {}
