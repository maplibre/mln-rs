//! A started object is only a constructor's or method's result.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use std::sync::Arc;

use mln_ffi_macros as ffi;
use vocab::Started;

/// A session.
#[ffi::object]
#[derive(Clone)]
pub struct Session(Arc<u32>);

#[ffi::export]
impl Session {
    /// Adopts a session that another call started.
    pub fn adopt(&self, other: Started<Session>) {}
}

fn main() {}
