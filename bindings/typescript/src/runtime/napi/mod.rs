//! The Node-API backend: the runtime's `Cx` and `Value` over Node's C API
//! (napi-sys, Node-API 8), and the module's registration.
//!
//! Every Node-API call goes through this module, under a small safe layer:
//! a [`Cx`] is the environment of one call from JavaScript, or of one job
//! on its thread, and a [`Value`] is a handle within it. A value lives until
//! the call or job returns; what must outlive it is a [`Ref`]. Each
//! `extern "C"` function here catches panics, so no panic unwinds into
//! Node.
//!
//! - [`dispatch`]: each environment's thread-safe function, through which
//!   the library's threads hand work back to JavaScript.
//! - [`host`]: the module's registration, its functions' trampoline, the
//!   wrapping of objects, and the environment's teardown.
//!
//! README.md lists the Node-API functions that the backend calls, which are
//! its contract with each host that runs it.

#![expect(unsafe_code, reason = "the Node-API backend calls Node's C API")]

pub(crate) mod dispatch;
pub(crate) mod host;

use core::ffi::{c_char, c_void};
use core::ptr;

use mln_style::error::Error;
use napi_sys::{
    Status, TypedarrayType, ValueType, napi_deferred, napi_env, napi_ref, napi_status, napi_value, napi_valuetype,
};

pub(crate) use self::dispatch::Poster;
pub(crate) use self::host::{plugin_host_call, plugin_host_commit, serve_tile_worker, set_plugin_bridge};
use super::{Kind, Name};

/// The environment of one call from JavaScript, or of one job on its
/// thread.
pub(crate) struct Cx {
    env: napi_env,
}

/// A JavaScript value, valid until the call or job that has it returns.
#[derive(Clone, Copy)]
pub(crate) struct Value(napi_value);

/// A JavaScript exception, which the call that returns it throws, or a job
/// that has it reports as uncaught.
pub(crate) struct Throw(Value);

/// A result whose error is a JavaScript exception.
pub(crate) type JsResult<T> = Result<T, Throw>;

/// The class of a new error that the runtime throws. An enum rather than
/// Node-API's functions themselves, which are Rust functions where Windows
/// loads them from the process (napi-sys's `dyn-symbols`).
#[derive(Clone, Copy)]
enum ErrorClass {
    Error,
    Type,
    Range,
}

/// A JavaScript value that outlives the call that had it: strongly, or
/// weakly, until its value is collected. Only its environment's thread
/// reads or deletes it, which [`Ref::delete`] does; it has no `Drop`, so a
/// reference that a job dropped elsewhere stays, as the environment's
/// teardown frees it.
pub(crate) struct Ref(napi_ref);

// SAFETY: a reference only moves between threads; only its environment's
// thread calls Node-API with it, through a `Cx`.
unsafe impl Send for Ref {}
// SAFETY: as for `Send`: other threads only hold it.
unsafe impl Sync for Ref {}

impl Ref {
    /// Another name for the same reference, which only one of them deletes.
    pub(crate) fn alias(reference: &Self) -> Self {
        Self(reference.0)
    }
}

/// A promise's resolution, which its environment's thread settles once.
pub(crate) struct Deferred(napi_deferred);

// SAFETY: as for `Ref`.
unsafe impl Send for Deferred {}

impl Cx {
    /// The context of `env`, which Node passed to the current callback.
    ///
    /// # Safety
    ///
    /// `env` is the environment of the callback that runs on this thread,
    /// and the context doesn't outlive it.
    pub(crate) unsafe fn new(env: napi_env) -> Self {
        Self { env }
    }

    /// The environment's identity, which keeps apart its objects from
    /// another's, such as a worker's.
    pub(crate) fn env_id(&self) -> usize {
        self.env as usize
    }

    /// `status`, as a result whose error is the pending exception, or an
    /// `Error` of Node-API's message.
    fn check(&mut self, status: napi_status) -> JsResult<()> {
        if status == Status::napi_ok {
            return Ok(());
        }
        let mut pending = false;
        // SAFETY: `self.env` is the current callback's environment.
        unsafe { napi_sys::napi_is_exception_pending(self.env, &raw mut pending) };
        if pending {
            let mut exception = ptr::null_mut();
            // SAFETY: as above.
            unsafe { napi_sys::napi_get_and_clear_last_exception(self.env, &raw mut exception) };
            return Err(Throw(Value(exception)));
        }
        Err(self.plain_error(&format!("a Node-API call failed with status {status}")))
    }

    /// A new `Error` of `message`, to throw.
    pub(crate) fn plain_error(&mut self, message: &str) -> Throw {
        self.error_of(message, ErrorClass::Error)
    }

    /// A new `TypeError` of `message`, to throw.
    pub(crate) fn type_error(&mut self, message: &str) -> Throw {
        self.error_of(message, ErrorClass::Type)
    }

    /// A new `RangeError` of `message`, to throw.
    pub(crate) fn range_error(&mut self, message: &str) -> Throw {
        self.error_of(message, ErrorClass::Range)
    }

    fn error_of(&mut self, message: &str, class: ErrorClass) -> Throw {
        let mut text = ptr::null_mut();
        let mut error = ptr::null_mut();
        // SAFETY: `self.env` is the current callback's environment, and the
        // string is UTF-8 of the length given.
        unsafe {
            napi_sys::napi_create_string_utf8(
                self.env,
                message.as_ptr().cast::<c_char>(),
                message.len() as isize,
                &raw mut text,
            );
        }
        #[cfg(target_env = "ohos")]
        if let Some(error) = self.constructed_error(Value(text), class) {
            return Throw(error);
        }
        // SAFETY: as above, and `text` is a string of this environment.
        unsafe {
            match class {
                ErrorClass::Error => napi_sys::napi_create_error(self.env, ptr::null_mut(), text, &raw mut error),
                ErrorClass::Type => napi_sys::napi_create_type_error(self.env, ptr::null_mut(), text, &raw mut error),
                ErrorClass::Range => napi_sys::napi_create_range_error(self.env, ptr::null_mut(), text, &raw mut error),
            };
        }
        Throw(Value(error))
    }

    /// A `TypeError` or `RangeError` of `text`, from the global constructor:
    /// `ArkTS`'s `napi_create_type_error` and `napi_create_range_error` make a
    /// plain `Error`, which isn't the class that the binding's errors name.
    /// None for a plain `Error`, or when the constructor fails.
    #[cfg(target_env = "ohos")]
    fn constructed_error(&mut self, text: Value, class: ErrorClass) -> Option<Value> {
        let name = match class {
            ErrorClass::Error => return None,
            ErrorClass::Type => "TypeError",
            ErrorClass::Range => "RangeError",
        };
        let global = self.global().ok()?;
        let constructor = self.get(global, name).ok()?;
        self.construct(constructor, &[text]).ok()
    }

    /// Throws `throw` as the current call's exception.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "the call consumes its handle, which Node-API settles or frees once"
    )]
    pub(crate) fn throw(&mut self, throw: Throw) {
        // SAFETY: `self.env` is the current callback's environment.
        unsafe { napi_sys::napi_throw(self.env, throw.0.0) };
    }

    pub(crate) fn undefined(&mut self) -> JsResult<Value> {
        let mut value = ptr::null_mut();
        // SAFETY: `self.env` is the current callback's environment.
        let status = unsafe { napi_sys::napi_get_undefined(self.env, &raw mut value) };
        self.check(status).map(|()| Value(value))
    }

    pub(crate) fn boolean(&mut self, value: bool) -> JsResult<Value> {
        let mut result = ptr::null_mut();
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_get_boolean(self.env, value, &raw mut result) };
        self.check(status).map(|()| Value(result))
    }

    pub(crate) fn number(&mut self, value: f64) -> JsResult<Value> {
        let mut result = ptr::null_mut();
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_create_double(self.env, value, &raw mut result) };
        self.check(status).map(|()| Value(result))
    }

    pub(crate) fn bigint_i64(&mut self, value: i64) -> JsResult<Value> {
        let mut result = ptr::null_mut();
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_create_bigint_int64(self.env, value, &raw mut result) };
        self.check(status).map(|()| Value(result))
    }

    pub(crate) fn bigint_u64(&mut self, value: u64) -> JsResult<Value> {
        let mut result = ptr::null_mut();
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_create_bigint_uint64(self.env, value, &raw mut result) };
        self.check(status).map(|()| Value(result))
    }

    pub(crate) fn string(&mut self, value: &str) -> JsResult<Value> {
        let mut result = ptr::null_mut();
        // SAFETY: as above, and the string is UTF-8 of the length given.
        let status = unsafe {
            napi_sys::napi_create_string_utf8(
                self.env,
                value.as_ptr().cast::<c_char>(),
                value.len() as isize,
                &raw mut result,
            )
        };
        self.check(status).map(|()| Value(result))
    }

    /// A new `Uint8Array` of a copy of `bytes`.
    pub(crate) fn bytes(&mut self, bytes: &[u8]) -> JsResult<Value> {
        let mut data: *mut c_void = ptr::null_mut();
        let mut buffer = ptr::null_mut();
        // SAFETY: as above; Node allocates `bytes.len()` bytes at `data`.
        let status =
            unsafe { napi_sys::napi_create_arraybuffer(self.env, bytes.len(), &raw mut data, &raw mut buffer) };
        self.check(status)?;
        if !bytes.is_empty() {
            // SAFETY: `data` holds `bytes.len()` bytes, apart from `bytes`.
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast::<u8>(), bytes.len()) };
        }
        let mut array = ptr::null_mut();
        // SAFETY: `buffer` is the array buffer just made.
        let status = unsafe {
            napi_sys::napi_create_typedarray(
                self.env,
                TypedarrayType::uint8_array,
                bytes.len(),
                buffer,
                0,
                &raw mut array,
            )
        };
        self.check(status).map(|()| Value(array))
    }

    pub(crate) fn object(&mut self) -> JsResult<Value> {
        let mut result = ptr::null_mut();
        // SAFETY: `self.env` is the current callback's environment.
        let status = unsafe { napi_sys::napi_create_object(self.env, &raw mut result) };
        self.check(status).map(|()| Value(result))
    }

    pub(crate) fn array(&mut self, length: usize) -> JsResult<Value> {
        let mut result = ptr::null_mut();
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_create_array_with_length(self.env, length, &raw mut result) };
        self.check(status).map(|()| Value(result))
    }

    /// Sets the property `key` of `object`.
    pub(crate) fn set(&mut self, object: Value, key: &str, value: Value) -> JsResult<()> {
        let key = self.string(key)?;
        self.set_property(object, key, value)
    }

    fn set_property(&mut self, object: Value, key: Value, value: Value) -> JsResult<()> {
        // SAFETY: as above, with values of this environment.
        let status = unsafe { napi_sys::napi_set_property(self.env, object.0, key.0, value.0) };
        self.check(status)
    }

    /// The property `key` of `object`.
    pub(crate) fn get(&mut self, object: Value, key: &str) -> JsResult<Value> {
        let key = self.string(key)?;
        let mut result = ptr::null_mut();
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_get_property(self.env, object.0, key.0, &raw mut result) };
        self.check(status).map(|()| Value(result))
    }

    pub(crate) fn set_index(&mut self, array: Value, index: u32, value: Value) -> JsResult<()> {
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_set_element(self.env, array.0, index, value.0) };
        self.check(status)
    }

    pub(crate) fn get_index(&mut self, array: Value, index: u32) -> JsResult<Value> {
        let mut result = ptr::null_mut();
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_get_element(self.env, array.0, index, &raw mut result) };
        self.check(status).map(|()| Value(result))
    }

    pub(crate) fn kind(&mut self, value: Value) -> JsResult<Kind> {
        let mut kind: napi_valuetype = 0;
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_typeof(self.env, value.0, &raw mut kind) };
        self.check(status)?;
        Ok(match kind {
            ValueType::napi_undefined => Kind::Undefined,
            ValueType::napi_null => Kind::Null,
            ValueType::napi_boolean => Kind::Boolean,
            ValueType::napi_number => Kind::Number,
            ValueType::napi_string => Kind::String,
            ValueType::napi_symbol => Kind::Symbol,
            ValueType::napi_object => Kind::Object,
            ValueType::napi_function => Kind::Function,
            ValueType::napi_bigint => Kind::BigInt,
            _ => Kind::Other,
        })
    }

    /// A boolean's value; the caller checked its kind.
    pub(crate) fn bool_of(&mut self, value: Value) -> JsResult<bool> {
        let mut result = false;
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_get_value_bool(self.env, value.0, &raw mut result) };
        self.check(status).map(|()| result)
    }

    /// A number's value; the caller checked its kind.
    pub(crate) fn f64_of(&mut self, value: Value) -> JsResult<f64> {
        let mut result = 0.0;
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_get_value_double(self.env, value.0, &raw mut result) };
        self.check(status).map(|()| result)
    }

    /// A bigint's value, and whether it fits an `i64`.
    pub(crate) fn i64_of(&mut self, value: Value) -> JsResult<(i64, bool)> {
        let (mut result, mut lossless) = (0, false);
        // SAFETY: as above.
        let status =
            unsafe { napi_sys::napi_get_value_bigint_int64(self.env, value.0, &raw mut result, &raw mut lossless) };
        self.check(status).map(|()| (result, lossless))
    }

    /// A bigint's value, and whether it fits a `u64`.
    pub(crate) fn u64_of(&mut self, value: Value) -> JsResult<(u64, bool)> {
        let (mut result, mut lossless) = (0, false);
        // SAFETY: as above.
        let status =
            unsafe { napi_sys::napi_get_value_bigint_uint64(self.env, value.0, &raw mut result, &raw mut lossless) };
        self.check(status).map(|()| (result, lossless))
    }

    /// A string's text; the caller checked its kind.
    pub(crate) fn string_of(&mut self, value: Value) -> JsResult<String> {
        let mut length = 0;
        // SAFETY: as above; a null buffer asks for the length.
        let status =
            unsafe { napi_sys::napi_get_value_string_utf8(self.env, value.0, ptr::null_mut(), 0, &raw mut length) };
        self.check(status)?;
        let mut buffer = vec![0u8; length + 1];
        let mut written = 0;
        // SAFETY: `buffer` holds the text and its terminator.
        let status = unsafe {
            napi_sys::napi_get_value_string_utf8(
                self.env,
                value.0,
                buffer.as_mut_ptr().cast::<c_char>(),
                buffer.len(),
                &raw mut written,
            )
        };
        self.check(status)?;
        buffer.truncate(written);
        // Node writes UTF-8.
        Ok(String::from_utf8(buffer).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()))
    }

    pub(crate) fn is_array(&mut self, value: Value) -> JsResult<bool> {
        let mut result = false;
        // SAFETY: `self.env` is the current callback's environment.
        let status = unsafe { napi_sys::napi_is_array(self.env, value.0, &raw mut result) };
        self.check(status).map(|()| result)
    }

    pub(crate) fn array_length(&mut self, value: Value) -> JsResult<u32> {
        let mut result = 0;
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_get_array_length(self.env, value.0, &raw mut result) };
        self.check(status).map(|()| result)
    }

    /// A copy of the bytes of `value`, if it is a `Uint8Array`.
    pub(crate) fn bytes_of(&mut self, value: Value) -> JsResult<Option<Vec<u8>>> {
        let mut typed = false;
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_is_typedarray(self.env, value.0, &raw mut typed) };
        self.check(status)?;
        if !typed {
            return Ok(None);
        }
        let (mut kind, mut length, mut data) = (0, 0, ptr::null_mut());
        // SAFETY: as above; `data` holds `length` bytes of a Uint8Array.
        let status = unsafe {
            napi_sys::napi_get_typedarray_info(
                self.env,
                value.0,
                &raw mut kind,
                &raw mut length,
                &raw mut data,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        self.check(status)?;
        if kind != TypedarrayType::uint8_array {
            return Ok(None);
        }
        if length == 0 || data.is_null() {
            return Ok(Some(Vec::new()));
        }
        // SAFETY: Node says `data` holds `length` bytes, which nothing
        // changes during this call.
        Ok(Some(unsafe { core::slice::from_raw_parts(data.cast::<u8>(), length) }.to_vec()))
    }

    /// Calls `function` with `this` and `args`.
    pub(crate) fn call(&mut self, function: Value, this: Value, args: &[Value]) -> JsResult<Value> {
        let args: Vec<napi_value> = args.iter().map(|arg| arg.0).collect();
        let mut result = ptr::null_mut();
        // SAFETY: as above, with `args.len()` values at `args`.
        let status = unsafe {
            napi_sys::napi_call_function(self.env, this.0, function.0, args.len(), args.as_ptr(), &raw mut result)
        };
        self.check(status).map(|()| Value(result))
    }

    /// `new constructor(...args)`.
    pub(crate) fn construct(&mut self, constructor: Value, args: &[Value]) -> JsResult<Value> {
        let args: Vec<napi_value> = args.iter().map(|arg| arg.0).collect();
        let mut result = ptr::null_mut();
        // SAFETY: as above.
        let status =
            unsafe { napi_sys::napi_new_instance(self.env, constructor.0, args.len(), args.as_ptr(), &raw mut result) };
        self.check(status).map(|()| Value(result))
    }

    /// The global object.
    pub(crate) fn global(&mut self) -> JsResult<Value> {
        let mut result = ptr::null_mut();
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_get_global(self.env, &raw mut result) };
        self.check(status).map(|()| Value(result))
    }

    /// A new promise, and its resolution.
    pub(crate) fn promise(&mut self) -> JsResult<(Deferred, Value)> {
        let (mut deferred, mut promise) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: as above.
        let status = unsafe { napi_sys::napi_create_promise(self.env, &raw mut deferred, &raw mut promise) };
        self.check(status).map(|()| (Deferred(deferred), Value(promise)))
    }

    /// Resolves `deferred`'s promise with `value`.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "the call consumes its handle, which Node-API settles or frees once"
    )]
    pub(crate) fn resolve(&mut self, deferred: Deferred, value: Value) -> JsResult<()> {
        // SAFETY: `deferred` is an unsettled resolution of this environment,
        // which the call consumes.
        let status = unsafe { napi_sys::napi_resolve_deferred(self.env, deferred.0, value.0) };
        self.check(status)
    }

    /// Rejects `deferred`'s promise with `throw`'s exception.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "the call consumes its handle, which Node-API settles or frees once"
    )]
    pub(crate) fn reject(&mut self, deferred: Deferred, throw: Throw) -> JsResult<()> {
        // SAFETY: as for `resolve`.
        let status = unsafe { napi_sys::napi_reject_deferred(self.env, deferred.0, throw.0.0) };
        self.check(status)
    }

    /// A reference to `value`: strong, which keeps it alive, or weak.
    pub(crate) fn reference(&mut self, value: Value, strong: bool) -> JsResult<Ref> {
        let mut result = ptr::null_mut();
        // SAFETY: `self.env` is the current callback's environment.
        let status = unsafe { napi_sys::napi_create_reference(self.env, value.0, u32::from(strong), &raw mut result) };
        self.check(status).map(|()| Ref(result))
    }

    /// The value of `reference`, unless it was weak and its value was
    /// collected.
    pub(crate) fn deref(&mut self, reference: &Ref) -> JsResult<Option<Value>> {
        let mut result = ptr::null_mut();
        // SAFETY: `reference` belongs to this environment.
        let status = unsafe { napi_sys::napi_get_reference_value(self.env, reference.0, &raw mut result) };
        self.check(status).map(|()| (!result.is_null()).then_some(Value(result)))
    }

    /// The native pointer at `address`, which a Node-API host's own native
    /// code gives it, and which is never 0.
    pub(crate) fn native_pointer(
        &mut self,
        address: u64,
        name: Name<'_>,
    ) -> JsResult<mln_ffi_runtime::vocab::NativePointer> {
        let invalid = |cx: &mut Self, message: String| super::throw(cx, Error::invalid_argument(message));
        let address = usize::try_from(address).map_err(|_| invalid(self, format!("{name} isn't an address")))?;
        mln_ffi_runtime::vocab::NativePointer::new(ptr::with_exposed_provenance_mut::<c_void>(address))
            .ok_or_else(|| invalid(self, format!("{name} must not be 0")))
    }

    /// A web object, which only a browser holds: Node-API's hosts have none,
    /// whatever the value, since their own canvases and contexts aren't a
    /// browser's.
    pub(crate) fn lend(&mut self, _: Value, name: Name<'_>) -> JsResult<mln_ffi_runtime::vocab::WebObject> {
        let error = Error::unsupported(format!("{name} is a web object, which exists only in a browser"));
        Err(super::throw(self, error))
    }

    /// The JavaScript object of a web object, which only a browser has.
    pub(crate) fn web_object(&mut self, _: mln_ffi_runtime::vocab::WebObject) -> JsResult<Value> {
        Err(super::throw(self, Error::unsupported("a web object exists only in a browser")))
    }

    /// Deletes `reference`.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "the call consumes its handle, which Node-API settles or frees once"
    )]
    pub(crate) fn delete(&mut self, reference: Ref) {
        // SAFETY: `reference` belongs to this environment, and the call
        // consumes it.
        unsafe { napi_sys::napi_delete_reference(self.env, reference.0) };
    }
}
