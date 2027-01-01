//! Standalone plugin entry points and reply layouts.

use core::ffi::c_void;

pub use crate::raw::*;

/// `mln_plugin_reply_writer::write` callback.
pub type ReplyWriteFn =
    Option<unsafe extern "C" fn(context: *mut c_void, reply: BufferView, payload: BufferView) -> Status>;

/// `mln_plugin_reply_writer` from `maplibre_plugin_abi.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ReplyWriter {
    pub context: *mut c_void,
    pub write: ReplyWriteFn,
}

/// `mln_plugin_wasm_output` from `maplibre_plugin_abi.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WasmOutput {
    pub reply_ptr: u32,
    pub reply_len: u32,
    pub payload_ptr: u32,
    pub payload_len: u32,
    pub diag_ptr: u32,
    pub diag_len: u32,
}

const _: () = assert!(size_of::<WasmOutput>() == 24);

/// `mln_plugin_host_call_fn` from `maplibre_plugin_abi.h`.
pub type HostCallFn = Option<
    unsafe extern "C" fn(
        host_context: *mut c_void,
        opcode: u32,
        handle: u64,
        request: BufferView,
        payload: BufferView,
        out_reply: *const ReplyWriter,
        out_diagnostic: *mut Diagnostic,
    ) -> Status,
>;

/// `mln_plugin_host` from `maplibre_plugin_abi.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PluginHost {
    pub size: u32,
    pub abi_version: u32,
    pub context: *mut c_void,
    pub call: HostCallFn,
}

/// `mln_plugin_invoke_fn` from `maplibre_plugin_abi.h`.
pub type PluginInvokeFn = Option<
    unsafe extern "C" fn(
        plugin_data: *mut c_void,
        opcode: u32,
        handle: u64,
        request: BufferView,
        payload: BufferView,
        out_reply: *const ReplyWriter,
        out_diagnostic: *mut Diagnostic,
    ) -> Status,
>;

/// `mln_plugin_entry_fn` from `maplibre_plugin_abi.h` and `registry.h`.
pub type PluginEntryFn = Option<
    unsafe extern "C" fn(
        host: *const PluginHost,
        user_data: *mut c_void,
        config: BufferView,
        out_diagnostic: *mut Diagnostic,
    ) -> Status,
>;

/// `mln_plugin_registration_callbacks` from `maplibre_plugin_abi.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RegistrationCallbacks {
    pub size: u32,
    pub flags: u32,
    pub invoke: PluginInvokeFn,
    pub user_data: *mut c_void,
    pub release_user_data: UserDataReleaseFn,
}
