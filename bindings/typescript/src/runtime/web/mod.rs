//! The browser's backend: the runtime's `Cx` and `Value` over wasm-bindgen,
//! and the native table as a JavaScript object ([`host::native`]).
//!
//! The browser build has one thread, which the browser's event loop runs:
//! JavaScript calls the module there, and the library runs its own work
//! there too, in tasks of its own (`mln_runtime::web`). A [`Cx`] is one
//! call's, or one job's, and holds the JavaScript values that it handles:
//! a [`Value`] is an index among them, valid until the call or job returns,
//! as Node-API's handles are within their scope. What must outlive it is a
//! [`Ref`], an entry of the instance's table of references.
//!
//! - [`dispatch`]: the jobs that the library's completions and streams hand
//!   back, which run as a microtask once the code that runs now returns.
//! - [`host`]: the native table's object and its functions' calls, the
//!   package's hooks, the wrapping of objects, and the web objects that a
//!   call lends the library.

#![expect(
    clippy::disallowed_types,
    reason = "the instance's tables live on its one thread, and no borrow of them spans a call out"
)]
#![expect(
    clippy::unnecessary_wraps,
    clippy::unused_self,
    reason = "the backend's calls are the ones of Node-API's backend, which can fail and act on their environment"
)]

pub(crate) mod dispatch;
pub(crate) mod host;

use core::cell::RefCell;

use js_sys::{Array, Function, Object, Reflect, Uint8Array};
use mln_ffi_runtime::vocab::{NativePointer, WebObject};
use mln_style::hash::HashMap;
use wasm_bindgen::{JsCast as _, JsValue};

pub(crate) use self::dispatch::Poster;
pub(crate) use self::host::{plugin_host_call, plugin_host_commit, serve_tile_worker, set_plugin_bridge};
use super::{Kind, Name};

/// The values of one call from JavaScript, or of one job, and the web
/// objects that the call lent the library.
pub(crate) struct Cx {
    values: Vec<JsValue>,
    /// The IDs of the web objects that the call put in ffi/runtime's table,
    /// which it frees as it returns: the library takes its own reference to
    /// what it keeps (`ffi/runtime/src/render_target`).
    lent: Vec<u32>,
    /// What a value that the context didn't hand out reads as.
    undefined: JsValue,
}

/// A JavaScript value, valid until the call or job that has it returns.
#[derive(Clone, Copy)]
pub(crate) struct Value(u32);

/// A JavaScript exception, which the call that returns it throws, or a job
/// that has it drops.
pub(crate) struct Throw(Value);

/// A result whose error is a JavaScript exception.
pub(crate) type JsResult<T> = Result<T, Throw>;

/// A JavaScript value that outlives the call that had it: strongly, or
/// weakly, until its value is collected. An entry of the instance's table,
/// which [`Cx::delete`] removes; it has no `Drop`, as Node-API's backend's
/// has none.
pub(crate) struct Ref(u64);

impl Ref {
    /// Another name for the same reference, which only one of them deletes.
    pub(crate) fn alias(reference: &Self) -> Self {
        Self(reference.0)
    }
}

/// A promise's resolution, which settles it once: an entry of the
/// instance's table of resolutions.
pub(crate) struct Deferred(u64);

/// What a reference holds.
enum Held {
    Strong(JsValue),
    Weak(js_sys::WeakRef),
}

/// The instance's references and resolutions, by their keys, which are never
/// reused, so that a reference that was deleted names nothing.
#[derive(Default)]
struct Tables {
    next: u64,
    references: HashMap<u64, Held>,
    deferreds: HashMap<u64, (Function, Function)>,
}

impl Tables {
    fn key(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
}

thread_local! {
    #[expect(clippy::disallowed_types, reason = "the instance's JavaScript values, on its one thread")]
    static TABLES: RefCell<Tables> = RefCell::new(Tables::default());
}

/// Runs `f` with the instance's tables, unless its thread is ending.
fn with_tables<R>(f: impl FnOnce(&mut Tables) -> R) -> Option<R> {
    TABLES.try_with(|tables| f(&mut tables.borrow_mut())).ok()
}

/// The class of a new error that the runtime throws.
#[derive(Clone, Copy)]
enum ErrorClass {
    Error,
    Type,
    Range,
}

impl Cx {
    /// A new context, for a call or a job.
    fn new() -> Self {
        Self { values: Vec::new(), lent: Vec::new(), undefined: JsValue::UNDEFINED }
    }

    /// `value`, as a value of this context.
    fn push(&mut self, value: JsValue) -> Value {
        let index = self.values.len() as u32;
        self.values.push(value);
        Value(index)
    }

    /// The JavaScript value of `value`.
    fn js(&self, value: Value) -> &JsValue {
        // A value is an index that this context handed out.
        self.values.get(value.0 as usize).unwrap_or(&self.undefined)
    }

    /// `result`, whose error is a JavaScript exception, as a result of this
    /// context.
    fn check(&mut self, result: Result<JsValue, JsValue>) -> JsResult<Value> {
        match result {
            Ok(value) => Ok(self.push(value)),
            Err(error) => Err(Throw(self.push(error))),
        }
    }

    /// The environment's identity: the instance has one.
    pub(crate) fn env_id(&self) -> usize {
        0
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
        let error: JsValue = match class {
            ErrorClass::Error => js_sys::Error::new(message).into(),
            ErrorClass::Type => js_sys::TypeError::new(message).into(),
            ErrorClass::Range => js_sys::RangeError::new(message).into(),
        };
        Throw(self.push(error))
    }

    pub(crate) fn undefined(&mut self) -> JsResult<Value> {
        Ok(self.push(JsValue::UNDEFINED))
    }

    pub(crate) fn boolean(&mut self, value: bool) -> JsResult<Value> {
        Ok(self.push(JsValue::from_bool(value)))
    }

    pub(crate) fn number(&mut self, value: f64) -> JsResult<Value> {
        Ok(self.push(JsValue::from_f64(value)))
    }

    pub(crate) fn bigint_i64(&mut self, value: i64) -> JsResult<Value> {
        Ok(self.push(JsValue::from(value)))
    }

    pub(crate) fn bigint_u64(&mut self, value: u64) -> JsResult<Value> {
        Ok(self.push(JsValue::from(value)))
    }

    pub(crate) fn string(&mut self, value: &str) -> JsResult<Value> {
        Ok(self.push(JsValue::from_str(value)))
    }

    /// A new `Uint8Array` of a copy of `bytes`.
    pub(crate) fn bytes(&mut self, bytes: &[u8]) -> JsResult<Value> {
        Ok(self.push(Uint8Array::from(bytes).into()))
    }

    pub(crate) fn object(&mut self) -> JsResult<Value> {
        Ok(self.push(Object::new().into()))
    }

    pub(crate) fn array(&mut self, length: usize) -> JsResult<Value> {
        Ok(self.push(Array::new_with_length(length as u32).into()))
    }

    /// Sets the property `key` of `object`.
    pub(crate) fn set(&mut self, object: Value, key: &str, value: Value) -> JsResult<()> {
        let result = Reflect::set(self.js(object), &JsValue::from_str(key), self.js(value));
        self.check(result.map(JsValue::from_bool)).map(drop)
    }

    /// The property `key` of `object`.
    pub(crate) fn get(&mut self, object: Value, key: &str) -> JsResult<Value> {
        let result = Reflect::get(self.js(object), &JsValue::from_str(key));
        self.check(result)
    }

    pub(crate) fn set_index(&mut self, array: Value, index: u32, value: Value) -> JsResult<()> {
        let result = Reflect::set_u32(self.js(array), index, self.js(value));
        self.check(result.map(JsValue::from_bool)).map(drop)
    }

    pub(crate) fn get_index(&mut self, array: Value, index: u32) -> JsResult<Value> {
        let result = Reflect::get_u32(self.js(array), index);
        self.check(result)
    }

    pub(crate) fn kind(&mut self, value: Value) -> JsResult<Kind> {
        let value = self.js(value);
        if value.is_null() {
            return Ok(Kind::Null);
        }
        Ok(match value.js_typeof().as_string().as_deref() {
            Some("undefined") => Kind::Undefined,
            Some("boolean") => Kind::Boolean,
            Some("number") => Kind::Number,
            Some("string") => Kind::String,
            Some("symbol") => Kind::Symbol,
            Some("object") => Kind::Object,
            Some("function") => Kind::Function,
            Some("bigint") => Kind::BigInt,
            _ => Kind::Other,
        })
    }

    /// A boolean's value; the caller checked its kind.
    pub(crate) fn bool_of(&mut self, value: Value) -> JsResult<bool> {
        Ok(self.js(value).as_bool().unwrap_or_default())
    }

    /// A number's value; the caller checked its kind.
    pub(crate) fn f64_of(&mut self, value: Value) -> JsResult<f64> {
        Ok(self.js(value).as_f64().unwrap_or_default())
    }

    /// A bigint's value, and whether it fits an `i64`.
    pub(crate) fn i64_of(&mut self, value: Value) -> JsResult<(i64, bool)> {
        Ok(i64::try_from(self.js(value).clone()).map_or((0, false), |value| (value, true)))
    }

    /// A bigint's value, and whether it fits a `u64`.
    pub(crate) fn u64_of(&mut self, value: Value) -> JsResult<(u64, bool)> {
        Ok(u64::try_from(self.js(value).clone()).map_or((0, false), |value| (value, true)))
    }

    /// A string's text; the caller checked its kind.
    pub(crate) fn string_of(&mut self, value: Value) -> JsResult<String> {
        Ok(self.js(value).as_string().unwrap_or_default())
    }

    pub(crate) fn is_array(&mut self, value: Value) -> JsResult<bool> {
        Ok(Array::is_array(self.js(value)))
    }

    /// An array's length; the caller checked that it is one.
    pub(crate) fn array_length(&mut self, value: Value) -> JsResult<u32> {
        Ok(self.js(value).unchecked_ref::<Array>().length())
    }

    /// A copy of the bytes of `value`, if it is a `Uint8Array`.
    pub(crate) fn bytes_of(&mut self, value: Value) -> JsResult<Option<Vec<u8>>> {
        Ok(self.js(value).dyn_ref::<Uint8Array>().map(Uint8Array::to_vec))
    }

    /// Calls `function` with `this` and `args`, which it passes as they are
    /// rather than in an array of their own, up to three of them.
    pub(crate) fn call(&mut self, function: Value, this: Value, args: &[Value]) -> JsResult<Value> {
        let Some(function) = self.js(function).dyn_ref::<Function>() else {
            return Err(self.type_error("the callee isn't a function"));
        };
        let this = self.js(this);
        let result = match *args {
            [] => function.call0(this),
            [a] => function.call1(this, self.js(a)),
            [a, b] => function.call2(this, self.js(a), self.js(b)),
            [a, b, c] => function.call3(this, self.js(a), self.js(b), self.js(c)),
            _ => {
                let list: Array = args.iter().map(|arg| self.js(*arg).clone()).collect();
                Reflect::apply(function, this, &list)
            }
        };
        self.check(result)
    }

    /// `new constructor(...args)`.
    pub(crate) fn construct(&mut self, constructor: Value, args: &[Value]) -> JsResult<Value> {
        let list: Array = args.iter().map(|arg| self.js(*arg).clone()).collect();
        let Some(constructor) = self.js(constructor).dyn_ref::<Function>().cloned() else {
            return Err(self.type_error("the constructor isn't a function"));
        };
        let result = Reflect::construct(&constructor, &list);
        self.check(result)
    }

    /// The global object.
    pub(crate) fn global(&mut self) -> JsResult<Value> {
        Ok(self.push(js_sys::global().into()))
    }

    /// A new promise, and its resolution.
    pub(crate) fn promise(&mut self) -> JsResult<(Deferred, Value)> {
        let mut functions = None;
        let promise = js_sys::Promise::new(&mut |resolve, reject| functions = Some((resolve, reject)));
        let Some(functions) = functions else { return Err(self.plain_error("the promise gave no resolution")) };
        let Some(key) = with_tables(|tables| {
            let key = tables.key();
            tables.deferreds.insert(key, functions);
            key
        }) else {
            return Err(self.plain_error("the module's instance is ending"));
        };
        Ok((Deferred(key), self.push(promise.into())))
    }

    /// Resolves `deferred`'s promise with `value`.
    #[expect(clippy::needless_pass_by_value, reason = "a resolution settles once, as Node-API's does")]
    pub(crate) fn resolve(&mut self, deferred: Deferred, value: Value) -> JsResult<()> {
        self.settle(&deferred, value, |functions| &functions.0)
    }

    /// Rejects `deferred`'s promise with `throw`'s exception.
    #[expect(clippy::needless_pass_by_value, reason = "a resolution settles once, as Node-API's does")]
    pub(crate) fn reject(&mut self, deferred: Deferred, throw: Throw) -> JsResult<()> {
        self.settle(&deferred, throw.0, |functions| &functions.1)
    }

    fn settle(
        &mut self,
        deferred: &Deferred,
        value: Value,
        pick: impl FnOnce(&(Function, Function)) -> &Function,
    ) -> JsResult<()> {
        let functions = with_tables(|tables| tables.deferreds.remove(&deferred.0)).flatten();
        let Some(functions) = functions else { return Ok(()) };
        let result = pick(&functions).call1(&JsValue::UNDEFINED, self.js(value));
        self.check(result).map(drop)
    }

    /// A reference to `value`: strong, which keeps it alive, or weak.
    pub(crate) fn reference(&mut self, value: Value, strong: bool) -> JsResult<Ref> {
        let value = self.js(value).clone();
        let held = if strong {
            Held::Strong(value)
        } else {
            let Some(object) = value.dyn_ref::<Object>() else {
                return Err(self.type_error("only an object has a weak reference"));
            };
            Held::Weak(js_sys::WeakRef::new(object))
        };
        let key = with_tables(|tables| {
            let key = tables.key();
            tables.references.insert(key, held);
            key
        });
        key.map(Ref).ok_or_else(|| self.plain_error("the module's instance is ending"))
    }

    /// The value of `reference`, unless it was weak and its value was
    /// collected.
    pub(crate) fn deref(&mut self, reference: &Ref) -> JsResult<Option<Value>> {
        let value = with_tables(|tables| match tables.references.get(&reference.0)? {
            Held::Strong(value) => Some(value.clone()),
            Held::Weak(weak) => weak.deref().map(JsValue::from),
        })
        .flatten();
        Ok(value.map(|value| self.push(value)))
    }

    /// Deletes `reference`.
    #[expect(clippy::needless_pass_by_value, reason = "a reference is deleted once")]
    pub(crate) fn delete(&mut self, reference: Ref) {
        let held = with_tables(|tables| tables.references.remove(&reference.0));
        drop(held);
    }

    /// Refuses a native pointer: a browser's JavaScript can't link an object
    /// or function into the library's module, so an address names nothing
    /// that the library could use.
    pub(crate) fn native_pointer(&mut self, _: u64, name: Name<'_>) -> JsResult<NativePointer> {
        let error = mln_style::error::Error::unsupported(format!(
            "{name} is a native pointer, which a browser's JavaScript can't give"
        ));
        Err(super::throw(self, error))
    }

    /// Lends the library `value`, a JavaScript object, for this call: its
    /// web object, which names it in ffi/runtime's table until the call
    /// returns.
    pub(crate) fn lend(&mut self, value: Value, name: Name<'_>) -> JsResult<WebObject> {
        if self.kind(value)? != Kind::Object {
            return Err(super::value::type_error(self, name, "an object"));
        }
        let id = mln_ffi_runtime::web::insert(self.js(value).clone());
        self.lent.push(id);
        WebObject::new(id).ok_or_else(|| self.plain_error("the web objects' table gave no ID"))
    }

    /// The JavaScript object that the library's `object` names.
    pub(crate) fn web_object(&mut self, object: WebObject) -> JsResult<Value> {
        match mln_ffi_runtime::web::object(object) {
            Ok(value) => Ok(self.push(value)),
            Err(error) => Err(super::throw(self, error)),
        }
    }
}

impl Drop for Cx {
    fn drop(&mut self) {
        for id in self.lent.drain(..) {
            mln_ffi_runtime::web::release(id);
        }
    }
}

/// The error of a library call that panicked.
fn panicked(cx: &mut Cx, message: &str) -> Throw {
    super::throw(cx, mln_ffi_runtime::panicked(message))
}
