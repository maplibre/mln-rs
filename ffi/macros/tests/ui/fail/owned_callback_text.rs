//! A callback borrows its text, which stays valid until it returns.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// Receives a message.
#[ffi::callback(stream(capacity = 8, overflow = drop_oldest, item = Message))]
pub trait MessageCallback: Send + Sync {
    fn message(&self, text: String);
}

fn main() {}
