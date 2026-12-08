use std::sync::Arc;

use super::{Convertible, Error};
use crate::expression::Functions;
use crate::expression::parse::create_expression;
use crate::filter::convert_filter;
use crate::sources::geojson::{ClusterProperties, GeoJSONOptions};

// A number outside an option's integer range saturates (`as`).

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn opt_number(value: &Convertible<'_>, key: &str, error: &mut Error) -> Result<Option<f32>, ()> {
    let Some(member) = value.object_member(key) else {
        return Ok(None);
    };
    if let Some(n) = member.to_number() {
        Ok(Some(n))
    } else {
        error.set(crate::error::diag!("invalid option", "GeoJSON source {key} value must be a number"));
        Err(())
    }
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn opt_bool(value: &Convertible<'_>, key: &str, error: &mut Error) -> Result<Option<bool>, ()> {
    let Some(member) = value.object_member(key) else {
        return Ok(None);
    };
    if let Some(b) = member.to_bool() {
        Ok(Some(b))
    } else {
        error.set(crate::error::diag!("invalid option", "GeoJSON source {key} value must be a boolean"));
        Err(())
    }
}

#[cold]
#[inline(never)]
fn invalid_opt<T>(error: &mut Error, msg: &'static str) -> Option<T> {
    error.set(msg);
    None
}

/// Converts a GeoJSON source's options, whose `clusterProperties`
/// expressions parse against `functions`.
pub fn convert_geojson_options(
    value: &Convertible<'_>,
    functions: &Arc<Functions>,
    error: &mut Error,
) -> Option<GeoJSONOptions> {
    let mut options = GeoJSONOptions::default();

    if let Some(n) = opt_number(value, "minzoom", error).ok()? {
        options.minzoom = n as u8;
    }
    if let Some(n) = opt_number(value, "maxzoom", error).ok()? {
        options.maxzoom = n as u8;
    }
    if let Some(n) = opt_number(value, "buffer", error).ok()? {
        options.buffer = n as u16;
    }
    if let Some(n) = opt_number(value, "tolerance", error).ok()? {
        options.tolerance = f64::from(n);
    }
    if let Some(b) = opt_bool(value, "cluster", error).ok()? {
        options.cluster = b;
    }
    if let Some(n) = opt_number(value, "clusterMaxZoom", error).ok()? {
        options.cluster_max_zoom = n as u8;
    }
    if let Some(n) = opt_number(value, "clusterRadius", error).ok()? {
        options.cluster_radius = n as u16;
    }
    if let Some(n) = opt_number(value, "clusterMinPoints", error).ok()? {
        options.cluster_min_points = n as usize;
    }
    if let Some(b) = opt_bool(value, "lineMetrics", error).ok()? {
        options.line_metrics = b;
    }
    if let Some(b) = opt_bool(value, "generateId", error).ok()? {
        options.generate_id = b;
    }

    if let Some(promote_id_value) = value.object_member("promoteId") {
        let Some(property) = convert_promote_id(&promote_id_value) else {
            return invalid_opt(
                error,
                crate::error::diag_str!(
                    "invalid option",
                    "GeoJSON source promoteId value must be a property name, or an object of one source layer's"
                ),
            );
        };
        options.promote_id = Some(property);
    }

    if let Some(filter_value) = value.object_member("filter") {
        let Some(filter) = convert_filter(&filter_value, functions, error) else {
            error.set(crate::error::diag!(
                "invalid option",
                "GeoJSON source filter value is not a valid filter: {}",
                error.message
            ));
            return None;
        };
        options.filter = Some(filter);
    }

    if let Some(b) = opt_bool(value, "synchronousUpdate", error).ok()? {
        options.synchronous_update = b;
    }

    if let Some(attribution_value) = value.object_member("attribution") {
        let Some(attribution) = attribution_value.to_string() else {
            return invalid_opt(
                error,
                crate::error::diag_str!("invalid option", "source attribution must be a string"),
            );
        };
        options.attribution = Some(attribution);
    }

    if let Some(cluster_properties) = value.object_member("clusterProperties") {
        if !cluster_properties.is_object() {
            return invalid_opt(
                error,
                crate::error::diag_str!("invalid option", "GeoJSON source clusterProperties value must be an object"),
            );
        }
        let mut result = ClusterProperties::new();
        debug_assert_eq!(error.message, "");
        cluster_properties.each_member(|k, v| -> Option<Error> {
            // Each property shall be formed as ["key" : [operator,
            // [mapExpression]]] or ["key" : [[operator, ['accumulated'],
            // ['get', key]], [mapExpression]]]
            if !v.is_array() || v.array_length() != 2 {
                return invalid_opt(
                    error,
                    crate::error::diag_str!(
                        "invalid option",
                        "GeoJSON source clusterProperties member must be an array with length of 2"
                    ),
                );
            }
            let Some(map) = create_expression(&v.array_member(1), functions) else {
                return invalid_opt(
                    error,
                    crate::error::diag_str!(
                        "invalid option",
                        "Failed to convert GeoJSON source clusterProperties map expression"
                    ),
                );
            };
            let reduce = if v.array_member(0).is_array() {
                create_expression(&v.array_member(0), functions)
            } else {
                let Some(reduce_op) = v.array_member(0).to_string() else {
                    return invalid_opt(
                        error,
                        crate::error::diag_str!(
                            "invalid option",
                            "GeoJSON source clusterProperties member must contain a valid operator"
                        ),
                    );
                };
                // Reformulate reduce expression to [operator,
                // ['accumulated'], ['get', key]].
                let reduce = crate::property::function::op2(
                    &reduce_op,
                    crate::property::function::op0("accumulated"),
                    crate::property::function::get(k),
                );
                create_expression(&Convertible::from(&reduce), functions)
            };
            let Some(reduce) = reduce else {
                return invalid_opt(
                    error,
                    crate::error::diag_str!(
                        "invalid option",
                        "Failed to convert GeoJSON source clusterProperties reduce expression"
                    ),
                );
            };
            // `emplace` keeps an existing key.
            if !result.contains_key(k) {
                result.insert(k.to_owned(), (Arc::from(map), Arc::from(reduce)));
            }
            None
        });
        if !error.message.is_empty() {
            return None;
        }
        options.cluster_properties = result;
    }

    Some(options)
}

/// A GeoJSON source's `promoteId`: a property name, or an object that names
/// one source layer's property. The source's one layer has no name the style
/// can give, so the object's key isn't read.
fn convert_promote_id(value: &Convertible<'_>) -> Option<String> {
    if !value.is_object() {
        return value.to_string();
    }
    let mut found = None;
    let mut count = 0usize;
    value.each_member(|_, property| {
        if count == 0 {
            found = property.to_string();
        }
        count += 1;
        None
    });
    (count == 1).then_some(found).flatten()
}

#[cfg(test)]
#[path = "geojson_options_test.rs"]
mod tests;
