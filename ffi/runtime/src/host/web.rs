//! Instance-local JavaScript object handles and worker registries.

mod table {
    use wasm_bindgen::prelude::*;

    use crate::host::error::Error;

    /// The objects, by handle; handle `index + 1` is at `index`.
    struct Table {
        objects: Vec<Option<JsValue>>,
        free: Vec<u32>,
    }

    thread_local! {
        #[expect(clippy::disallowed_types, reason = "thread-local !Send JS object table on single-threaded wasm32")]
        static TABLE: std::cell::RefCell<Table> =
            const { std::cell::RefCell::new(Table { objects: Vec::new(), free: Vec::new() }) };
    }

    /// Puts `value` in the table, and returns its handle: an
    /// `mln_web_object`, which `mln_web_object_release()` releases.
    #[must_use]
    pub fn insert(value: JsValue) -> u32 {
        TABLE.with(|table| {
            let mut table = table.borrow_mut();
            if let Some(handle) = table.free.pop() {
                table.objects[handle as usize - 1] = Some(value);
                handle
            } else {
                table.objects.push(Some(value));
                table.objects.len() as u32
            }
        })
    }

    /// The object of a handle, or `undefined` for one that names none.
    #[must_use]
    pub fn get(handle: u32) -> JsValue {
        object(handle).unwrap_or(JsValue::UNDEFINED)
    }

    /// The object of `handle`, if it names one.
    #[must_use]
    pub fn object(handle: u32) -> Option<JsValue> {
        let index = (handle as usize).checked_sub(1)?;
        TABLE.with(|table| table.borrow().objects.get(index).cloned().flatten())
    }

    /// The object of a descriptor's `name`d handle, which must name one.
    pub(crate) fn required(handle: u32, name: &str) -> Result<JsValue, Error> {
        if handle == 0 {
            return Err(Error::invalid_argument(format!("{name} must not be 0")));
        }
        object(handle).ok_or_else(|| Error::invalid_argument(format!("{name} names no object")))
    }

    pub fn release(handle: u32) {
        let Some(index) = (handle as usize).checked_sub(1) else { return };
        TABLE.with(|table| {
            let mut table = table.borrow_mut();
            if table.objects.get_mut(index).and_then(Option::take).is_some() {
                table.free.push(handle);
            }
        });
    }

    /// A handle that the library lends the host, released when dropped.
    #[cfg(any(has_webgl, feature = "webgpu"))]
    pub(crate) struct OwnedWebObject(u32);

    #[cfg(any(has_webgl, feature = "webgpu"))]
    impl OwnedWebObject {
        pub(crate) fn new(value: JsValue) -> Self {
            Self(insert(value))
        }

        pub(crate) const fn handle(&self) -> u32 {
            self.0
        }
    }

    #[cfg(any(has_webgl, feature = "webgpu"))]
    impl Drop for OwnedWebObject {
        fn drop(&mut self) {
            release(self.0);
        }
    }
}

#[cfg(all(target_family = "wasm", any(has_webgl, feature = "webgpu")))]
pub(crate) use table::OwnedWebObject;
pub(crate) use table::required;
pub use table::{get, insert, object, release};
pub use tile_worker::{build_registry, serve};

/// The entry point of the tile workers' Web Workers, whose script the
/// package ships.
mod tile_worker {
    use wasm_bindgen::prelude::*;

    use crate::host::registry;

    // The worker receives structured clones of the map's registry steps.
    // Replay them locally so it needs only the platform bridge.
    fn replay(builder: u64, steps: &js_sys::Array) -> Result<u64, JsValue> {
        use mln_rpc::api::{LoadPlugin, PluginModule, Service};

        use crate::host::rpc::Application;

        for step in steps.iter() {
            let kind = js_sys::Reflect::get(&step, &"kind".into())?;
            if kind == "builtins" {
                continue;
            }
            if kind == "experimentalStyle" {
                registry::enable_experimental_style(builder)?;
            } else if kind == "plugin" {
                let config = js_sys::Reflect::get(&step, &"config".into())?.dyn_into::<js_sys::Uint8Array>()?.to_vec();
                let module = super::table::insert(js_sys::Reflect::get(&step, &"module".into())?);
                let result =
                    Application::load_plugin(builder, LoadPlugin { module: PluginModule::Web(module), config });
                super::table::release(module);
                result?;
            } else {
                return Err("unknown tile worker registry step".into());
            }
        }
        registry::build(builder).map_err(Into::into)
    }

    impl From<crate::host::error::Error> for JsValue {
        fn from(error: crate::host::error::Error) -> Self {
            Self::from_str(error.message())
        }
    }

    /// Builds the registry for one tile worker session in this instance.
    pub fn build_registry(builtins: bool, steps: &js_sys::Array) -> Result<u64, JsValue> {
        let builder = registry::create_builder(builtins)?;
        let result = replay(builder, steps);
        let _ = registry::dispose_builder(builder);
        result
    }

    /// Runs tile workers for multiplexed map `session`.
    ///
    /// When `registry` is omitted or `0` (`MLN_HANDLE_NULL`), tile workers lay
    /// out with the default built-in registry. Pass an `mln_registry` handle
    /// built on this Web Worker instance when the map uses custom plugin layer
    /// types, expression functions, or projections.
    pub fn serve(session: u32, registry: Option<u64>, data_cache_bytes: Option<u32>) -> Result<(), JsValue> {
        let (registry, keep_alive) = match registry {
            None | Some(0) => (registry::registry(), None),
            Some(handle) => {
                let entry = registry::resolve(handle)?;
                let keep_alive = std::sync::Arc::clone(&entry.keep_alive);
                let keep_alive: std::sync::Arc<dyn std::any::Any + Send + Sync> = keep_alive;
                (std::sync::Arc::clone(&entry.registry), Some(keep_alive))
            }
        };
        crate::web::tile_worker::serve_with_cache_bytes(session, registry, keep_alive, data_cache_bytes);
        Ok(())
    }
}

#[cfg(feature = "plugins")]
pub use super::plugin_host::web::{commit_plugin_host_call, handle_plugin_host_call, set_bridge};
