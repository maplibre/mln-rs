//! Compatibility shims for browser tile worker entry points.
//!
//! Tile layout and decoding now run directly in-process on the runtime's
//! time-sliced [`Pool::local`](mln_engine::exec::pool::Pool::local), so no
//! separate tile-worker Web Workers or `mln_wire` tile codecs are used.

use std::sync::Arc;

use mln_engine::Registry;

/// No-op compatibility shim; closes `port` immediately.
pub fn serve(port: &web_sys::MessagePort, _registry: Arc<Registry>) {
    port.close();
}

/// No-op compatibility shim; closes `port` immediately.
pub fn serve_with_keep_alive(
    port: &web_sys::MessagePort,
    _registry: Arc<Registry>,
    _keep_alive: Option<Arc<dyn std::any::Any + Send + Sync>>,
) {
    port.close();
}

/// No-op compatibility shim; closes `port` immediately.
pub fn serve_with_cache_bytes(
    port: &web_sys::MessagePort,
    _registry: Arc<Registry>,
    _keep_alive: Option<Arc<dyn std::any::Any + Send + Sync>>,
    _data_cache_bytes: Option<u32>,
) {
    port.close();
}
