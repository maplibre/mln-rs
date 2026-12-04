//! Build registries of layer types, source types, and expression functions for
//! runtimes.

use std::any::Any;
use std::fmt;
use std::sync::{Arc, LazyLock};

use mln_style::expression::Functions;

use crate::{ffi, registry};

/// What a registry keeps alive for as long as anything uses it: the state of
/// the host's plugins that it holds, whose release runs once every runtime,
/// map and registry that uses it is gone.
pub type KeepAlive = Arc<Vec<Arc<dyn Any + Send + Sync>>>;

/// An immutable set of layer types, source types, and expression functions,
/// which runtimes and style expressions use.
#[ffi::object]
#[derive(Clone)]
pub struct Registry {
    registry: Arc<mln_engine::Registry>,
    keep_alive: KeepAlive,
}

impl Registry {
    /// A registry of `registry`'s registrations, which keeps `keep_alive`
    /// alive while it is used.
    #[must_use]
    pub fn new(registry: Arc<mln_engine::Registry>, keep_alive: Vec<Arc<dyn Any + Send + Sync>>) -> Self {
        Self { registry, keep_alive: Arc::new(keep_alive) }
    }

    /// The registrations.
    #[must_use]
    pub fn registry(&self) -> &Arc<mln_engine::Registry> {
        &self.registry
    }

    /// The expression functions.
    #[must_use]
    pub fn functions(&self) -> &Arc<Functions> {
        self.registry.functions()
    }

    /// What the registry keeps alive.
    #[must_use]
    pub fn keep_alive(&self) -> &KeepAlive {
        &self.keep_alive
    }
}

/// The default registry: the MapLibre Style Spec built-ins and the bundled
/// layer plugins ([`registry::default_registry`]), which keeps nothing alive.
impl Default for Registry {
    fn default() -> Self {
        static EMPTY: LazyLock<KeepAlive> = LazyLock::new(|| Arc::new(Vec::new()));
        Self { registry: registry::default_registry(), keep_alive: Arc::clone(&EMPTY) }
    }
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registry").field("keep_alive", &self.keep_alive.len()).finish_non_exhaustive()
    }
}
