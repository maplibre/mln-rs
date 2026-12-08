//! The binding surface: the types and functions that every language binding
//! of mln-rs presents, and that tools/binding-gen extracts into
//! ffi/runtime/api.json.
//!
//! Each module is one module of the bindings, such as a C header. Its items
//! carry the attributes of ffi/macros, which check them against the binding
//! vocabulary ([`crate::vocab`]) as the crate compiles. The crate's other
//! modules implement them.

/// The epoch of the bindings' API, which the C API calls `MLN_C_VERSION`.
/// From epoch 1 on, a release keeps the API of the earlier releases of its
/// epoch.
pub const EPOCH: u32 = 0;

pub mod camera;
pub mod gesture;
pub mod gpu_device;
pub mod logging;
pub mod map;
pub mod plugin_source;
pub mod projection;
pub mod query;
pub mod registry;
pub mod render_session;
pub mod render_target;
pub mod runtime;
pub mod style;
pub mod style_expression;
pub mod texture;
