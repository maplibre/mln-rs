//! Build registries of layer types, source types, expression functions, and
//! projections for runtimes.

use std::any::Any;
use std::fmt;
use std::sync::{Arc, LazyLock};

use mln_style::error::{Error, ErrorKind};
use mln_style::expression::Functions;
use parking_lot::Mutex;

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
}

impl Registry {
    /// A registry of `registry`'s registrations, which keeps `keep_alive`
    /// alive while it is used.
    #[must_use]
    pub fn new(registry: Arc<mln_engine::Registry>, keep_alive: Vec<Arc<dyn Any + Send + Sync>>) -> Self {
        Self(Arc::new(RegistryInner { registry, keep_alive: Arc::new(keep_alive) }))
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
}

/// A new default registry: the MapLibre Style Spec built-ins and the bundled
/// layer plugins ([`registry::default_registry`]), which keeps nothing alive.
impl Default for Registry {
    fn default() -> Self {
        static EMPTY: LazyLock<KeepAlive> = LazyLock::new(|| Arc::new(Vec::new()));
        Self(Arc::new(RegistryInner { registry: registry::default_registry(), keep_alive: Arc::clone(&EMPTY) }))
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
    /// The registrations, until the registry is built.
    builder: Option<mln_engine::RegistryBuilder>,
    builtins_registered: bool,
    keep_alive: Vec<Arc<dyn Any + Send + Sync>>,
}

#[ffi::export]
impl RegistryBuilder {
    /// Creates an empty registry builder.
    ///
    /// [Register the MapLibre Style Spec's built-ins](Self::register_builtins)
    /// and any other layer or source types, and then
    /// [build the registry](Self::build).
    #[must_use]
    pub fn create() -> Self {
        let state = BuilderState {
            builder: Some(mln_engine::RegistryBuilder::new()),
            builtins_registered: false,
            keep_alive: Vec::new(),
        };
        Self(Arc::new(Mutex::new(state)))
    }

    /// Registers the MapLibre Style Spec's built-in layer types, source
    /// types, expression functions, and projections, and the layer plugins
    /// bundled with the library (`org.maplibre.location-puck`).
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the builder was built.
    /// - [`ErrorKind::AlreadyExists`] when the built-ins were registered
    ///   already, or one of them has the name of a type or function that the
    ///   builder has. The builder is left as it was.
    pub fn register_builtins(&self) -> Result<(), Error> {
        self.register_builtins_with(true)
    }

    /// Builds an immutable registry of the builder's registrations, which
    /// move into it. The builder takes no more registrations after.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the builder was built.
    pub fn build(&self) -> Result<Registry, Error> {
        let mut state = self.0.lock();
        let builder = state.builder.take().ok_or_else(built)?;
        let keep_alive = core::mem::take(&mut state.keep_alive);
        Ok(Registry::new(builder.build(), keep_alive))
    }
}

/// The error of a builder that was built.
fn built() -> Error {
    Error::invalid_state("the registry builder was built already")
}

impl RegistryBuilder {
    /// Runs `f` on the builder's registrations and on what its registry
    /// will keep alive, for an adapter's registrations outside the binding
    /// surface.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidState`] when the builder was built, or what `f`
    /// returns.
    pub fn with_builder<R, E: From<Error>>(
        &self,
        f: impl FnOnce(&mut mln_engine::RegistryBuilder, &mut Vec<Arc<dyn Any + Send + Sync>>) -> Result<R, E>,
    ) -> Result<R, E> {
        let mut state = self.0.lock();
        let BuilderState { builder, keep_alive, .. } = &mut *state;
        f(builder.as_mut().ok_or_else(built)?, keep_alive)
    }

    /// Registers the MapLibre Style Spec's built-ins without the bundled
    /// layer plugins, as [`register_builtins`](Self::register_builtins)
    /// does otherwise: for a test that registers a bundled plugin itself.
    ///
    /// # Errors
    ///
    /// As [`register_builtins`](Self::register_builtins).
    pub fn register_style_spec_builtins(&self) -> Result<(), Error> {
        self.register_builtins_with(false)
    }

    fn register_builtins_with(&self, include_bundled_plugins: bool) -> Result<(), Error> {
        let mut state = self.0.lock();
        if state.builtins_registered && state.builder.is_some() {
            return Err(Error::new(ErrorKind::AlreadyExists, "the built-ins were registered already"));
        }
        let builder = state.builder.as_mut().ok_or_else(built)?;
        registry::register_builtins(builder, include_bundled_plugins)?;
        state.builtins_registered = true;
        Ok(())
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
