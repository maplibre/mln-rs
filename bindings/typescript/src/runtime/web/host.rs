//! The native table as a JavaScript object, its functions' calls, the
//! package's hooks, and the wrapping of objects.
//!
//! [`native`], the module's export, makes an object with a function for each
//! function of the native table, as Node-API's backend defines them on
//! `exports`. A wrapped object is an entry of the instance's table of
//! wrapped objects, whose key a `WeakMap` gives for the JavaScript object,
//! and a `FinalizationRegistry` drops the entry once the object is
//! collected.

#![expect(
    clippy::disallowed_types,
    reason = "the instance's hooks and objects live on its one thread, and no borrow of them spans a call out"
)]

use core::cell::RefCell;
use std::sync::Arc;

use js_sys::{Array, FinalizationRegistry, Function, Object, Reflect, WeakMap};
use mln_style::hash::HashMap;
use wasm_bindgen::prelude::*;

use super::{Cx, JsResult, Poster, Throw, Value, panicked};
use crate::runtime::object::{Wrappable, Wrapped};
use crate::runtime::{Args, Export, Kind, Name};

#[wasm_bindgen(inline_js = "export function variadic(call) { return (...args) => call(args); }")]
extern "C" {
    /// A function that calls `call` with its arguments as an array.
    fn variadic(call: &JsValue) -> Function;
}

/// What the package's TypeScript gives the module at `init`.
struct Hooks {
    /// `create(id)`: a new instance of the class of the object type, stream
    /// or signal `id`, whose constructor doesn't run.
    create: Function,
    /// The class `MapLibreError`.
    error: Function,
}

/// The instance's wrapped objects.
struct Objects {
    next: f64,
    wrapped: HashMap<u64, Wrapped>,
    /// Each wrapped JavaScript object's key.
    keys: WeakMap,
    /// Drops a collected object's entry.
    collected: FinalizationRegistry,
}

thread_local! {
    #[expect(clippy::disallowed_types, reason = "the package's hooks, on the instance's one thread")]
    static HOOKS: RefCell<Option<Hooks>> = const { RefCell::new(None) };
    #[expect(clippy::disallowed_types, reason = "the instance's wrapped objects, on its one thread")]
    static OBJECTS: RefCell<Objects> = RefCell::new(Objects {
        next: 0.0,
        wrapped: HashMap::default(),
        keys: WeakMap::new(),
        collected: FinalizationRegistry::new(
            Closure::<dyn Fn(JsValue)>::new(finalize).into_js_value().unchecked_ref(),
        ),
    });
    /// The native table's object, which [`native`] makes once.
    static NATIVE: Object = table();
}

/// The native table: an object of the binding surface's functions and the
/// runtime's own, by their names, for the package's `bind()`.
#[wasm_bindgen]
#[must_use]
#[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
pub fn native() -> Object {
    NATIVE.with(Clone::clone)
}

fn table() -> Object {
    let object = Object::new();
    let functions = crate::generated::MODULES.iter().copied().flatten().chain(crate::runtime::FUNCTIONS);
    for export in functions {
        let call = Closure::<dyn Fn(Array) -> Result<JsValue, JsValue>>::new(move |args: Array| call(export, &args));
        let function = variadic(&call.into_js_value());
        let _ = Reflect::set(&object, &JsValue::from_str(export.0), &function);
    }
    object
}

/// Calls `export` with `args`, and throws its error.
fn call(export: &'static Export, args: &Array) -> Result<JsValue, JsValue> {
    let mut cx = Cx::new();
    let values = args.iter().map(|arg| cx.push(arg)).collect();
    let undefined = cx.push(JsValue::UNDEFINED);
    let args = Args::new(values, undefined);
    let result = match mln_engine::exec::panic::catch(|| (export.1)(&mut cx, &args)) {
        Ok(result) => result,
        Err(message) => Err(panicked(&mut cx, &message)),
    };
    match result {
        Ok(value) => Ok(cx.js(value).clone()),
        Err(Throw(error)) => Err(cx.js(error).clone()),
    }
}

impl Cx {
    /// What posts jobs to the instance's thread.
    #[expect(
        clippy::unnecessary_wraps,
        clippy::unused_self,
        reason = "Node-API's backend's poster is its environment's, which can be missing"
    )]
    pub(crate) fn poster(&mut self) -> JsResult<Poster> {
        Ok(Poster)
    }

    /// Keeps the package's hooks: `create`, which makes an instance of a
    /// class by its id, and the class `MapLibreError`.
    pub(crate) fn init(&mut self, create: Value, error: Value) -> JsResult<()> {
        let (Some(create), Some(error)) =
            (self.js(create).dyn_ref::<Function>().cloned(), self.js(error).dyn_ref::<Function>().cloned())
        else {
            return Err(self.type_error("the hooks must be functions"));
        };
        HOOKS.with(|hooks| *hooks.borrow_mut() = Some(Hooks { create, error }));
        Ok(())
    }

    /// A new instance of the class of `id`, whose constructor doesn't run.
    pub(crate) fn create(&mut self, id: &str) -> JsResult<Value> {
        let Some(create) = HOOKS.with(|hooks| hooks.borrow().as_ref().map(|hooks| hooks.create.clone())) else {
            return Err(self.plain_error("the package didn't initialize the module"));
        };
        let result = create.call1(&JsValue::UNDEFINED, &JsValue::from_str(id));
        self.check(result)
    }

    /// A `MapLibreError` of `kind` with `message`, to throw.
    pub(crate) fn library_error(&mut self, kind: &str, message: &str) -> Throw {
        let Some(class) = HOOKS.with(|hooks| hooks.borrow().as_ref().map(|hooks| hooks.error.clone())) else {
            return self.plain_error(message);
        };
        let class = self.push(class.into());
        let made = self.string(message).and_then(|message| {
            let kind = self.string(kind)?;
            self.construct(class, &[message, kind])
        });
        match made {
            Ok(error) => Throw(error),
            Err(throw) => throw,
        }
    }

    /// Wraps `wrapped` in `object`, which holds it until it's collected.
    pub(crate) fn wrap(&mut self, object: Value, wrapped: Wrapped) -> JsResult<()> {
        let target = self.js(object).clone();
        if !target.is_object() {
            return Err(self.type_error("only an object wraps a value"));
        }
        let wrapped = OBJECTS.with(|objects| {
            let mut objects = objects.borrow_mut();
            if objects.keys.has(target.unchecked_ref()) {
                return Some(wrapped);
            }
            objects.next += 1.0;
            let key = objects.next;
            objects.keys.set(target.unchecked_ref(), &JsValue::from_f64(key));
            objects.collected.register(&target, &JsValue::from_f64(key));
            objects.wrapped.insert(key as u64, wrapped);
            None
        });
        match wrapped {
            None => Ok(()),
            Some(wrapped) => {
                drop(wrapped);
                Err(self.plain_error("the object wraps a value already"))
            }
        }
    }

    /// What `object` holds, if it is one that the module wrapped.
    pub(crate) fn unwrap(&mut self, object: Value) -> JsResult<Option<Arc<dyn Wrappable>>> {
        if self.kind(object)? != Kind::Object {
            return Ok(None);
        }
        let target = self.js(object).clone();
        Ok(OBJECTS.with(|objects| {
            let objects = objects.borrow();
            let key = objects.keys.get(target.unchecked_ref()).as_f64()?;
            objects.wrapped.get(&(key as u64)).map(|wrapped| Arc::clone(&wrapped.object))
        }))
    }
}

/// Drops what a collected object wrapped, by its key.
#[expect(clippy::needless_pass_by_value, reason = "the registry's callback takes its value")]
fn finalize(key: JsValue) {
    let Some(key) = key.as_f64() else { return };
    let wrapped = OBJECTS.try_with(|objects| objects.borrow_mut().wrapped.remove(&(key as u64))).ok().flatten();
    let Some(Wrapped { object, finalize }) = wrapped else { return };
    let _ = mln_engine::exec::panic::catch(move || {
        if let Some(finalize) = finalize {
            finalize(&mut Cx::new());
        }
        drop(object);
    });
}

/// `serveTileWorker(port, registry?)`: serves the tile workers of the map
/// at the other end of `port`, a `MessagePort`, in this instance, a tile
/// worker's Web Worker, which lays out with `registry`, or the default
/// registry.
pub(crate) fn serve_tile_worker(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    let Some(port) = cx.js(args.get(0)).dyn_ref::<web_sys::MessagePort>().cloned() else {
        return Err(crate::runtime::value::type_error(cx, Name::Arg("port"), "a MessagePort"));
    };
    let registry = crate::runtime::value::optional(cx, &args.get(1), |cx, value| {
        crate::generated::registry::decode_registry(cx, value, Name::Arg("registry"))
    })?;
    let registry = match registry {
        Some(registry) => Arc::clone(registry.registry()),
        None => mln_ffi_runtime::registry::default_registry(),
    };
    mln_runtime::web::tile_worker::serve(&port, registry);
    cx.undefined()
}
