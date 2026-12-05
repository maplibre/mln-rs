//! `gesture.h`: gesture recognizers that move a map's camera.
//!
//! `mln_ffi_runtime::api::gesture` recognizes gestures, and
//! `crate::exports::gesture` exports them; this module holds their handles.

use mln_ffi_runtime::api::gesture::GestureRecognizer;

use crate::error::Error;
use crate::handles::{CObject, HandleKind, HandleTable};

/// Recognizers, each behind its own lock: calls run on the caller's thread,
/// and the camera moves they make go to the map as commands.
static RECOGNIZERS: HandleTable<GestureRecognizer> = HandleTable::new(HandleKind::GestureRecognizer);

impl CObject for GestureRecognizer {
    type Entry = Self;

    fn table() -> &'static HandleTable<Self> {
        &RECOGNIZERS
    }

    fn object(entry: &Self) -> Self {
        entry.clone()
    }

    fn adopt(object: Self) -> Result<Self, Error> {
        Ok(object)
    }
}
