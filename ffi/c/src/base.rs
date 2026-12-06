//! `base.h`: what the library reports about itself.

use crate::generated::types::MLN_C_VERSION;

/// `mln_c_version()`: the API epoch of the headers this library implements.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn mln_c_version() -> u32 {
    MLN_C_VERSION
}
