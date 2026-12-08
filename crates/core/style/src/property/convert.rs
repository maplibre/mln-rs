use std::sync::Arc;

use crate::conversion::{Converter, Convertible, Error, convert};
use crate::expression::type_::Type;
use crate::expression::{Dependency, Functions, ParsingContext, Value, ValueConverter, is_expression};
use crate::property::expression::{PropertyExpression, PropertyExpressionBase};
use crate::property::function::{has_tokens, parse_converted, parse_function, token_string_expression};
use crate::property::table::PropertyInfo;
use crate::property::value::PropertyValue;
use crate::types::{enum_name_at, parse_enum_u8};

fn from_enum_parsed<T: ValueConverter>(parsed: EnumParsed) -> PropertyValue<T> {
    match parsed {
        EnumParsed::Undefined => PropertyValue::Undefined,
        EnumParsed::Constant(index) => T::from_enum_u8(index).map_or(PropertyValue::Undefined, PropertyValue::Constant),
        EnumParsed::Expression(base) => PropertyValue::Expression(PropertyExpression::from_arc(base)),
    }
}

/// Converts a property's value: a constant, an expression, or a legacy
/// function or (with `convert_tokens`) `{token}` string, which become the
/// expressions they stand for. Expressions parse against `functions`.
pub fn convert_property_value<T>(
    value: &Convertible<'_>,
    error: &mut Error,
    allow_data_expressions: bool,
    convert_tokens: bool,
    interpolated: bool,
    functions: &Arc<Functions>,
) -> Option<PropertyValue<T>>
where
    T: Converter + ValueConverter + Clone,
{
    let options = ParseOptions { allow_data_expressions, convert_tokens, interpolated };
    if let Some(names) = T::ENUM_NAMES {
        return convert_enum_property_value(value, names, options, None, functions, error).map(from_enum_parsed);
    }
    match convert_non_enum_property_value(value, options, None, functions) {
        Ok(v) => Some(v),
        Err(e) => {
            *error = e;
            None
        }
    }
}

/// Converts a property's value for `info` and validates its dependencies.
#[inline]
pub(crate) fn convert_property_value_for_info<T>(
    value: &Convertible<'_>,
    info: &PropertyInfo,
    functions: &Arc<Functions>,
) -> Result<PropertyValue<T>, Error>
where
    T: Converter + ValueConverter + Clone,
{
    if let Some(names) = T::ENUM_NAMES {
        let parsed = convert_enum_property_value_for_info(value, names, info, functions)?;
        return Ok(from_enum_parsed(parsed));
    }
    convert_non_enum_property_value(value, ParseOptions::EMPTY, Some(info), functions)
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn base_literal_value(base: &PropertyExpressionBase) -> Option<&Value> {
    base.expression().literal_value()
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn convert_non_enum_property_value<T>(
    value: &Convertible<'_>,
    options: ParseOptions,
    info: Option<&PropertyInfo>,
    functions: &Arc<Functions>,
) -> Result<PropertyValue<T>, Error>
where
    T: Converter + ValueConverter + Clone,
{
    let convert_default =
        |value: &Convertible<'_>, error: &mut Error| convert::<T>(value, error).map(|d| d.to_expression_value());
    match parse_property_value(value, T::expression_type, convert_default, options, info, functions)? {
        Parsed::Undefined => Ok(PropertyValue::Undefined),
        Parsed::Constant => {
            let mut error = Error::default();
            convert::<T>(value, &mut error).map(PropertyValue::Constant).ok_or(error)
        }
        Parsed::Expression(base) => {
            // A literal with no value as `T`, such as NaN, stays an expression,
            // which evaluates to the property's default.
            let constant = base_literal_value(&base).and_then(T::from_expression_value);
            Ok(constant
                .map_or_else(|| PropertyValue::Expression(PropertyExpression::from_arc(base)), PropertyValue::Constant))
        }
    }
}

#[derive(Clone, Copy)]
struct ParseOptions {
    allow_data_expressions: bool,
    convert_tokens: bool,
    interpolated: bool,
}

impl ParseOptions {
    const EMPTY: Self = Self { allow_data_expressions: false, convert_tokens: false, interpolated: false };

    fn from_info(info: &PropertyInfo) -> Self {
        ParseOptions {
            allow_data_expressions: info.is_data_driven(),
            convert_tokens: info.has_tokens(),
            interpolated: info.is_interpolated(),
        }
    }
}

/// A property's value as [`parse_property_value`] leaves it for
/// [`convert_property_value`] to give its type.
enum Parsed {
    Undefined,
    /// A constant, to convert to the property's type.
    Constant,
    /// A parsed expression (with any legacy function `default` stored inside).
    Expression(Arc<PropertyExpressionBase>),
}

pub(crate) enum EnumParsed {
    Undefined,
    Constant(u8),
    Expression(Arc<PropertyExpressionBase>),
}

/// Converts an enum property value for `info` without monomorphizing per enum.
pub(crate) fn convert_enum_property_value_for_info(
    value: &Convertible<'_>,
    names: &'static str,
    info: &PropertyInfo,
    functions: &Arc<Functions>,
) -> Result<EnumParsed, Error> {
    let mut error = Error::default();
    let options = ParseOptions {
        allow_data_expressions: info.is_data_driven(),
        convert_tokens: info.has_tokens(),
        interpolated: info.is_interpolated(),
    };
    convert_enum_property_value(value, names, options, Some(info), functions, &mut error).ok_or(error)
}

#[inline(never)]
fn convert_enum_property_value(
    value: &Convertible<'_>,
    names: &'static str,
    options: ParseOptions,
    info: Option<&PropertyInfo>,
    functions: &Arc<Functions>,
    error: &mut Error,
) -> Option<EnumParsed> {
    let parse_const = |v: &Convertible<'_>, err: &mut Error| -> Option<u8> {
        let Some(string) = v.to_string() else {
            err.set(crate::error::diag_str!("invalid value", "value must be a string"));
            return None;
        };
        let result = parse_enum_u8(&string, names);
        if result.is_none() {
            err.set(crate::error::diag_str!("invalid value", "value must be a valid enumeration value"));
        }
        result
    };
    let parsed = parse_property_value_with(
        value,
        Type::String,
        &mut |v, err| parse_const(v, err).map(|idx| Value::String(enum_name_at(idx, names).to_owned())),
        options,
        info,
        functions,
        error,
    )?;
    match parsed {
        Parsed::Undefined => Some(EnumParsed::Undefined),
        Parsed::Constant => parse_const(value, error).map(EnumParsed::Constant),
        Parsed::Expression(base) => {
            let constant = base.expression().literal_value().and_then(|v| match v {
                Value::String(s) => parse_enum_u8(s, names),
                _ => None,
            });
            Some(constant.map_or(EnumParsed::Expression(base), EnumParsed::Constant))
        }
    }
}

/// The part of [`convert_property_value`] that doesn't depend on the
/// property's type, compiled once rather than for each type.
#[inline(never)]
fn parse_property_value(
    value: &Convertible<'_>,
    expected: fn() -> Type,
    convert_default: fn(&Convertible<'_>, &mut Error) -> Option<Value>,
    options: ParseOptions,
    info: Option<&PropertyInfo>,
    functions: &Arc<Functions>,
) -> Result<Parsed, Error> {
    if value.is_undefined() {
        return Ok(Parsed::Undefined);
    }
    let options = info.map_or(options, ParseOptions::from_info);
    let mut error = Error::default();
    parse_property_value_with(
        value,
        expected(),
        &mut |v, err| convert_default(v, err),
        options,
        info,
        functions,
        &mut error,
    )
    .ok_or(error)
}

#[inline(never)]
fn parse_property_value_with(
    value: &Convertible<'_>,
    expected: Type,
    convert_default: &mut dyn FnMut(&Convertible<'_>, &mut Error) -> Option<Value>,
    options: ParseOptions,
    info: Option<&PropertyInfo>,
    functions: &Arc<Functions>,
    error: &mut Error,
) -> Option<Parsed> {
    if value.is_undefined() {
        return Some(Parsed::Undefined);
    }
    let mut default_value = None;
    let parsed = if is_expression(value, functions) {
        let mut ctx = ParsingContext::with_expected(functions, expected);
        let parsed = ctx.parse_layer_property_expression(value);
        if parsed.is_none() {
            error.set(ctx.combined_errors());
        }
        parsed?
    } else if value.is_object() {
        if let Some(default) = value.object_member("default") {
            let Some(default) = convert_default(&default, error) else {
                error.set(crate::error::diag!("invalid value", r#"wrong type for "default": {}"#, error.message));
                return None;
            };
            default_value = Some(default);
        }
        parse_function(value, &expected, options.interpolated, options.convert_tokens, functions, error)?
    } else if let Some(string) = value.to_string().filter(|s| options.convert_tokens && has_tokens(s)) {
        parse_converted(&token_string_expression(&string), &expected, functions, error)?
    } else if let Some(nan) = value.to_double().filter(|number| expected == Type::Number && number.is_nan()) {
        // A bare `NaN` cannot occur in JSON and only arises when an expression
        // such as `["sqrt", -1]` serialized its constant-folded literal; keep
        // it an expression so evaluation falls back to the property default.
        // The NaN keeps its bits, so the layer encodes the same once it
        // crosses.
        crate::expression::Expr::literal(Value::Number(nan))
    } else {
        return Some(Parsed::Constant);
    };
    let base = PropertyExpressionBase::new_arc(Arc::new(parsed), default_value);
    if !options.allow_data_expressions && !base.is_feature_constant() {
        error.set(crate::error::diag_str!("invalid value", "data expressions not supported"));
        None
    } else if !base.is_feature_constant()
        || !base.is_zoom_constant()
        || !base.is_runtime_constant()
        || base.dependencies().intersects(Dependency::ELEVATION)
        || base.expression().literal_value().is_some()
    {
        if let Some(info) = info
            && let Err(dep_err) = check_property_deps(base.dependencies(), info)
        {
            *error = dep_err;
            return None;
        }
        Some(Parsed::Expression(base))
    } else {
        debug_assert!(false, "expected a literal expression");
        error.set(crate::error::diag_str!("invalid value", "expected a literal expression"));
        None
    }
}

/// Validates elevation, camera, and tile dependencies against `info` once
/// rather than per property value type.
#[inline(never)]
pub(crate) fn check_property_deps(deps: Dependency, info: &PropertyInfo) -> Result<(), Error> {
    check_elevation(deps, info.allows_elevation())?;
    let defers_to_tile =
        deps.intersects(Dependency::FEATURE | Dependency::IMAGE | Dependency::ELEVATION | Dependency::TILE);
    let allow_camera = info.scope() == crate::layer::PropertyScope::Paint && !info.is_cross_faded() && !defers_to_tile;
    check_camera(deps, allow_camera)?;
    let allow_tile = info.scope() == crate::layer::PropertyScope::Layout || info.is_data_driven();
    check_tile(deps, allow_tile)
}

/// Fails for a value of `dependencies` that reads `["elevation"]` in a
/// property that doesn't `allow` it, which has no elevation to give it.
pub(crate) fn check_elevation(dependencies: Dependency, allow: bool) -> Result<(), Error> {
    if !allow && dependencies.intersects(Dependency::ELEVATION) {
        return Err(Error::new(crate::error::diag_str!("invalid value", r#""elevation" expressions not supported"#)));
    }
    Ok(())
}

/// Fails for a value of `dependencies` that reads camera state in a property
/// that doesn't `allow` it (layout properties, cross-faded properties, or
/// feature-dependent expressions).
pub(crate) fn check_camera(dependencies: Dependency, allow: bool) -> Result<(), Error> {
    if !allow && dependencies.intersects(Dependency::CAMERA) {
        return Err(Error::new(crate::error::diag_str!(
            "invalid value",
            "camera expressions are only supported in non-data-driven paint properties"
        )));
    }
    Ok(())
}

/// Fails for a value of `dependencies` that reads tile state in a property
/// that doesn't evaluate per tile.
pub(crate) fn check_tile(dependencies: Dependency, allow: bool) -> Result<(), Error> {
    if !allow && dependencies.intersects(Dependency::TILE) {
        return Err(Error::new(crate::error::diag_str!("invalid value", "tile expressions not supported")));
    }
    Ok(())
}

#[cfg(test)]
#[path = "convert_test.rs"]
mod tests;
