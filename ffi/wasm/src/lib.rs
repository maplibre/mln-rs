//! Browser transport for the application service. Requests and their optional
//! bulk payloads occupy adjacent ranges of the instance's linear memory.

#![cfg(target_family = "wasm")]
#![expect(unsafe_code, reason = "raw WebAssembly memory and callbacks")]

use mln_rpc::Call;
use mln_runtime::host::types::{mln_buffer_view, mln_diagnostic, mln_render_input, mln_reply, mln_status};
use mln_runtime::host::{self, web};
use wasm_bindgen::prelude::*;

#[unsafe(no_mangle)]
extern "C" fn mln_web_compatibility_id() -> u64 {
    include!(concat!(env!("OUT_DIR"), "/compatibility.rs"))
}

#[unsafe(no_mangle)]
extern "C" fn mln_web_finalize(handle: u64) {
    host::finalize(handle);
}

mod canvas;
mod memory;

mod log_target {
    pub(crate) const GENERAL: &str = "mln_wasm::general";
}

#[rustfmt::skip]
mod generated {
    #![allow(clippy::wildcard_imports, clippy::semicolon_if_nothing_returned, reason = "generated from the platform headers")]
    mod exports;
    pub(crate) mod trampolines;
}

/// # Safety
/// The caller lends one readable range containing both parts of the call.
unsafe fn input<'a>(
    opcode: u32,
    handle: u64,
    data: *const u8,
    message: usize,
    bulk: usize,
) -> Result<Call<'a>, host::Error> {
    let size = message.checked_add(bulk).ok_or_else(|| host::Error::invalid_argument("input too large"))?;
    // SAFETY: the caller lends the combined range through dispatch.
    let bytes = unsafe { host::bytes(mln_buffer_view { data: data.cast(), size }, "input")? };
    let (request, payload) = bytes.split_at(message);
    Ok(Call { opcode, handle, request, payload })
}

/// # Safety
/// The input, exclusively owned reply and optional diagnostic are disjoint.
#[unsafe(no_mangle)]
unsafe extern "C" fn mln_web_call(
    opcode: u32,
    handle: u64,
    data: *const u8,
    message: usize,
    bulk: usize,
    reply: *mut mln_reply,
    diagnostic: *mut mln_diagnostic,
) -> mln_status {
    // SAFETY: the host lends the input and reply through this call.
    unsafe { host::invoke(diagnostic, || host::dispatch(input(opcode, handle, data, message, bulk)?, reply)) }
}

/// # Safety
/// The input, graphics descriptors and outputs are live for the submission.
/// The host retains registered objects until released.
#[unsafe(no_mangle)]
unsafe extern "C" fn mln_web_submit(
    opcode: u32,
    handle: u64,
    data: *const u8,
    message: usize,
    bulk: usize,
    graphics: *const mln_render_input,
    mailbox: u64,
    correlation: u64,
    output: *mut u64,
    diagnostic: *mut mln_diagnostic,
) -> mln_status {
    // SAFETY: the host supplies valid memory and descriptor lifetimes.
    unsafe {
        host::invoke(diagnostic, || {
            host::submit(input(opcode, handle, data, message, bulk)?, graphics, mailbox, correlation, output)
        })
    }
}

#[wasm_bindgen(js_name = mlnWebObjectInsert)]
#[must_use]
pub fn insert(value: JsValue) -> u32 {
    web::insert(value)
}

#[wasm_bindgen(js_name = mlnWebObjectGet)]
#[must_use]
pub fn get(handle: u32) -> JsValue {
    web::get(handle)
}

#[wasm_bindgen(js_name = mlnWebBuildWorkerRegistry)]
pub fn build_registry(builtins: bool, steps: &js_sys::Array) -> Result<u64, JsValue> {
    web::build_registry(builtins, steps)
}

#[wasm_bindgen(js_name = mlnWebServeTileWorker)]
pub fn serve(session: u32, registry: Option<u64>, data_cache_bytes: Option<u32>) -> Result<(), JsValue> {
    web::serve(session, registry, data_cache_bytes)
}

/// The callback trampolines: the browser host can't put its own functions
/// in the module's function table, so it puts a trampoline's address in a
/// callback field (`mlnWebUpcallPointer`), and its own key in the user data.
/// The trampoline calls the host's dispatcher (`mlnWebSetUpcallDispatcher`)
/// with the callback typedef's name and its arguments: integers of up to 32
/// bits, floats and addresses as numbers, 64-bit integers as `BigInt`s, and
/// a struct passed by value as the address of a copy that lives until the
/// dispatcher returns. The dispatcher's result is the callback's.
mod upcalls {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::thread::LocalKey;

    use wasm_bindgen::prelude::*;

    use crate::log_target;

    thread_local! {
        /// Counted so that an upcall holds the dispatcher without a
        /// JavaScript reference of its own, even when the host replaces it
        /// during the call.
        static DISPATCHER: Cell<Option<Rc<js_sys::Function>>> = const { Cell::new(None) };
    }

    /// Sets the function that the trampolines call: `dispatcher(name,
    /// ...arguments)`.
    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[wasm_bindgen(js_name = mlnWebSetUpcallDispatcher)]
    pub fn set_dispatcher(dispatcher: js_sys::Function) {
        DISPATCHER.with(|cell| cell.set(Some(Rc::new(dispatcher))));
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

    /// Calls the host's dispatcher with the callback typedef `name`, which
    /// `interned` holds as a JavaScript string, and `arguments`. A dispatcher
    /// that throws, or none, gives `undefined`, which a trampoline returns as
    /// zero.
    pub(crate) fn dispatch(name: &'static str, interned: &'static LocalKey<JsValue>, arguments: &[JsValue]) -> JsValue {
        let Some(dispatcher) = DISPATCHER.with(|cell| {
            let dispatcher = cell.take();
            cell.set(dispatcher.clone());
            dispatcher
        }) else {
            tracing::error!(target: log_target::GENERAL, name, "an upcall ran with no dispatcher set");
            return JsValue::UNDEFINED;
        };
        interned.with(|interned| call(&dispatcher, interned, arguments)).unwrap_or_else(|error| {
            tracing::error!(target: log_target::GENERAL, name, ?error, "the upcall dispatcher threw");
            JsValue::UNDEFINED
        })
    }

    /// Calls `dispatcher(name, ...arguments)`, passing the arguments as they
    /// are rather than in an array.
    fn call(dispatcher: &js_sys::Function, name: &JsValue, arguments: &[JsValue]) -> Result<JsValue, JsValue> {
        let this = &JsValue::NULL;
        match arguments {
            [] => dispatcher.call1(this, name),
            [a] => dispatcher.call2(this, name, a),
            [a, b] => dispatcher.call3(this, name, a, b),
            [a, b, c] => dispatcher.call4(this, name, a, b, c),
            [a, b, c, d] => dispatcher.call5(this, name, a, b, c, d),
            [a, b, c, d, e] => dispatcher.call6(this, name, a, b, c, d, e),
            [a, b, c, d, e, f] => dispatcher.call7(this, name, a, b, c, d, e, f),
            [a, b, c, d, e, f, g] => dispatcher.call8(this, name, a, b, c, d, e, f, g),
            _ => {
                let call = std::iter::once(name.clone()).chain(arguments.iter().cloned()).collect::<js_sys::Array>();
                dispatcher.apply(this, &call)
            }
        }
    }
}

/// The JavaScript bridge hooks for standalone WebAssembly (`WEB_MODULE`)
/// plugins (`maplibre_plugin_abi.h`).
mod plugin_bridge {
    use wasm_bindgen::prelude::*;

    /// Registers the JavaScript bridge object providing
    /// `loadModule(instanceId, wasmModule, abiVersion, config)`,
    /// `invoke(instanceId, opcode, handle, req, payload)`, and
    /// `dropInstance(instanceId)`.
    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[cfg_attr(
        not(feature = "plugins"),
        expect(clippy::needless_pass_by_value, reason = "wasm-bindgen export matches the plugins-enabled signature")
    )]
    #[wasm_bindgen(js_name = mlnWebSetPluginBridge)]
    pub fn set_plugin_bridge(bridge: JsValue) {
        #[cfg(feature = "plugins")]
        mln_runtime::host::web::set_bridge(bridge);
        #[cfg(not(feature = "plugins"))]
        let _ = bridge;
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
        #[cfg(feature = "plugins")]
        {
            mln_runtime::host::web::handle_plugin_host_call(opcode, handle, req, payload)
        }
        #[cfg(not(feature = "plugins"))]
        {
            let _ = (opcode, handle, req, payload);
            unsupported_plugin_result()
        }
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
        #[cfg(feature = "plugins")]
        {
            mln_runtime::host::web::commit_plugin_host_call(commit)
        }
        #[cfg(not(feature = "plugins"))]
        {
            let _ = commit;
            unsupported_plugin_result()
        }
    }

    #[cfg(not(feature = "plugins"))]
    fn unsupported_plugin_result() -> JsValue {
        let obj = js_sys::Object::new();
        let _ = js_sys::Reflect::set(
            &obj,
            &JsValue::from_str("status"),
            &JsValue::from_f64(f64::from(mln_runtime::host::types::MLN_STATUS_UNSUPPORTED)),
        );
        let _ = js_sys::Reflect::set(
            &obj,
            &JsValue::from_str("diagnostic"),
            &JsValue::from_str("plugin loading is not enabled in this build (enable the `plugins` feature)"),
        );
        obj.into()
    }
}

/// Browser-owned wakes must keep working when another host in this
/// instance installs its own upcall dispatcher.
mod wakes {
    use core::ffi::c_void;

    use mln_runtime::host::types::{MLN_STATUS_OK, mln_wake};
    use mln_runtime::host::web as table;
    use wasm_bindgen::prelude::*;

    unsafe extern "C" fn notify(data: *mut c_void) {
        mln_runtime::host::catch_and_log(|| {
            if let Some(callback) = table::object(data as u32)
                && let Err(error) = callback.unchecked_into::<js_sys::Function>().call0(&JsValue::UNDEFINED)
            {
                tracing::error!(target: crate::log_target::GENERAL, ?error, "browser wake failed");
            }
        });
    }

    unsafe extern "C" fn release(data: *mut c_void) {
        mln_runtime::host::catch_and_log(|| table::release(data as u32));
    }

    pub(super) fn wake(key: u32) -> mln_wake {
        mln_wake {
            callback: if key == 0 { None } else { Some(notify) },
            user_data: key as *mut c_void,
            release_user_data: if key == 0 { None } else { Some(release) },
            queue: 0,
        }
    }

    #[expect(unreachable_pub, reason = "wasm-bindgen exports only pub functions")]
    #[wasm_bindgen(js_name = mlnWebCreateMailbox)]
    pub fn create(callback: js_sys::Function) -> Result<u64, JsValue> {
        let key = table::insert(callback.into());
        let wake = wake(key);
        let mut handle = 0;
        // SAFETY: the local descriptor and output live through creation. Its
        // registration owns the callback key on success.
        let status = unsafe {
            mln_runtime::host::platform::mln_mailbox_create(&raw const wake, &raw mut handle, core::ptr::null_mut())
        };
        if status == MLN_STATUS_OK {
            Ok(handle)
        } else {
            table::release(key);
            Err(JsValue::from_str("mailbox creation failed"))
        }
    }
}
