//! Standalone style expressions. The parse thread supplies stack space even
//! for deeply nested expressions on a host thread with a small stack.

use std::sync::Arc;

use mln_rpc::api::{
    CreateExpression, ExpressionCamera, ExpressionInfo, ExpressionInputs, ExpressionKind, ExpressionType,
};
use mln_style::collections::VecSet;
use mln_style::conversion::Convertible;
use mln_style::expression::{
    CameraContext, Dependency, EvaluationContext, Expr, Functions, ParsingContext, Type, TypeAnnotationOption,
};
use mln_style::feature::{Feature, Value as JsonValue, ValueObject};
use mln_style::tile_id::CanonicalTileID;

use crate::host::error::Error;
use crate::host::handles::{HandleKind, HandleTable};
use crate::host::{parse_thread, registry};

static EXPRESSIONS: HandleTable<Expr> = HandleTable::new(HandleKind::StyleExpression);

fn to_wire_json(input: mln_rpc::api::JsonInput) -> mln_wire::json::JsonInput {
    match input {
        mln_rpc::api::JsonInput::Text(text) => mln_wire::json::JsonInput::Text(text),
        mln_rpc::api::JsonInput::Wire(wire) => mln_wire::json::JsonInput::Wire(wire),
    }
}

fn parse_json(input: mln_wire::json::JsonSlice<'_>, name: &str) -> Result<mln_wire::json::Value, Error> {
    input.parse().map_err(|error| Error::invalid_argument(format!("{name} is not valid JSON: {error}")))
}

pub(crate) fn expected_type(expected: ExpressionType) -> Result<Type, Error> {
    let kind = match expected.kind {
        ExpressionKind::Null => Type::Null,
        ExpressionKind::Value => Type::Value,
        ExpressionKind::Number => Type::Number,
        ExpressionKind::String => Type::String,
        ExpressionKind::Boolean => Type::Boolean,
        ExpressionKind::Color => Type::Color,
        ExpressionKind::Object => Type::Object,
        ExpressionKind::Formatted => Type::Formatted,
        ExpressionKind::Image => Type::Image,
        ExpressionKind::Padding => Type::Padding,
        ExpressionKind::VariableAnchorOffsetCollection => Type::VariableAnchorOffsetCollection,
    };
    match (expected.array, expected.count) {
        (false, 0) => Ok(kind),
        (false, _) => Err(Error::invalid_argument("only array expressions take an item count")),
        (true, 0) => Ok(Type::array(kind)),
        (true, count) => Ok(Type::array_n(kind, count as usize)),
    }
}

fn parse(
    json: mln_wire::json::JsonSlice<'_>,
    expected: Option<Type>,
    functions: &Arc<Functions>,
) -> Result<Expr, Error> {
    let document = parse_json(json, "expression")?;
    // A result that must be a string is coerced rather than asserted, as a
    // string layer property's is.
    let annotation = (expected == Some(Type::String)).then_some(TypeAnnotationOption::Coerce);
    let mut context = match expected {
        Some(expected) => ParsingContext::with_expected(functions, expected),
        None => ParsingContext::new(functions),
    };
    let Some(parsed) = context.parse_expression(&Convertible::from(&document), annotation) else {
        return Err(Error::invalid_argument(format!("expression: {}", context.combined_errors())));
    };
    // No value of another type holds a collator, so checking the result's
    // type keeps every result serializable.
    if parsed.ty() == Type::Collator {
        return Err(Error::invalid_argument("expression: a collator result has no JSON form"));
    }
    Ok(parsed)
}

pub(crate) fn create(input: CreateExpression) -> Result<u64, Error> {
    let expected = input.expected.map(expected_type).transpose()?;
    let functions = match input.registry {
        Some(handle) => Arc::clone(registry::resolve(handle.0)?.registry.functions()),
        None => Functions::with_builtins(),
    };
    let json = to_wire_json(input.json);
    let parsed = parse_thread::run(move || parse(json.as_slice(), expected, &functions))??;
    EXPRESSIONS.insert(Arc::new(parsed))
}

pub(crate) fn dispose(expression: u64) -> Result<(), Error> {
    // An evaluation that is running finishes with its own reference.
    EXPRESSIONS.retire(expression).map(drop)
}

pub(crate) fn info(handle: u64) -> Result<ExpressionInfo, Error> {
    let expression = EXPRESSIONS.get(handle)?;
    Ok(ExpressionInfo {
        is_feature_constant: !expression.has(Dependency::FEATURE),
        is_zoom_constant: !expression.has(Dependency::ZOOM),
    })
}

/// The inputs of one evaluation, copied from the caller's for the parse
/// thread. The JSON ones stay unparsed until evaluation.
#[derive(Default)]
struct Inputs {
    zoom: Option<f64>,
    color_ramp_parameter: Option<f64>,
    feature: Option<mln_wire::json::JsonInput>,
    feature_state: Option<mln_wire::json::JsonInput>,
    global_state: Option<mln_wire::json::JsonInput>,
    canonical_tile_id: Option<CanonicalTileID>,
    available_images: VecSet<String>,
    camera: Option<CameraContext>,
}

fn finite(value: Option<f64>, name: &str) -> Result<Option<f64>, Error> {
    match value {
        Some(value) if !value.is_finite() => Err(Error::invalid_argument(format!("{name} must be finite"))),
        value => Ok(value),
    }
}

fn finite_required(value: f64, name: &str) -> Result<f64, Error> {
    if !value.is_finite() {
        return Err(Error::invalid_argument(format!("{name} must be finite")));
    }
    Ok(value)
}

fn read_camera(camera: ExpressionCamera) -> Result<CameraContext, Error> {
    Ok(CameraContext {
        zoom: finite_required(camera.zoom, "camera.zoom")?,
        bearing: finite_required(camera.bearing, "camera.bearing")?,
        pitch: finite_required(camera.pitch, "camera.pitch")?,
        roll: finite_required(camera.roll, "camera.roll")?,
        field_of_view: finite_required(camera.field_of_view, "camera.field_of_view")?,
        center: mln_style::geo::LatLng::new(
            finite_required(camera.center.latitude, "camera.latitude")?,
            finite_required(camera.center.longitude, "camera.longitude")?,
        )?,
        center_altitude: finite_required(camera.center_altitude, "camera.center_altitude")?,
        viewport_width: finite_required(camera.viewport_width, "camera.viewport_width")?,
        viewport_height: finite_required(camera.viewport_height, "camera.viewport_height")?,
        meters_per_pixel: finite_required(camera.meters_per_pixel, "camera.meters_per_pixel")?,
        is_globe: camera.is_globe,
    })
}

pub(crate) fn run(handle: u64, input: ExpressionInputs) -> Result<String, Error> {
    let expression = EXPRESSIONS.get(handle)?;
    let canonical_tile_id = input
        .canonical_tile_id
        .map(|tile| {
            let z = u8::try_from(tile.z).map_err(|_| Error::invalid_argument("canonical tile zoom exceeds 32"))?;
            CanonicalTileID::try_new(z, tile.x, tile.y).map_err(|err| Error::invalid_argument(err.into_message()))
        })
        .transpose()?;
    if input.available_images.iter().any(|id| id.is_empty() || id.contains('\0')) {
        return Err(Error::invalid_argument("invalid available image ID"));
    }
    let inputs = Inputs {
        zoom: finite(input.zoom, "zoom")?,
        color_ramp_parameter: finite(input.color_ramp_parameter, "color_ramp_parameter")?,
        feature: input.feature.map(to_wire_json),
        feature_state: input.feature_state.map(to_wire_json),
        global_state: input.global_state.map(to_wire_json),
        canonical_tile_id,
        available_images: input.available_images.into_iter().collect(),
        camera: input.camera.map(read_camera).transpose()?,
    };
    parse_thread::run(move || evaluate(&expression, &inputs))?
}

fn parse_feature(input: mln_wire::json::JsonSlice<'_>) -> Result<Feature<f64>, Error> {
    let document = parse_json(input, "feature")?;
    let parsed = mln_style::feature::geojson::from_convertible(&Convertible::from(&document))
        .map_err(|error| Error::invalid_argument(format!("feature is invalid: {error}")))?;
    match parsed {
        mln_style::feature::geojson::GeoJson::Feature { feature, .. } => Ok(feature),
        _ => Err(Error::invalid_argument("feature must contain one GeoJSON Feature")),
    }
}

fn parse_object(input: Option<mln_wire::json::JsonSlice<'_>>, name: &str) -> Result<Option<ValueObject>, Error> {
    let Some(input) = input else { return Ok(None) };
    let document = parse_json(input, name)?;
    match mln_style::conversion::into_feature_value(document) {
        JsonValue::Object(object) => Ok(Some(object)),
        _ => Err(Error::invalid_argument(format!("{name} must contain a JSON object"))),
    }
}

/// Evaluates `expression` and writes its result as JSON.
fn evaluate(expression: &Expr, inputs: &Inputs) -> Result<String, Error> {
    let feature = inputs.feature.as_ref().map(|v| parse_feature(v.as_slice())).transpose()?;
    let feature_state =
        parse_object(inputs.feature_state.as_ref().map(mln_wire::json::JsonInput::as_slice), "feature_state")?;
    let global_state =
        parse_object(inputs.global_state.as_ref().map(mln_wire::json::JsonInput::as_slice), "global_state")?;
    let context = EvaluationContext {
        zoom: inputs.zoom,
        color_ramp_parameter: inputs.color_ramp_parameter,
        feature_state: feature_state.as_ref(),
        global_state: global_state.as_ref(),
        canonical: inputs.canonical_tile_id.as_ref(),
        available_images: Some(&inputs.available_images),
        camera: inputs.camera,
        ..EvaluationContext::default()
    };
    let result = match &feature {
        Some(feature) => mln_style::expression::evaluate_feature_with_context(expression, feature, context),
        None => expression.evaluate(&context),
    };
    let result = result.map_err(|error| Error::invalid_argument(format!("expression: {}", error.message())))?;
    // A NaN or infinite number becomes null, as `JSON.stringify()` writes it.
    Ok(mln_style::conversion::feature_value_to_string(&mln_style::expression::value::to_feature_value(&result)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn without_inputs(json: String) -> String {
        let handle = create(CreateExpression { json: json.into(), ..CreateExpression::default() }).unwrap();
        let result = run(handle, ExpressionInputs::default()).unwrap();
        dispose(handle).unwrap();
        result
    }

    #[test]
    fn the_deepest_expression_parses_and_evaluates_on_a_small_stack() {
        // serde_json's recursion limit, as nested sums, from a thread with
        // musl's default stack.
        let depth = 126;
        let json = format!("{}1{}", r#"["+", 1, "#.repeat(depth), "]".repeat(depth));
        let result = std::thread::Builder::new()
            .stack_size(128 << 10)
            .spawn(move || without_inputs(json))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(result, format!("{}.0", depth + 1));
    }

    #[test]
    fn builtin_pitch_and_bearing_read_camera_inputs() {
        let handle =
            create(CreateExpression { json: r#"["+", ["pitch"], ["bearing"]]"#.into(), ..CreateExpression::default() })
                .unwrap();
        let inputs = ExpressionInputs {
            camera: Some(ExpressionCamera { bearing: -15.0, pitch: 45.0, ..ExpressionCamera::default() }),
            ..ExpressionInputs::default()
        };
        assert_eq!(run(handle, inputs).unwrap(), "30.0");
        assert_eq!(run(handle, ExpressionInputs::default()).unwrap(), "0.0");
        dispose(handle).unwrap();
    }

    #[test]
    fn wire_encoded_json_expressions_and_inputs_evaluate() {
        use mln_wire::Wire as _;
        let to_wire = |s| {
            let mut w = mln_wire::Writer::new();
            mln_wire::json::parse_str(s).unwrap().write(&mut w);
            w.finish().unwrap()
        };
        let expr_wire = to_wire(r#"["+", ["get", "a"], ["feature-state", "b"], ["global-state", "c"]]"#);
        let feature_wire =
            to_wire(r#"{"type":"Feature","geometry":{"type":"Point","coordinates":[0,0]},"properties":{"a":10}}"#);
        let feature_state_wire = to_wire(r#"{"b":20}"#);
        let global_state_wire = to_wire(r#"{"c":12}"#);

        let handle =
            create(CreateExpression { json: mln_rpc::api::JsonInput::Wire(expr_wire), ..CreateExpression::default() })
                .unwrap();
        let inputs = ExpressionInputs {
            feature: Some(mln_rpc::api::JsonInput::Wire(feature_wire)),
            feature_state: Some(mln_rpc::api::JsonInput::Wire(feature_state_wire)),
            global_state: Some(mln_rpc::api::JsonInput::Wire(global_state_wire)),
            ..ExpressionInputs::default()
        };
        assert_eq!(run(handle, inputs).unwrap(), "42.0");
        dispose(handle).unwrap();
    }
}
