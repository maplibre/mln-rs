//! The render modes of the handwritten exports, which the binding surface's
//! type converts.

use ::mln_engine::RenderMode;
use mln_ffi_runtime::vocab::Enumeration as _;

use crate::generated::types::mln_render_mode;

/// The C value of a render mode.
pub(crate) fn render_mode(mode: RenderMode) -> mln_render_mode {
    mode.value()
}
