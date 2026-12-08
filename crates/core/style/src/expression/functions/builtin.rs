//! The style specification's expression functions.

use std::borrow::Cow;

use super::{Eval, Functions, OverloadSpec, Params, RegisterError, Role};
#[cfg(not(target_arch = "wasm32"))]
use crate::color::Color;
use crate::expression::forms::coercion::rgba;
use crate::expression::type_::{self, Type};
use crate::expression::value::{ObjectType, Value, from_feature_value, from_feature_value_ref, to_string, type_of};
use crate::expression::{Dependency, EvalResult, EvaluationContext, EvaluationError, EvaluationResult, Expr};
#[cfg(not(target_arch = "wasm32"))]
use crate::feature::ValueRef as FeatureValueRef;
use crate::feature::{GeometryTileFeature, Identifier as FeatureIdentifier};
use crate::geometry::FeatureType;
use crate::i18n;
use crate::math::{fmax, fmin};
#[cfg(not(target_arch = "wasm32"))]
use crate::string::to_string_double;

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy, Debug)]
pub enum BuiltinOp {
    E,
    Pi,
    Ln2,
    Typeof,
    ToRgba,
    Rgba,
    Rgb,
    Zoom,
    Pitch,
    Bearing,
    HeatmapDensity,
    Elevation,
    LineProgress,
    Accumulated,
    Properties,
    GeometryType,
    Id,
    Add,
    Mul,
    Div,
    Rem,
    Pow,
    Sqrt,
    Log10,
    Ln,
    Log2,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Min,
    Max,
    Round,
    Floor,
    Ceil,
    Abs,
    Not,
    IsSupportedScript,
    Upcase,
    Downcase,
    Concat,
    Split,
    Join,
    ResolvedLocale,
    Error,
    FeatureState,
    GlobalState,
    Has,
    HasObject,
    Get,
    GetObject,
    Sub,
    Neg,
}

#[cfg(target_arch = "wasm32")]
macro_rules! builtin_eval {
    ($variant:ident, $func:ident, $op:ident) => {
        BuiltinOp::$op
    };
}

#[cfg(not(target_arch = "wasm32"))]
macro_rules! builtin_eval {
    ($variant:ident, $func:ident, $op:ident) => {
        Eval::$variant($func)
    };
}

/// Adds the style specification's functions to `functions`, each name's
/// overloads in the order parsing tries them. Fails if `functions` already
/// has one of their names or roles.
pub fn register_builtin_functions(functions: &mut Functions) -> Result<(), RegisterError> {
    use Dependency as D;
    use Type as T;

    #[derive(Clone, Copy)]
    enum ParamSig {
        None,
        Num1,
        Num2,
        Num3,
        Num4,
        NumVar,
        Str1,
        Str2,
        StrObj,
        Bool1,
        Val1,
        ValVar,
        Color1,
        Collator1,
        StrArrStr,
    }

    #[derive(Clone, Copy)]
    enum RetSig {
        Number,
        Boolean,
        String,
        Color,
        Value,
        Error,
        Object,
        Num4,
        StrArr,
    }

    impl ParamSig {
        fn into_params(self) -> Params {
            let slice: &[Type] = match self {
                Self::None => &[],
                Self::Num1 => &[T::Number],
                Self::Num2 => &[T::Number, T::Number],
                Self::Num3 => &[T::Number, T::Number, T::Number],
                Self::Num4 => &[T::Number, T::Number, T::Number, T::Number],
                Self::NumVar => return Params::Varargs(T::Number),
                Self::Str1 => &[T::String],
                Self::Str2 => &[T::String, T::String],
                Self::StrObj => &[T::String, T::Object],
                Self::Bool1 => &[T::Boolean],
                Self::Val1 => &[T::Value],
                Self::ValVar => return Params::Varargs(T::Value),
                Self::Color1 => &[T::Color],
                Self::Collator1 => &[T::Collator],
                Self::StrArrStr => return Params::Fixed(vec![T::array(T::String), T::String]),
            };
            Params::Fixed(slice.to_vec())
        }
    }

    impl RetSig {
        fn into_type(self) -> Type {
            match self {
                Self::Number => T::Number,
                Self::Boolean => T::Boolean,
                Self::String => T::String,
                Self::Color => T::Color,
                Self::Value => T::Value,
                Self::Error => T::Error,
                Self::Object => T::Object,
                Self::Num4 => T::array_n(T::Number, 4),
                Self::StrArr => T::array(T::String),
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    type EntryEval = BuiltinOp;
    #[cfg(not(target_arch = "wasm32"))]
    type EntryEval = Eval;

    struct Entry {
        result: RetSig,
        params: ParamSig,
        deps: Dependency,
        role: Role,
        eval: EntryEval,
    }

    const fn entry(result: RetSig, params: ParamSig, deps: Dependency, role: Role, eval: EntryEval) -> Entry {
        Entry { result, params, deps, role, eval }
    }

    const fn num(params: ParamSig, eval: EntryEval) -> Entry {
        entry(RetSig::Number, params, D::NONE, Role::Plain, eval)
    }

    macro_rules! singles_table {
        ($(($name:literal, $entry:expr $(,)?)),* $(,)?) => {
            const SINGLE_NAMES: &str = concat!($($name, "\0",)*);
            const SINGLES: &[Entry] = &[$($entry,)*];
        };
    }

    singles_table![
        ("e", num(ParamSig::None, builtin_eval!(Number, e, E))),
        ("pi", num(ParamSig::None, builtin_eval!(Number, pi, Pi))),
        ("ln2", num(ParamSig::None, builtin_eval!(Number, ln2, Ln2))),
        ("typeof", entry(RetSig::String, ParamSig::Val1, D::NONE, Role::Plain, builtin_eval!(String, typeof_, Typeof))),
        (
            "to-rgba",
            entry(RetSig::Num4, ParamSig::Color1, D::NONE, Role::Plain, builtin_eval!(Value, to_rgba_, ToRgba))
        ),
        ("rgba", entry(RetSig::Color, ParamSig::Num4, D::NONE, Role::Plain, builtin_eval!(Color, rgba_, Rgba))),
        ("rgb", entry(RetSig::Color, ParamSig::Num3, D::NONE, Role::Plain, builtin_eval!(Color, rgb, Rgb))),
        ("zoom", entry(RetSig::Number, ParamSig::None, D::ZOOM, Role::Zoom, builtin_eval!(Number, zoom, Zoom))),
        ("pitch", entry(RetSig::Number, ParamSig::None, D::CAMERA, Role::Plain, builtin_eval!(Number, pitch, Pitch))),
        (
            "bearing",
            entry(RetSig::Number, ParamSig::None, D::CAMERA, Role::Plain, builtin_eval!(Number, bearing, Bearing))
        ),
        (
            "heatmap-density",
            entry(
                RetSig::Number,
                ParamSig::None,
                D::PROPERTY_INPUT,
                Role::Plain,
                builtin_eval!(Number, heatmap_density, HeatmapDensity)
            ),
        ),
        (
            "elevation",
            entry(
                RetSig::Number,
                ParamSig::None,
                D::ELEVATION,
                Role::Plain,
                builtin_eval!(Number, elevation, Elevation)
            ),
        ),
        (
            "line-progress",
            entry(
                RetSig::Number,
                ParamSig::None,
                D::PROPERTY_INPUT,
                Role::Plain,
                builtin_eval!(Number, line_progress, LineProgress)
            ),
        ),
        (
            "accumulated",
            entry(
                RetSig::Value,
                ParamSig::None,
                D::PROPERTY_INPUT,
                Role::Plain,
                builtin_eval!(Value, accumulated, Accumulated)
            ),
        ),
        (
            "properties",
            entry(
                RetSig::Object,
                ParamSig::None,
                D::FEATURE,
                Role::Plain,
                builtin_eval!(Value, properties, Properties)
            ),
        ),
        (
            "geometry-type",
            entry(
                RetSig::String,
                ParamSig::None,
                D::FEATURE,
                Role::GeometryType,
                builtin_eval!(String, geometry_type, GeometryType)
            ),
        ),
        ("id", entry(RetSig::Value, ParamSig::None, D::FEATURE, Role::FeatureId, builtin_eval!(Value, id, Id))),
        ("+", num(ParamSig::NumVar, builtin_eval!(Number, add_, Add))),
        ("*", num(ParamSig::NumVar, builtin_eval!(Number, mul, Mul))),
        ("/", num(ParamSig::Num2, builtin_eval!(Number, div, Div))),
        ("%", num(ParamSig::Num2, builtin_eval!(Number, rem, Rem))),
        ("^", num(ParamSig::Num2, builtin_eval!(Number, pow, Pow))),
        ("sqrt", num(ParamSig::Num1, builtin_eval!(Number, sqrt, Sqrt))),
        ("log10", num(ParamSig::Num1, builtin_eval!(Number, log10, Log10))),
        ("ln", num(ParamSig::Num1, builtin_eval!(Number, ln, Ln))),
        ("log2", num(ParamSig::Num1, builtin_eval!(Number, log2, Log2))),
        ("sin", num(ParamSig::Num1, builtin_eval!(Number, sin, Sin))),
        ("cos", num(ParamSig::Num1, builtin_eval!(Number, cos, Cos))),
        ("tan", num(ParamSig::Num1, builtin_eval!(Number, tan, Tan))),
        ("asin", num(ParamSig::Num1, builtin_eval!(Number, asin, Asin))),
        ("acos", num(ParamSig::Num1, builtin_eval!(Number, acos, Acos))),
        ("atan", num(ParamSig::Num1, builtin_eval!(Number, atan, Atan))),
        ("min", num(ParamSig::NumVar, builtin_eval!(Number, min, Min))),
        ("max", num(ParamSig::NumVar, builtin_eval!(Number, max, Max))),
        ("round", num(ParamSig::Num1, builtin_eval!(Number, round, Round))),
        ("floor", num(ParamSig::Num1, builtin_eval!(Number, floor, Floor))),
        ("ceil", num(ParamSig::Num1, builtin_eval!(Number, ceil, Ceil))),
        ("abs", num(ParamSig::Num1, builtin_eval!(Number, abs, Abs))),
        ("!", entry(RetSig::Boolean, ParamSig::Bool1, D::NONE, Role::Plain, builtin_eval!(Boolean, not, Not))),
        (
            "is-supported-script",
            entry(
                RetSig::Boolean,
                ParamSig::Str1,
                D::NONE,
                Role::Plain,
                builtin_eval!(Boolean, is_supported_script, IsSupportedScript)
            ),
        ),
        ("upcase", entry(RetSig::String, ParamSig::Str1, D::NONE, Role::Plain, builtin_eval!(String, upcase, Upcase))),
        (
            "downcase",
            entry(RetSig::String, ParamSig::Str1, D::NONE, Role::Plain, builtin_eval!(String, downcase, Downcase))
        ),
        (
            "concat",
            entry(RetSig::String, ParamSig::ValVar, D::NONE, Role::Plain, builtin_eval!(String, concat, Concat))
        ),
        ("split", entry(RetSig::StrArr, ParamSig::Str2, D::NONE, Role::Plain, builtin_eval!(Value, split, Split))),
        ("join", entry(RetSig::String, ParamSig::StrArrStr, D::NONE, Role::Plain, builtin_eval!(String, join, Join))),
        (
            "resolved-locale",
            entry(
                RetSig::String,
                ParamSig::Collator1,
                D::NONE,
                Role::Plain,
                builtin_eval!(String, resolved_locale, ResolvedLocale)
            ),
        ),
        ("error", entry(RetSig::Error, ParamSig::Str1, D::NONE, Role::Plain, builtin_eval!(Value, error, Error))),
        (
            "feature-state",
            entry(
                RetSig::Value,
                ParamSig::Str1,
                D(D::FEATURE.0 | D::FEATURE_STATE.0),
                Role::FeatureState,
                builtin_eval!(Value, feature_state, FeatureState)
            ),
        ),
        (
            "global-state",
            entry(
                RetSig::Value,
                ParamSig::Str1,
                D::GLOBAL_STATE,
                Role::GlobalState,
                builtin_eval!(Value, global_state, GlobalState)
            ),
        ),
    ];

    const PAIRS: &[(&str, [Entry; 2])] = &[
        (
            "has",
            [
                entry(
                    RetSig::Boolean,
                    ParamSig::Str1,
                    D::FEATURE,
                    Role::FeatureProperty,
                    builtin_eval!(Boolean, has, Has),
                ),
                entry(
                    RetSig::Boolean,
                    ParamSig::StrObj,
                    D::NONE,
                    Role::Plain,
                    builtin_eval!(Boolean, has_object, HasObject),
                ),
            ],
        ),
        (
            "get",
            [
                entry(RetSig::Value, ParamSig::Str1, D::FEATURE, Role::FeatureProperty, builtin_eval!(Value, get, Get)),
                entry(
                    RetSig::Value,
                    ParamSig::StrObj,
                    D::NONE,
                    Role::Plain,
                    builtin_eval!(Value, get_object, GetObject),
                ),
            ],
        ),
        (
            "-",
            [
                num(ParamSig::Num2, builtin_eval!(Number, sub, Sub)),
                num(ParamSig::Num1, builtin_eval!(Number, neg, Neg)),
            ],
        ),
    ];

    let to_spec = |e: &Entry| OverloadSpec {
        result: e.result.into_type(),
        params: e.params.into_params(),
        dependencies: e.deps,
        role: e.role,
        #[cfg(target_arch = "wasm32")]
        eval: Eval::Builtin(e.eval),
        #[cfg(not(target_arch = "wasm32"))]
        eval: e.eval.clone(),
    };

    for (i, name) in SINGLE_NAMES.split_terminator('\0').enumerate() {
        functions.add(name, vec![to_spec(&SINGLES[i])])?;
    }
    for (name, pair) in PAIRS {
        functions.add(name, vec![to_spec(&pair[0]), to_spec(&pair[1])])?;
    }
    Ok(())
}

fn feature_unavailable() -> EvaluationError {
    EvaluationError::new(crate::error::diag_str!(
        "unavailable",
        "Feature data is unavailable in the current evaluation context."
    ))
}

fn feature<'p>(cx: &EvaluationContext<'p>) -> EvalResult<&'p dyn GeometryTileFeature> {
    cx.feature.ok_or_else(feature_unavailable)
}

/// Calls `read` with what `input` reads from the feature or state, when
/// `input` is `["get", key]`, `["feature-state", key]`, `["global-state", key]`
/// with a literal key, or `["id"]`: the value, borrowed, or `None` when absent
/// or `Null`. `None` when `input` is another expression.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn read_feature<R>(
    input: &Expr,
    cx: &EvaluationContext<'_>,
    read: impl FnOnce(Option<FeatureValueRef<'_>>) -> R,
) -> Option<EvalResult<R>> {
    let compound = input.as_compound()?;
    let overload = compound.overload();
    match overload.role {
        Role::FeatureProperty if overload.result == Type::Value => {
            let key = compound.args()[0].literal_value()?.as_str()?;
            Some(
                feature(cx).map(|feature| {
                    read(feature.value_ref(key).filter(|value| !matches!(value, FeatureValueRef::Null)))
                }),
            )
        }
        Role::FeatureId => Some(feature(cx).map(|feature| {
            read(match &feature.id() {
                FeatureIdentifier::Null => None,
                FeatureIdentifier::Uint(v) => Some(FeatureValueRef::Uint(*v)),
                FeatureIdentifier::Int(v) => Some(FeatureValueRef::Int(*v)),
                FeatureIdentifier::Double(v) => Some(FeatureValueRef::Double(*v)),
                FeatureIdentifier::String(v) => Some(FeatureValueRef::String(v)),
            })
        })),
        Role::FeatureState => {
            let key = compound.args()[0].literal_value()?.as_str()?;
            let value = cx
                .feature_state
                .and_then(|state| state.get(key))
                .map(FeatureValueRef::from)
                .filter(|value| !matches!(value, FeatureValueRef::Null));
            Some(Ok(read(value)))
        }
        Role::GlobalState => {
            let key = compound.args()[0].literal_value()?.as_str()?;
            let value = cx
                .global_state
                .and_then(|state| state.get(key))
                .map(FeatureValueRef::from)
                .filter(|value| !matches!(value, FeatureValueRef::Null));
            Some(Ok(read(value)))
        }
        _ => None,
    }
}

/// Zero-allocation equality check between a borrowed feature value (from
/// [`read_feature`]) and an expression [`Value`].
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn feature_value_eq(value: Option<FeatureValueRef<'_>>, other: &Value) -> bool {
    match (value, other) {
        (None | Some(FeatureValueRef::Null), Value::Null) => true,
        (Some(FeatureValueRef::Bool(a)), Value::Bool(b)) => a == *b,
        (Some(FeatureValueRef::Double(a)), Value::Number(b)) => a == *b,
        (Some(FeatureValueRef::Int(a)), Value::Number(b)) => (a as f64) == *b,
        (Some(FeatureValueRef::Uint(a)), Value::Number(b)) => (a as f64) == *b,
        (Some(FeatureValueRef::String(a)), Value::String(b)) => a == b.as_str(),
        (Some(v @ FeatureValueRef::Array(_)), Value::Array(_))
        | (Some(v @ FeatureValueRef::Object(_)), Value::Object(_)) => from_feature_value_ref(v) == *other,
        _ => false,
    }
}

/// The style spec's `typeof` name for a borrowed feature value without
/// allocating for scalars.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn feature_value_type_name(value: Option<FeatureValueRef<'_>>) -> Cow<'static, str> {
    match value {
        None | Some(FeatureValueRef::Null) => Cow::Borrowed("null"),
        Some(FeatureValueRef::Bool(_)) => Cow::Borrowed("boolean"),
        Some(FeatureValueRef::Uint(_) | FeatureValueRef::Int(_) | FeatureValueRef::Double(_)) => {
            Cow::Borrowed("number")
        }
        Some(FeatureValueRef::String(_)) => Cow::Borrowed("string"),
        Some(FeatureValueRef::Object(_)) => Cow::Borrowed("object"),
        Some(v @ FeatureValueRef::Array(_)) => Cow::Owned(type_::to_string(&type_of(&from_feature_value_ref(v)))),
    }
}

/// The style spec's `typeof` name for a [`Value`], borrowed for every
/// non-array value.
pub(crate) fn value_type_name(value: &Value) -> Cow<'static, str> {
    match value {
        Value::Null => Cow::Borrowed("null"),
        Value::Number(_) => Cow::Borrowed("number"),
        Value::Bool(_) => Cow::Borrowed("boolean"),
        Value::String(_) => Cow::Borrowed("string"),
        Value::Color(_) => Cow::Borrowed("color"),
        Value::NumberArray(_) => Cow::Borrowed("numberArray"),
        Value::ColorArray(_) => Cow::Borrowed("colorArray"),
        Value::Padding(_) => Cow::Borrowed("padding"),
        Value::ProjectionDefinition(_) => Cow::Borrowed("projectionDefinition"),
        Value::VariableAnchorOffsetCollection(_) => Cow::Borrowed("variableAnchorOffsetCollection"),
        Value::Object(_) => Cow::Borrowed("object"),
        Value::Collator(_) => Cow::Borrowed("collator"),
        Value::Formatted(_) => Cow::Borrowed("formatted"),
        Value::Image(_) => Cow::Borrowed("resolvedImage"),
        Value::Array(_) => Cow::Owned(type_::to_string(&type_of(value))),
    }
}

fn identifier_to_expression_value(id: FeatureIdentifier) -> Value {
    match id {
        FeatureIdentifier::Null => Value::Null,
        FeatureIdentifier::Uint(v) => Value::Number(v as f64),
        FeatureIdentifier::Int(v) => Value::Number(v as f64),
        FeatureIdentifier::Double(v) => Value::Number(v),
        FeatureIdentifier::String(v) => Value::String(v),
    }
}

fn feature_type_as_string(t: FeatureType) -> &'static str {
    match t {
        FeatureType::Point => "Point",
        FeatureType::LineString => "LineString",
        FeatureType::Polygon => "Polygon",
        FeatureType::Unknown => "Unknown",
    }
}

#[cfg(target_arch = "wasm32")]
#[cold]
#[inline(never)]
fn unavailable() -> EvaluationError {
    EvaluationError::new("unavailable")
}

#[cfg(target_arch = "wasm32")]
fn arg_at(args: &[Expr], i: usize) -> EvalResult<&Expr> {
    args.get(i).ok_or_else(unavailable)
}

#[cfg(target_arch = "wasm32")]
fn eval_num_at(args: &[Expr], i: usize, cx: &EvaluationContext<'_>) -> EvalResult<f64> {
    arg_at(args, i)?.eval_num(cx)
}

#[cfg(target_arch = "wasm32")]
#[inline(never)]
pub(crate) fn eval_builtin(op: BuiltinOp, args: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult {
    use BuiltinOp as O;
    match op {
        O::E => Ok(Value::Number(std::f64::consts::E)),
        O::Pi => Ok(Value::Number(std::f64::consts::PI)),
        O::Ln2 => Ok(Value::Number(std::f64::consts::LN_2)),
        O::Zoom | O::HeatmapDensity | O::LineProgress => {
            let v = if matches!(op, O::Zoom) { cx.zoom } else { cx.color_ramp_parameter };
            v.map(Value::Number).ok_or_else(unavailable)
        }
        O::Pitch => Ok(Value::Number(cx.camera.map_or(0.0, |c| c.pitch))),
        O::Bearing => Ok(Value::Number(cx.camera.map_or(0.0, |c| c.bearing))),
        O::Elevation => Ok(Value::Number(cx.color_ramp_parameter.or(cx.elevation.map(f64::from)).unwrap_or(0.0))),
        O::Add | O::Mul | O::Min | O::Max => {
            let mut acc = match op {
                O::Add => 0.0,
                O::Mul => 1.0,
                O::Min => f64::INFINITY,
                _ => f64::NEG_INFINITY,
            };
            for arg in args {
                let x = arg.eval_num(cx)?;
                acc = match op {
                    O::Add => acc + x,
                    O::Mul => acc * x,
                    O::Min => fmin(x, acc),
                    _ => fmax(x, acc),
                };
            }
            Ok(Value::Number(acc))
        }
        O::Sub | O::Div | O::Rem | O::Pow => {
            let a = eval_num_at(args, 0, cx)?;
            let b = eval_num_at(args, 1, cx)?;
            Ok(Value::Number(match op {
                O::Sub => a - b,
                O::Div => a / b,
                O::Rem => a % b,
                _ => a.powf(b),
            }))
        }
        O::Neg
        | O::Sqrt
        | O::Log10
        | O::Ln
        | O::Log2
        | O::Sin
        | O::Cos
        | O::Tan
        | O::Asin
        | O::Acos
        | O::Atan
        | O::Round
        | O::Floor
        | O::Ceil
        | O::Abs => {
            let x = eval_num_at(args, 0, cx)?;
            Ok(Value::Number(match op {
                O::Neg => -x,
                O::Sqrt => x.sqrt(),
                O::Log10 => crate::math::log10(x),
                O::Ln => x.ln(),
                O::Log2 => x.log2(),
                O::Sin => x.sin(),
                O::Cos => x.cos(),
                O::Tan => x.tan(),
                O::Asin => x.asin(),
                O::Acos => x.acos(),
                O::Atan => x.atan(),
                O::Round => x.round(),
                O::Floor => x.floor(),
                O::Ceil => x.ceil(),
                _ => x.abs(),
            }))
        }
        O::Not => Ok(Value::Bool(!arg_at(args, 0)?.eval_bool(cx)?)),
        O::Has
        | O::HasObject
        | O::GetObject
        | O::IsSupportedScript
        | O::Upcase
        | O::Downcase
        | O::Get
        | O::Split
        | O::FeatureState
        | O::GlobalState
        | O::Error => {
            let s = arg_at(args, 0)?.eval_str(cx)?;
            match op {
                O::Has => Ok(Value::Bool(feature(cx)?.value_ref(&s).is_some())),
                O::HasObject | O::GetObject => {
                    let object = arg_at(args, 1)?.evaluate_ref(cx)?;
                    let Value::Object(object) = &*object else {
                        return Err(EvaluationError::type_mismatch(&Type::Object, &object));
                    };
                    if matches!(op, O::HasObject) {
                        Ok(Value::Bool(object.contains_key(&*s)))
                    } else {
                        Ok(object.get(&*s).cloned().unwrap_or(Value::Null))
                    }
                }
                O::IsSupportedScript => {
                    Ok(Value::Bool(s.chars().all(|chr| {
                        i18n::char_in_supported_script(chr) || cx.font_faces.is_some_and(|ff| ff.covers(chr))
                    })))
                }
                O::Upcase => Ok(Value::String(crate::string::to_uppercase(&s))),
                O::Downcase => Ok(Value::String(crate::string::to_lowercase(&s))),
                O::Get => Ok(feature(cx)?.value_ref(&s).map_or(Value::Null, from_feature_value_ref)),
                O::Split => Ok(Value::Array(split_str(&s, &arg_at(args, 1)?.eval_str(cx)?))),
                O::FeatureState | O::GlobalState => {
                    let map = if matches!(op, O::FeatureState) { cx.feature_state } else { cx.global_state };
                    Ok(map.and_then(|st| st.get(&*s)).map_or(Value::Null, from_feature_value))
                }
                _ => Err(EvaluationError::new("")),
            }
        }
        O::Typeof => {
            let value = arg_at(args, 0)?.evaluate_ref(cx)?;
            Ok(Value::String(value_type_name(&value).into_owned()))
        }
        O::GeometryType => Ok(Value::String(feature_type_as_string(feature(cx)?.feature_type()).to_owned())),
        O::Concat => concat(args, cx).map(|s| Value::String(s.into_owned())),
        O::Join => join(args, cx).map(|s| Value::String(s.into_owned())),
        O::ResolvedLocale => {
            let collator = arg_at(args, 0)?.evaluate_ref(cx)?;
            let Value::Collator(c) = &*collator else {
                return Err(EvaluationError::type_mismatch(&Type::Collator, &collator));
            };
            Ok(Value::String(c.resolved_locale().to_owned()))
        }
        O::Rgb | O::Rgba => {
            let mut c = [1.0; 4];
            for i in 0..args.len().min(4) {
                c[i] = args[i].eval_num(cx)?;
            }
            rgba(c[0], c[1], c[2], c[3]).map(Value::Color)
        }
        O::ToRgba => Ok(Value::Array(arg_at(args, 0)?.eval_color(cx)?.to_array().map(Value::Number).into())),
        O::Accumulated => cx.accumulated.map(from_feature_value).ok_or_else(unavailable),
        O::Properties => {
            let mut result = ObjectType::new();
            for (k, v) in feature(cx)?.properties().iter() {
                result.insert(k.clone(), from_feature_value(v));
            }
            Ok(Value::Object(result))
        }
        O::Id => Ok(identifier_to_expression_value(feature(cx)?.id())),
    }
}

#[cfg(not(target_arch = "wasm32"))]
use native_ops::{
    abs, accumulated, acos, add_, asin, atan, bearing, ceil, cos, div, downcase, e, elevation, error, feature_state,
    floor, geometry_type, get, get_object, global_state, has, has_object, heatmap_density, id, is_supported_script,
    line_progress, ln, ln2, log2, log10, max, min, mul, neg, not, pi, pitch, pow, properties, rem, resolved_locale,
    rgb, rgba_, round, sin, split, sqrt, sub, tan, to_rgba_, typeof_, upcase, zoom,
};

#[cfg(not(target_arch = "wasm32"))]
mod native_ops {
    use super::{
        Color, Cow, EvalResult, EvaluationContext, EvaluationError, EvaluationResult, Expr, ObjectType, Type, Value,
        feature, feature_type_as_string, feature_value_type_name, fmax, fmin, from_feature_value,
        from_feature_value_ref, i18n, identifier_to_expression_value, read_feature, rgba, split_str, value_type_name,
    };

    // Numbers.

    #[expect(clippy::unnecessary_wraps, reason = "every number evaluator has this signature")]
    pub(super) fn e(_: &[Expr], _: &EvaluationContext<'_>) -> EvalResult<f64> {
        Ok(std::f64::consts::E)
    }

    #[expect(clippy::unnecessary_wraps, reason = "every number evaluator has this signature")]
    pub(super) fn pi(_: &[Expr], _: &EvaluationContext<'_>) -> EvalResult<f64> {
        Ok(std::f64::consts::PI)
    }

    #[expect(clippy::unnecessary_wraps, reason = "every number evaluator has this signature")]
    pub(super) fn ln2(_: &[Expr], _: &EvaluationContext<'_>) -> EvalResult<f64> {
        Ok(std::f64::consts::LN_2)
    }

    pub(super) fn zoom(_: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        match cx.zoom {
            Some(zoom) => Ok(zoom),
            None => Err(EvaluationError::new(crate::error::diag_str!(
                "unavailable",
                "The 'zoom' expression is unavailable in the current evaluation context."
            ))),
        }
    }

    #[expect(clippy::unnecessary_wraps, reason = "every number evaluator has this signature")]
    pub(super) fn pitch(_: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        Ok(cx.camera.map_or(0.0, |camera| camera.pitch))
    }

    #[expect(clippy::unnecessary_wraps, reason = "every number evaluator has this signature")]
    pub(super) fn bearing(_: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        Ok(cx.camera.map_or(0.0, |camera| camera.bearing))
    }

    pub(super) fn heatmap_density(_: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        cx.color_ramp_parameter.ok_or_else(|| {
            EvaluationError::new(crate::error::diag_str!(
                "unavailable",
                "The 'heatmap-density' expression is unavailable in the current evaluation context."
            ))
        })
    }

    #[expect(clippy::unnecessary_wraps, reason = "every number evaluator has this signature")]
    pub(super) fn elevation(_: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        Ok(cx.color_ramp_parameter.or(cx.elevation.map(f64::from)).unwrap_or(0.0))
    }

    pub(super) fn line_progress(_: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        cx.color_ramp_parameter.ok_or_else(|| {
            EvaluationError::new(crate::error::diag_str!(
                "unavailable",
                "The 'line-progress' expression is unavailable in the current evaluation context."
            ))
        })
    }

    pub(super) fn add_(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        let mut sum = 0.0;
        for arg in args {
            sum += arg.eval_num(cx)?;
        }
        Ok(sum)
    }

    pub(super) fn mul(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        let mut product = 1.0;
        for arg in args {
            product *= arg.eval_num(cx)?;
        }
        Ok(product)
    }

    pub(super) fn min(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        let mut result = f64::INFINITY;
        for arg in args {
            result = fmin(arg.eval_num(cx)?, result);
        }
        Ok(result)
    }

    pub(super) fn max(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        let mut result = f64::NEG_INFINITY;
        for arg in args {
            result = fmax(arg.eval_num(cx)?, result);
        }
        Ok(result)
    }

    pub(super) fn sub(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        Ok(args[0].eval_num(cx)? - args[1].eval_num(cx)?)
    }

    pub(super) fn neg(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        Ok(-args[0].eval_num(cx)?)
    }

    pub(super) fn div(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        Ok(args[0].eval_num(cx)? / args[1].eval_num(cx)?)
    }

    pub(super) fn rem(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        Ok(args[0].eval_num(cx)? % args[1].eval_num(cx)?)
    }

    pub(super) fn pow(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        Ok(args[0].eval_num(cx)?.powf(args[1].eval_num(cx)?))
    }

    macro_rules! unary {
        ($($(#[$meta:meta])* $name:ident => $method:ident;)*) => {
            $(
                $(#[$meta])*
                pub(super) fn $name(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
                    Ok(args[0].eval_num(cx)?.$method())
                }
            )*
        };
    }

    pub(super) fn log10(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        Ok(crate::math::log10(args[0].eval_num(cx)?))
    }

    unary! {
        sqrt => sqrt;
        ln => ln;
        log2 => log2;
        sin => sin;
        cos => cos;
        tan => tan;
        asin => asin;
        acos => acos;
        atan => atan;
        round => round;
        floor => floor;
        ceil => ceil;
        abs => abs;
    }

    // Booleans.

    pub(super) fn not(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<bool> {
        Ok(!args[0].eval_bool(cx)?)
    }

    pub(super) fn has(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<bool> {
        let key = args[0].eval_str(cx)?;
        Ok(feature(cx)?.value_ref(&key).is_some())
    }

    pub(super) fn has_object(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<bool> {
        let key = args[0].eval_str(cx)?;
        let object = args[1].evaluate_ref(cx)?;
        let Value::Object(object) = &*object else {
            return Err(EvaluationError::type_mismatch(&Type::Object, &object));
        };
        Ok(object.contains_key(&*key))
    }

    pub(super) fn is_supported_script(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<bool> {
        let x = args[0].eval_str(cx)?;
        let Some(font_faces) = cx.font_faces else {
            return Ok(i18n::is_string_in_supported_script(&x));
        };
        Ok(x.chars().all(|chr| i18n::char_in_supported_script(chr) || font_faces.covers(chr)))
    }

    // Strings.

    pub(super) fn typeof_<'e>(args: &'e [Expr], cx: &EvaluationContext<'_>) -> EvalResult<Cow<'e, str>> {
        if let Some(read) = read_feature(&args[0], cx, feature_value_type_name) {
            return read;
        }
        let value = args[0].evaluate_ref(cx)?;
        Ok(value_type_name(&value))
    }

    pub(super) fn geometry_type<'e>(_: &'e [Expr], cx: &EvaluationContext<'_>) -> EvalResult<Cow<'e, str>> {
        Ok(Cow::Borrowed(feature_type_as_string(feature(cx)?.feature_type())))
    }

    pub(super) fn upcase<'e>(args: &'e [Expr], cx: &EvaluationContext<'_>) -> EvalResult<Cow<'e, str>> {
        Ok(Cow::Owned(crate::string::to_uppercase(&args[0].eval_str(cx)?)))
    }

    pub(super) fn downcase<'e>(args: &'e [Expr], cx: &EvaluationContext<'_>) -> EvalResult<Cow<'e, str>> {
        Ok(Cow::Owned(crate::string::to_lowercase(&args[0].eval_str(cx)?)))
    }

    pub(super) fn resolved_locale<'e>(args: &'e [Expr], cx: &EvaluationContext<'_>) -> EvalResult<Cow<'e, str>> {
        let collator = args[0].evaluate_ref(cx)?;
        let Value::Collator(collator_value) = &*collator else {
            return Err(EvaluationError::type_mismatch(&Type::Collator, &collator));
        };
        Ok(Cow::Owned(collator_value.resolved_locale().to_owned()))
    }

    // Colors.

    pub(super) fn rgba_(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<Color> {
        rgba(args[0].eval_num(cx)?, args[1].eval_num(cx)?, args[2].eval_num(cx)?, args[3].eval_num(cx)?)
    }

    pub(super) fn rgb(args: &[Expr], cx: &EvaluationContext<'_>) -> EvalResult<Color> {
        rgba(args[0].eval_num(cx)?, args[1].eval_num(cx)?, args[2].eval_num(cx)?, 1.0)
    }

    // Other values.

    pub(super) fn to_rgba_(args: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult {
        let [r, g, b, a] = args[0].eval_color(cx)?.to_array();
        Ok(Value::Array(vec![Value::Number(r), Value::Number(g), Value::Number(b), Value::Number(a)]))
    }

    pub(super) fn accumulated(_: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult {
        match cx.accumulated {
            None => Err(EvaluationError::new(crate::error::diag_str!(
                "unavailable",
                "The 'accumulated' expression is unavailable in the current evaluation context."
            ))),
            Some(v) => Ok(from_feature_value(v)),
        }
    }

    pub(super) fn get(args: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult {
        let key = args[0].eval_str(cx)?;
        Ok(feature(cx)?.value_ref(&key).map_or(Value::Null, from_feature_value_ref))
    }

    pub(super) fn get_object(args: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult {
        let key = args[0].eval_str(cx)?;
        let object = args[1].evaluate_ref(cx)?;
        let Value::Object(object) = &*object else {
            return Err(EvaluationError::type_mismatch(&Type::Object, &object));
        };
        Ok(object.get(&*key).cloned().unwrap_or(Value::Null))
    }

    pub(super) fn properties(_: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult {
        let mut result = ObjectType::new();
        for (k, v) in feature(cx)?.properties().iter() {
            result.insert(k.clone(), from_feature_value(v));
        }
        Ok(Value::Object(result))
    }

    pub(super) fn id(_: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult {
        Ok(identifier_to_expression_value(feature(cx)?.id()))
    }

    pub(super) fn split(args: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult {
        let input = args[0].eval_str(cx)?;
        let delimiter = args[1].eval_str(cx)?;
        Ok(Value::Array(split_str(&input, &delimiter)))
    }

    pub(super) fn feature_state(args: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult {
        let key = args[0].eval_str(cx)?;
        let state = cx.feature_state.and_then(|state| state.get(&*key));
        Ok(state.map_or(Value::Null, from_feature_value))
    }

    pub(super) fn global_state(args: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult {
        let key = args[0].eval_str(cx)?;
        let state = cx.global_state.and_then(|state| state.get(&*key));
        Ok(state.map_or(Value::Null, from_feature_value))
    }

    /// `["error", message]` fails with its message.
    pub(super) fn error(args: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult {
        Err(match args[0].eval_str(cx) {
            Ok(message) => EvaluationError::new(message.into_owned()),
            Err(e) => e,
        })
    }
}

fn concat<'e>(args: &'e [Expr], cx: &EvaluationContext<'_>) -> EvalResult<Cow<'e, str>> {
    let mut s = String::new();
    for arg in args {
        #[cfg(not(target_arch = "wasm32"))]
        if arg.has_type(&Type::String) {
            s.push_str(&arg.eval_str(cx)?);
            continue;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(read) = read_feature(arg, cx, |value| match value {
            None | Some(FeatureValueRef::Null) => {}
            Some(FeatureValueRef::String(part)) => s.push_str(part),
            Some(FeatureValueRef::Bool(b)) => s.push_str(if b { "true" } else { "false" }),
            Some(FeatureValueRef::Double(n)) => s.push_str(&to_string_double(n)),
            Some(FeatureValueRef::Int(n)) => s.push_str(&to_string_double(n as f64)),
            Some(FeatureValueRef::Uint(n)) => s.push_str(&to_string_double(n as f64)),
            Some(other) => s.push_str(&to_string(&from_feature_value_ref(other))),
        }) {
            read?;
            continue;
        }
        #[cfg(not(target_arch = "wasm32"))]
        match &*arg.evaluate_ref(cx)? {
            Value::Null => {}
            Value::String(part) => s.push_str(part),
            Value::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => s.push_str(&to_string_double(*n)),
            other => s.push_str(&to_string(other)),
        }
        #[cfg(target_arch = "wasm32")]
        match &*arg.evaluate_ref(cx)? {
            Value::String(part) => s.push_str(part),
            other => s.push_str(&to_string(other)),
        }
    }
    Ok(Cow::Owned(s))
}

fn join<'e>(args: &'e [Expr], cx: &EvaluationContext<'_>) -> EvalResult<Cow<'e, str>> {
    let input = args[0].evaluate_ref(cx)?;
    let Value::Array(items) = &*input else {
        return Err(EvaluationError::type_mismatch(&Type::array(Type::String), &input));
    };
    if !items.iter().all(|item| item.as_str().is_some()) {
        return Err(EvaluationError::type_mismatch(&Type::array(Type::String), &input));
    }
    let sep = args[1].eval_str(cx)?;
    let mut out = String::new();
    for (i, item) in items.iter().enumerate() {
        if let Some(part) = item.as_str() {
            if i > 0 {
                out.push_str(&sep);
            }
            out.push_str(part);
        }
    }
    Ok(Cow::Owned(out))
}

fn split_str(input: &str, delimiter: &str) -> Vec<Value> {
    let mut out = Vec::new();
    if delimiter.is_empty() {
        for c in input.chars() {
            out.push(Value::String(String::from(c)));
        }
    } else {
        for part in input.split(delimiter) {
            out.push(Value::String(part.to_owned()));
        }
    }
    out
}
