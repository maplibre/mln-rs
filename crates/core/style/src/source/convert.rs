use crate::StyleRegistry;
use crate::conversion::{Convertible, Error};
use crate::source::Source;

/// Converts the source `id` through its type in `registry`. A GeoJSON
/// source's `clusterProperties` expressions parse against the registry's
/// functions.
pub fn convert_source(
    value: &Convertible<'_>,
    error: &mut Error,
    id: &str,
    registry: &StyleRegistry,
) -> Option<Source> {
    if !value.is_object() {
        error.set("source must be an object");
        return None;
    }

    let Some(type_value) = value.object_member("type") else {
        error.set("source must have a type");
        return None;
    };

    let Some(kind) = type_value.to_string() else {
        error.set("source type must be a string");
        return None;
    };
    if let Some(source_type) = registry.source_type(&kind).filter(|source_type| source_type.info().from_json) {
        source_type.create_from_json(id, value, registry.functions(), error)
    } else {
        error.set("invalid source type");
        None
    }
}
