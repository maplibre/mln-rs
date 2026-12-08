use std::sync::Arc;

use super::{Convertible, Error};
use crate::expression::Functions;
use crate::layer::{ErasedLayerStyle, ErasedStyleLayerType, Layer, PropertyScope, SourceKind};
use crate::log_target;
use crate::member::{Place, is_extension_member};
use crate::registry::StyleRegistry;
use crate::types::VisibilityType;

fn set_object_member(layer: &mut Layer, value: &Convertible<'_>, member: &str, error: &mut Error) -> bool {
    if let Some(member_value) = value.object_member(member)
        && let Some(error_) = layer.set_property(member, &member_value, None)
    {
        *error = error_;
        return false;
    }
    true
}

/// What converting a layer does with a layout or paint property that it can't
/// set: the layer doesn't take the property, or the value doesn't fit it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InvalidProperty {
    /// The conversion fails with the property's error.
    Fail,
    /// The conversion warns with the property's error and leaves the property
    /// unset, as a style load does.
    Skip,
}

/// Sets each member of the object `properties` (the layer's `layout` or
/// `paint`) as a property of `layer`.
fn set_properties(
    layer: &mut Layer,
    properties: &Convertible<'_>,
    scope: PropertyScope,
    invalid: InvalidProperty,
) -> Option<Error> {
    properties.each_member(|name, value| {
        let error = layer.set_property(name, value, Some(scope))?;
        match invalid {
            InvalidProperty::Fail => Some(error),
            InvalidProperty::Skip => {
                crate::log_warn!(target: log_target::PARSE_STYLE, error = %error.message, "Layer property is invalid");
                None
            }
        }
    })
}

pub(crate) fn set_paint_properties(
    layer: &mut Layer,
    value: &Convertible<'_>,
    invalid: InvalidProperty,
) -> Option<Error> {
    let paint_value = value.object_member("paint")?;
    if !paint_value.is_object() {
        return Some(Error::new(crate::error::diag!(
            "invalid layer",
            "layer '{}': paint must be an object",
            layer.id()
        )));
    }
    set_properties(layer, &paint_value, PropertyScope::Paint, invalid)
}

/// Converts a [layer](https://maplibre.org/maplibre-style-spec/layers/) of
/// one of `registry`'s types, whose expressions parse against its functions.
/// Fails on the first error, including a layout or paint property that the
/// layer can't set.
pub fn convert_layer(registry: &StyleRegistry, value: &Convertible<'_>, error: &mut Error) -> Option<Layer> {
    convert_layer_with(registry, value, error, InvalidProperty::Fail)
}

pub(crate) fn convert_layer_with(
    registry: &StyleRegistry,
    value: &Convertible<'_>,
    error: &mut Error,
    invalid: InvalidProperty,
) -> Option<Layer> {
    if !value.is_object() {
        error.set(crate::error::diag_str!("invalid layer", "layer must be an object"));
        return None;
    }

    let Some(id_value) = value.object_member("id") else {
        error.set(crate::error::diag_str!("invalid layer", "layer must have an id"));
        return None;
    };

    let Some(id) = id_value.to_string() else {
        error.set(crate::error::diag_str!("invalid layer", "layer id must be a string"));
        return None;
    };

    let Some(type_value) = value.object_member("type") else {
        error.set(crate::error::diag_str!("invalid layer", "layer must have a type"));
        return None;
    };

    let Some(kind) = type_value.to_string() else {
        error.set(crate::error::diag_str!("invalid layer", "layer type must be a string"));
        return None;
    };

    let mut layer = registry.create_layer(&kind, &id, value, error)?;
    if !populate_layer(&mut layer, value, error, invalid) {
        return None;
    }

    if let Some(error_) = set_members(registry, &mut layer, value, invalid) {
        *error = error_;
        return None;
    }

    Some(layer)
}

/// Populates a newly created `layer` with its common members, layout, and paint
/// properties from `value`.
fn populate_layer(layer: &mut Layer, value: &Convertible<'_>, error: &mut Error, invalid: InvalidProperty) -> bool {
    if !set_object_member(layer, value, "minzoom", error) {
        return false;
    }
    if !set_object_member(layer, value, "maxzoom", error) {
        return false;
    }
    if !set_object_member(layer, value, "filter", error) {
        return false;
    }
    if layer.info().source != SourceKind::None && !set_object_member(layer, value, "source-layer", error) {
        return false;
    }

    if let Some(layout_value) = value.object_member("layout") {
        if !layout_value.is_object() {
            error.set(crate::error::diag!("invalid layer", "layer '{}': layout must be an object", layer.id()));
            return false;
        }
        if let Some(error_) = set_properties(layer, &layout_value, PropertyScope::Layout, invalid) {
            *error = error_;
            return false;
        }
    }

    if let Some(error_) = set_paint_properties(layer, value, invalid) {
        *error = error_;
        return false;
    }

    true
}

/// Reconstructs a layer's style data from its serialized style-JSON [`Value`]
/// for a known `layer_type` (including types with `from_json == false` or an
/// empty source). Extension members are omitted.
pub(crate) fn deserialize_layer_style(
    functions: &Arc<Functions>,
    layer_type: &'static dyn ErasedStyleLayerType,
    value: &Convertible<'_>,
    visibility_none: bool,
) -> Result<Arc<dyn ErasedLayerStyle>, Error> {
    if !value.is_object() {
        return Err(Error::new(crate::error::diag_str!("invalid layer", "layer must be an object")));
    }
    let Some(id) = value.object_member("id").and_then(|v| v.to_string()) else {
        return Err(Error::new(crate::error::diag_str!("invalid layer", "layer must have an id")));
    };
    let source = value.object_member("source").and_then(|v| v.to_string()).unwrap_or_default();
    let mut layer = Layer::from_style(layer_type.create(&id, &source), Arc::clone(functions));
    let mut error = Error::default();
    if !populate_layer(&mut layer, value, &mut error, InvalidProperty::Fail) {
        return Err(error);
    }
    if layer.style().base().visibility_expression.is_some() {
        let visibility = if visibility_none { VisibilityType::None } else { VisibilityType::Visible };
        layer.mutate_base(&mut |base| base.visibility = visibility);
    }
    Ok(Arc::clone(layer.style()))
}

/// Sets the extension members of `layer` from the members of its style JSON
/// `value` whose names are those of extension members.
fn set_members(
    registry: &StyleRegistry,
    layer: &mut Layer,
    value: &Convertible<'_>,
    invalid: InvalidProperty,
) -> Option<Error> {
    value.each_member(|name, member| {
        if !is_extension_member(name) {
            return None;
        }
        match registry.member_value(Place::Layer, name, member) {
            Ok(value) => {
                layer.set_member(name, value);
                None
            }
            Err(error) => {
                let _ = &error;
                let error = Error::new(crate::error::diag!("invalid layer", "layer '{}': {}", layer.id(), error.message));
                match invalid {
                    InvalidProperty::Fail => Some(error),
                    InvalidProperty::Skip => {
                        crate::log_warn!(target: log_target::PARSE_STYLE, error = %error.message, "Layer property is invalid");
                        None
                    }
                }
            }
        }
    })
}

#[cfg(test)]
#[path = "convert_test.rs"]
mod tests;
