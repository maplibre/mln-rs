//! `web.h`: the JavaScript objects that a browser host lends the library, as
//! handles into a table of the instance's, and linear memory for the host's
//! descriptors.
//!
//! The browser build's other JavaScript-facing exports, which wasm-bindgen
//! makes rather than the headers, live here too: the table's `insert` and
//! `get`, the callback trampolines (`trampoline.rs`), and the tile workers'
//! entry point. `mln_runtime` exports the hooks that start the tile workers'
//! Web Workers and load the shaper module; the package that ships those
//! files beside the module's bindings calls them.

#[cfg(target_family = "wasm")]
mod table {
    use wasm_bindgen::prelude::*;

    use crate::error::Error;

    /// The objects, by handle; handle `index + 1` is at `index`.
    struct Table {
        objects: Vec<Option<JsValue>>,
        free: Vec<u32>,
    }

    #[expect(clippy::disallowed_types, reason = "single-threaded wasm32 JS object table")]
    static TABLE: crate::export::WasmSync<std::cell::RefCell<Table>> =
        crate::export::WasmSync(std::cell::RefCell::new(Table { objects: Vec::new(), free: Vec::new() }));

    /// Puts `value` in the table, and returns its handle: an
    /// `mln_web_object`, which `mln_web_object_release()` releases.
    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[wasm_bindgen(js_name = mlnWebObjectInsert)]
    #[must_use]
    pub fn insert(value: JsValue) -> u32 {
        let mut table = TABLE.0.borrow_mut();
        if let Some(handle) = table.free.pop() {
            table.objects[handle as usize - 1] = Some(value);
            handle
        } else {
            table.objects.push(Some(value));
            table.objects.len() as u32
        }
    }

    /// The object of a handle, or `undefined` for one that names none.
    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[wasm_bindgen(js_name = mlnWebObjectGet)]
    #[must_use]
    pub fn get(handle: u32) -> JsValue {
        object(handle).unwrap_or(JsValue::UNDEFINED)
    }

    /// The object of `handle`, if it names one.
    pub(crate) fn object(handle: u32) -> Option<JsValue> {
        let index = (handle as usize).checked_sub(1)?;
        TABLE.0.borrow().objects.get(index).cloned().flatten()
    }

    /// The object of a descriptor's `name`d handle, which must name one.
    #[inline]
    pub(crate) fn required(handle: u32, _name: &str) -> Result<JsValue, Error> {
        required_inner(handle)
    }

    #[inline(never)]
    fn required_inner(handle: u32) -> Result<JsValue, Error> {
        if handle == 0 {
            return Err(Error::kind(mln_style::error::ErrorKind::InvalidArgument));
        }
        object(handle).ok_or_else(|| Error::kind(mln_style::error::ErrorKind::InvalidArgument))
    }

    pub(crate) fn release(handle: u32) {
        let Some(index) = (handle as usize).checked_sub(1) else { return };
        let mut table = TABLE.0.borrow_mut();
        if table.objects.get_mut(index).and_then(Option::take).is_some() {
            table.free.push(handle);
        }
    }
}

#[cfg(all(target_family = "wasm", feature = "gl"))]
pub(crate) use table::insert;
#[cfg(target_family = "wasm")]
pub(crate) use table::{release, required};

/// The callback trampolines: the browser host can't put its own functions
/// in the module's function table, so it puts a trampoline's address in a
/// callback field (`mlnWebUpcallPointer`), and its own key in the user data.
/// The trampoline calls the host's dispatcher (`mlnWebSetUpcallDispatcher`)
/// with the callback typedef's name and its arguments: integers of up to 32
/// bits, floats and addresses as numbers, 64-bit integers as `BigInt`s, and
/// a struct passed by value as the address of a copy that lives until the
/// dispatcher returns. The dispatcher's result is the callback's.
#[cfg(target_family = "wasm")]
mod upcalls {
    use std::cell::Cell;
    use std::thread::LocalKey;

    use mln_runtime::web::c_bridge;
    use wasm_bindgen::prelude::*;

    use crate::log_target;

    /// Cloned before each call so that replacing the dispatcher during an
    /// upcall keeps the running one alive.
    static DISPATCHER: crate::export::WasmSync<Cell<Option<JsValue>>> = crate::export::WasmSync(Cell::new(None));

    /// Interned JS strings for callback typedef names, keyed by static string
    /// pointer, avoiding per-trampoline `thread_local!` TLS overhead.
    #[expect(clippy::disallowed_types, reason = "single-threaded wasm32 interned callback name cache")]
    static NAMES: crate::export::WasmSync<std::cell::RefCell<Vec<(*const u8, JsValue)>>> =
        crate::export::WasmSync(std::cell::RefCell::new(Vec::new()));

    fn intern_name(name: &'static str) -> JsValue {
        let ptr = name.as_ptr();
        let mut names = NAMES.0.borrow_mut();
        if let Some((_, val)) = names.iter().find(|(p, _)| *p == ptr) {
            return val.clone();
        }
        let val = JsValue::from_str(name);
        names.push((ptr, val.clone()));
        val
    }

    /// Sets the function that the trampolines call: `dispatcher(name,
    /// ...arguments)`.
    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[wasm_bindgen(js_name = mlnWebSetUpcallDispatcher)]
    pub fn set_dispatcher(dispatcher: JsValue) {
        DISPATCHER.0.set(Some(dispatcher));
    }

    /// The address of the trampoline of the callback typedef `name`, such as
    /// `"mln_wake_callback"`, for a callback field, or 0 for a name that the
    /// headers don't declare.
    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[wasm_bindgen(js_name = mlnWebUpcallPointer)]
    #[must_use]
    pub fn pointer(name: &str) -> u32 {
        crate::generated::trampolines::pointer(name).map_or(0, |pointer| pointer as u32)
    }

    /// Calls the host's dispatcher with the callback typedef `name` and
    /// `arguments`. A dispatcher that throws, or none, gives `undefined`,
    /// which a trampoline returns as zero.
    #[inline(never)]
    pub(crate) fn dispatch(
        name: &'static str,
        _interned: &'static LocalKey<JsValue>,
        arguments: &[JsValue],
    ) -> JsValue {
        let dispatcher = DISPATCHER.0.take();
        DISPATCHER.0.set(dispatcher.clone());
        let Some(dispatcher) = dispatcher else {
            mln_engine::log_error!(target: log_target::GENERAL, name, "no upcall dispatcher");
            return JsValue::UNDEFINED;
        };
        let interned = intern_name(name);
        c_bridge::push_arg(&interned);
        for arg in arguments {
            c_bridge::push_arg(arg);
        }
        c_bridge::call_upcall(&dispatcher).unwrap_or_else(|error| {
            mln_engine::log_error!(target: log_target::GENERAL, name, error = ?error, "upcall threw");
            JsValue::UNDEFINED
        })
    }
}

/// Compatibility shim for the legacy tile-worker Web Worker entry point.
///
/// Tiles now lay out in-process on the runtime's time-sliced `Pool::local()`,
/// so no tile-worker Web Workers are spawned.
#[cfg(target_family = "wasm")]
mod tile_worker {
    use wasm_bindgen::prelude::*;

    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[wasm_bindgen(js_name = mlnWebServeTileWorker)]
    pub fn serve(port: &JsValue, _registry: Option<u64>, _data_cache_bytes: Option<u32>) {
        mln_runtime::web::c_bridge::close_port(port);
    }
}

/// The JavaScript bridge hooks for standalone WebAssembly (`WEB_MODULE`)
/// plugins (`maplibre_plugin_abi.h`).
#[cfg(target_family = "wasm")]
mod plugin_bridge {
    use wasm_bindgen::prelude::*;

    /// Registers the JavaScript bridge object providing
    /// `loadModule(instanceId, wasmModule, abiVersion, config)`,
    /// `invoke(instanceId, opcode, handle, req, payload)`, and
    /// `dropInstance(instanceId)`.
    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[wasm_bindgen(js_name = mlnWebSetPluginBridge)]
    pub fn set_plugin_bridge(bridge: JsValue) {
        crate::plugin_host::web::set_bridge(bridge);
    }

    /// Dispatches a `"mln_plugin_host".host_call` from a standalone Wasm
    /// plugin instance through the active host-call context.
    ///
    /// Returns `{ status, reply, payload, diagnostic }`. The bridge then
    /// commits the call with [`plugin_host_commit`].
    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[wasm_bindgen(js_name = mlnWebPluginHostCall)]
    #[must_use]
    pub fn plugin_host_call(opcode: u32, handle: u64, req: &[u8], payload: &[u8]) -> JsValue {
        crate::plugin_host::web::handle_plugin_host_call(opcode, handle, req, payload)
    }

    /// Commits what the latest uncommitted [`plugin_host_call`] registered,
    /// once the bridge has written its reply into the plugin's memory, or
    /// abandons it when `commit` is false because the bridge couldn't. A
    /// call's registration takes effect only at its commit.
    ///
    /// Returns `{ status, diagnostic }`, the commit's failure, which the
    /// plugin gets as the host call's.
    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[wasm_bindgen(js_name = mlnWebPluginHostCommit)]
    #[must_use]
    pub fn plugin_host_commit(commit: bool) -> JsValue {
        crate::plugin_host::web::commit_plugin_host_call(commit)
    }
}

use core::ffi::c_void;
use std::alloc::Layout;

#[cfg(target_family = "wasm")]
pub(crate) use upcalls::dispatch;

use crate::generated::types::mln_web_object;

/// `mln_web_object_release()`. The other builds have no objects to release.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn mln_web_object_release(object: mln_web_object) {
    #[cfg(target_family = "wasm")]
    crate::export::catch_and_log(|| release(object));
    #[cfg(not(target_family = "wasm"))]
    let _ = object;
}

/// `mln_web_alloc()`.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn mln_web_alloc(size: usize, align: usize) -> *mut c_void {
    match Layout::from_size_align(size, align) {
        // SAFETY: the layout has a size.
        Ok(layout) if size != 0 => unsafe { std::alloc::alloc(layout) }.cast(),
        _ => core::ptr::null_mut(),
    }
}

/// `mln_web_free()`.
///
/// # Safety
///
/// `pointer` is null or what `mln_web_alloc(size, align)` returned, not freed
/// yet.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_web_free(pointer: *mut c_void, size: usize, align: usize) {
    if pointer.is_null() {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(size, align) {
        // SAFETY: the caller's contract.
        unsafe { std::alloc::dealloc(pointer.cast(), layout) }
    }
}
