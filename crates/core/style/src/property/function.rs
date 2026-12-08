//! Legacy functions and `{token}` strings, rewritten as the expressions the
//! style specification defines them by. The parser then types and checks
//! them as it does any other expression.

use std::sync::Arc;

use crate::conversion::{Convertible, Error};
use crate::expression::{Expr, Functions, ParsingContext, Type};
use crate::feature::{Value, ValueObject};
use crate::sort;

/// The parser's errors for an expression a conversion wrote, without their
/// positions: those are in that expression, not in the style.
pub(crate) fn conversion_errors(ctx: &ParsingContext) -> String {
    #[cfg(target_family = "wasm")]
    {
        ctx.combined_errors()
    }
    #[cfg(not(target_family = "wasm"))]
    {
        ctx.errors().into_iter().map(|e| e.message).collect::<Vec<_>>().join("\n")
    }
}

/// `[name, args...]`.
#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn op_vec(name: &str, mut args: Vec<Value>) -> Value {
    args.insert(0, Value::from(name));
    Value::Array(args)
}

#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn op0(name: &str) -> Value {
    Value::Array(vec![Value::from(name)])
}

#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn op1(name: &str, a: Value) -> Value {
    Value::Array(vec![Value::from(name), a])
}

#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn op2(name: &str, a: Value, b: Value) -> Value {
    Value::Array(vec![Value::from(name), a, b])
}

#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn get(key: &str) -> Value {
    op1("get", key.into())
}

/// A copy of `value`.
pub(crate) fn owned(value: &Convertible<'_>) -> Value {
    if value.is_undefined() {
        Value::Null
    } else if value.is_array() {
        let len = value.array_length();
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            out.push(owned(&value.array_member(i)));
        }
        Value::Array(out)
    } else if value.is_object() {
        let mut object = ValueObject::new();
        value.each_member(|key, member| {
            object.insert(key.to_owned(), owned(member));
            None
        });
        Value::Object(object)
    } else {
        value.to_value().unwrap_or(Value::Null)
    }
}

/// An expression that evaluates to `value`.
pub(crate) fn literal(value: Value) -> Value {
    match value {
        Value::Array(_) | Value::Object(_) => op1("literal", value),
        value => value,
    }
}

pub(crate) fn number(value: &Value) -> Option<f64> {
    match *value {
        Value::Uint(n) => Some(n as f64),
        Value::Int(n) => Some(n as f64),
        Value::Double(n) => Some(n),
        _ => None,
    }
}

/// The largest integer that `match` takes as a label, 2^53 - 1.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

fn is_matchable_int(label: &Value) -> bool {
    number(label).is_some_and(|n| n.fract() == 0.0 && n.abs() <= MAX_SAFE_INTEGER)
}

/// Whether `match` takes `labels` as they are: all strings, or all integers.
pub(crate) fn matchable(labels: &[Value]) -> bool {
    labels.iter().all(|label| matches!(label, Value::String(_))) || labels.iter().all(is_matchable_int)
}

enum Piece<'a> {
    Text(&'a str),
    Token(&'a str),
}

/// `source` split into text and the names of its `{token}`s.
fn pieces(source: &str) -> Vec<Piece<'_>> {
    let bytes = source.as_bytes();
    let end = bytes.len();
    let mut pieces = Vec::new();
    let mut pos = 0;
    while pos != end {
        let open = bytes[pos..].iter().position(|&c| c == b'{').map_or(end, |o| pos + o);
        if pos != open {
            pieces.push(Piece::Text(&source[pos..open]));
        }
        if open == end {
            break;
        }
        let close = bytes[open + 1..].iter().position(|&c| c == b'{' || c == b'}').map_or(end, |o| open + 1 + o);
        if close != end && bytes[close] == b'}' {
            pieces.push(Piece::Token(&source[open + 1..close]));
            pos = close + 1;
        } else {
            pieces.push(Piece::Text(&source[open..close]));
            pos = close;
        }
    }
    pieces
}

/// Whether `source` contains a `{token}`.
#[must_use]
pub(crate) fn has_tokens(source: &str) -> bool {
    pieces(source).iter().any(|piece| matches!(piece, Piece::Token(_)))
}

/// `source` with each `{token}` replaced by the feature's property of that
/// name.
#[must_use]
pub(crate) fn token_string_expression(source: &str) -> Value {
    let ps = pieces(source);
    let mut inputs = Vec::with_capacity(ps.len());
    for piece in ps {
        inputs.push(match piece {
            Piece::Text(text) => text.into(),
            Piece::Token(key) => get(key),
        });
    }
    if inputs.len() == 1 { op_vec("to-string", inputs) } else { op_vec("concat", inputs) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Interval,
    Exponential,
    Categorical,
}

#[cfg(target_family = "wasm")]
#[cold]
#[inline(never)]
fn fail_invalid(error: &mut Error) {
    error.set("invalid function");
}

#[cfg(not(target_family = "wasm"))]
#[cold]
#[inline(never)]
fn fail_msg<T>(error: &mut Error, message: &str) -> Option<T> {
    error.set(message);
    None
}

macro_rules! fail {
    ($error:expr, $message:literal) => {{
        #[cfg(target_family = "wasm")]
        {
            fail_invalid($error);
            None
        }
        #[cfg(not(target_family = "wasm"))]
        {
            fail_msg($error, $message)
        }
    }};
}

/// The function's stops, each its input and the expression of its output.
fn stops(function: &Convertible<'_>, error: &mut Error, convert_tokens: bool) -> Option<Vec<(Value, Value)>> {
    let Some(stops) = function.object_member("stops") else {
        return fail!(error, "function value must specify stops");
    };
    if !stops.is_array() {
        return fail!(error, "function stops must be an array");
    }
    if stops.array_length() == 0 {
        return fail!(error, "function must have at least one stop");
    }
    let mut out = Vec::with_capacity(stops.array_length());
    for i in 0..stops.array_length() {
        let stop = stops.array_member(i);
        if !stop.is_array() {
            return fail!(error, "function stop must be an array");
        }
        if stop.array_length() != 2 {
            return fail!(error, "function stop must have two elements");
        }
        let val = match owned(&stop.array_member(1)) {
            Value::String(s) if convert_tokens && has_tokens(&s) => token_string_expression(&s),
            output => literal(output),
        };
        out.push((owned(&stop.array_member(0)), val));
    }
    Some(out)
}

/// Stops with numeric inputs, in ascending order, keeping the first of
/// equal inputs.
fn numeric(stops: Vec<(Value, Value)>, error: &mut Error) -> Option<Vec<(f64, Value)>> {
    let mut numeric = Vec::with_capacity(stops.len());
    for (input, output) in stops {
        let Some(input) = number(&input) else {
            return fail!(error, "stop domain value must be a number");
        };
        numeric.push((input, output));
    }
    sort::sort_by(&mut numeric, |a, b| a.0.total_cmp(&b.0));
    numeric.dedup_by(|b, a| a.0 == b.0);
    Some(numeric)
}

fn step(input: Value, stops: Vec<(f64, Value)>) -> Value {
    let mut expression = vec!["step".into(), input];
    let base = stops[0].1.clone();
    for (i, (label, output)) in stops.into_iter().enumerate() {
        if i > 0 {
            expression.push(label.into());
        }
        expression.push(output);
    }
    // "step" takes at least one stop besides its base.
    if expression.len() == 3 {
        expression.push(0.0.into());
        expression.push(base);
    }
    Value::Array(expression)
}

struct Curve {
    operator: &'static str,
    base: f64,
}

impl Curve {
    fn new(function: &Convertible<'_>, ty: &Type, error: &mut Error) -> Option<Curve> {
        let base = match function.object_member("base") {
            None => 1.0,
            Some(base) => match base.to_double() {
                Some(base) => base,
                None => return fail!(error, "function base must be a number"),
            },
        };
        let color_space = function.object_member("colorSpace").and_then(|c| c.to_string());
        let is_color = matches!(ty, Type::Color | Type::ColorArray);
        let operator = match color_space.as_deref() {
            Some("lab") if is_color => "interpolate-lab",
            Some("hcl") if is_color => "interpolate-hcl",
            Some("oklch") if is_color => "interpolate-oklch",
            Some("oklab") if is_color => "interpolate-oklab",
            _ => "interpolate",
        };
        Some(Curve { operator, base })
    }

    fn interpolate(&self, input: Value, stops: Vec<(f64, Value)>) -> Value {
        let interpolation = if self.base == 1.0 { op0("linear") } else { op1("exponential", self.base.into()) };
        let mut expression = vec![self.operator.into(), interpolation, input];
        for (label, output) in stops {
            expression.push(label.into());
            expression.push(output);
        }
        Value::Array(expression)
    }
}

/// `expression` where `property` is a number, else `default`.
fn number_or(property: &str, expression: Value, default: Option<&Value>) -> Value {
    match default {
        None => expression,
        Some(default) => {
            op_vec("case", vec![op2("==", op1("typeof", get(property)), "number".into()), expression, default.clone()])
        }
    }
}

/// The output of the stop whose input `property` equals, else `default`.
fn categorical(
    property: &str,
    stops: Vec<(Value, Value)>,
    default: Option<&Value>,
    error: &mut Error,
) -> Option<Value> {
    let mut branches: Vec<(Value, Value)> = Vec::with_capacity(stops.len());
    for (input, output) in stops {
        let input = match input {
            Value::String(_) | Value::Bool(_) => input,
            _ => match number(&input) {
                Some(n) => n.into(),
                None => return fail!(error, "stop domain value must be a number, string, or boolean"),
            },
        };
        if !branches.iter().any(|(label, _)| *label == input) {
            branches.push((input, output));
        }
    }
    // Without a default, the property's default value replaces the error.
    let fallback = default.cloned().unwrap_or_else(|| op1("error", "replaced with default".into()));
    let is_matchable = branches.iter().all(|(l, _)| matches!(l, Value::String(_)))
        || branches.iter().all(|(l, _)| is_matchable_int(l));
    let mut expression = Vec::with_capacity(2 * branches.len() + 2);
    if is_matchable {
        expression.push("match".into());
        expression.push(get(property));
        for (label, output) in branches {
            expression.push(label);
            expression.push(output);
        }
    } else {
        expression.push("case".into());
        for (label, output) in branches {
            expression.push(op2("==", get(property), label));
            expression.push(output);
        }
    }
    expression.push(fallback);
    Some(Value::Array(expression))
}

/// The feature's `property`, as `ty`.
fn identity(ty: &Type, property: &str, default: Option<Value>) -> Value {
    let get = get(property);
    let Some(default) = default else {
        // The parser asserts or coerces a value to the property's type, but
        // it coerces to a string, which a function asserts.
        return if *ty == Type::String { op1("string", get) } else { get };
    };
    if let Type::Array(array) = ty {
        let item = match array.item_type {
            Type::Number => "number",
            Type::String => "string",
            Type::Boolean => "boolean",
            _ => "value",
        };
        let length = array.n.map_or(Value::Null, |n| Value::Uint(n as u64));
        return op_vec("array", vec![item.into(), length, get, default]);
    }
    let op_name = match ty {
        Type::Number => "number",
        Type::String => "string",
        Type::Boolean => "boolean",
        Type::Color => "to-color",
        Type::Padding => "to-padding",
        _ => "coalesce",
    };
    op2(op_name, get, default)
}

/// `function`, a legacy function, as the expression it stands for, whose
/// output is `ty`. `interpolated` is whether the property's stops may
/// interpolate. With `convert_tokens`, the `{token}`s of a zoom function's
/// string outputs read the feature's properties. The expression parses against
/// `functions`.
pub fn parse_function(
    function: &Convertible<'_>,
    ty: &Type,
    interpolated: bool,
    convert_tokens: bool,
    functions: &Arc<Functions>,
    error: &mut Error,
) -> Option<Expr> {
    parse_converted(&function_expression(function, ty, interpolated, convert_tokens, error)?, ty, functions, error)
}

/// Parses `expression`, which a conversion wrote, as a property's
/// expression whose output is `ty`, against `functions`.
pub(crate) fn parse_converted(
    expression: &Value,
    ty: &Type,
    functions: &Arc<Functions>,
    error: &mut Error,
) -> Option<Expr> {
    let mut ctx = ParsingContext::with_expected(functions, ty.clone());
    let parsed = ctx.parse_layer_property_expression(&Convertible::from(expression));
    if parsed.is_none() {
        error.set(conversion_errors(&ctx));
    }
    parsed
}

fn function_expression(
    function: &Convertible<'_>,
    ty: &Type,
    interpolated: bool,
    convert_tokens: bool,
    error: &mut Error,
) -> Option<Value> {
    if !function.is_object() {
        return fail!(error, "function must be an object");
    }

    // None for an identity function.
    let kind = match function.object_member("type").map(|t| t.to_string()) {
        None if interpolated => Some(Kind::Exponential),
        None => Some(Kind::Interval),
        Some(Some(t)) if t == "interval" => Some(Kind::Interval),
        Some(Some(t)) if t == "exponential" && interpolated => Some(Kind::Exponential),
        Some(Some(t)) if t == "categorical" => Some(Kind::Categorical),
        Some(Some(t)) if t == "identity" => None,
        Some(_) => return fail!(error, "unsupported function type"),
    };
    let default = function.object_member("default").map(|d| literal(owned(&d)));

    let Some(property) = function.object_member("property") else {
        let stops = numeric(stops(function, error, convert_tokens)?, error)?;
        let zoom = op0("zoom");
        return match kind {
            Some(Kind::Interval) => Some(step(zoom, stops)),
            Some(Kind::Exponential) => Some(Curve::new(function, ty, error)?.interpolate(zoom, stops)),
            Some(Kind::Categorical) | None => fail!(error, "unsupported function type"),
        };
    };
    let Some(property) = property.to_string() else {
        return fail!(error, "function property must be a string");
    };

    let Some(kind) = kind else {
        return Some(identity(ty, &property, default));
    };

    let stops = stops(function, error, false)?;
    let curve = Curve::new(function, ty, error)?;
    let input = op1("number", get(&property));

    if !matches!(stops[0].0, Value::Object(_)) {
        return by_property_fn(kind, &property, &curve, &input, default.as_ref(), stops, error);
    }

    // A zoom-and-property function: a property function at each zoom.
    let mut zooms: Vec<(f64, Vec<(Value, Value)>)> = Vec::new();
    for (input, output) in stops {
        let Value::Object(input) = input else {
            return fail!(error, "stop input must be an object");
        };
        let Some(zoom) = input.get("zoom") else {
            return fail!(error, "stop input must specify zoom");
        };
        let Some(zoom) = number(zoom) else {
            return fail!(error, "stop domain value must be a number");
        };
        let Some(value) = input.get("value") else {
            return fail!(error, "stop input must specify value");
        };
        let i = zooms.partition_point(|(z, _)| *z < zoom);
        if zooms.get(i).is_none_or(|(z, _)| *z != zoom) {
            zooms.insert(i, (zoom, Vec::new()));
        }
        zooms[i].1.push((value.clone(), output));
    }
    let mut zoom_stops = Vec::with_capacity(zooms.len());
    for (zoom, stops) in zooms {
        zoom_stops.push((zoom, by_property_fn(kind, &property, &curve, &input, default.as_ref(), stops, error)?));
    }
    let zoom = op0("zoom");
    Some(if interpolated {
        Curve { operator: curve.operator, base: 1.0 }.interpolate(zoom, zoom_stops)
    } else {
        step(zoom, zoom_stops)
    })
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn by_property_fn(
    kind: Kind,
    property: &str,
    curve: &Curve,
    input: &Value,
    default: Option<&Value>,
    stops: Vec<(Value, Value)>,
    error: &mut Error,
) -> Option<Value> {
    match kind {
        Kind::Interval => Some(number_or(property, step(input.clone(), numeric(stops, error)?), default)),
        Kind::Exponential => {
            Some(number_or(property, curve.interpolate(input.clone(), numeric(stops, error)?), default))
        }
        Kind::Categorical => categorical(property, stops, default, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(source: &str) -> String {
        crate::conversion::value_to_json(&token_string_expression(source)).to_string()
    }

    /// A `{token}` reads the feature property of that name; unclosed braces
    /// stay text.
    #[test]
    fn token_strings_become_property_lookups() {
        for text in ["", "{", "{token"] {
            assert!(!has_tokens(text), "{text}");
        }
        // (text, expression)
        let cases = [
            ("{token}", r#"["to-string",["get","token"]]"#),
            ("token {token}", r#"["concat","token ",["get","token"]]"#),
            ("{token} token", r#"["concat",["get","token"]," token"]"#),
            ("{token} {token}", r#"["concat",["get","token"]," ",["get","token"]]"#),
            ("{token} {token", r#"["concat",["get","token"]," ","{token"]"#),
            ("{token {token}", r#"["concat","{token ",["get","token"]]"#),
        ];
        for (text, expression) in cases {
            assert!(has_tokens(text), "{text}");
            assert_eq!(tokens(text), expression, "{text}");
        }
    }
}
