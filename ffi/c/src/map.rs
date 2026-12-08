//! `map.h`: the handles of maps. The binding surface's exports
//! (`exports::map`, `exports::camera`) implement the header's functions.

use mln_ffi_runtime::api::map::Map;

use crate::error::Error;
use crate::generated::types::mln_map;
use crate::handles::{self, CObject, HandleKind, HandleTable};

static MAPS: HandleTable<Map> = HandleTable::new(HandleKind::Map);

impl CObject for Map {
    type Entry = Map;

    fn table() -> &'static HandleTable<Map> {
        &MAPS
    }

    fn object(entry: &Map) -> Self {
        entry.clone()
    }

    fn adopt(map: Self) -> Map {
        map
    }
}

/// Releases `map` whatever its state, without waiting, as
/// `mln_map_dispose()` does. A map that was released or disposed already
/// leaves nothing to do.
pub(crate) fn dispose(map: mln_map) -> Result<(), Error> {
    if let Some(object) = handles::retire::<Map>(map)? {
        object.dispose()?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::exports::map::{mln_map_release, mln_runtime_create_map};
    use crate::generated::types::{
        MLN_STATUS_OK, mln_buffer_view, mln_diagnostic, mln_logical_extent, mln_map_options, mln_runtime,
    };
    use crate::runtime::tests::Waiter;

    const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    pub(crate) fn options(scale_factor: f64) -> mln_map_options {
        // SAFETY: zeros are valid options, which the fields below complete.
        let mut options: mln_map_options = unsafe { core::mem::zeroed() };
        options.size = size_of::<mln_map_options>() as u32;
        options.initial_extent = mln_logical_extent { width: 64, height: 32, scale_factor };
        options
    }

    pub(crate) fn create_map(runtime: mln_runtime, options: &mln_map_options) -> mln_map {
        let waiter = Waiter::new();
        let mut map = 0;
        // SAFETY: local arguments.
        let status = unsafe {
            mln_runtime_create_map(runtime, options, &raw mut map, &raw const waiter.descriptor, NO_DIAGNOSTIC)
        };
        assert_eq!(status, MLN_STATUS_OK);
        assert_eq!(waiter.status(), MLN_STATUS_OK);
        map
    }

    pub(crate) fn release_map(map: mln_map) {
        let waiter = Waiter::new();
        // SAFETY: a local completion.
        assert_eq!(unsafe { mln_map_release(map, &raw const waiter.descriptor, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        assert_eq!(waiter.status(), MLN_STATUS_OK);
    }

    pub(crate) fn view(text: &str) -> mln_buffer_view {
        mln_buffer_view { data: text.as_ptr().cast(), size: text.len() }
    }
}
