//! The JavaScript objects that a browser host lends the library, by the IDs
//! that [`WebObject`]s carry: a table of the instance's, which the adapter
//! fills as the host hands it objects; the steps that built a registry,
//! which tile workers' Web Workers replay; and the serving of a tile
//! worker's Web Worker, which replays them ([`serve_tile_worker`]).

use std::sync::Arc;

use mln_runtime::web::{WebWorkerPlugin, WebWorkerRegistryStep};
use mln_style::error::Error;
use wasm_bindgen::JsValue;

use crate::vocab::WebObject;

/// The objects, by ID; ID `index + 1` is at `index`.
struct Table {
    objects: Vec<Option<JsValue>>,
    free: Vec<u32>,
}

thread_local! {
    #[expect(clippy::disallowed_types, reason = "thread-local !Send JS object table on single-threaded wasm32")]
    static TABLE: std::cell::RefCell<Table> =
        const { std::cell::RefCell::new(Table { objects: Vec::new(), free: Vec::new() }) };
}

/// Puts `value` in the table, and returns its ID, which [`release`] frees.
#[must_use]
pub fn insert(value: JsValue) -> u32 {
    TABLE.with(|table| {
        let mut table = table.borrow_mut();
        if let Some(id) = table.free.pop() {
            table.objects[id as usize - 1] = Some(value);
            id
        } else {
            table.objects.push(Some(value));
            table.objects.len() as u32
        }
    })
}

/// The object of `id`, if it names one.
#[must_use]
pub fn get(id: u32) -> Option<JsValue> {
    let index = (id as usize).checked_sub(1)?;
    TABLE.with(|table| table.borrow().objects.get(index).cloned().flatten())
}

/// Frees `id`, if it names an object.
pub fn release(id: u32) {
    let Some(index) = (id as usize).checked_sub(1) else { return };
    // Once the thread's table is gone, so are its objects.
    let _ = TABLE.try_with(|table| {
        let mut table = table.borrow_mut();
        if table.objects.get_mut(index).and_then(Option::take).is_some() {
            table.free.push(id);
        }
    });
}

/// The object that `object` names.
///
/// # Errors
///
/// Fails with `ErrorKind::InvalidArgument` when the table holds no object of
/// its ID.
pub fn object(object: WebObject) -> Result<JsValue, Error> {
    get(object.get()).ok_or_else(|| Error::invalid_argument(format!("web object {} names no object", object.get())))
}

/// An object that the library holds in the table, by its ID, until the last
/// clone of its holder drops.
struct Held(u32);

impl Drop for Held {
    fn drop(&mut self) {
        release(self.0);
    }
}

/// One of [`RegistrySteps`], with its plugin's module in the table.
#[derive(Clone)]
enum RegistryStep {
    Builtins,
    Plugin { module: Arc<Held>, config: Vec<u8> },
}

/// The steps that built a registry, in order: its built-ins and the
/// WebAssembly plugin modules that loaded into it, which tile workers' Web
/// Workers replay to build theirs. It holds the modules in the object table,
/// so that it is `Send` and `Sync` as a registry is.
#[derive(Clone, Default)]
pub(crate) struct RegistrySteps(Vec<RegistryStep>);

impl RegistrySteps {
    /// The steps of the default registry: the built-ins.
    pub(crate) fn builtins() -> Self {
        Self(vec![RegistryStep::Builtins])
    }

    pub(crate) fn push_builtins(&mut self) {
        self.0.push(RegistryStep::Builtins);
    }

    pub(crate) fn push_plugin(&mut self, module: JsValue, config: Vec<u8>) {
        self.0.push(RegistryStep::Plugin { module: Arc::new(Held(insert(module))), config });
    }

    /// The steps, with their modules.
    pub(crate) fn steps(&self) -> Vec<WebWorkerRegistryStep> {
        self.0
            .iter()
            .filter_map(|step| match step {
                RegistryStep::Builtins => Some(WebWorkerRegistryStep::Builtins),
                RegistryStep::Plugin { module, config } => get(module.0)
                    .map(|module| WebWorkerRegistryStep::Plugin(WebWorkerPlugin { module, config: config.clone() })),
            })
            .collect()
    }
}

/// Serves the tile workers of the map side at the other end of `port`, a
/// tile worker's Web Worker's end, with a registry that `registry_steps`
/// builds: the `registrySteps` of the map side's message, each
/// `{kind: "builtins"}` or `{kind: "plugin", module, config}`, or the
/// default registry without them. `data_cache_bytes`, the `dataCacheBytes`
/// of the message, bounds the port's data caches, or a default bounds them
/// without it.
///
/// The port's tile workers keep the registry, and the instances of its
/// plugins' modules, until the map side disconnects.
///
/// # Errors
///
/// What building the registry failed with, after the port got
/// `{setupError: message}`, which tells the map side not to start this Web
/// Worker again, and closed.
pub fn serve_tile_worker(
    port: &web_sys::MessagePort,
    registry_steps: Option<&js_sys::Array>,
    data_cache_bytes: Option<u32>,
) -> Result<(), Error> {
    let registry = match registry_steps {
        None => crate::api::registry::Registry::default(),
        Some(steps) => match replay(steps) {
            Ok(registry) => registry,
            Err(error) => {
                let message = js_sys::Object::new();
                let _ = js_sys::Reflect::set(
                    &message,
                    &JsValue::from_str("setupError"),
                    &JsValue::from_str(&error.message),
                );
                let _ = port.post_message(&message);
                port.close();
                return Err(error);
            }
        },
    };
    let keep_alive: Arc<dyn core::any::Any + Send + Sync> = Arc::new(registry.clone());
    mln_runtime::web::tile_worker::serve_with_cache_bytes(
        port,
        Arc::clone(registry.registry()),
        Some(keep_alive),
        data_cache_bytes,
    );
    Ok(())
}

/// A registry built by `steps`, as [`serve_tile_worker`] reads them.
fn replay(steps: &js_sys::Array) -> Result<crate::api::registry::Registry, Error> {
    use wasm_bindgen::JsCast as _;

    use crate::api::registry::{PluginModule, PluginWebModule, RegistryBuilder};

    let field = |step: &JsValue, name: &str| js_sys::Reflect::get(step, &JsValue::from_str(name)).unwrap_or_default();
    let builder = RegistryBuilder::create();
    for step in steps.iter() {
        match field(&step, "kind").as_string().as_deref() {
            Some("builtins") => builder.register_builtins()?,
            Some("plugin") => {
                let config = field(&step, "config")
                    .dyn_into::<js_sys::Uint8Array>()
                    .map(|config| config.to_vec())
                    .map_err(|_| Error::invalid_argument("a plugin step's config is not a Uint8Array"))?;
                let module = Held(insert(field(&step, "module")));
                let object = WebObject::new(module.0)
                    .ok_or_else(|| Error::failed("the object table gave the plugin's module no ID"))?;
                builder.load_plugin(PluginModule::WebModule(PluginWebModule { module: object, config }))?;
            }
            kind => return Err(Error::invalid_argument(format!("a registry step's kind is {kind:?}"))),
        }
    }
    builder.build()
}
