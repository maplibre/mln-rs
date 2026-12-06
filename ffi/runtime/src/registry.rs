//! The default registry, and the built-ins that a registry builder takes: the
//! MapLibre Style Spec's layer types, source types and expression functions.

use std::sync::Arc;

use mln_engine::{Registry, RegistryBuilder};
use mln_style::error::{Error, ErrorKind};
use mln_style::expression::functions::RegisterError;

/// Built-in style-spec layer type names registered by `mln_builtins`.
const STYLE_SPEC_LAYER_NAMES: [&str; 10] = [
    "fill",
    "line",
    "circle",
    "raster",
    "background",
    "hillshade",
    "color-relief",
    "fill-extrusion",
    "heatmap",
    "symbol",
];

/// Built-in style-spec source type names registered by `mln_builtins`.
const BUILTIN_SOURCE_NAMES: [&str; 5] = ["vector", "raster", "raster-dem", "geojson", "image"];

/// Registers the style-spec built-ins, or nothing if `builder` already has
/// one of their names.
///
/// # Errors
///
/// [`ErrorKind::AlreadyExists`] for the first name that `builder` already
/// has, which leaves `builder` unchanged.
pub fn register_builtins(builder: &mut RegistryBuilder) -> Result<(), Error> {
    // Pre-check all names so a collision leaves the builder unchanged.
    for name in STYLE_SPEC_LAYER_NAMES {
        if builder.has_layer_type(name) {
            return Err(Error::new(ErrorKind::AlreadyExists, format!("layer type '{name}' is already registered")));
        }
    }
    for name in BUILTIN_SOURCE_NAMES {
        if builder.has_source_type(name) {
            return Err(Error::new(ErrorKind::AlreadyExists, format!("source type '{name}' is already registered")));
        }
    }
    for name in mln_style::expression::Functions::with_builtins().names() {
        if builder.has_function(name) {
            return Err(Error::new(
                ErrorKind::AlreadyExists,
                format!("expression function '{name}' is already registered"),
            ));
        }
    }
    mln_builtins::register_builtins(builder).map_err(register_error)
}

/// The failure of a registration: [`ErrorKind::AlreadyExists`] for a name
/// that is taken, and [`ErrorKind::InvalidArgument`] for any other.
#[must_use]
pub fn register_error(err: RegisterError) -> Error {
    match err {
        RegisterError::Duplicate(name) => {
            Error::new(ErrorKind::AlreadyExists, format!("registration '{name}' already exists"))
        }
        other => Error::invalid_argument(other.to_string()),
    }
}

/// The default registry, for a runtime that names none: the MapLibre Style
/// Spec built-ins.
#[must_use]
pub fn default_registry() -> Arc<Registry> {
    mln_builtins::registry()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_registry_holds_only_the_style_spec_built_ins() {
        let registry = default_registry();
        for name in STYLE_SPEC_LAYER_NAMES {
            assert!(registry.style().layer_type(name).is_some(), "{name}");
        }
        assert!(registry.style().layer_type("org.maplibre.location-puck").is_none());
    }
}
