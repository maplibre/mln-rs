//! The default registry, and the built-ins that a registry builder takes: the
//! MapLibre Style Spec's layer types, source types and expression functions,
//! and the layer plugins bundled with the library
//! (`org.maplibre.location-puck`).

use std::sync::{Arc, LazyLock};

use mln_engine::layer::dynamic::DynamicLayerType;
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

/// Layer plugin type names bundled as built-ins with the library.
const BUNDLED_PLUGIN_LAYER_NAMES: [&str; 1] = [mln_location_puck::LAYER_TYPE];

/// Built-in style-spec source type names registered by `mln_builtins`.
const BUILTIN_SOURCE_NAMES: [&str; 5] = ["vector", "raster", "raster-dem", "geojson", "image"];

/// Lazily initialized, reusable layer type for the bundled
/// `org.maplibre.location-puck` plugin.
fn location_puck_layer_type() -> Result<&'static DynamicLayerType, Error> {
    static LAYER_TYPE: LazyLock<Result<&'static DynamicLayerType, String>> = LazyLock::new(|| {
        mln_engine::plugin::build_layer_type(mln_location_puck::LocationPuckPlugin::new())
            .map_err(|err| err.to_string())
    });
    match &*LAYER_TYPE {
        Ok(layer_type) => Ok(*layer_type),
        Err(msg) => Err(Error::failed(msg.clone())),
    }
}

/// Registers the style-spec built-ins plus the library's bundled layer
/// plugins (`org.maplibre.location-puck`).
///
/// # Errors
///
/// As [`register_error`] maps a failed registration, such as of a name that
/// `builder` already has.
pub fn register_bundled(builder: &mut RegistryBuilder) -> Result<(), Error> {
    mln_builtins::register_builtins(builder).map_err(register_error)?;
    builder.add_dynamic_layer_type(location_puck_layer_type()?).map_err(register_error)?;
    Ok(())
}

/// Registers the style-spec built-ins, and the bundled layer plugins if
/// `include_bundled_plugins`, or nothing if `builder` already has one of
/// their names.
///
/// # Errors
///
/// [`ErrorKind::AlreadyExists`] for the first name that `builder` already
/// has, which leaves `builder` unchanged.
pub fn register_builtins(builder: &mut RegistryBuilder, include_bundled_plugins: bool) -> Result<(), Error> {
    // Pre-check all names so a collision leaves the builder unchanged.
    for name in STYLE_SPEC_LAYER_NAMES {
        if builder.has_layer_type(name) {
            return Err(Error::new(ErrorKind::AlreadyExists, format!("layer type '{name}' is already registered")));
        }
    }
    if include_bundled_plugins {
        for name in BUNDLED_PLUGIN_LAYER_NAMES {
            if builder.has_layer_type(name) {
                return Err(Error::new(ErrorKind::AlreadyExists, format!("layer type '{name}' is already registered")));
            }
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
    if include_bundled_plugins {
        register_bundled(builder)
    } else {
        mln_builtins::register_builtins(builder).map_err(register_error)
    }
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
/// Spec built-ins plus bundled layer plugins (`org.maplibre.location-puck`).
#[must_use]
pub fn default_registry() -> Arc<Registry> {
    static REGISTRY: LazyLock<Arc<Registry>> = LazyLock::new(|| {
        let mut builder = RegistryBuilder::new();
        // Into an empty builder, the built-ins register cleanly.
        let registered = register_bundled(&mut builder);
        debug_assert!(registered.is_ok(), "built-in registration failed: {registered:?}");
        builder.build()
    });
    Arc::clone(&REGISTRY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_registry_includes_location_puck() {
        let default_reg = default_registry();
        assert!(default_reg.style().layer_type(mln_location_puck::LAYER_TYPE).is_some());
    }

    #[test]
    fn register_builtins_rejects_colliding_location_puck_atomically() {
        let mut builder = RegistryBuilder::new();
        builder.add_dynamic_layer_type(location_puck_layer_type().unwrap()).map_err(register_error).unwrap();

        let error = register_builtins(&mut builder, true).unwrap_err();
        assert_eq!(error.kind, ErrorKind::AlreadyExists);
        assert_eq!(error.message, "layer type 'org.maplibre.location-puck' is already registered");
        assert!(builder.has_layer_type(mln_location_puck::LAYER_TYPE));
        assert!(!builder.has_layer_type("fill"));
        assert!(!builder.has_source_type("vector"));
    }
}
