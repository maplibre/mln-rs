//! Compatibility types and no-op configuration hooks for browser tile workers.
//!
//! Tile layout and decoding run directly in-process on the runtime's
//! time-sliced [`Pool::local`](mln_engine::exec::pool::Pool::local) with zero
//! cross-worker wire serialization.

use wasm_bindgen::prelude::*;

/// A standalone WebAssembly plugin descriptor kept for API compatibility.
#[derive(Clone, Debug, PartialEq)]
pub struct WebWorkerPlugin {
    /// The compiled `WebAssembly.Module` of the plugin.
    pub module: JsValue,
    /// The configuration bytes passed to the plugin's entry point.
    pub config: Vec<u8>,
}

/// One step of a browser registry plan, kept for API compatibility.
#[derive(Clone, Debug, PartialEq)]
pub enum WebWorkerRegistryStep {
    /// Register the MapLibre Style Spec built-ins.
    Builtins,
    /// Load a standalone WebAssembly plugin module.
    Plugin(WebWorkerPlugin),
}

/// Browser registry plan, kept for API compatibility.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum WebWorkerRegistryPlan {
    /// Use the default built-in registry.
    #[default]
    DefaultBuiltins,
    /// Replay ordered built-in and standalone WebAssembly plugin steps.
    ReplaySteps(Vec<WebWorkerRegistryStep>),
    /// Lay out tiles locally on this thread.
    LocalOnly,
}

/// No-op compatibility shim: tiles always run in-process on `Pool::local()`.
pub fn configure(_count: Option<u32>, _spawn: Option<js_sys::Function>) {}

/// No-op compatibility shim: tiles always run in-process on `Pool::local()`.
#[wasm_bindgen(js_name = mlnWebConfigureTileWorkers)]
pub fn configure_with_cache_bytes(
    _count: Option<u32>,
    _spawn: Option<js_sys::Function>,
    _data_cache_bytes: Option<u32>,
) {
}
