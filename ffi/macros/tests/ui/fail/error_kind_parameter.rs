//! An error kind is a value only as a record's `Option<ErrorKind>` field.

#![allow(dead_code, unused_variables)]

#[path = "../vocab.rs"]
mod vocab;

use mln_ffi_macros as ffi;
use vocab::ErrorKind;

/// Reports an error.
#[ffi::export]
pub fn report(kind: ErrorKind) {}

fn main() {}
