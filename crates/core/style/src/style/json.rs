//! The style's JSON-text entry points: they take and return style-spec JSON
//! as text, so a caller on another thread hands over text and the style's
//! own thread parses it.

use std::sync::Arc;
use std::time::Duration;

use crate::constants::DEFAULT_TRANSITION_DURATION;
use crate::conversion::borrowed::{Json, borrowed_json_to_value, member, members};
use crate::conversion::{Converter, Convertible, json_write};
use crate::error::Error;
use crate::expression::GlobalStateMap;
use crate::feature::{Value, ValueObject};
use crate::layer::{Layer, SourceKind, convert_layer};
use crate::light::{Light, convert_light};
use crate::member::is_extension_member;
use crate::projection::{Projection, convert_projection};
use crate::property::table::{Kind, StyleProperty, defined_properties};
use crate::property::transition::PropertyTransition;
use crate::sky::convert_sky;
use crate::style::{Style, layer_not_found};
use crate::terrain::convert_terrain;

impl Style {
    /// Adds the [layer](https://maplibre.org/maplibre-style-spec/layers/)
    /// that `json` describes, below the layer named `before_layer_id`, or
    /// above every layer when it is `None`.
    ///
    /// Fails with [`ErrorKind::NotFound`](crate::error::ErrorKind) if the style has no layer named
    /// `before_layer_id` or no source with the ID that the layer uses, with
    /// `AlreadyExists` if the style has a layer with the new layer's ID, and
    /// with `InvalidArgument` if `json` isn't a valid layer or its source
    /// can't feed a layer of its type.
    pub fn add_layer_json(&mut self, json: &str, before_layer_id: Option<&str>) -> Result<(), Error> {
        if let Some(before) = before_layer_id
            && self.layer(before).is_none()
        {
            return Err(before_layer_not_found(before));
        }

        let value = parse(json, "style layer")?;
        let mut error = crate::conversion::Error::default();
        let Some(layer) = convert_layer(self.registry(), &Convertible::from(&value), &mut error) else {
            return Err(conversion_error("style layer", &error));
        };

        self.add_layer(layer, before_layer_id)
    }

    /// Adds `layer` below the layer named `before_layer_id`, or above every
    /// layer when it is `None`.
    ///
    /// Fails as [`Style::add_layer_json`] does for a valid layer. The style
    /// drops `layer`, and what it keeps alive, when it fails.
    pub fn add_layer(&mut self, layer: Layer, before_layer_id: Option<&str>) -> Result<(), Error> {
        if let Some(before) = before_layer_id
            && self.layer(before).is_none()
        {
            return Err(before_layer_not_found(before));
        }
        let id = layer.id();
        if self.layer(id).is_some() {
            return Err(Error::already_exists(crate::error::diag!(
                "layer already exists",
                "layer \"{id}\" already exists"
            )));
        }
        let type_info = layer.info();
        if type_info.source != SourceKind::None {
            let source_id = layer.source_id();
            let Some(source) = self.source(source_id) else {
                return Err(Error::not_found(crate::error::diag!(
                    "source not found",
                    "layer \"{id}\" uses source \"{source_id}\", which does not exist",
                )));
            };
            if type_info.source != SourceKind::Any && source.info().layer_kind != type_info.source {
                return Err(Error::invalid_argument(crate::error::diag!(
                    "invalid source",
                    "source \"{source_id}\" does not support {} layer \"{id}\"",
                    type_info.name,
                )));
            }
        }
        self.insert_layer_checked(layer, before_layer_id);
        Ok(())
    }

    /// Moves the layer named `id` below the layer named `before_layer_id`,
    /// or above every layer when it is `None`. A move below itself changes
    /// nothing.
    ///
    /// Fails with [`ErrorKind::NotFound`](crate::error::ErrorKind) if the style has no layer
    /// named `id` or `before_layer_id`.
    pub fn move_layer(&mut self, id: &str, before_layer_id: Option<&str>) -> Result<(), Error> {
        if self.layer(id).is_none() {
            return Err(layer_not_found(id));
        }
        if let Some(before) = before_layer_id {
            if before == id {
                return Ok(());
            }
            if self.layer(before).is_none() {
                return Err(before_layer_not_found(before));
            }
        }
        Arc::make_mut(&mut self.layers).move_before(id, before_layer_id);
        Ok(())
    }

    /// The layer named `id` as a
    /// [layer](https://maplibre.org/maplibre-style-spec/layers/) object, or
    /// `None` if the style has no such layer. Adding the JSON back gives the
    /// same layer.
    #[must_use]
    pub fn layer_json(&self, id: &str) -> Option<String> {
        self.layer(id).map(|layer| json_text(&layer.serialize()))
    }

    /// Sets the property `name` of the layer named `layer_id` to the JSON
    /// value `json`.
    ///
    /// `name` is one of the layer's layout or paint
    /// [properties](https://maplibre.org/maplibre-style-spec/layers/),
    /// `filter`, `minzoom`, `maxzoom`, `source` or `source-layer`, or an
    /// extension member (`<namespace>:<name>`). A `null` resets any of these
    /// but `source` and `source-layer` to its default, and unsets an
    /// extension member. The value of an extension member that the registry
    /// lacks is kept as it is, with a warning.
    ///
    /// Fails with [`ErrorKind::NotFound`](crate::error::ErrorKind) if the style has no layer named
    /// `layer_id`, and with `InvalidArgument` if `json` isn't valid JSON,
    /// the layer has no property `name` or the value doesn't fit it.
    pub fn set_layer_property_json(&mut self, layer_id: &str, name: &str, json: &str) -> Result<(), Error> {
        let context = crate::error::diag!("invalid layer property", "property \"{name}\" of layer \"{layer_id}\"");
        let context: &str = AsRef::as_ref(&context);
        let value = parse(json, context)?;
        self.apply_layer_property(layer_id, name, &Convertible::from(&value))
    }

    /// The JSON value of the property `name` of the layer named `layer_id`,
    /// or `None` if the layer doesn't set it. `name` is one of the names
    /// [`set_layer_property_json`](Self::set_layer_property_json) takes. The
    /// value can differ in form from the value that was set: a color set as
    /// `"#ff0000"` reads back as `"rgba(255,0,0,1)"`.
    ///
    /// Fails with [`ErrorKind::NotFound`](crate::error::ErrorKind) if the style
    /// has no layer named `layer_id`.
    pub fn layer_property_json(&self, layer_id: &str, name: &str) -> Result<Option<String>, Error> {
        let Some(layer) = self.layer(layer_id) else {
            return Err(layer_not_found(layer_id));
        };
        let value = match name {
            "filter" => {
                let filter = layer.filter();
                filter.is_set().then(|| filter.serialize())
            }
            "source" | "source-layer" => {
                let source = if name == "source" { layer.source_id() } else { layer.source_layer() };
                (!source.is_empty()).then(|| Value::String(source.to_owned()))
            }
            "minzoom" => {
                let zoom = layer.min_zoom();
                (zoom != f64::NEG_INFINITY).then_some(Value::Double(zoom))
            }
            "maxzoom" => {
                let zoom = layer.max_zoom();
                (zoom != f64::INFINITY).then_some(Value::Double(zoom))
            }
            "visibility" => layer.visibility_value(),
            _ if is_extension_member(name) => layer.members().json(name).cloned(),
            _ => {
                let property = layer.property(name);
                (property.kind() != Kind::Undefined).then(|| property.into_value())
            }
        };
        Ok(value.as_ref().map(json_text))
    }

    /// Sets the [root property](https://maplibre.org/maplibre-style-spec/root/)
    /// `name` to the JSON value `json`, without reloading the style. A `null`
    /// resets it to its default, as if the style didn't set it.
    ///
    /// `light`, `sky`, `terrain`, `projection`, `state`, `transition` and the
    /// extension members (`<namespace>:<name>`) change. A `state` sets every
    /// global state property to its new default. A `transition` keeps
    /// whether placements fade, which the style spec's transition doesn't
    /// hold. The value of an extension member that the registry lacks is
    /// kept as it is, with a warning.
    ///
    /// Fails with [`ErrorKind::InvalidArgument`](crate::error::ErrorKind) if
    /// `name` isn't a root property, or is `sources` or `layers`, or if
    /// `json` isn't a valid value for it; and with `Unsupported` for the root properties that only
    /// take effect as a style loads (the default camera, the sprite, the
    /// glyphs and font faces, and the metadata).
    pub fn set_root_property_json(&mut self, name: &str, json: &str) -> Result<(), Error> {
        require_root_property(name)?;
        let context = crate::error::diag!("invalid root property", "style root property \"{name}\"");
        let context: &str = AsRef::as_ref(&context);
        let value = parse(json, context)?;
        let convertible = Convertible::from(&value);
        if is_extension_member(name) {
            return self.apply_member(name, &convertible);
        }
        let mut error = crate::conversion::Error::default();
        let functions = Arc::clone(self.registry().functions());
        match name {
            "light" => self.set_light(if value.is_null() {
                Light::default()
            } else {
                or_conv(convert_light(&convertible, &functions, &mut error), context, &error)?
            }),
            "sky" => self.set_sky(if value.is_null() {
                None
            } else {
                Some(or_conv(convert_sky(&convertible, &functions, &mut error), context, &error)?)
            }),
            "terrain" => self.set_terrain(if value.is_null() {
                None
            } else {
                Some(or_conv(convert_terrain(&convertible, &mut error), context, &error)?)
            })?,
            "projection" => self.set_projection(if value.is_null() {
                Projection::default()
            } else {
                or_conv(convert_projection(&convertible, &functions, &mut error), context, &error)?
            }),
            "state" => self.set_global_state_defaults(if value.is_null() {
                GlobalStateMap::new()
            } else {
                state_defaults(&value, context)?
            }),
            "transition" => {
                let transition = if value.is_null() {
                    PropertyTransition::with_duration(DEFAULT_TRANSITION_DURATION)
                } else {
                    or_conv(PropertyTransition::convert(&convertible, &mut error), context, &error)?
                };
                self.transition = transition;
            }
            _ => {
                return Err(Error::unsupported(crate::error::diag!(
                    "unsupported",
                    "{context} can't change while the style is loaded"
                )));
            }
        }
        Ok(())
    }

    /// The JSON value of the [root property](https://maplibre.org/maplibre-style-spec/root/)
    /// `name`, or `None` if neither the style nor the map sets it: the map
    /// gives a style without a `transition` a default duration. The value can
    /// differ in form from the value that was set, as with
    /// [`layer_property_json`](Self::layer_property_json). The root
    /// properties that [`set_root_property_json`](Self::set_root_property_json)
    /// can't change read as the style loaded them. `terrain` reads as the
    /// style holds it: with its default exaggeration filled in, and absent if
    /// the style dropped it as it loaded.
    ///
    /// Fails with [`ErrorKind::InvalidArgument`](crate::error::ErrorKind) if
    /// `name` isn't a root property, or is `sources` or `layers`.
    pub fn root_property_json(&self, name: &str) -> Result<Option<String>, Error> {
        require_root_property(name)?;
        if is_extension_member(name) {
            return Ok(self.members().json(name).map(json_text));
        }
        let text = match name {
            "light" => defined_properties_json(defined_properties(&**self.light())),
            "sky" => self.sky().and_then(|sky| defined_properties_json(defined_properties(&**sky))),
            "terrain" => self.terrain().map(|terrain| {
                json_write::object_entries_to_string(&[
                    ("source".to_owned(), Value::String(terrain.source.clone())),
                    ("exaggeration".to_owned(), Value::Double(shortest_f64(terrain.exaggeration))),
                ])
            }),
            "projection" => {
                let property = self.projection().property("type");
                (property.kind() != Kind::Undefined)
                    .then(|| json_write::object_entries_to_string(&[("type".to_owned(), property.into_value())]))
            }
            "state" => {
                let defaults = self.global_state_defaults();
                (!defaults.is_empty()).then(|| {
                    let mut obj = ValueObject::new();
                    for (name, default) in defaults.iter() {
                        let mut def = ValueObject::new();
                        def.insert("default".to_owned(), default.clone());
                        obj.insert(name.clone(), Value::Object(def));
                    }
                    json_text(&Value::Object(obj))
                })
            }
            "transition" => {
                let transition = self.transition();
                let mut members = Vec::new();
                for (name, duration) in [("duration", transition.duration), ("delay", transition.delay)] {
                    if let Some(duration) = duration {
                        members.push((name.to_owned(), milliseconds_json(duration)));
                    }
                }
                (!members.is_empty()).then(|| json_write::object_entries_to_string(&members))
            }
            _ => {
                return Ok(mln_wire::json::parse(self.json())
                    .ok()
                    .and_then(|document| member(document.as_object()?, name).map(json_write::borrowed_to_string)));
            }
        };
        Ok(text)
    }

    /// Sets the value `name` that the style's `global-state` expressions
    /// read to the JSON value `json`. A `null` resets it to the default that
    /// the style's `state` gives it.
    ///
    /// Fails with [`ErrorKind::InvalidArgument`](crate::error::ErrorKind) if `json` isn't valid
    /// JSON.
    pub fn set_global_state_property_json(&mut self, name: &str, json: &str) -> Result<(), Error> {
        let context = crate::error::diag!("invalid state", "global state property \"{name}\"");
        let value = parse(json, AsRef::as_ref(&context))?;
        self.set_global_state(name, &borrowed_json_to_value(&value));
        Ok(())
    }

    /// The values that the style's `global-state` expressions read, as a
    /// JSON object.
    #[must_use]
    pub fn global_state_json(&self) -> String {
        json_text(&Value::Object((**self.global_state()).clone()))
    }
}

/// The style spec's root properties, other than `sources` and `layers`,
/// which the source and layer calls change.
const ROOT_PROPERTIES: &str = concat!(
    "version\0",
    "name\0",
    "metadata\0",
    "center\0",
    "centerAltitude\0",
    "zoom\0",
    "bearing\0",
    "pitch\0",
    "roll\0",
    "state\0",
    "light\0",
    "sky\0",
    "projection\0",
    "terrain\0",
    "sprite\0",
    "glyphs\0",
    "font-faces\0",
    "transition\0",
);

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn require_root_property(name: &str) -> Result<(), Error> {
    if ROOT_PROPERTIES.split_terminator('\0').any(|prop| prop == name) || is_extension_member(name) {
        Ok(())
    } else {
        Err(Error::invalid_argument(crate::error::diag!(
            "invalid root property",
            "\"{name}\" is not a style root property that this call takes"
        )))
    }
}

/// An object of the properties that are set, or `None` when none is.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn defined_properties_json(defined: Vec<(String, crate::layer::PropertyScope, StyleProperty)>) -> Option<String> {
    if defined.is_empty() {
        return None;
    }
    let mut members = Vec::with_capacity(defined.len());
    for (name, _, prop) in defined {
        members.push((name, prop.into_value()));
    }
    Some(json_write::object_entries_to_string(&members))
}

/// Whole milliseconds as an integer, and finer durations with their
/// fraction.
fn milliseconds_json(duration: Duration) -> Value {
    if duration.subsec_nanos().is_multiple_of(1_000_000) {
        Value::Uint(u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
    } else {
        Value::Double(duration.as_nanos() as f64 / 1e6)
    }
}

/// `value` as the `f64` with the same shortest decimal digits, so that an
/// `f32` of 0.3 reads back as 0.3.
fn shortest_f64(value: f32) -> f64 {
    crate::string::shortest_f32_as_f64(value)
}

/// The defaults of a root `state` object: each member is an object, whose
/// `default` is the property's default.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn state_defaults(value: &Json<'_>, context: &str) -> Result<GlobalStateMap, Error> {
    let _ = context;
    let Some(object) = value.as_object() else {
        return Err(Error::invalid_argument(crate::error::diag!(
            "invalid state",
            "{context}: state must be an object"
        )));
    };
    let mut defaults = GlobalStateMap::new();
    for (name, definition) in members(object) {
        let Some(definition) = definition.as_object() else {
            return Err(Error::invalid_argument(crate::error::diag!(
                "invalid state",
                "{context}: state property \"{name}\" must be an object"
            )));
        };
        if let Some(default) = member(definition, "default") {
            defaults.insert(name.to_owned(), borrowed_json_to_value(default));
        }
    }
    Ok(defaults)
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn parse<'a>(json: &'a str, context: &str) -> Result<Json<'a>, Error> {
    let _ = context;
    mln_wire::json::parse(json).map_err(|error| {
        let _ = &error;
        Error::invalid_argument(crate::error::diag!("invalid JSON", "{context} is not valid JSON: {error}"))
    })
}

#[cfg_attr(target_family = "wasm", expect(clippy::trivially_copy_pass_by_ref, reason = "non-Copy on native"))]
fn or_conv<T>(value: Option<T>, context: &str, error: &crate::conversion::Error) -> Result<T, Error> {
    match value {
        Some(v) => Ok(v),
        None => Err(conversion_error(context, error)),
    }
}

#[cold]
#[inline(never)]
#[cfg_attr(target_family = "wasm", expect(clippy::trivially_copy_pass_by_ref, reason = "non-Copy on native"))]
fn conversion_error(context: &str, error: &crate::conversion::Error) -> Error {
    let _ = (context, error);
    Error::invalid_argument(crate::error::diag!("invalid value", "{context}: {}", error.message))
}

#[cold]
#[inline(never)]
fn before_layer_not_found(id: &str) -> Error {
    let _ = id;
    Error::not_found(crate::error::diag!("not found", "before_layer_id \"{id}\" does not exist"))
}

fn json_text(value: &Value) -> String {
    json_write::value_to_string(value)
}

#[cfg(test)]
#[path = "json_test.rs"]
mod tests;
