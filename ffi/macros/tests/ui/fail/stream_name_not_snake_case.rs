//! A function names its stream in snake case, as the bindings name the
//! function for it.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;

/// Receives a message.
#[ffi::callback(stream(capacity = 8, overflow = fail, item = Message))]
pub trait MessageCallback: Send + Sync {
    fn message(&self, text: &str);
}

/// A message, as the stream yields it.
#[ffi::record]
pub struct Message {
    pub text: String,
}

/// A message callback, for [`set_handler`].
#[ffi::registration]
pub struct MessageHandler {
    pub callback: Box<dyn MessageCallback>,
}

/// Sends messages to a handler.
#[ffi::export]
#[ffi(stream = "Messages")]
pub fn set_handler(handler: MessageHandler) {}

fn main() {}
