//! `registry.h`: build immutable registries of layer types, source types,
//! expression functions, and projections for runtimes, and load compiled plugin
//! modules.

use std::any::Any;
use std::sync::{Arc, LazyLock};

use mln_builtins::register_builtins;
use mln_engine::{Registry, RegistryBuilder};
use mln_style::error::ErrorKind;
use mln_style::expression::functions::RegisterError;
use parking_lot::Mutex;

use crate::host::error::Error;
use crate::host::handles::{HandleKind, HandleTable};
use crate::host::types::{
    mln_diagnostic, mln_plugin_entry_point_module, mln_registry, mln_registry_builder, mln_status,
};

/// Type-erased callback registrations held alive by a registry builder,
/// built registry, runtime, or map so `release_user_data` runs once after
/// every owner drops.
pub(crate) type KeepAlive = Arc<Vec<Arc<dyn Any + Send + Sync>>>;

#[cfg(target_family = "wasm")]
pub(crate) mod web_plugins {
    use std::sync::Arc;

    use mln_style::hash::HashMap;

    use crate::web::WebWorkerRegistryStep;

    #[derive(Default)]
    struct Table {
        next_id: u64,
        entries: HashMap<u64, Vec<WebWorkerRegistryStep>>,
    }

    thread_local! {
        #[expect(clippy::disallowed_types, reason = "thread-local !Send JS WebWorkerRegistryStep table on single-threaded wasm32")]
        static TABLE: std::cell::RefCell<Table> = std::cell::RefCell::default();
    }

    fn with_table<R>(f: impl FnOnce(&mut Table) -> R) -> Option<R> {
        TABLE.try_with(|table| f(&mut table.borrow_mut())).ok()
    }

    struct Slot {
        id: u64,
    }

    impl Drop for Slot {
        fn drop(&mut self) {
            let _ = with_table(|table| table.entries.remove(&self.id));
        }
    }

    /// A `Send + Sync` handle to the ordered [`WebWorkerRegistryStep`]s stored
    /// on this single-threaded wasm32 instance.
    #[derive(Clone, Default)]
    pub(crate) struct WebRegistrySteps {
        slot: Option<Arc<Slot>>,
    }

    impl WebRegistrySteps {
        pub(crate) fn from_vec(steps: Vec<WebWorkerRegistryStep>) -> Self {
            if steps.is_empty() {
                return Self::default();
            }
            let slot = with_table(|table| {
                let id = table.next_id;
                table.next_id += 1;
                table.entries.insert(id, steps);
                Arc::new(Slot { id })
            });
            Self { slot }
        }

        pub(crate) fn push(&mut self, step: WebWorkerRegistryStep) {
            if let Some(slot) = &self.slot {
                let _ = with_table(|table| {
                    if let Some(list) = table.entries.get_mut(&slot.id) {
                        list.push(step);
                    }
                });
            } else {
                *self = Self::from_vec(vec![step]);
            }
        }

        pub(crate) fn clone_all(&self) -> Vec<WebWorkerRegistryStep> {
            let Some(slot) = &self.slot else {
                return Vec::new();
            };
            with_table(|table| table.entries.get(&slot.id).cloned()).flatten().unwrap_or_default()
        }
    }
}

struct BuilderState {
    builder: Option<RegistryBuilder>,
    loading: bool,
    keep_alive: Vec<Arc<dyn Any + Send + Sync>>,
    #[cfg(target_family = "wasm")]
    web_steps: web_plugins::WebRegistrySteps,
    #[cfg(target_family = "wasm")]
    has_in_process_plugins: bool,
}

pub(crate) struct RegistryEntry {
    pub(crate) registry: Arc<Registry>,
    pub(crate) keep_alive: KeepAlive,
    #[cfg(target_family = "wasm")]
    pub(crate) web_steps: web_plugins::WebRegistrySteps,
    #[cfg(target_family = "wasm")]
    pub(crate) has_in_process_plugins: bool,
}

static BUILDERS: HandleTable<Mutex<BuilderState>> = HandleTable::new(HandleKind::RegistryBuilder);
static REGISTRIES: HandleTable<RegistryEntry> = HandleTable::new(HandleKind::Registry);

/// Empty keep-alive list shared by the default registry.
pub(crate) fn empty_keep_alive() -> KeepAlive {
    static EMPTY: LazyLock<KeepAlive> = LazyLock::new(|| Arc::new(Vec::new()));
    Arc::clone(&EMPTY)
}

/// The default registry used when `CreateRuntime.registry` is
/// `MLN_HANDLE_NULL`: the MapLibre Style Spec built-ins.
pub(crate) fn registry() -> Arc<Registry> {
    static REGISTRY: LazyLock<Arc<Registry>> = LazyLock::new(|| {
        let mut builder = RegistryBuilder::new();
        // Into an empty builder, the built-ins register cleanly.
        let registered = register_builtins(&mut builder);
        debug_assert!(registered.is_ok(), "built-in registration failed: {registered:?}");
        builder.build()
    });
    Arc::clone(&REGISTRY)
}

/// Resolves a live `mln_registry` handle to its `RegistryEntry`.
pub(crate) fn resolve(handle: mln_registry) -> Result<Arc<RegistryEntry>, Error> {
    REGISTRIES.get(handle)
}

/// Borrows the mutable `RegistryBuilder` and its callback keep-alive list
/// behind `handle`, returning `MLN_STATUS_INVALID_STATE` if already built or
/// currently loading a plugin.
pub(crate) fn with_builder_and_keep_alive<R>(
    handle: mln_registry_builder,
    f: impl FnOnce(&mut RegistryBuilder, &mut Vec<Arc<dyn Any + Send + Sync>>) -> Result<R, Error>,
) -> Result<R, Error> {
    let entry = BUILDERS.get(handle)?;
    let mut state = entry.lock();
    if state.loading {
        return Err(Error::invalid_state("mln_registry_builder is currently loading a plugin"));
    }
    let BuilderState { builder, keep_alive, .. } = &mut *state;
    let Some(builder) = builder.as_mut() else {
        return Err(Error::invalid_state("mln_registry_builder has already been built"));
    };
    f(builder, keep_alive)
}

/// Mutable builder state temporarily checked out during
/// `mln_registry_load_entry`.
#[cfg(feature = "plugins")]
pub(crate) struct LoadTarget<'a> {
    pub(crate) builder: &'a mut RegistryBuilder,
    pub(crate) keep_alive: &'a mut Vec<Arc<dyn Any + Send + Sync>>,
    #[cfg(target_family = "wasm")]
    pub(crate) web_steps: &'a mut web_plugins::WebRegistrySteps,
    #[cfg(target_family = "wasm")]
    pub(crate) has_in_process_plugins: &'a mut bool,
}

/// Temporarily checks out a builder's mutable state for a synchronous plugin
/// load so the plugin's entry point can register types without holding the
/// builder mutex across foreign code. Restores the builder state on return or
/// unwind.
#[cfg(feature = "plugins")]
pub(crate) fn checkout_builder_for_load<R>(
    handle: mln_registry_builder,
    f: impl FnOnce(&mut LoadTarget<'_>) -> Result<R, Error>,
) -> Result<R, Error> {
    struct RestoreGuard {
        entry: Arc<Mutex<BuilderState>>,
        builder: Option<RegistryBuilder>,
        keep_alive: Vec<Arc<dyn Any + Send + Sync>>,
        #[cfg(target_family = "wasm")]
        web_steps: web_plugins::WebRegistrySteps,
        #[cfg(target_family = "wasm")]
        has_in_process_plugins: bool,
    }

    impl Drop for RestoreGuard {
        fn drop(&mut self) {
            let mut state = self.entry.lock();
            state.builder = self.builder.take();
            state.keep_alive = core::mem::take(&mut self.keep_alive);
            #[cfg(target_family = "wasm")]
            {
                state.web_steps = core::mem::take(&mut self.web_steps);
                state.has_in_process_plugins = self.has_in_process_plugins;
            }
            state.loading = false;
        }
    }

    let entry = BUILDERS.get(handle)?;
    let (builder, keep_alive) = {
        let mut state = entry.lock();
        if state.loading {
            return Err(Error::invalid_state("mln_registry_builder is already loading a plugin"));
        }
        let Some(builder) = state.builder.take() else {
            return Err(Error::invalid_state("mln_registry_builder has already been built"));
        };
        state.loading = true;
        let keep_alive = core::mem::take(&mut state.keep_alive);
        (builder, keep_alive)
    };
    #[cfg(target_family = "wasm")]
    let (web_steps, has_in_process_plugins) = {
        let mut state = entry.lock();
        (core::mem::take(&mut state.web_steps), state.has_in_process_plugins)
    };

    let mut guard = RestoreGuard {
        entry,
        builder: Some(builder),
        keep_alive,
        #[cfg(target_family = "wasm")]
        web_steps,
        #[cfg(target_family = "wasm")]
        has_in_process_plugins,
    };
    let Some(builder) = guard.builder.as_mut() else {
        return Err(Error::invalid_state("mln_registry_builder missing during plugin load"));
    };
    let mut target = LoadTarget {
        builder,
        keep_alive: &mut guard.keep_alive,
        #[cfg(target_family = "wasm")]
        web_steps: &mut guard.web_steps,
        #[cfg(target_family = "wasm")]
        has_in_process_plugins: &mut guard.has_in_process_plugins,
    };
    let result = f(&mut target);
    drop(guard);
    result
}

pub(crate) fn map_register_error(err: RegisterError) -> Error {
    match err {
        RegisterError::Duplicate(name) => {
            Error::new(ErrorKind::AlreadyExists, format!("registration '{name}' already exists"))
        }
        other => Error::invalid_argument(other.to_string()),
    }
}

pub(crate) fn create_builder(include_builtins: bool) -> Result<mln_registry_builder, Error> {
    let mut builder = RegistryBuilder::new();
    #[cfg(target_family = "wasm")]
    let mut web_steps = web_plugins::WebRegistrySteps::default();
    if include_builtins {
        register_builtins(&mut builder).map_err(map_register_error)?;
        #[cfg(target_family = "wasm")]
        web_steps.push(crate::web::WebWorkerRegistryStep::Builtins);
    }
    let state = BuilderState {
        builder: Some(builder),
        loading: false,
        keep_alive: Vec::new(),
        #[cfg(target_family = "wasm")]
        web_steps,
        #[cfg(target_family = "wasm")]
        has_in_process_plugins: false,
    };
    BUILDERS.insert(Arc::new(Mutex::new(state)))
}

pub(crate) fn enable_experimental_style(builder: mln_registry_builder) -> Result<(), Error> {
    with_builder_and_keep_alive(builder, |builder, _| {
        builder.enable_experimental_style();
        Ok(())
    })
}

/// Disposes of `builder`, as `mln_handle_dispose()` does.
pub(crate) fn dispose_builder(builder: mln_registry_builder) -> Result<(), Error> {
    BUILDERS.retire(builder).map(drop)
}

#[cfg(not(feature = "plugins"))]
pub(crate) fn plugins_disabled() -> Error {
    Error::new(ErrorKind::Unsupported, "plugin loading is not enabled in this build (enable the `plugins` feature)")
}

/// `mln_registry_load_entry()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
pub unsafe fn mln_registry_load_entry(
    builder: mln_registry_builder,
    plugin: *const mln_plugin_entry_point_module,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, non_null(plugin), {
        #[cfg(feature = "plugins")]
        {
            // SAFETY: non-null and the caller's contract.
            unsafe { crate::host::plugin_host::loader::load_entry(builder, &*plugin) }
        }
        #[cfg(not(feature = "plugins"))]
        {
            let _ = (builder, plugin);
            Err(plugins_disabled())
        }
    })
}

pub(crate) fn build(builder: mln_registry_builder) -> Result<mln_registry, Error> {
    let entry = BUILDERS.get(builder)?;
    let mut state = entry.lock();
    if state.loading {
        return Err(Error::invalid_state("mln_registry_builder is currently loading a plugin"));
    }
    let Some(inner) = state.builder.take() else {
        return Err(Error::invalid_state("mln_registry_builder has already been built"));
    };
    let keep_alive = Arc::new(core::mem::take(&mut state.keep_alive));
    #[cfg(target_family = "wasm")]
    let (web_steps, has_in_process_plugins) = (core::mem::take(&mut state.web_steps), state.has_in_process_plugins);
    let built = inner.build();
    REGISTRIES.insert(Arc::new(RegistryEntry {
        registry: built,
        keep_alive,
        #[cfg(target_family = "wasm")]
        web_steps,
        #[cfg(target_family = "wasm")]
        has_in_process_plugins,
    }))
}

/// Disposes of `registry`, as `mln_handle_dispose()` does. Runtimes made
/// with it keep their own reference.
pub(crate) fn dispose(registry: mln_registry) -> Result<(), Error> {
    REGISTRIES.retire(registry).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::runtime::tests as runtime_tests;

    #[test]
    fn building_consumes_registrations_and_leaves_a_disposable_builder() {
        let builder = create_builder(true).unwrap();

        // Built-ins include strictly the enabled MapLibre Style Spec layer and source types.
        with_builder_and_keep_alive(builder, |inner, _| {
            assert_eq!(inner.has_layer_type("fill"), cfg!(feature = "layer-fill"));
            assert_eq!(inner.has_layer_type("symbol"), cfg!(feature = "layer-symbol"));
            assert!(!inner.has_layer_type("org.maplibre.mlnrs.plugin.location-puck"));
            assert!(inner.has_source_type("vector"));
            Ok(())
        })
        .unwrap();

        let reg = build(builder).unwrap();
        assert_eq!(build(builder).unwrap_err().status(), crate::host::types::MLN_STATUS_INVALID_STATE);
        assert!(with_builder_and_keep_alive(builder, |_, _| Ok(())).is_err());

        // Dispose of both handles; disposing again does nothing.
        crate::host::base::tests::dispose(builder);
        crate::host::base::tests::dispose(builder);
        crate::host::base::tests::dispose(reg);
        crate::host::base::tests::dispose(reg);
    }

    #[test]
    fn a_builder_starts_with_the_built_ins_only_when_asked() {
        for include_builtins in [false, true] {
            let builder = create_builder(include_builtins).unwrap();
            with_builder_and_keep_alive(builder, |inner, _| {
                assert_eq!(inner.has_layer_type("fill"), include_builtins && cfg!(feature = "layer-fill"));
                assert_eq!(inner.has_source_type("geojson"), include_builtins);
                Ok(())
            })
            .unwrap();
            crate::host::base::tests::dispose(builder);
        }
    }

    #[test]
    fn experimental_style_is_local_to_the_built_registry() {
        let builder = create_builder(true).unwrap();
        enable_experimental_style(builder).unwrap();
        let reg = build(builder).unwrap();
        assert!(enable_experimental_style(builder).is_err());
        assert!(resolve(reg).unwrap().registry.style().experimental_style());
        assert!(!registry().style().experimental_style());
        crate::host::base::tests::dispose(builder);
        crate::host::base::tests::dispose(reg);
    }

    #[test]
    fn default_registry_contains_style_spec_builtins_only() {
        let default_reg = registry();
        assert_eq!(default_reg.style().layer_type("fill").is_some(), cfg!(feature = "layer-fill"));
        assert!(default_reg.style().layer_type("org.maplibre.mlnrs.plugin.location-puck").is_none());
    }

    #[cfg(not(feature = "plugins"))]
    #[test]
    fn load_plugin_returns_unsupported_without_plugins_feature() {
        use crate::host::types::{MLN_STATUS_UNSUPPORTED, mln_plugin_entry_point_module};

        let builder = create_builder(false).unwrap();
        // SAFETY: a null entry and empty buffer are valid descriptor fields.
        let module: mln_plugin_entry_point_module = unsafe { core::mem::zeroed() };
        // SAFETY: live builder and valid pointer to `module`.
        assert_eq!(
            unsafe { mln_registry_load_entry(builder, &raw const module, core::ptr::null_mut()) },
            MLN_STATUS_UNSUPPORTED
        );
        crate::host::base::tests::dispose(builder);
    }

    #[test]
    fn runtime_create_accepts_custom_registry_and_survives_registry_disposal() {
        let builder = create_builder(true).unwrap();
        let reg = build(builder).unwrap();
        crate::host::base::tests::dispose(builder);

        let runtime = runtime_tests::with_registry(reg);
        assert_ne!(runtime, crate::host::handles::NULL);

        // Disposing of the registry handle does not tear down the running runtime.
        crate::host::base::tests::dispose(reg);

        // Creating another runtime with the released registry handle fails.
        let options =
            mln_rpc::api::CreateRuntime { registry: Some(mln_rpc::api::RegistryHandle(reg)), ..Default::default() };
        assert!(crate::host::runtime::create(options).is_err());

        runtime_tests::release(runtime);
    }
}
