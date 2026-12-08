// The module is `in_` because `in` is a Rust keyword.

use crate::conversion::Convertible;
#[cfg(not(target_arch = "wasm32"))]
use crate::expression::functions::builtin::value_type_name;
#[cfg(not(target_arch = "wasm32"))]
use crate::expression::functions::builtin::{feature_value_eq, feature_value_type_name, read_feature};
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::type_::Type;
use crate::expression::value::{Value, to_string};
use crate::expression::{EvalResult, EvaluationContext, EvaluationError, Expr, Node};
#[cfg(not(target_arch = "wasm32"))]
use crate::feature::ValueRef as FeatureValueRef;
#[cfg(not(target_arch = "wasm32"))]
use crate::string::to_string_double;

fn is_comparable_type(t: &Type) -> bool {
    *t == Type::Boolean || *t == Type::String || *t == Type::Number || *t == Type::Null || *t == Type::Value
}

fn is_searchable_type(t: &Type) -> bool {
    *t == Type::String || t.is_array() || *t == Type::Null || *t == Type::Value
}

#[cfg(not(target_arch = "wasm32"))]
fn invalid_needle(found: &str) -> EvaluationError {
    EvaluationError::expected_arg_type("first", "boolean, string, number or null", found)
}

#[cfg(not(target_arch = "wasm32"))]
fn invalid_haystack(found: &str) -> EvaluationError {
    EvaluationError::expected_arg_type("second", "array or string", found)
}

/// `["in", needle, haystack]`.
#[derive(Clone, PartialEq)]
pub(crate) struct In {
    needle: Expr,
    haystack: Expr,
}

impl In {
    pub(crate) fn parse(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
        debug_assert!(value.is_array());

        let length = value.array_length();
        if length != 3 {
            ctx.error_expected_args("2 arguments", length - 1);
            return None;
        }

        let needle = ctx.parse(&value.array_member(1), 1, Some(Type::Value), None)?;
        let haystack = ctx.parse(&value.array_member(2), 2, Some(Type::Value), None)?;

        let needle_type = needle.ty();
        let haystack_type = haystack.ty();

        if !is_comparable_type(&needle_type) {
            ctx.error_expected_arg_type("first", "boolean, string, number or null", &needle_type, false);
            return None;
        }

        if !is_searchable_type(&haystack_type) {
            ctx.error_expected_arg_type("second", "array or string", &haystack_type, true);
            return None;
        }
        Some(Expr::new(Node::In(Box::new(In { needle, haystack }))))
    }

    #[inline(never)]
    pub(crate) fn eval_bool(&self, params: &EvaluationContext<'_>) -> EvalResult<bool> {
        let evaluated_haystack = self.haystack.evaluate_ref(params)?;

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(read) = read_feature(&self.needle, params, |needle| {
            if matches!(needle, Some(FeatureValueRef::Array(_) | FeatureValueRef::Object(_))) {
                return Err(invalid_needle(&feature_value_type_name(needle)));
            }
            match &*evaluated_haystack {
                Value::String(haystack_string) => match needle {
                    None | Some(FeatureValueRef::Null) => Ok(false),
                    _ if haystack_string.is_empty() => Ok(false),
                    Some(FeatureValueRef::String(s)) => Ok(haystack_string.contains(s)),
                    Some(FeatureValueRef::Bool(b)) => Ok(haystack_string.contains(if b { "true" } else { "false" })),
                    Some(FeatureValueRef::Double(n)) => Ok(haystack_string.contains(&to_string_double(n))),
                    Some(FeatureValueRef::Int(n)) => Ok(haystack_string.contains(&to_string_double(n as f64))),
                    Some(FeatureValueRef::Uint(n)) => Ok(haystack_string.contains(&to_string_double(n as f64))),
                    Some(FeatureValueRef::Array(_) | FeatureValueRef::Object(_)) => Ok(false),
                },
                Value::Array(haystack_array) => Ok(haystack_array.iter().any(|item| feature_value_eq(needle, item))),
                Value::Null => Ok(false),
                other => Err(invalid_haystack(&value_type_name(other))),
            }
        }) {
            return read?;
        }

        let evaluated_needle = self.needle.evaluate_ref(params)?;
        if !matches!(&*evaluated_needle, Value::Bool(_) | Value::String(_) | Value::Number(_) | Value::Null) {
            return Err(EvaluationError::expected_arg_type_of(
                "first",
                "boolean, string, number or null",
                &evaluated_needle,
            ));
        }

        // A null needle is found only in an array, and nothing is found in an
        // empty string.
        match (&*evaluated_haystack, &*evaluated_needle) {
            (Value::String(_), Value::Null) | (Value::Null, _) => Ok(false),
            (Value::String(haystack_string), needle) => {
                if haystack_string.is_empty() {
                    return Ok(false);
                }
                let owned;
                let needle_str = if let Value::String(s) = needle {
                    s.as_str()
                } else {
                    owned = to_string(needle);
                    owned.as_str()
                };
                Ok(haystack_string.contains(needle_str))
            }
            (Value::Array(haystack_array), needle) => Ok(haystack_array.contains(needle)),
            (other, _) => Err(EvaluationError::expected_arg_type_of("second", "array or string", other)),
        }
    }

    pub(crate) fn each_child<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        visit(&self.needle);
        visit(&self.haystack);
    }
}
