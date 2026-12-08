#[cfg(not(target_arch = "wasm32"))]
use std::borrow::Cow;

use crate::conversion::Convertible;
#[cfg(not(target_arch = "wasm32"))]
use crate::expression::functions::builtin::{feature_value_type_name, read_feature};
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::type_::{self, Type, is_subtype};
use crate::expression::value::{Value, type_of};
#[cfg(not(target_arch = "wasm32"))]
use crate::expression::{EvalResult, Output};
use crate::expression::{EvaluationContext, EvaluationError, EvaluationResult, Expr, Node};
use crate::feature::Value as FeatureValue;

/// `["number", ...]` and the other type assertions: the first input whose
/// value has the type, or an error.
#[derive(Clone, PartialEq)]
pub(crate) struct Assertion {
    ty: Type,
    inputs: Box<[Expr]>,
    /// Whether each input has the asserted type, so its typed evaluation
    /// needs no check.
    #[cfg(not(target_arch = "wasm32"))]
    typed: Box<[bool]>,
}

fn assertion_type(name: &str) -> Option<Type> {
    match name {
        "string" => Some(Type::String),
        "number" => Some(Type::Number),
        "boolean" => Some(Type::Boolean),
        "object" => Some(Type::Object),
        _ => None,
    }
}

impl Assertion {
    pub(crate) fn new_expr(ty: Type, inputs: Vec<Expr>) -> Expr {
        debug_assert!(!inputs.is_empty(), "Assertion without inputs");
        #[cfg(not(target_arch = "wasm32"))]
        let typed = inputs.iter().map(|input| input.ty() == ty).collect();
        Expr::new(Node::Assertion(Box::new(Assertion {
            ty,
            inputs: inputs.into(),
            #[cfg(not(target_arch = "wasm32"))]
            typed,
        })))
    }

    pub(crate) fn ty(&self) -> &Type {
        &self.ty
    }

    pub(crate) fn inputs(&self) -> &[Expr] {
        &self.inputs
    }

    pub(crate) fn parse(ty: Option<Type>, value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
        let length = value.array_length();

        if length < 2 {
            ctx.error_str(crate::error::diag_str!("invalid expression", "Expected at least one argument."));
            return None;
        }

        let mut i = 1;
        let ty = if let Some(ty) = ty {
            ty
        } else {
            let item_type = if length > 2 {
                let item_type_name = value.array_member(1).to_string();
                let it = item_type_name.as_deref().and_then(assertion_type);
                let Some(t) = it.filter(|t| *t != Type::Object) else {
                    ctx.error_str_at(
                        crate::error::diag_str!(
                            "invalid expression",
                            r#"The item type argument of "array" must be one of string, number, boolean"#
                        ),
                        1,
                    );
                    return None;
                };
                i += 1;
                t
            } else {
                Type::Value
            };

            let mut n = None;
            if length > 3 {
                let m = value.array_member(2);
                let num = m.to_number();
                if !m.is_undefined() && num.is_none_or(|v| v < 0.0 || v != v.floor()) {
                    ctx.error_str_at(
                        crate::error::diag_str!(
                            "invalid expression",
                            r#"The length argument to "array" must be a positive integer literal."#
                        ),
                        2,
                    );
                    return None;
                }
                if let Some(num) = num {
                    n = Some(num as usize);
                }
                i += 1;
            }

            type_::Array::with_n(item_type, n).into()
        };

        let parsed = ctx.parse_args(value, i, &Type::Value)?;
        Some(Assertion::new_expr(ty, parsed))
    }

    pub(crate) fn evaluate(&self, params: &EvaluationContext<'_>) -> EvaluationResult {
        // The parser makes an assertion of at least one input.
        let mut mismatch = Value::Null;
        for input in &self.inputs {
            let value = input.evaluate(params)?;
            if is_subtype(&self.ty, &type_of(&value)) {
                return Ok(value);
            }
            mismatch = value;
        }
        Err(self.mismatch(&mismatch))
    }

    fn mismatch(&self, value: &Value) -> EvaluationError {
        EvaluationError::type_mismatch(&self.ty, value)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn mismatch_type(&self, found: &str) -> EvaluationError {
        EvaluationError::expected_type(&type_::to_string(&self.ty), found)
    }

    /// The typed evaluations: an input of the asserted type evaluates typed,
    /// and a feature accessor (`["get", k]`, `["id"]`, `["feature-state", k]`,
    /// `["global-state", k]`) is read without building a value first.
    #[cfg(not(target_arch = "wasm32"))]
    fn eval_typed<'e, T: Output<'e>>(&'e self, params: &EvaluationContext<'_>) -> EvalResult<T> {
        let Some(last_idx) = self.inputs.len().checked_sub(1) else {
            return Err(self.mismatch(&Value::Null));
        };
        for (idx, (input, &typed)) in self.inputs.iter().zip(&self.typed).enumerate() {
            if typed {
                return T::eval(input, params);
            }
            let is_last = idx == last_idx;
            if let Some(read) = read_feature(input, params, |value| match value.and_then(T::from_feature) {
                Some(typed) => Ok(Some(typed)),
                None if is_last => Err(self.mismatch_type(&feature_value_type_name(value))),
                None => Ok(None),
            }) {
                if let Some(typed) = read?? {
                    return Ok(typed);
                }
                continue;
            }
            let value = input.evaluate(params)?;
            if is_subtype(&self.ty, &type_of(&value)) {
                return T::from_value(value);
            }
            if is_last {
                return Err(self.mismatch(&value));
            }
        }
        Err(self.mismatch(&Value::Null))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn eval_num(&self, params: &EvaluationContext<'_>) -> EvalResult<f64> {
        self.eval_typed(params)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn eval_bool(&self, params: &EvaluationContext<'_>) -> EvalResult<bool> {
        self.eval_typed(params)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn eval_str<'e>(&'e self, params: &EvaluationContext<'_>) -> EvalResult<Cow<'e, str>> {
        self.eval_typed(params)
    }

    pub(crate) fn serialize_args(&self, serialized: &mut Vec<FeatureValue>) {
        if let Type::Array(array) = &self.ty
            && matches!(array.item_type, Type::String | Type::Number | Type::Boolean)
        {
            serialized.push(FeatureValue::String(type_::to_string(&array.item_type)));
            if let Some(n) = array.n {
                serialized.push(FeatureValue::Uint(n as u64));
            } else if self.inputs.len() > 1 {
                serialized.push(FeatureValue::Null);
            }
        }

        for input in &self.inputs {
            serialized.push(input.serialize());
        }
    }

    pub(crate) fn operator(&self) -> &'static str {
        match self.ty {
            Type::Array(_) => "array",
            Type::String => "string",
            Type::Number => "number",
            Type::Boolean => "boolean",
            Type::Object => "object",
            _ => {
                debug_assert!(false, "assertion to {}", self.ty);
                ""
            }
        }
    }
}
