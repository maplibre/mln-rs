//! Build registries of layer types, source types, expression functions, and
//! projections for runtimes.

use std::any::Any;
use std::fmt;
use std::sync::{Arc, LazyLock};

use mln_style::error::{Error, ErrorKind};
use mln_style::expression::Functions;
use parking_lot::Mutex;

use crate::vocab::{NativePointer, WebObject};
use crate::{ffi, registry};

/// What a registry keeps alive for as long as anything uses it: the state of
/// the host's plugins that it holds, whose release runs once every runtime,
/// map and registry that uses it is gone.
pub type KeepAlive = Arc<Vec<Arc<dyn Any + Send + Sync>>>;

/// An immutable set of layer types, source types, expression functions, and
/// projections, which runtimes and style expressions use.
#[ffi::object]
#[derive(Clone)]
pub struct Registry(Arc<RegistryInner>);

/// What a registry and its clones share.
struct RegistryInner {
    registry: Arc<mln_engine::Registry>,
    keep_alive: KeepAlive,
    /// The steps that built the registry, which tile workers' Web Workers
    /// replay to build their own.
    #[cfg(target_family = "wasm")]
    web_steps: crate::web::RegistrySteps,
    /// Whether a plugin of the registry runs in this module, so that no
    /// other Web Worker can replay its steps.
    #[cfg(target_family = "wasm")]
    has_in_process_plugins: bool,
}

impl Registry {
    /// A registry of `registry`'s registrations, which keeps `keep_alive`
    /// alive while it is used. In the browser, tile workers' Web Workers
    /// can't rebuild it, so its maps lay out their tiles on their own thread.
    #[must_use]
    pub fn new(registry: Arc<mln_engine::Registry>, keep_alive: Vec<Arc<dyn Any + Send + Sync>>) -> Self {
        Self(Arc::new(RegistryInner {
            registry,
            keep_alive: Arc::new(keep_alive),
            #[cfg(target_family = "wasm")]
            web_steps: crate::web::RegistrySteps::default(),
            #[cfg(target_family = "wasm")]
            has_in_process_plugins: true,
        }))
    }

    /// The registrations.
    #[must_use]
    pub fn registry(&self) -> &Arc<mln_engine::Registry> {
        &self.0.registry
    }

    /// The expression functions.
    #[must_use]
    pub fn functions(&self) -> &Arc<Functions> {
        self.0.registry.functions()
    }

    /// What the registry keeps alive.
    #[must_use]
    pub fn keep_alive(&self) -> &KeepAlive {
        &self.0.keep_alive
    }

    /// How tile workers' Web Workers build this registry: the default
    /// registry's built-ins, a replay of the steps that built it, or not at
    /// all, when a plugin of it runs only in this module and tiles lay out on
    /// this thread.
    #[cfg(target_family = "wasm")]
    #[must_use]
    pub fn web_worker_plan(&self) -> mln_runtime::web::WebWorkerRegistryPlan {
        use mln_runtime::web::WebWorkerRegistryPlan;
        if self.0.has_in_process_plugins {
            WebWorkerRegistryPlan::LocalOnly
        } else {
            WebWorkerRegistryPlan::ReplaySteps(self.0.web_steps.steps())
        }
    }
}

/// A new default registry: the MapLibre Style Spec built-ins
/// ([`registry::default_registry`]), which keeps nothing alive.
impl Default for Registry {
    fn default() -> Self {
        static EMPTY: LazyLock<KeepAlive> = LazyLock::new(|| Arc::new(Vec::new()));
        Self(Arc::new(RegistryInner {
            registry: registry::default_registry(),
            keep_alive: Arc::clone(&EMPTY),
            #[cfg(target_family = "wasm")]
            web_steps: crate::web::RegistrySteps::builtins(),
            #[cfg(target_family = "wasm")]
            has_in_process_plugins: false,
        }))
    }
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registry").field("keep_alive", &self.0.keep_alive.len()).finish_non_exhaustive()
    }
}

/// Builds a [`Registry`]: a host registers the built-ins and its own layer
/// types, source types, expression functions, and projections on it, and
/// then builds the registry, after which the builder takes no more.
#[ffi::object]
#[derive(Clone)]
pub struct RegistryBuilder(Arc<Mutex<BuilderState>>);

/// What a registry builder holds until it builds its registry.
struct BuilderState {
    /// The registrations, until the registry is built. While a plugin loads,
    /// they are checked out to the load ([`RegistryBuilder::checkout_for_load`]).
    builder: Option<mln_engine::RegistryBuilder>,
    /// Whether a plugin is loading into the builder.
    loading: bool,
    builtins_registered: bool,
    keep_alive: Vec<Arc<dyn Any + Send + Sync>>,
    #[cfg(target_family = "wasm")]
    web_steps: crate::web::RegistrySteps,
    #[cfg(target_family = "wasm")]
    has_in_process_plugins: bool,
}

impl BuilderState {
    /// The registrations, failing while a plugin loads or once the registry
    /// was built.
    fn builder(&mut self) -> Result<&mut mln_engine::RegistryBuilder, Error> {
        if self.loading {
            return Err(loading());
        }
        self.builder.as_mut().ok_or_else(built)
    }
}

/// A compiled plugin, which [`RegistryBuilder::load_plugin`] loads.
#[ffi::union(sized)]
#[derive(Clone, Debug, PartialEq)]
#[repr(u32)]
pub enum PluginModule {
    /// A shared library, which the library opens by its path.
    #[ffi(platforms(android, freebsd, ios, linux, macos, ohos, tvos, visionos, windows))]
    LibraryPath(PluginLibraryPathModule) = 1,
    /// A plugin's entry function in this process. In the browser, only a
    /// plugin linked into the library's own module, by an app that links
    /// the library itself; its registrations run only there, so that maps
    /// lay out their tiles on their own thread rather than in tile workers.
    EntryPoint(PluginEntryPointModule) = 2,
    /// A plugin's own WebAssembly module.
    #[ffi(platforms(web))]
    WebModule(PluginWebModule) = 3,
}

/// A plugin in a shared library.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginLibraryPathModule {
    /// The library's path.
    pub path: String,
    /// The name of the plugin's entry function in the library; none for the
    /// plugin ABI's default name.
    pub symbol: Option<String>,
    /// The bytes that the entry function gets, as the plugin defines them.
    pub config: Vec<u8>,
}

/// A plugin's entry function in this process.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginEntryPointModule {
    /// The plugin's entry function, as the plugin ABI declares it.
    pub entry: NativePointer,
    /// The pointer that the entry function gets. It is yours: the library
    /// never frees it.
    pub user_data: Option<NativePointer>,
    /// The bytes that the entry function gets, as the plugin defines them.
    pub config: Vec<u8>,
}

/// A plugin's own WebAssembly module.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginWebModule {
    /// The plugin's `WebAssembly.Module`, with the plugin ABI's exports. The
    /// library keeps its own reference to it before the load returns.
    pub module: WebObject,
    /// The bytes that the plugin's entry function gets, as the plugin defines
    /// them.
    pub config: Vec<u8>,
}

/// What a plugin's load changes of a builder, which it checks out of the
/// builder for the load ([`RegistryBuilder::checkout_for_load`]).
pub(crate) struct LoadTarget<'a> {
    pub(crate) builder: &'a mut mln_engine::RegistryBuilder,
    pub(crate) keep_alive: &'a mut Vec<Arc<dyn Any + Send + Sync>>,
    #[cfg(target_family = "wasm")]
    pub(crate) web_steps: &'a mut crate::web::RegistrySteps,
    #[cfg(target_family = "wasm")]
    pub(crate) has_in_process_plugins: &'a mut bool,
}

#[ffi::export]
impl RegistryBuilder {
    /// Creates an empty registry builder.
    ///
    /// [Register the built-ins](Self::register_builtins) and any other layer
    /// or source types, and then [build the registry](Self::build).
    #[must_use]
    pub fn create() -> Self {
        let state = BuilderState {
            builder: Some(mln_engine::RegistryBuilder::new()),
            loading: false,
            builtins_registered: false,
            keep_alive: Vec::new(),
            #[cfg(target_family = "wasm")]
            web_steps: crate::web::RegistrySteps::default(),
            #[cfg(target_family = "wasm")]
            has_in_process_plugins: false,
        };
        Self(Arc::new(Mutex::new(state)))
    }

    /// Registers the MapLibre Style Spec's built-in layer types, source
    /// types, expression functions, and projections.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the builder was built, or a
    ///   plugin's entry function is still running on it.
    /// - [`ErrorKind::AlreadyExists`] when the built-ins were registered
    ///   already, or one of them has the name of a type or function that the
    ///   builder has. The builder is left as it was.
    pub fn register_builtins(&self) -> Result<(), Error> {
        let mut state = self.0.lock();
        let builtins_registered = state.builtins_registered;
        let builder = state.builder()?;
        if builtins_registered {
            return Err(Error::new(ErrorKind::AlreadyExists, "the built-ins were registered already"));
        }
        registry::register_builtins(builder)?;
        state.builtins_registered = true;
        #[cfg(target_family = "wasm")]
        state.web_steps.push_builtins();
        Ok(())
    }

    /// Builds an immutable registry of the builder's registrations, which
    /// move into it. The builder takes no more registrations after.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the builder was built, or a
    ///   plugin's entry function is still running on it.
    pub fn build(&self) -> Result<Registry, Error> {
        let mut state = self.0.lock();
        state.builder()?;
        let builder = state.builder.take().ok_or_else(built)?;
        let keep_alive = core::mem::take(&mut state.keep_alive);
        Ok(Registry(Arc::new(RegistryInner {
            registry: builder.build(),
            keep_alive: Arc::new(keep_alive),
            #[cfg(target_family = "wasm")]
            web_steps: core::mem::take(&mut state.web_steps),
            #[cfg(target_family = "wasm")]
            has_in_process_plugins: state.has_in_process_plugins,
        })))
    }

    /// Loads a compiled plugin: runs its entry function, which registers the
    /// plugin's layer types, expression functions, projections and style
    /// members on the builder. The registrations take effect only if the
    /// entry function succeeds; otherwise the builder is left as it was.
    ///
    /// The library keeps its own reference to a WebAssembly module before
    /// the load returns, and never frees an entry point's user data, which
    /// stays yours.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the library path is empty, a
    ///   WebAssembly module is not a `WebAssembly.Module` or lacks the plugin
    ///   ABI's exports, or a registration's descriptor is invalid.
    /// - [`ErrorKind::InvalidState`] when the builder was built, or another
    ///   plugin's entry function is still running on it.
    /// - [`ErrorKind::Unsupported`] when this platform can't load the
    ///   module's kind: a library path in the browser, a WebAssembly module
    ///   anywhere else, or an entry point from a language that can't link a
    ///   plugin into the library's module, such as a browser's JavaScript.
    /// - [`ErrorKind::NotFound`] when the library or its entry function is
    ///   not found.
    /// - [`ErrorKind::AlreadyExists`] when a registration's name is taken.
    ///   The builder is left as it was.
    /// - [`ErrorKind::Failed`] when loading or instantiating the module
    ///   failed, or the entry function failed.
    ///
    /// # Threads
    ///
    /// Runs the entry function synchronously on the calling thread.
    ///
    /// # Web
    ///
    /// Tile workers' Web Workers load a WebAssembly module's plugin too. An
    /// entry point's registrations run only in the library's own module, so
    /// maps of the registry lay out their tiles on their own thread.
    pub fn load_plugin(&self, plugin: PluginModule) -> Result<(), Error> {
        crate::plugin_host::loader::load_plugin(self, plugin)
    }
}

/// The error of a builder that was built.
fn built() -> Error {
    Error::invalid_state("the registry builder was built already")
}

/// The error of a builder that a plugin is loading into.
fn loading() -> Error {
    Error::invalid_state("a plugin's entry function is still running on the registry builder")
}

impl RegistryBuilder {
    /// Runs `f` on the builder's registrations and on what its registry
    /// will keep alive, for an adapter's registrations outside the binding
    /// surface.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidState`] when the builder was built, or a plugin's
    /// entry function is still running on it, or what `f` returns.
    pub fn with_builder<R, E: From<Error>>(
        &self,
        f: impl FnOnce(&mut mln_engine::RegistryBuilder, &mut Vec<Arc<dyn Any + Send + Sync>>) -> Result<R, E>,
    ) -> Result<R, E> {
        let mut state = self.0.lock();
        state.builder()?;
        let BuilderState { builder, keep_alive, .. } = &mut *state;
        f(builder.as_mut().ok_or_else(built)?, keep_alive)
    }

    /// Checks the builder's registrations out for a plugin's load, so that
    /// its entry function registers on them without the builder's lock held
    /// across the plugin's code, and puts them back when `f` returns or
    /// unwinds. Meanwhile, the builder's other calls fail with
    /// [`ErrorKind::InvalidState`].
    pub(crate) fn checkout_for_load<R>(
        &self,
        f: impl FnOnce(&mut LoadTarget<'_>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        /// Puts the checked-out state back into the builder on drop.
        struct RestoreGuard<'a> {
            state: &'a Mutex<BuilderState>,
            builder: Option<mln_engine::RegistryBuilder>,
            keep_alive: Vec<Arc<dyn Any + Send + Sync>>,
            #[cfg(target_family = "wasm")]
            web_steps: crate::web::RegistrySteps,
            #[cfg(target_family = "wasm")]
            has_in_process_plugins: bool,
        }

        impl Drop for RestoreGuard<'_> {
            fn drop(&mut self) {
                let mut state = self.state.lock();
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

        let mut guard = {
            let mut state = self.0.lock();
            state.builder()?;
            let builder = state.builder.take();
            state.loading = true;
            RestoreGuard {
                state: &self.0,
                builder,
                keep_alive: core::mem::take(&mut state.keep_alive),
                #[cfg(target_family = "wasm")]
                web_steps: core::mem::take(&mut state.web_steps),
                #[cfg(target_family = "wasm")]
                has_in_process_plugins: state.has_in_process_plugins,
            }
        };
        let RestoreGuard {
            builder,
            keep_alive,
            #[cfg(target_family = "wasm")]
            web_steps,
            #[cfg(target_family = "wasm")]
            has_in_process_plugins,
            ..
        } = &mut guard;
        let mut target = LoadTarget {
            builder: builder.as_mut().ok_or_else(built)?,
            keep_alive,
            #[cfg(target_family = "wasm")]
            web_steps,
            #[cfg(target_family = "wasm")]
            has_in_process_plugins,
        };
        f(&mut target)
    }
}

impl fmt::Debug for RegistryBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let built = self.0.lock().builder.is_none();
        f.debug_struct("RegistryBuilder").field("built", &built).finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::hash::{BuildHasher, RandomState};

    use super::*;

    #[test]
    fn a_built_builder_takes_no_more_registrations() {
        let builder = RegistryBuilder::create();
        builder.register_builtins().unwrap();
        let again = builder.register_builtins().unwrap_err();
        assert_eq!(again.kind, ErrorKind::AlreadyExists, "{again}");
        let registry = builder.build().unwrap();
        assert!(registry.registry().style().layer_type("fill").is_some());
        for error in [builder.register_builtins().unwrap_err(), builder.build().map(drop).unwrap_err()] {
            assert_eq!(error.kind, ErrorKind::InvalidState, "{error}");
        }
        let error = builder.with_builder(|_, _| Ok::<_, Error>(())).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidState, "{error}");
    }

    #[test]
    fn objects_compare_by_identity() {
        let registry = Registry::default();
        let clone = registry.clone();
        let other = Registry::default();
        let hasher = RandomState::new();
        assert_eq!(registry, clone);
        assert_eq!(hasher.hash_one(&registry), hasher.hash_one(&clone));
        assert_ne!(registry, other);
    }
}
