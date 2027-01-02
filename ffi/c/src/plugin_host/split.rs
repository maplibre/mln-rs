//! Browser Wasm lazy code-splitting boundary for the plugin host (`split_plugins.wasm`).

#![expect(unsafe_code, reason = "wasm-split placeholder imports and exports for the plugin host")]

use core::ffi::c_void;

use mln_engine::web::split::{LoadCallbackFn, SplitLoader};
use wasm_bindgen::prelude::*;

use crate::error::Error;
use crate::generated::types::{MLN_STATUS_INVALID_STATE, mln_plugin_module, mln_registry_builder};

#[link(wasm_import_module = "__wasm_split_placeholder__")]
unsafe extern "C" {
    fn __wasm_split_load_plugins(callback: LoadCallbackFn, data: *const c_void);
    fn __wasm_split_00plugins00_import_00000000000000000000000000000001(call: *mut c_void);
    fn __wasm_split_00plugins00_import_00000000000000000000000000000002(call: *mut c_void);
    fn __wasm_split_00plugins00_import_00000000000000000000000000000003(call: *mut c_void);
}

unsafe extern "C" fn on_loaded(_data: *const c_void, ok: bool) {
    LOADER.with(|loader| loader.finish(ok));
}

thread_local! {
    static LOADER: SplitLoader = const { SplitLoader::new(__wasm_split_load_plugins, on_loaded) };
}

pub(crate) fn is_loaded() -> bool {
    LOADER.with(SplitLoader::is_loaded)
}

pub(crate) fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
    LOADER.with(|loader| loader.ensure_loaded(done));
}

const NOT_LOADED_MSG: &str =
    "WebAssembly plugin host chunk is not loaded; await mlnWebEnsurePluginHost() before loading plugins";

fn not_loaded_js_result() -> JsValue {
    let obj = js_sys::Object::new();
    let _ = js_sys::Reflect::set(
        &obj,
        &JsValue::from_str("status"),
        &JsValue::from_f64(f64::from(MLN_STATUS_INVALID_STATE)),
    );
    let _ = js_sys::Reflect::set(&obj, &JsValue::from_str("diagnostic"), &JsValue::from_str(NOT_LOADED_MSG));
    obj.into()
}

struct LoadPluginCall {
    builder: mln_registry_builder,
    plugin: *const mln_plugin_module,
    result: Option<Result<(), Error>>,
}

#[unsafe(export_name = "__wasm_split_00plugins00_export_00000000000000000000000000000001")]
extern "C" fn split_load_plugin_export(call: *mut c_void) {
    // SAFETY: `call` points to a live `LoadPluginCall` created by `load_plugin` on the stack,
    // and its `plugin` pointer satisfies `mln_registry_builder_load_plugin`'s contract.
    let call = unsafe { &mut *call.cast::<LoadPluginCall>() };
    call.result = Some(unsafe { super::loader::load_plugin(call.builder, call.plugin) });
}

/// # Safety
///
/// `plugin` must be non-null and satisfy `mln_registry_builder_load_plugin`'s contract.
pub(crate) unsafe fn load_plugin(builder: mln_registry_builder, plugin: *const mln_plugin_module) -> Result<(), Error> {
    if !is_loaded() {
        return Err(Error::invalid_state(NOT_LOADED_MSG));
    }
    let mut call = LoadPluginCall { builder, plugin, result: None };
    // SAFETY: `is_loaded()` is true and `call` matches `split_load_plugin_export`'s layout.
    unsafe { __wasm_split_00plugins00_import_00000000000000000000000000000001((&raw mut call).cast::<c_void>()) };
    call.result.unwrap_or_else(|| Err(Error::failed("plugin host load entry point returned no result")))
}

struct HostCall<'a> {
    opcode: u32,
    handle: u64,
    req: &'a [u8],
    payload: &'a [u8],
    result: Option<JsValue>,
}

#[unsafe(export_name = "__wasm_split_00plugins00_export_00000000000000000000000000000002")]
extern "C" fn split_host_call_export(call: *mut c_void) {
    // SAFETY: `call` points to a live `HostCall` created by `handle_plugin_host_call` on the stack.
    let call = unsafe { &mut *call.cast::<HostCall<'_>>() };
    call.result = Some(super::web::handle_plugin_host_call(call.opcode, call.handle, call.req, call.payload));
}

pub(crate) fn handle_plugin_host_call(opcode: u32, handle: u64, req: &[u8], payload: &[u8]) -> JsValue {
    if !is_loaded() {
        return not_loaded_js_result();
    }
    let mut call = HostCall { opcode, handle, req, payload, result: None };
    // SAFETY: `is_loaded()` is true and `call` matches `split_host_call_export`'s layout.
    unsafe { __wasm_split_00plugins00_import_00000000000000000000000000000002((&raw mut call).cast::<c_void>()) };
    call.result.unwrap_or_else(not_loaded_js_result)
}

struct CommitCall {
    commit: bool,
    result: Option<JsValue>,
}

#[unsafe(export_name = "__wasm_split_00plugins00_export_00000000000000000000000000000003")]
extern "C" fn split_commit_export(call: *mut c_void) {
    // SAFETY: `call` points to a live `CommitCall` created by `commit_plugin_host_call` on the stack.
    let call = unsafe { &mut *call.cast::<CommitCall>() };
    call.result = Some(super::web::commit_plugin_host_call(call.commit));
}

pub(crate) fn commit_plugin_host_call(commit: bool) -> JsValue {
    if !is_loaded() {
        return not_loaded_js_result();
    }
    let mut call = CommitCall { commit, result: None };
    // SAFETY: `is_loaded()` is true and `call` matches `split_commit_export`'s layout.
    unsafe { __wasm_split_00plugins00_import_00000000000000000000000000000003((&raw mut call).cast::<c_void>()) };
    call.result.unwrap_or_else(not_loaded_js_result)
}
