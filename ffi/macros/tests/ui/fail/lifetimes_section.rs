//! A lifetime is a fact of a parameter's type, not a doc section.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// Logs a message.
///
/// # Lifetimes
///
/// `message` stays valid until the function returns.
#[ffi::export]
pub fn log(message: &str) {}

fn main() {}
