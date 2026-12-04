//! Parse and evaluate style expressions without a map.

use std::sync::Arc;

use mln_style::error::Error;
#[cfg(any(doc, test))]
use mln_style::error::ErrorKind;
use mln_style::expression::{CameraContext, Dependency, Expr, Functions, Type};

use crate::api::map::LatLng;
use crate::api::registry::Registry;
use crate::api::style::CanonicalTileId;
use crate::ffi;
use crate::style_expression::{self, ExpressionInputs};
use crate::vocab::Json;

/// The type of a style expression's result, or of the items of an array result.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum StyleExpressionTypeKind {
    /// Any type.
    Value = 0,
    Number = 1,
    String = 2,
    Boolean = 3,
    Color = 4,
    Object = 5,
    Formatted = 6,
    Image = 7,
    Padding = 8,
    VariableAnchorOffsetCollection = 9,
    Array = 10,
}

impl StyleExpressionTypeKind {
    /// The type of this kind, or `None` for an array, whose type has its
    /// items' too.
    fn scalar(self) -> Option<Type> {
        Some(match self {
            Self::Value => Type::Value,
            Self::Number => Type::Number,
            Self::String => Type::String,
            Self::Boolean => Type::Boolean,
            Self::Color => Type::Color,
            Self::Object => Type::Object,
            Self::Formatted => Type::Formatted,
            Self::Image => Type::Image,
            Self::Padding => Type::Padding,
            Self::VariableAnchorOffsetCollection => Type::VariableAnchorOffsetCollection,
            Self::Array => return None,
        })
    }
}

/// The type of a style expression's result.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StyleExpressionType {
    pub kind: StyleExpressionTypeKind,
    /// The type of each item when `kind` is
    /// [`StyleExpressionTypeKind::Array`]. It can't be an array itself.
    pub item_kind: StyleExpressionTypeKind,
    /// The length of an array, or 0 for any length.
    pub item_count: u32,
}

impl StyleExpressionType {
    /// The type, checked to be no array of arrays.
    fn to_type(self) -> Result<Type, Error> {
        if let Some(ty) = self.kind.scalar() {
            return Ok(ty);
        }
        let Some(item) = self.item_kind.scalar() else {
            return Err(Error::invalid_argument("expected_type.item_kind must not be an array"));
        };
        Ok(match self.item_count {
            0 => Type::array(item),
            count => Type::array_n(item, count as usize),
        })
    }
}

/// Options for parsing a style expression.
#[ffi::options]
#[derive(Clone, Debug, Default)]
pub struct StyleExpressionOptions {
    /// The type that the result must have.
    #[ffi(bit = 0)]
    pub expected_type: Option<StyleExpressionType>,
    /// The registry whose expression functions are available while parsing, or
    /// none to use the MapLibre Style Spec built-in functions.
    #[ffi(bit = 1)]
    pub registry: Option<Registry>,
}

/// Camera state supplied when evaluating a standalone style expression.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StyleExpressionCamera {
    pub zoom: f64,
    /// Bearing in degrees clockwise from north.
    pub bearing: f64,
    /// Pitch in degrees from nadir.
    pub pitch: f64,
    /// Roll in degrees.
    pub roll: f64,
    /// Vertical field of view in degrees.
    pub field_of_view: f64,
    /// Camera center in WGS84 degrees.
    pub center: LatLng,
    /// Center altitude in meters above sea level.
    pub center_altitude: f64,
    /// Viewport width in logical pixels.
    pub viewport_width: f64,
    /// Viewport height in logical pixels.
    pub viewport_height: f64,
    /// Ground resolution at the camera center in meters per logical pixel.
    pub meters_per_pixel: f64,
    /// True when evaluating in globe projection.
    pub is_globe: bool,
}

impl TryFrom<StyleExpressionCamera> for CameraContext {
    type Error = Error;

    fn try_from(camera: StyleExpressionCamera) -> Result<Self, Error> {
        Ok(Self {
            zoom: finite(camera.zoom, "camera.zoom")?,
            bearing: finite(camera.bearing, "camera.bearing")?,
            pitch: finite(camera.pitch, "camera.pitch")?,
            roll: finite(camera.roll, "camera.roll")?,
            field_of_view: finite(camera.field_of_view, "camera.field_of_view")?,
            center: camera.center.try_into()?,
            center_altitude: finite(camera.center_altitude, "camera.center_altitude")?,
            viewport_width: finite(camera.viewport_width, "camera.viewport_width")?,
            viewport_height: finite(camera.viewport_height, "camera.viewport_height")?,
            meters_per_pixel: finite(camera.meters_per_pixel, "camera.meters_per_pixel")?,
            is_globe: camera.is_globe,
        })
    }
}

/// The inputs that a style expression reads while it evaluates.
#[ffi::options]
#[derive(Clone, Debug, Default)]
pub struct StyleExpressionInputs {
    #[ffi(bit = 0)]
    pub zoom: Option<f64>,
    /// The value of `heatmap-density`, `line-progress`, and `elevation`.
    #[ffi(bit = 1)]
    pub color_ramp_parameter: Option<f64>,
    /// The feature to evaluate against, as a GeoJSON feature, if any.
    pub feature: Option<Json>,
    /// The feature's state, as a JSON object, if any.
    pub feature_state: Option<Json>,
    /// The values that `global-state` reads, as a JSON object, if any.
    pub global_state: Option<Json>,
    /// The tile that holds the feature. `within` and `distance` need it to read
    /// the feature's geometry.
    #[ffi(bit = 3)]
    pub canonical_tile_id: Option<CanonicalTileId>,
    /// The IDs of the images that `image` treats as available.
    pub available_images: Vec<String>,
    /// Camera state read by custom `CAMERA` expression functions.
    #[ffi(bit = 4)]
    pub camera: Option<StyleExpressionCamera>,
}

impl TryFrom<StyleExpressionInputs> for ExpressionInputs {
    type Error = Error;

    fn try_from(inputs: StyleExpressionInputs) -> Result<Self, Error> {
        if inputs.available_images.iter().any(String::is_empty) {
            return Err(Error::invalid_argument("available image ID must not be empty"));
        }
        Ok(Self {
            zoom: inputs.zoom.map(|zoom| finite(zoom, "zoom")).transpose()?,
            color_ramp_parameter: inputs
                .color_ramp_parameter
                .map(|parameter| finite(parameter, "color_ramp_parameter"))
                .transpose()?,
            feature: inputs.feature.map(|json| json.0),
            feature_state: inputs.feature_state.map(|json| json.0),
            global_state: inputs.global_state.map(|json| json.0),
            canonical_tile_id: inputs.canonical_tile_id.map(|tile| tile.to_tile_id("canonical_tile_id")).transpose()?,
            available_images: inputs.available_images.into_iter().collect(),
            camera: inputs.camera.map(CameraContext::try_from).transpose()?,
        })
    }
}

/// What a style expression's result depends on.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StyleExpressionInfo {
    /// True when the result doesn't depend on the feature or its state.
    pub is_feature_constant: bool,
    /// True when the result doesn't depend on the zoom level.
    pub is_zoom_constant: bool,
}

/// A parsed style expression, which any number of threads may evaluate at
/// once.
#[ffi::object]
#[derive(Clone)]
pub struct StyleExpression(Arc<Expr>);

#[ffi::export]
impl StyleExpression {
    /// Parses a style
    /// [expression](https://maplibre.org/maplibre-style-spec/expressions/) to
    /// evaluate without a map.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `expression` isn't a valid
    ///   expression, or its result can't have the expected type.
    pub fn create(expression: Json, options: StyleExpressionOptions) -> Result<Self, Error> {
        if expression.0.is_empty() {
            return Err(Error::invalid_argument("expression must not be empty"));
        }
        let expected = options.expected_type.map(StyleExpressionType::to_type).transpose()?;
        let functions =
            options.registry.map_or_else(Functions::with_builtins, |registry| Arc::clone(registry.functions()));
        let parsed = style_expression::create(expression.0, expected, functions)?;
        Ok(Self(Arc::new(parsed)))
    }

    /// Reads what a style expression's result depends on.
    #[must_use]
    pub fn get_info(&self) -> StyleExpressionInfo {
        StyleExpressionInfo {
            is_feature_constant: !self.0.has(Dependency::FEATURE),
            is_zoom_constant: !self.0.has(Dependency::ZOOM),
        }
    }

    /// Evaluates a style expression and writes its result as JSON.
    ///
    /// A number in the result that isn't finite becomes null. An sRGB color is
    /// `["rgba", r, g, b, a]`, with red, green, and blue from 0 to 255 and alpha
    /// from 0 to 1, and a wide-gamut color is `["to-color", "color(display-p3 …)"]`,
    /// each exact only to single precision. Formatted text is a
    /// `["format", …]` expression, an image is `{"name": …, "available": …}`,
    /// padding is `[top, right, bottom, left]`, and a variable anchor offset is
    /// `[anchor, [x, y], …]`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the expression fails to evaluate,
    ///   such as when it reads an input that `inputs` doesn't set.
    ///
    /// # Lifetimes
    ///
    /// The function writes the result and a terminating NUL to `out_json` only
    /// when `json_capacity` is greater than the result's length. It always sets
    /// `out_json_length` to the length without the NUL.
    pub fn evaluate(&self, inputs: StyleExpressionInputs) -> Result<Json, Error> {
        let inputs = ExpressionInputs::try_from(inputs)?;
        style_expression::evaluate_json(Arc::clone(&self.0), inputs).map(Json)
    }
}

/// `value`, checked to be finite.
fn finite(value: f64, name: &str) -> Result<f64, Error> {
    if !value.is_finite() {
        return Err(Error::invalid_argument(format!("{name} must be finite")));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create(json: &str, options: StyleExpressionOptions) -> Result<StyleExpression, Error> {
        StyleExpression::create(Json(json.to_owned()), options)
    }

    #[test]
    fn default_options_parse_with_the_built_in_functions_and_any_type() {
        let expression = create(r#"["sin", 0]"#, StyleExpressionOptions::default()).unwrap();
        assert_eq!(expression.evaluate(StyleExpressionInputs::default()).unwrap(), Json("0.0".to_owned()));
        let info = create(r#"["zoom"]"#, StyleExpressionOptions::default()).unwrap().get_info();
        assert_eq!(info, StyleExpressionInfo { is_feature_constant: true, is_zoom_constant: false });
    }

    #[test]
    fn default_inputs_set_nothing() {
        let expression = create(r#"["zoom"]"#, StyleExpressionOptions::default()).unwrap();
        let error = expression.evaluate(StyleExpressionInputs::default()).unwrap_err();
        assert!(error.message.contains("unavailable"), "{error}");
    }

    #[test]
    fn invalid_options_and_inputs_fail_with_what_is_wrong() {
        let array_of_arrays = StyleExpressionType {
            kind: StyleExpressionTypeKind::Array,
            item_kind: StyleExpressionTypeKind::Array,
            item_count: 0,
        };
        let options = StyleExpressionOptions { expected_type: Some(array_of_arrays), ..Default::default() };
        let parse_cases = [
            ("", StyleExpressionOptions::default(), "expression must not be empty"),
            (r#"["literal", [[1]]]"#, options, "expected_type.item_kind must not be an array"),
        ];
        for (json, options, message) in parse_cases {
            let error = create(json, options).map(drop).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidArgument, "{json}");
            assert!(error.message.contains(message), "{json}: {error}");
        }

        let camera = StyleExpressionCamera { viewport_width: 512.0, viewport_height: 512.0, ..Default::default() };
        let evaluate_cases = [
            (StyleExpressionInputs { zoom: Some(f64::NAN), ..Default::default() }, "zoom must be finite"),
            (
                StyleExpressionInputs { color_ramp_parameter: Some(f64::INFINITY), ..Default::default() },
                "color_ramp_parameter must be finite",
            ),
            (
                StyleExpressionInputs {
                    canonical_tile_id: Some(CanonicalTileId { z: 33, x: 0, y: 0 }),
                    ..Default::default()
                },
                "canonical_tile_id.z must be within [0, 32]",
            ),
            (
                StyleExpressionInputs {
                    canonical_tile_id: Some(CanonicalTileId { z: 1, x: 2, y: 0 }),
                    ..Default::default()
                },
                "canonical_tile_id.x and canonical_tile_id.y must be less than 2^canonical_tile_id.z",
            ),
            (
                StyleExpressionInputs {
                    camera: Some(StyleExpressionCamera { pitch: f64::NAN, ..camera }),
                    ..Default::default()
                },
                "camera.pitch must be finite",
            ),
            (
                StyleExpressionInputs {
                    camera: Some(StyleExpressionCamera { center: LatLng { latitude: 91.0, longitude: 0.0 }, ..camera }),
                    ..Default::default()
                },
                "within [-90, 90]",
            ),
            (
                StyleExpressionInputs { available_images: vec![String::new()], ..Default::default() },
                "available image ID must not be empty",
            ),
        ];
        let expression = create("1", StyleExpressionOptions::default()).unwrap();
        for (inputs, message) in evaluate_cases {
            let error = expression.evaluate(inputs).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidArgument, "{message}");
            assert!(error.message.contains(message), "{message}: {error}");
        }
    }
}
