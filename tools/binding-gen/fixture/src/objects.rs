//! The handle tables of the fixture's objects, as the C library's modules
//! keep those of its own. The C library has a handle kind for each of its
//! objects; the fixture's objects without one of their own borrow a kind,
//! which names them only in errors.

use mln_ffi_runtime::api::runtime::{CacheView, HostWork, Registry, RequestQuestion, Runtime};
use mln_ffi_runtime::api::values::Map;

use crate::error::Error;
use crate::handles::{CObject, HandleKind, HandleTable};

macro_rules! objects {
    ($($object:ty => $kind:ident),* $(,)?) => {
        $(
            impl CObject for $object {
                type Entry = Self;

                fn table() -> &'static HandleTable<Self> {
                    static TABLE: HandleTable<$object> = HandleTable::new(HandleKind::$kind);
                    &TABLE
                }

                fn object(entry: &Self) -> Self {
                    entry.clone()
                }

                fn adopt(object: Self) -> Result<Self, Error> {
                    Ok(object)
                }
            }
        )*
    };
}

objects! {
    Runtime => Runtime,
    Registry => Registry,
    Map => Map,
    CacheView => MapProjection,
    RequestQuestion => ResourceRequest,
    HostWork => RenderSession,
}
