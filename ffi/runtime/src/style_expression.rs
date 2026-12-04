//! Style expressions parsed and evaluated without a map.
//!
//! Both run on the [`parse_thread`](crate::parse_thread), so a deep expression
//! needs no stack from the caller's thread.

use std::sync::Arc;

use mln_style::collections::VecSet;
use mln_style::conversion::Convertible;
use mln_style::error::Error;
use mln_style::expression::{
    CameraContext, EvaluationContext, Expr, Functions, ParsingContext, Type, TypeAnnotationOption,
};
use mln_style::feature::{Feature, Value as JsonValue, ValueObject};
use mln_style::tile_id::CanonicalTileID;

use crate::parse_thread;

/// The inputs of one evaluation. The JSON ones are still text, which
/// evaluation parses.
#[derive(Clone, Debug, Default)]
pub struct ExpressionInputs {
    /// The zoom level that `["zoom"]` reads.
    pub zoom: Option<f64>,
    /// The value that `["line-progress"]` and `["heatmap-density"]` read.
    pub color_ramp_parameter: Option<f64>,
    /// One GeoJSON Feature, as JSON text.
    pub feature: Option<String>,
    /// The feature's state, as the text of a JSON object.
    pub feature_state: Option<String>,
    /// The style's global state, as the text of a JSON object.
    pub global_state: Option<String>,
    /// The tile that the feature is in, which `["within"]` and `["distance"]`
    /// read.
    pub canonical_tile_id: Option<CanonicalTileID>,
    /// The image IDs that `["image"]` finds.
    pub available_images: VecSet<String>,
    /// The camera that `["pitch"]`, `["bearing"]` and the other camera
    /// expressions read.
    pub camera: Option<CameraContext>,
}

/// Parses `json` as an expression whose result has the `expected` type, if
/// any, with `functions`, on the parse thread.
///
/// # Errors
///
/// An invalid argument when `json` isn't JSON or isn't a valid expression,
/// or when its result is a collator, which has no JSON form. A failure when
/// the parse thread can't run it.
pub fn create(json: String, expected: Option<Type>, functions: Arc<Functions>) -> Result<Expr, Error> {
    parse_thread::run(move || parse(&json, expected, &functions))?
}

/// Evaluates `expression` with `inputs` on the parse thread, and returns its
/// result as JSON. A NaN or infinite number becomes `null`.
///
/// # Errors
///
/// An invalid argument when an input's JSON is invalid, or when the
/// evaluation fails. A failure when the parse thread can't run it.
pub fn evaluate_json(expression: Arc<Expr>, inputs: ExpressionInputs) -> Result<String, Error> {
    parse_thread::run(move || evaluate(&expression, &inputs))?
}

fn parse_json(text: &str, name: &str) -> Result<serde_json::Value, Error> {
    serde_json::from_str(text).map_err(|error| Error::invalid_argument(format!("{name} is not valid JSON: {error}")))
}

fn parse(json: &str, expected: Option<Type>, functions: &Arc<Functions>) -> Result<Expr, Error> {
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

fn parse_feature(text: &str) -> Result<Feature<f64>, Error> {
    let invalid = |error: geojson::Error| Error::invalid_argument(format!("feature is invalid: {error}"));
    match serde_json::from_value(parse_json(text, "feature")?).map_err(geojson::Error::from).map_err(invalid)? {
        geojson::GeoJson::Feature(feature) => Feature::try_from(feature).map_err(invalid),
        _ => Err(Error::invalid_argument("feature must contain one GeoJSON Feature")),
    }
}

fn parse_object(text: Option<&str>, name: &str) -> Result<Option<ValueObject>, Error> {
    let Some(text) = text else { return Ok(None) };
    let document = parse_json(text, name)?;
    if !document.is_object() {
        return Err(Error::invalid_argument(format!("{name} must contain a JSON object")));
    }
    match JsonValue::from(document) {
        JsonValue::Object(object) => Ok(Some(object)),
        _ => Err(Error::invalid_argument(format!("{name} must contain a JSON object"))),
    }
}

/// Evaluates `expression` and writes its result as JSON.
fn evaluate(expression: &Expr, inputs: &ExpressionInputs) -> Result<String, Error> {
    let feature = inputs.feature.as_deref().map(parse_feature).transpose()?;
    let feature_state = parse_object(inputs.feature_state.as_deref(), "feature_state")?;
    let global_state = parse_object(inputs.global_state.as_deref(), "global_state")?;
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
    Ok(mln_style::conversion::value_to_json(&mln_style::expression::value::to_feature_value(&result)).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_deepest_expression_parses_and_evaluates_on_a_small_stack() {
        // serde_json's recursion limit, as nested sums, from a thread with
        // musl's default stack.
        let depth = 126;
        let json = format!("{}1{}", r#"["+", 1, "#.repeat(depth), "]".repeat(depth));
        let result = std::thread::Builder::new()
            .stack_size(128 << 10)
            .spawn(move || {
                let expression = create(json, None, Functions::with_builtins()).unwrap();
                evaluate_json(Arc::new(expression), ExpressionInputs::default()).unwrap()
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(result, format!("{}.0", depth + 1));
    }
}
