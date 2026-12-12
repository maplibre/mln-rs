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

#[cfg(any(target_family = "wasm", test))]
mod objects {
    use core::num::NonZeroU32;

    const GENERATION_BITS: u32 = 16;
    const INDEX_BITS: u32 = 16;
    const MAX_GENERATION: u32 = (1 << GENERATION_BITS) - 1;
    const MAX_INDEX: u32 = (1 << INDEX_BITS) - 1;

    /// An `mln_web_object`: a slot's index above the generation it was
    /// filled with, from 1, as in `handles.rs`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct WebObject(NonZeroU32);

    impl WebObject {
        pub(crate) fn new(handle: u32) -> Option<Self> {
            NonZeroU32::new(handle).map(Self)
        }

        pub(crate) const fn handle(self) -> u32 {
            self.0.get()
        }

        const fn index(self) -> usize {
            (self.0.get() >> GENERATION_BITS) as usize
        }

        const fn generation(self) -> u32 {
            self.0.get() & MAX_GENERATION
        }
    }

    /// The objects, by handle. A released slot's generation advances, and
    /// one whose generation runs out is never filled again.
    pub(crate) struct Table<T> {
        slots: Vec<Slot<T>>,
        free: Vec<u32>,
    }

    struct Slot<T> {
        generation: u32,
        object: Option<T>,
    }

    impl<T> Table<T> {
        pub(crate) const fn new() -> Self {
            Self { slots: Vec::new(), free: Vec::new() }
        }

        /// Stores `value` and returns its handle, or `None` when the table
        /// is full.
        pub(crate) fn insert(&mut self, value: T) -> Option<WebObject> {
            let (index, generation) = if let Some(index) = self.free.pop() {
                let slot = &mut self.slots[index as usize];
                slot.object = Some(value);
                (index, slot.generation)
            } else {
                let index = u32::try_from(self.slots.len()).ok().filter(|index| *index <= MAX_INDEX)?;
                self.slots.push(Slot { generation: 1, object: Some(value) });
                (index, 1)
            };
            WebObject::new((index << GENERATION_BITS) | generation)
        }

        pub(crate) fn get(&self, object: WebObject) -> Option<&T> {
            let slot = self.slots.get(object.index())?;
            slot.object.as_ref().filter(|_| slot.generation == object.generation())
        }

        pub(crate) fn release(&mut self, object: WebObject) {
            let Some(slot) = self.slots.get_mut(object.index()) else { return };
            if slot.generation != object.generation() || slot.object.take().is_none() {
                return;
            }
            slot.generation += 1;
            if slot.generation <= MAX_GENERATION {
                self.free.push(object.index() as u32);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_released_handle_names_no_object_after_its_slot_is_refilled() {
            let mut table = Table::new();
            let first = table.insert("first").unwrap();
            table.release(first);
            let second = table.insert("second").unwrap();

            assert_ne!(first.handle(), second.handle());
            assert_eq!(table.get(first), None);
            assert_eq!(table.get(second), Some(&"second"));
        }

        #[test]
        fn releasing_a_stale_handle_leaves_the_slots_new_object() {
            let mut table = Table::new();
            let lent = table.insert("frame texture").unwrap();
            table.release(lent);
            let host = table.insert("host canvas").unwrap();

            table.release(lent);

            assert_eq!(table.get(host), Some(&"host canvas"));
        }

        #[test]
        fn an_exhausted_slot_is_retired() {
            let mut table = Table::new();
            let first = table.insert("first").unwrap();
            table.slots[0].generation = MAX_GENERATION;
            let last = WebObject::new(MAX_GENERATION).unwrap();
            table.release(last);
            let next = table.insert("next").unwrap();

            assert_eq!(table.free, Vec::<u32>::new());
            assert_ne!(next, first);
            assert_ne!(next, last);
            assert_eq!(table.get(last), None);
            assert_eq!(table.get(next), Some(&"next"));
        }
    }
}

#[cfg(target_family = "wasm")]
mod table {
    use wasm_bindgen::prelude::*;

    use super::objects::{Table, WebObject};
    use crate::error::Error;

    thread_local! {
        #[expect(clippy::disallowed_types, reason = "thread-local !Send JS object table on single-threaded wasm32")]
        static TABLE: std::cell::RefCell<Table<JsValue>> = const { std::cell::RefCell::new(Table::new()) };
    }

    /// Puts `value` in the table, and returns its handle: an
    /// `mln_web_object`, which `mln_web_object_release()` releases, or 0
    /// when the table is full.
    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[wasm_bindgen(js_name = mlnWebObjectInsert)]
    #[must_use]
    pub fn insert(value: JsValue) -> u32 {
        TABLE.with(|table| table.borrow_mut().insert(value)).map_or(0, WebObject::handle)
    }

    /// The object of a handle, or `undefined` for one that names none.
    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[wasm_bindgen(js_name = mlnWebObjectGet)]
    #[must_use]
    pub fn get(handle: u32) -> JsValue {
        object(handle).unwrap_or(JsValue::UNDEFINED)
    }

    /// The object of `handle`, if it names one.
    fn object(handle: u32) -> Option<JsValue> {
        let object = WebObject::new(handle)?;
        TABLE.with(|table| table.borrow().get(object).cloned())
    }

    /// The object of a descriptor's `name`d handle, which must name one.
    pub(crate) fn required(handle: u32, name: &str) -> Result<JsValue, Error> {
        if handle == 0 {
            return Err(Error::invalid_argument(format!("{name} must not be 0")));
        }
        object(handle).ok_or_else(|| Error::invalid_argument(format!("{name} names no object")))
    }

    pub(crate) fn release(handle: u32) {
        let Some(object) = WebObject::new(handle) else { return };
        TABLE.with(|table| table.borrow_mut().release(object));
    }

    /// A handle that the library lends the host, released when dropped.
    #[cfg(feature = "gl")]
    pub(crate) struct OwnedWebObject(WebObject);

    #[cfg(feature = "gl")]
    impl OwnedWebObject {
        pub(crate) fn new(value: JsValue) -> Result<Self, Error> {
            TABLE
                .with(|table| table.borrow_mut().insert(value))
                .map(Self)
                .ok_or_else(|| Error::failed("the web object table is full"))
        }

        pub(crate) const fn handle(&self) -> u32 {
            self.0.handle()
        }
    }

    #[cfg(feature = "gl")]
    impl Drop for OwnedWebObject {
        fn drop(&mut self) {
            TABLE.with(|table| table.borrow_mut().release(self.0));
        }
    }
}

#[cfg(all(target_family = "wasm", feature = "gl"))]
pub(crate) use table::OwnedWebObject;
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

/// The entry point of the tile workers' Web Workers, whose script the
/// package ships.
#[cfg(target_family = "wasm")]
mod tile_worker {
    use wasm_bindgen::prelude::*;

    /// Runs tile workers for the map side at the other end of `port`.
    ///
    /// When `registry` is omitted or `0` (`MLN_HANDLE_NULL`), tile workers lay
    /// out with the default built-in registry. Pass an `mln_registry` handle
    /// built on this Web Worker instance when the map uses custom plugin layer
    /// types, expression functions, or projections.
    #[expect(unreachable_pub, reason = "wasm-bindgen exports only `pub` functions")]
    #[wasm_bindgen(js_name = mlnWebServeTileWorker)]
    pub fn serve(
        port: &web_sys::MessagePort,
        registry: Option<u64>,
        data_cache_bytes: Option<u32>,
    ) -> Result<(), JsValue> {
        let (registry, keep_alive) = match registry {
            None | Some(0) => (crate::registry::registry(), None),
            Some(handle) => {
                let entry = crate::registry::resolve(handle).map_err(|error| JsValue::from_str(error.message()))?;
                let keep_alive = std::sync::Arc::clone(&entry.keep_alive);
                let keep_alive: std::sync::Arc<dyn std::any::Any + Send + Sync> = keep_alive;
                (std::sync::Arc::clone(&entry.registry), Some(keep_alive))
            }
        };
        mln_runtime::web::tile_worker::serve_with_cache_bytes(port, registry, keep_alive, data_cache_bytes);
        Ok(())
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
