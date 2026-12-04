//! A stream names the record that each queued call becomes.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// Receives a message.
#[ffi::callback(stream(capacity = 8, overflow = drop_oldest))]
pub trait MessageCallback: Send + Sync {
    fn message(&self, text: &str);
}

fn main() {}
