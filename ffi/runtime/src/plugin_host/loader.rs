//! Plugin module loading ([`RegistryBuilder::load_plugin`]) across all three
//! module kinds: [`PluginModule::LibraryPath`], [`PluginModule::EntryPoint`],
//! and [`PluginModule::WebModule`].

use core::ffi::{CStr, c_void};

use mln_plugin_abi::{ABI_VERSION, raw};
use mln_style::error::{Error, ErrorKind};

use crate::api::registry::{PluginModule, RegistryBuilder};
use crate::plugin_host::{
    AbiStatus as _, CallScope, HandleOwner, HostReply, StagedLoad, dispatch, next_native_owner, status_to_error,
    write_diagnostic,
};

#[cfg(not(target_family = "wasm"))]
mod native_loader {
    use std::ffi::CString;
    use std::path::{Path, PathBuf};
    use std::sync::LazyLock;

    use libloading::Library;
    use mln_plugin_abi::DEFAULT_SYMBOL;
    use mln_plugin_abi::raw::PluginEntryFn;
    use mln_style::error::{Error, ErrorKind};
    use mln_style::hash::HashMap;
    use parking_lot::Mutex;

    /// Process-lifetime cache of dynamically opened plugin libraries so
    /// registered layer types and shader programs never reference unloaded code,
    /// and repeated loads of the same path reuse the same library handle.
    static LOADED_LIBRARIES: LazyLock<Mutex<HashMap<PathBuf, &'static Library>>> =
        LazyLock::new(|| Mutex::new(HashMap::default()));

    fn open_library(path: &Path) -> Result<&'static Library, Error> {
        let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(&lib) = LOADED_LIBRARIES.lock().get(&key) {
            return Ok(lib);
        }
        // Open outside `LOADED_LIBRARIES` so a library constructor (`DllMain` /
        // `__attribute__((constructor))`) that loads another plugin cannot
        // deadlock on the cache mutex. Open the exact resolved path used as the
        // cache key so a relative filename cannot canonicalize to CWD while the
        // dynamic loader opens a different library from the system search path.
        // SAFETY: loading a user-specified shared library per `LIBRARY_PATH` contract.
        let lib = unsafe { Library::new(&key) }.map_err(|err| {
            let missing = !key.exists()
                || matches!(err, libloading::Error::DlOpen { .. } | libloading::Error::LoadLibraryExW { .. })
                    && !key.is_file();
            if missing {
                Error::new(ErrorKind::NotFound, format!("plugin library '{}' not found: {err}", path.display()))
            } else {
                Error::failed(format!("failed to load plugin library '{}': {err}", path.display()))
            }
        })?;
        let mut cache = LOADED_LIBRARIES.lock();
        if let Some(&existing) = cache.get(&key) {
            drop(cache);
            drop(lib);
            return Ok(existing);
        }
        let leaked: &'static Library = Box::leak(Box::new(lib));
        cache.insert(key, leaked);
        Ok(leaked)
    }

    pub(super) fn resolve_library_entry(path_str: &str, symbol_str: &str) -> Result<PluginEntryFn, Error> {
        if path_str.is_empty() {
            return Err(Error::invalid_argument("the plugin library's path must not be empty"));
        }
        let symbol_name = if symbol_str.is_empty() { DEFAULT_SYMBOL } else { symbol_str };
        let c_symbol = CString::new(symbol_name)
            .map_err(|_| Error::invalid_argument("the plugin's entry symbol must not contain NUL bytes"))?;
        let lib = open_library(Path::new(path_str))?;
        // SAFETY: `lib` is leaked for process lifetime and `c_symbol` is NUL-terminated.
        let sym = unsafe {
            lib.get::<unsafe extern "C" fn(
                *const mln_plugin_abi::raw::PluginHost,
                *mut core::ffi::c_void,
                mln_plugin_abi::raw::BufferView,
                *mut mln_plugin_abi::raw::Diagnostic,
            ) -> mln_plugin_abi::raw::Status>(c_symbol.as_bytes_with_nul())
        }
        .map_err(|err| {
            Error::new(ErrorKind::NotFound, format!("plugin symbol '{symbol_name}' not found in '{path_str}': {err}"))
        })?;
        Ok(Some(*sym))
    }
}

/// The host call of native plugins (`mln_plugin_host_call_fn`).
unsafe extern "C" fn native_host_call(
    host_context: *mut c_void,
    opcode: u32,
    handle: u64,
    request: raw::BufferView,
    payload: raw::BufferView,
    out_reply: *const raw::ReplyWriter,
    out_diagnostic: *mut raw::Diagnostic,
) -> raw::Status {
    crate::logging::install();
    let outcome = mln_engine::exec::panic::catch(|| -> Result<HostReply, Error> {
        let req_bytes = if request.size == 0 {
            &[]
        } else if request.data.is_null() {
            return Err(Error::invalid_argument("request.data is null with nonzero size"));
        } else {
            // SAFETY: non-null with `request.size` readable bytes.
            unsafe { core::slice::from_raw_parts(request.data.cast::<u8>(), request.size) }
        };
        let payload_bytes = if payload.size == 0 {
            &[]
        } else if payload.data.is_null() {
            return Err(Error::invalid_argument("payload.data is null with nonzero size"));
        } else {
            // SAFETY: non-null with `payload.size` readable bytes.
            unsafe { core::slice::from_raw_parts(payload.data.cast::<u8>(), payload.size) }
        };
        let owner = HandleOwner::Native(host_context.addr());
        dispatch::handle_host_call(owner, opcode, handle, req_bytes, payload_bytes)
    });

    match outcome {
        Ok(Ok(HostReply { reply, payload, on_commit })) => {
            // Clear diagnostic on success.
            // SAFETY: the plugin's diagnostic, as the plugin ABI requires.
            unsafe { write_diagnostic(out_diagnostic, "") };
            if !out_reply.is_null() {
                // SAFETY: non-null `out_reply` follows caller's contract.
                let writer = unsafe { &*out_reply };
                if let Some(write_fn) = writer.write {
                    // SAFETY: `reply` and `payload` remain valid until `write_fn` returns.
                    let status = unsafe {
                        write_fn(
                            writer.context,
                            raw::BufferView::from_slice(&reply),
                            raw::BufferView::from_slice(&payload),
                        )
                    };
                    if status != raw::STATUS_OK {
                        // Reply delivery failed: drop `on_commit` without accepting
                        // callback ownership or mutating staged/host state.
                        return status;
                    }
                }
            }
            if let Some(commit) = on_commit {
                match mln_engine::exec::panic::catch(commit) {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        // SAFETY: the plugin's diagnostic, as the plugin ABI requires.
                        unsafe { write_diagnostic(out_diagnostic, err.message()) };
                        return err.status();
                    }
                    Err(panic_msg) => {
                        let err = crate::panicked(&panic_msg);
                        // SAFETY: the plugin's diagnostic, as the plugin ABI requires.
                        unsafe { write_diagnostic(out_diagnostic, err.message()) };
                        return err.status();
                    }
                }
            }
            raw::STATUS_OK
        }
        Ok(Err(err)) => {
            // SAFETY: the plugin's diagnostic, as the plugin ABI requires.
            unsafe { write_diagnostic(out_diagnostic, err.message()) };
            err.status()
        }
        Err(panic_msg) => {
            let err = crate::panicked(&panic_msg);
            // SAFETY: the plugin's diagnostic, as the plugin ABI requires.
            unsafe { write_diagnostic(out_diagnostic, err.message()) };
            err.status()
        }
    }
}

fn invoke_native_entry(
    builder: &RegistryBuilder,
    entry: raw::PluginEntryFn,
    user_data: *mut c_void,
    config: &[u8],
) -> Result<(), Error> {
    let Some(entry_fn) = entry else {
        return Err(Error::invalid_argument("plugin entry function pointer must not be null"));
    };
    crate::process_exit::watch();
    builder.checkout_for_load(|target| {
        let mut staged = StagedLoad::default();
        let owner_id = next_native_owner();
        let status = {
            let _scope = CallScope::enter_registration(target.builder, &mut staged);
            let host = raw::PluginHost {
                size: size_of::<raw::PluginHost>() as u32,
                abi_version: ABI_VERSION,
                // Opaque per-load token identifying this plugin instance on
                // subsequent `native_host_call` invocations (never dereferenced).
                context: core::ptr::without_provenance_mut(owner_id),
                call: Some(native_host_call),
            };
            let mut diag = raw::Diagnostic::new();
            let outcome = mln_engine::exec::panic::catch(|| {
                // SAFETY: `host`, `config`, and `diag` stay valid across the synchronous entry call.
                unsafe { entry_fn(&raw const host, user_data, raw::BufferView::from_slice(config), &raw mut diag) }
            });
            match outcome {
                Ok(raw::STATUS_OK) => Ok(()),
                Ok(status) => {
                    // SAFETY: `diag.message` is zero-initialized and NUL-terminated.
                    let msg = unsafe { CStr::from_ptr(diag.message.as_ptr()) }.to_string_lossy();
                    let msg = if msg.is_empty() {
                        format!("plugin entry failed with status {status}")
                    } else {
                        msg.into_owned()
                    };
                    Err(status_to_error(status, msg))
                }
                Err(panic_msg) => Err(crate::panicked(&panic_msg)),
            }
        };
        status?;
        staged.commit(target.builder, target.keep_alive)?;
        #[cfg(target_family = "wasm")]
        {
            *target.has_in_process_plugins = true;
        }
        Ok(())
    })
}

/// Loads `plugin` into `builder`, as [`RegistryBuilder::load_plugin`]
/// documents.
pub(crate) fn load_plugin(builder: &RegistryBuilder, plugin: PluginModule) -> Result<(), Error> {
    match plugin {
        PluginModule::LibraryPath(module) => {
            #[cfg(target_family = "wasm")]
            {
                let _ = (builder, module);
                Err(Error::new(ErrorKind::Unsupported, "a plugin library can't load in the browser"))
            }
            #[cfg(not(target_family = "wasm"))]
            {
                let symbol = module.symbol.as_deref().unwrap_or_default();
                let entry = native_loader::resolve_library_entry(&module.path, symbol)?;
                invoke_native_entry(builder, entry, core::ptr::null_mut(), &module.config)
            }
        }
        PluginModule::EntryPoint(module) => {
            type EntryFn = unsafe extern "C" fn(
                *const raw::PluginHost,
                *mut c_void,
                raw::BufferView,
                *mut raw::Diagnostic,
            ) -> raw::Status;
            // SAFETY: the adapter that made the `NativePointer`, or the host
            // through it, vouches that it is the plugin's entry function,
            // `mln_plugin_entry_fn`, whose signature and ABI `EntryFn` is.
            let entry = unsafe { core::mem::transmute::<*mut c_void, EntryFn>(module.entry.as_non_null().as_ptr()) };
            let user_data =
                module.user_data.map_or(core::ptr::null_mut(), |user_data| user_data.as_non_null().as_ptr());
            invoke_native_entry(builder, Some(entry), user_data, &module.config)
        }
        PluginModule::WebModule(module) => {
            #[cfg(not(target_family = "wasm"))]
            {
                let _ = (builder, module);
                Err(Error::new(ErrorKind::Unsupported, "a WebAssembly plugin module loads only in the browser"))
            }
            #[cfg(target_family = "wasm")]
            {
                let js_module = crate::web::object(module.module)?;
                let config = module.config;
                crate::plugin_host::web::ensure_bridge_installed()?;
                crate::process_exit::watch();
                builder.checkout_for_load(|target| {
                    let instance_id = crate::plugin_host::web::allocate_instance_id();
                    let guard = crate::plugin_host::web::WasmInstanceGuard::new(instance_id);
                    let owner_teardown = crate::plugin_host::web::WasmOwnerTeardownGuard::new(instance_id);
                    let mut staged = StagedLoad::default();
                    let result = {
                        let _scope = CallScope::enter_registration(target.builder, &mut staged);
                        let _wasm = crate::plugin_host::ActiveWasmGuard::push(std::sync::Arc::clone(&guard));
                        crate::plugin_host::web::load_module(instance_id, &js_module, &config)
                    };
                    if let Err(err) = result {
                        // Roll back staged registrations and drain any handles
                        // created during the failed load while `guard` keeps
                        // the Wasm instance alive for `ReleaseRegistration`.
                        drop(staged);
                        drop(owner_teardown);
                        drop(guard);
                        return Err(err);
                    }
                    if let Err(err) = staged.commit(target.builder, target.keep_alive) {
                        drop(owner_teardown);
                        drop(guard);
                        return Err(err);
                    }
                    // Push `owner_teardown` before `guard` so on registry
                    // teardown: (1) staged `GuestTarget`s drop, (2) any leaked
                    // handles (including compiled expressions referencing this
                    // plugin's own evaluators) are drained and dropped while
                    // `guard` still keeps the JS instance alive for
                    // `ReleaseRegistration`, and (3) `guard` calls `dropInstance`.
                    target.keep_alive.push(owner_teardown);
                    target.keep_alive.push(guard);
                    target.web_steps.push_plugin(js_module, config);
                    Ok(())
                })
            }
        }
    }
}
