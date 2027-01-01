//! Shared application service, asynchronous delivery and standalone plugin hosting.
//! Transports borrow input bytes for one call and retain ownership of reply buffers.

#![expect(unsafe_code, reason = "host callback registrations and native graphics descriptors")]
// Whether a cast between C's types is trivial depends on the target, so
// no `expect` holds on every one.
#![allow(
    trivial_numeric_casts,
    reason = "a cast between C's types can be to the same type on one platform only: `c_char` is signed on some and unsigned on others, `c_ulong` 32 or 64 bits"
)]

#[macro_use]
mod export;

mod abi;
mod acquired_frame;
mod android;
mod base;
mod buffer;
mod callback;
mod completion;
#[cfg(test)]
#[cfg(has_d3d12)]
mod d3d12_tests;
mod delivery;
mod diagnostic;
mod dynamic_images;
mod error;
mod events;
mod finalizer;
mod geo;
mod gesture;
mod gpu_device;
mod handles;
mod logging;
mod mailbox;
mod map;
mod offline;
mod parse_thread;
#[cfg(feature = "plugins")]
mod plugin_host;
mod plugin_source;
mod process_exit;
mod query;
mod registry;
mod render_session;
mod render_target;
mod resources;
mod rpc;
mod runtime;
mod settings;
mod style;
mod style_expression;
mod texture;
mod transforms;
mod view;
#[cfg(target_family = "wasm")]
pub mod web;
#[cfg(test)]
#[cfg(all(windows, has_native_gl))]
mod wgl_tests;

/// Extracted engine [`mln_engine::Registry`] paired with the C registry
/// entry's keep-alive ownership (such as registered tile source subscriptions).
///
/// Keep this guard alive for as long as maps may instantiate plugin sources
/// from the registry.
#[doc(hidden)]
pub struct ExtractedRegistry(std::sync::Arc<registry::RegistryEntry>);

impl ExtractedRegistry {
    /// Returns a cloned [`std::sync::Arc`] to the engine registry.
    #[must_use]
    pub fn registry(&self) -> std::sync::Arc<mln_engine::Registry> {
        std::sync::Arc::clone(&self.0.registry)
    }
}

/// Resolves an `mln_registry` handle to its underlying engine [`mln_engine::Registry`],
/// retaining tile source subscriptions for as long as the returned guard lives.
///
/// Exposed for in-repo validation suites (`bindings/rust`) that construct
/// a registry through the C plugin ABI and feed it to `tools/render-test`.
#[doc(hidden)]
#[must_use]
pub fn extract_registry(handle: u64) -> Option<ExtractedRegistry> {
    registry::resolve(handle).ok().map(ExtractedRegistry)
}

#[rustfmt::skip]
mod generated {
    // An allow, not an expect: which lints the generated code trips changes
    // with the headers and the build's target.
    #![allow(
        dead_code,
        non_camel_case_types,
        non_snake_case,
        non_upper_case_globals,
        unreachable_pub,
        unused_variables,
        clippy::all,
        clippy::pedantic,
        reason = "tools/c-abi-gen declares every item of the C headers, with C's names"
    )]
    pub(crate) mod abi;
    pub mod types;
}

pub use buffer::bytes;
pub use error::Error;
pub use export::{catch_and_log, enter, invoke};
pub use finalizer::finalize;
pub use generated::types;
pub use mailbox::{drain_mailbox, submit};

/// # Safety
/// The supplied callback and context remain valid until the release callback.
pub unsafe fn create_mailbox(wake: &types::mln_wake) -> Result<u64, Error> {
    mailbox::create(Some(wake))
}

/// Explicitly dispose a handle while the host's graphics objects are still live.
pub fn dispose(id: u64) -> Result<(), Error> {
    base::dispose(id, false)
}
pub use rpc::{Application, dispatch};

/// Platform descriptors and callback registrations shared by the transports.
pub mod platform {
    pub use super::acquired_frame::{
        mln_acquired_frame_get_texture, mln_acquired_frame_release, mln_acquired_frame_view_begin,
        mln_acquired_frame_view_end,
    };
    pub use super::android::mln_android_init;
    pub use super::base::mln_handle_dispose;
    pub use super::delivery::{mln_delivery_queue_create, mln_delivery_queue_dispatch};
    pub use super::dynamic_images::mln_gpu_image_import;
    pub use super::gpu_device::{mln_gpu_device_create, mln_gpu_device_get_native_context, mln_gpu_device_wrap};
    pub use super::mailbox::{mln_mailbox_create, mln_mailbox_drain};
    pub use super::registry::mln_registry_load_entry;
    pub use super::render_session::mln_apple_frame_pacer_create;
    pub use super::rpc::mln_reply_free;
    pub use super::texture::{mln_gpu_texture_get_info, mln_gpu_texture_view_begin, mln_gpu_texture_view_end};
}
