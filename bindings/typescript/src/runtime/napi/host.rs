//! The module's registration, its functions' trampoline, each environment's
//! data, the wrapping of objects, and the environment's teardown.
//!
//! Node calls `napi_register_module_v1` once per environment, as each
//! worker loads the module: it sets up the environment's data and
//! dispatcher, and defines each function of the native table on `exports`,
//! with its [`Export`] as the function's data, which the trampoline calls.
//! The environment's cleanup hook stops its dispatcher.

#![expect(unsafe_code, reason = "the module's registration and trampolines are Node-API's")]

use core::ffi::{c_char, c_void};
use core::ptr;
use std::sync::Arc;

use mln_style::error::Error;
use napi_sys::{napi_callback_info, napi_env, napi_type_tag, napi_value};

use super::dispatch::{Dispatcher, Poster};
use super::{Cx, JsResult, Ref, Throw, Value};
use crate::runtime::object::{Wrappable, Wrapped};
use crate::runtime::{Args, Export};

/// The tag of every object that the module wraps, so that it never takes
/// another module's object for its own.
static TAG: napi_type_tag = napi_type_tag { lower: 0x6d6c_6e2d_6a73_2d6f, upper: 0x626a_6563_742d_7461 };

/// What an environment keeps.
struct EnvData {
    dispatcher: Arc<Dispatcher>,
    /// The package's hooks, once `init` gave them.
    hooks: Option<Hooks>,
}

/// What the package's TypeScript gives the module at `init`.
struct Hooks {
    /// `create(id)`: a new instance of the class of the object type, stream
    /// or wake `id`, whose constructor doesn't run.
    create: Ref,
    /// The class `MapLibreError`.
    error: Ref,
}

impl Cx {
    fn data(&mut self) -> JsResult<&mut EnvData> {
        let mut data: *mut c_void = ptr::null_mut();
        // SAFETY: `self.env` is the current callback's environment.
        let status = unsafe { napi_sys::napi_get_instance_data(self.env, &raw mut data) };
        self.check(status)?;
        if data.is_null() {
            return Err(self.plain_error("the module isn't registered in this environment"));
        }
        // SAFETY: the registration set the data to an `EnvData`, which lives
        // until the environment ends, and only its thread reaches it.
        Ok(unsafe { &mut *data.cast::<EnvData>() })
    }

    /// What posts jobs to this environment's thread.
    pub(crate) fn poster(&mut self) -> JsResult<Poster> {
        Ok(Poster::new(Arc::clone(&self.data()?.dispatcher)))
    }

    /// Keeps the package's hooks: `create`, which makes an instance of a
    /// class by its id, and the class `MapLibreError`.
    pub(crate) fn init(&mut self, create: Value, error: Value) -> JsResult<()> {
        let create = self.reference(create, true)?;
        let error = self.reference(error, true)?;
        let replaced = self.data()?.hooks.replace(Hooks { create, error });
        if let Some(replaced) = replaced {
            self.delete(replaced.create);
            self.delete(replaced.error);
        }
        Ok(())
    }

    /// A new instance of the class of `id`, whose constructor doesn't run.
    pub(crate) fn create(&mut self, id: &str) -> JsResult<Value> {
        let Some(create) = self.data()?.hooks.as_ref().map(|hooks| Ref(hooks.create.0)) else {
            return Err(self.plain_error("the package didn't initialize the module"));
        };
        let function = self.deref(&create)?;
        let Some(function) = function else { return Err(self.plain_error("the package's hooks were collected")) };
        let id = self.string(id)?;
        let this = self.undefined()?;
        self.call(function, this, &[id])
    }

    /// A `MapLibreError` of `kind` with `message`, to throw.
    pub(crate) fn library_error(&mut self, kind: &str, message: &str) -> Throw {
        let made = (|| -> JsResult<Value> {
            let Some(error) = self.data()?.hooks.as_ref().map(|hooks| Ref(hooks.error.0)) else {
                return Err(self.plain_error(message));
            };
            let Some(class) = self.deref(&error)? else { return Err(self.plain_error(message)) };
            let message = self.string(message)?;
            let kind = self.string(kind)?;
            self.construct(class, &[message, kind])
        })();
        match made {
            Ok(error) => Throw(error),
            Err(throw) => throw,
        }
    }

    /// Wraps `wrapped` in `object`, which holds it until it's collected.
    pub(crate) fn wrap(&mut self, object: Value, wrapped: Wrapped) -> JsResult<()> {
        // SAFETY: `self.env` is the current callback's environment.
        let status = unsafe { napi_sys::napi_type_tag_object(self.env, object.0, &raw const TAG) };
        self.check(status)?;
        let data = Box::into_raw(Box::new(wrapped));
        // SAFETY: as above; Node owns `data` once the wrap succeeds, and
        // hands it to `finalize` once the object is collected.
        let status = unsafe {
            napi_sys::napi_wrap(
                self.env,
                object.0,
                data.cast::<c_void>(),
                Some(finalize),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if let Err(throw) = self.check(status) {
            // SAFETY: Node didn't take `data`.
            drop(unsafe { Box::from_raw(data) });
            return Err(throw);
        }
        Ok(())
    }

    /// What `object` holds, if it is one that the module wrapped.
    pub(crate) fn unwrap(&mut self, object: Value) -> JsResult<Option<Arc<dyn Wrappable>>> {
        if self.kind(object)? != super::Kind::Object {
            return Ok(None);
        }
        let mut tagged = false;
        // SAFETY: `self.env` is the current callback's environment.
        let status =
            unsafe { napi_sys::napi_check_object_type_tag(self.env, object.0, &raw const TAG, &raw mut tagged) };
        self.check(status)?;
        if !tagged {
            return Ok(None);
        }
        let mut data: *mut c_void = ptr::null_mut();
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_unwrap(self.env, object.0, &raw mut data) };
        if status != napi_sys::Status::napi_ok || data.is_null() {
            return Ok(None);
        }
        // SAFETY: every object with the tag wraps a `Wrapped`, which lives
        // while the object does.
        Ok(Some(Arc::clone(&unsafe { &*data.cast::<Wrapped>() }.object)))
    }
}

/// Drops what a collected object wrapped.
unsafe extern "C" fn finalize(env: napi_env, data: *mut c_void, _hint: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` is the `Wrapped` that `wrap` handed Node, which hands
    // it back once.
    let wrapped = unsafe { Box::from_raw(data.cast::<Wrapped>()) };
    let _ = mln_engine::exec::panic::catch(move || {
        let Wrapped { object, finalize } = *wrapped;
        if let Some(finalize) = finalize {
            // SAFETY: Node finalizes on `env`'s thread.
            finalize(&mut unsafe { Cx::new(env) });
        }
        drop(object);
    });
}

/// Drops an environment's data as the environment ends.
unsafe extern "C" fn finalize_data(_env: napi_env, data: *mut c_void, _hint: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` is the `EnvData` that the registration handed Node.
    let data = unsafe { Box::from_raw(data.cast::<EnvData>()) };
    let _ = mln_engine::exec::panic::catch(move || drop(data));
}

/// Stops an environment's dispatcher as the environment ends, before Node
/// tears down its loop.
unsafe extern "C" fn cleanup(arg: *mut c_void) {
    if arg.is_null() {
        return;
    }
    // SAFETY: `arg` is the dispatcher that the registration leaked for this
    // hook, which Node calls once.
    let dispatcher = unsafe { Arc::from_raw(arg.cast::<Dispatcher>()) };
    let _ = mln_engine::exec::panic::catch(move || dispatcher.stop());
}

/// Calls the function of the native table that `info`'s data names, with
/// its arguments, and throws its error.
unsafe extern "C" fn trampoline(env: napi_env, info: napi_callback_info) -> napi_value {
    let called = mln_engine::exec::panic::catch(|| {
        // SAFETY: Node calls the trampoline on `env`'s thread.
        let mut cx = unsafe { Cx::new(env) };
        // SAFETY: as above, with `info` of this call.
        let result = unsafe { call(&mut cx, info) };
        match result {
            Ok(value) => value.0,
            Err(throw) => {
                cx.throw(throw);
                ptr::null_mut()
            }
        }
    });
    called.unwrap_or_else(|message| {
        // SAFETY: as above.
        let mut cx = unsafe { Cx::new(env) };
        let error = mln_ffi_runtime::panicked(&message);
        let throw = crate::runtime::throw(&mut cx, error);
        cx.throw(throw);
        ptr::null_mut()
    })
}

/// The call of `info`'s function.
///
/// # Safety
///
/// `info` is the current call's, of a function that the registration
/// defined.
unsafe fn call(cx: &mut Cx, info: napi_callback_info) -> JsResult<Value> {
    const INLINE: usize = 8;
    let mut argc = INLINE;
    let mut argv = vec![ptr::null_mut(); INLINE];
    let mut data: *mut c_void = ptr::null_mut();
    // SAFETY: `argv` holds `argc` values.
    let status = unsafe {
        napi_sys::napi_get_cb_info(cx.env, info, &raw mut argc, argv.as_mut_ptr(), ptr::null_mut(), &raw mut data)
    };
    cx.check(status)?;
    if argc > INLINE {
        argv = vec![ptr::null_mut(); argc];
        // SAFETY: as above.
        let status = unsafe {
            napi_sys::napi_get_cb_info(cx.env, info, &raw mut argc, argv.as_mut_ptr(), ptr::null_mut(), ptr::null_mut())
        };
        cx.check(status)?;
    }
    argv.truncate(argc);
    // SAFETY: the registration made each function's data its `Export`, which
    // is static.
    let export = unsafe { &*data.cast::<Export>() };
    let undefined = cx.undefined()?;
    let args = Args::new(argv.into_iter().map(Value).collect(), undefined);
    (export.1)(cx, &args)
}

/// Registers the module in `env`: its data, its dispatcher, and each
/// function of `functions` on `exports`.
fn register(cx: &mut Cx, exports: Value, functions: impl Iterator<Item = &'static Export>) -> JsResult<()> {
    let dispatcher = Dispatcher::new(cx)?;
    let data = Box::into_raw(Box::new(EnvData { dispatcher: Arc::clone(&dispatcher), hooks: None }));
    // SAFETY: Node owns `data` once the call succeeds, and hands it to
    // `finalize_data` as the environment ends.
    let status = unsafe {
        napi_sys::napi_set_instance_data(cx.env, data.cast::<c_void>(), Some(finalize_data), ptr::null_mut())
    };
    if let Err(throw) = cx.check(status) {
        // SAFETY: Node didn't take `data`.
        drop(unsafe { Box::from_raw(data) });
        return Err(throw);
    }
    let hook = Arc::into_raw(dispatcher).cast_mut().cast::<c_void>();
    // SAFETY: the hook takes back the dispatcher that `hook` leaks.
    let status = unsafe { napi_sys::napi_add_env_cleanup_hook(cx.env, Some(cleanup), hook) };
    cx.check(status)?;
    for export in functions {
        let mut function = ptr::null_mut();
        let name = export.0;
        // SAFETY: the name is UTF-8 of the length given, and the data is the
        // static `Export`, which the trampoline reads.
        let status = unsafe {
            napi_sys::napi_create_function(
                cx.env,
                name.as_ptr().cast::<c_char>(),
                name.len() as isize,
                Some(trampoline),
                ptr::from_ref(export).cast_mut().cast::<c_void>(),
                &raw mut function,
            )
        };
        cx.check(status)?;
        cx.set(exports, name, Value(function))?;
    }
    Ok(())
}

/// The Node-API version that the module needs.
#[unsafe(no_mangle)]
#[expect(unreachable_pub, reason = "Node finds the module's entries by their symbols")]
pub extern "C" fn node_api_module_get_api_version_v1() -> i32 {
    8
}

/// Node's entry to the module, once per environment.
///
/// # Safety
///
/// Node calls it with the environment that loads the module and the
/// module's `exports`.
#[unsafe(no_mangle)]
#[expect(unreachable_pub, reason = "Node finds the module's entries by their symbols")]
pub unsafe extern "C" fn napi_register_module_v1(env: napi_env, exports: napi_value) -> napi_value {
    let registered = mln_engine::exec::panic::catch(|| {
        #[cfg(windows)]
        load_symbols();
        // SAFETY: Node calls the entry on `env`'s thread.
        let mut cx = unsafe { Cx::new(env) };
        let functions = crate::generated::MODULES.iter().copied().flatten().chain(crate::runtime::FUNCTIONS);
        if let Err(throw) = register(&mut cx, Value(exports), functions) {
            cx.throw(throw);
        }
    });
    if let Err(message) = registered {
        // SAFETY: as above.
        let mut cx = unsafe { Cx::new(env) };
        let throw = cx.plain_error(&format!("the module panicked as it loaded: {message}"));
        cx.throw(throw);
    }
    exports
}

/// Registers the module as the library loads, on OpenHarmony, whose `ArkTS`
/// imports `libmln_js.so` by its name, `mln_js`, and finds the module that
/// the library registered rather than its entry's symbol.
#[cfg(target_env = "ohos")]
#[used]
#[unsafe(link_section = ".init_array")]
static REGISTER: extern "C" fn() = register_ohos;

#[cfg(target_env = "ohos")]
extern "C" fn register_ohos() {
    let _ = mln_engine::exec::panic::catch(|| {
        // The module stays registered for the process's life.
        let module = Box::leak(Box::new(napi_sys::napi_module {
            nm_version: 1,
            nm_flags: 0,
            nm_filename: ptr::null(),
            nm_register_func: Some(napi_register_module_v1),
            nm_modname: c"mln_js".as_ptr(),
            nm_priv: ptr::null_mut(),
            reserved: [ptr::null_mut(); 4],
        }));
        // SAFETY: the module is static from here on, and its entry is the
        // module's own.
        unsafe { napi_sys::napi_module_register(module) };
    });
}

/// Loads Node-API's symbols from the process, which Windows' modules don't
/// link against, once.
#[cfg(windows)]
fn load_symbols() {
    static LOADED: std::sync::Once = std::sync::Once::new();
    LOADED.call_once(|| {
        // SAFETY: Node runs the module in its own process, whose executable
        // exports Node-API. The library stays loaded for the process's life.
        if let Ok(library) = mln_engine::exec::panic::catch(|| unsafe { napi_sys::setup() }) {
            core::mem::forget(library);
        }
    });
}

/// `serveTileWorker(port, registry?, dataCacheBytes?)`: a browser's tile workers, which
/// Node-API's hosts have none of.
pub(crate) fn serve_tile_worker(cx: &mut Cx, _: &Args) -> JsResult<Value> {
    Err(crate::runtime::throw(cx, Error::unsupported("tile workers' Web Workers exist only in a browser")))
}

/// `setPluginBridge(bridge)`: the bridge to WebAssembly plugin modules, which
/// only a browser loads.
pub(crate) fn set_plugin_bridge(cx: &mut Cx, _: &Args) -> JsResult<Value> {
    Err(crate::runtime::throw(cx, Error::unsupported("WebAssembly plugin modules load only in a browser")))
}

/// `pluginHostCall(opcode, handle, request, payload)`: a WebAssembly plugin's
/// call to the library, which only a browser loads.
pub(crate) fn plugin_host_call(cx: &mut Cx, _: &Args) -> JsResult<Value> {
    Err(crate::runtime::throw(cx, Error::unsupported("WebAssembly plugin modules load only in a browser")))
}

/// `pluginHostCommit(commit)`: the commit of a WebAssembly plugin's call to
/// the library, which only a browser loads.
pub(crate) fn plugin_host_commit(cx: &mut Cx, _: &Args) -> JsResult<Value> {
    Err(crate::runtime::throw(cx, Error::unsupported("WebAssembly plugin modules load only in a browser")))
}
