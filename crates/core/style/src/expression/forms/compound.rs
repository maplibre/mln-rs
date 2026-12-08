// The compound expressions: calls of the functions (crate::expression::functions) that
// parsing resolves by name. A compound expression keeps the overload its
// arguments matched and evaluates through its evaluator.

#[cfg(not(target_arch = "wasm32"))]
use std::borrow::Cow;
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use crate::color::Color;
use crate::conversion::Convertible;
use crate::expression::functions::{Eval, FunctionDef, Overload, Params, Role};
use crate::expression::parse::{ParseResult, ParsingContext};
#[cfg(not(target_family = "wasm"))]
use crate::expression::type_;
use crate::expression::type_::is_subtype;
#[cfg(not(target_family = "wasm"))]
use crate::expression::type_::{TypeMismatch, check_subtype};
#[cfg(not(target_arch = "wasm32"))]
use crate::expression::value::Value;
use crate::expression::value::type_of;
#[cfg(not(target_arch = "wasm32"))]
use crate::expression::{EvalResult, Output};
use crate::expression::{EvaluationContext, EvaluationError, EvaluationResult, Expr, Node};

/// A call of a function with typed arguments.
#[derive(Clone)]
pub(crate) struct CompoundExpression {
    overload: Arc<Overload>,
    args: Box<[Expr]>,
}

/// Equal when they call the same overload of the same name with equal
/// arguments, so that a decoded copy equals its original.
impl PartialEq for CompoundExpression {
    fn eq(&self, other: &Self) -> bool {
        self.overload.index == other.overload.index
            && self.overload.name == other.overload.name
            && self.args == other.args
    }
}

/// Why arguments don't fit an overload's parameters.
#[cfg(not(target_family = "wasm"))]
enum ArgsMismatch {
    /// A number of arguments other than the fixed parameters' number.
    Count { expected: usize, found: usize },
    /// The arguments whose types aren't subtypes of their parameters', by
    /// position.
    Types(Vec<(usize, TypeMismatch)>),
}

#[cfg(not(target_family = "wasm"))]
fn check_args(params: &Params, args: &[Expr]) -> Result<(), ArgsMismatch> {
    if let Params::Fixed(params) = params
        && params.len() != args.len()
    {
        return Err(ArgsMismatch::Count { expected: params.len(), found: args.len() });
    }
    let mismatches: Vec<_> = args
        .iter()
        .enumerate()
        .filter_map(|(i, arg)| {
            let param = match params {
                Params::Fixed(params) => params.get(i)?,
                Params::Varargs(param) => param,
            };
            check_subtype(param, &arg.ty()).err().map(|mismatch| (i, mismatch))
        })
        .collect();
    if mismatches.is_empty() { Ok(()) } else { Err(ArgsMismatch::Types(mismatches)) }
}

impl CompoundExpression {
    /// The call of `overload` with `args`, if their number and types fit its
    /// parameters, or why they don't with the arguments handed back.
    #[cfg(not(target_family = "wasm"))]
    fn checked(overload: Arc<Overload>, args: Box<[Expr]>) -> Result<Self, (ArgsMismatch, Box<[Expr]>)> {
        match check_args(&overload.params, &args) {
            Ok(()) => Ok(CompoundExpression { overload, args }),
            Err(mismatch) => Err((mismatch, args)),
        }
    }

    /// The overload the arguments matched.
    #[must_use]
    pub(crate) fn overload(&self) -> &Overload {
        &self.overload
    }

    #[must_use]
    pub(crate) fn args(&self) -> &[Expr] {
        &self.args
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn eval_num(&self, cx: &EvaluationContext<'_>) -> EvalResult<f64> {
        match &self.overload.eval {
            Eval::Number(f) => f(&self.args, cx),
            _ => f64::from_value(self.evaluate(cx)?),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn eval_bool(&self, cx: &EvaluationContext<'_>) -> EvalResult<bool> {
        match &self.overload.eval {
            Eval::Boolean(f) => f(&self.args, cx),
            _ => bool::from_value(self.evaluate(cx)?),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn eval_str<'e>(&'e self, cx: &EvaluationContext<'_>) -> EvalResult<Cow<'e, str>> {
        match &self.overload.eval {
            Eval::String(f) => f(&self.args, cx),
            _ => Cow::from_value(self.evaluate(cx)?),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn eval_color(&self, cx: &EvaluationContext<'_>) -> EvalResult<Color> {
        match &self.overload.eval {
            Eval::Color(f) => f(&self.args, cx),
            _ => Color::from_value(self.evaluate(cx)?),
        }
    }

    pub(crate) fn evaluate(&self, cx: &EvaluationContext<'_>) -> EvaluationResult {
        match &self.overload.eval {
            #[cfg(not(target_arch = "wasm32"))]
            Eval::Number(f) => f(&self.args, cx).map(Value::Number),
            #[cfg(not(target_arch = "wasm32"))]
            Eval::Boolean(f) => f(&self.args, cx).map(Value::Bool),
            #[cfg(not(target_arch = "wasm32"))]
            Eval::String(f) => f(&self.args, cx).map(|s| Value::String(s.into_owned())),
            #[cfg(not(target_arch = "wasm32"))]
            Eval::Color(f) => f(&self.args, cx).map(Value::Color),
            #[cfg(not(target_arch = "wasm32"))]
            Eval::Value(f) => f(&self.args, cx),
            #[cfg(target_arch = "wasm32")]
            Eval::Builtin(op) => crate::expression::functions::builtin::eval_builtin(*op, &self.args, cx),
            Eval::Dynamic(evaluator) => {
                let value = evaluator.evaluate(&self.args, cx)?;
                if !is_subtype(&self.overload.result, &type_of(&value)) {
                    return Err(EvaluationError::type_mismatch(&self.overload.result, &value));
                }
                Ok(value)
            }
        }
    }
}

#[cfg(not(target_family = "wasm"))]
fn expected_types_error(overloads: &[Arc<Overload>], args: &[Expr]) -> String {
    // Only used if there are no overloads with matching number of args
    let mut available: Vec<String> = Vec::new();
    let mut matching: Vec<String> = Vec::new();
    for overload in overloads {
        match &overload.params {
            Params::Varargs(t) => {
                matching.push(format!("({})", type_::to_string(t)));
            }
            Params::Fixed(params) => {
                let types = format!("({})", params.iter().map(type_::to_string).collect::<Vec<_>>().join(", "));
                if params.len() == args.len() {
                    matching.push(types);
                } else {
                    available.push(types);
                }
            }
        }
    }

    let signatures = if matching.is_empty() { available.join(" | ") } else { matching.join(" | ") };

    let actual_types = args.iter().map(|arg| type_::to_string(&arg.ty())).collect::<Vec<_>>().join(", ");

    format!("Expected arguments of type {signatures}, but found ({actual_types}) instead.")
}

fn create_compound_expression_from(
    overloads: &[Arc<Overload>],
    args: Vec<Expr>,
    ctx: &mut ParsingContext,
) -> ParseResult {
    #[cfg(target_family = "wasm")]
    {
        for overload in overloads {
            let matched = match &overload.params {
                Params::Fixed(params) => {
                    params.len() == args.len() && params.iter().zip(&args).all(|(p, a)| is_subtype(p, &a.ty()))
                }
                Params::Varargs(param_type) => args.iter().all(|a| is_subtype(param_type, &a.ty())),
            };
            if matched {
                return Some(Expr::new(Node::Compound(Box::new(CompoundExpression {
                    overload: Arc::clone(overload),
                    args: args.into(),
                }))));
            }
        }
        ctx.error_str("");
        None
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let mut signature_context = ctx.detached();
        let mut args: Box<[Expr]> = args.into();

        for overload in overloads {
            signature_context.clear_errors();

            let mismatch = match CompoundExpression::checked(Arc::clone(overload), args) {
                Ok(compound) => return Some(Expr::new(Node::Compound(Box::new(compound)))),
                Err((mismatch, returned)) => {
                    args = returned;
                    mismatch
                }
            };
            match mismatch {
                ArgsMismatch::Count { expected, found } => {
                    signature_context.error(format!("Expected {expected} arguments, but found {found} instead."));
                }
                ArgsMismatch::Types(mismatches) => {
                    for (i, mismatch) in mismatches {
                        signature_context.error_at(mismatch.to_string(), i + 1);
                    }
                }
            }
        }

        if overloads.len() == 1 {
            ctx.append_errors(&mut signature_context);
        } else {
            ctx.error(expected_types_error(overloads, &args));
        }

        None
    }
}

pub(crate) fn parse_compound_expression(name: &str, value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
    debug_assert!(value.is_array() && value.array_length() > 0);

    let functions = Arc::clone(ctx.functions());
    let Some(function) = functions.get(name) else {
        ctx.error_at(
            crate::error::diag!(
                "unknown expression",
                r#"Unknown expression "{name}". If you wanted a literal array, use ["literal", [...]]."#
            ),
            0,
        );
        return None;
    };
    let overloads = function.overloads();

    let length = value.array_length();

    // Per the style specification, the "global-state" property name must be
    // a string literal, not the result of a sub-expression.
    if overloads.iter().any(|overload| overload.role == Role::GlobalState)
        && length == 2
        && value.array_member(1).to_string().is_none()
    {
        ctx.error_str_at(
            crate::error::diag_str!("invalid expression", "Global state property must be a string literal."),
            1,
        );
        return None;
    }

    // Each failed overload parses its arguments, so two overloads of one arity
    // would make parsing a nested chain of them exponential in its depth.
    let mut overload_matched_arity = false;
    for overload in overloads {
        let matches = match &overload.params {
            Params::Varargs(_) => true,
            Params::Fixed(p) => p.len() == length - 1,
        };
        if matches {
            debug_assert!(!overload_matched_arity);
            overload_matched_arity = true;

            // First parse all the args, potentially coercing to the types
            // expected by this overload.
            ctx.clear_errors();
            let mut arg_parse_failed = false;
            let mut args = Vec::with_capacity(length - 1);

            for i in 1..length {
                let expected = match &overload.params {
                    Params::Varargs(t) => t.clone(),
                    Params::Fixed(params) => params[i - 1].clone(),
                };

                let Some(parsed) = ctx.parse(&value.array_member(i), i, Some(expected), None) else {
                    arg_parse_failed = true;
                    break;
                };
                args.push(parsed);
            }
            // When the args couldn't be coerced to this overload's expected
            // types, move on to the next one.
            if !arg_parse_failed {
                let parse_with_args = create_compound_expression_from(overloads, args, ctx);
                if parse_with_args.is_some() {
                    return parse_with_args;
                }
            }
        }
    }
    // The overload that takes this many arguments failed, and its errors say
    // why. Parsing the arguments again would double the work at every level.
    if overload_matched_arity {
        return None;
    }

    #[cfg(target_family = "wasm")]
    {
        ctx.error_str("");
        None
    }
    #[cfg(not(target_family = "wasm"))]
    {
        // No overload takes this many arguments. Parse the arguments without
        // expected types just for the error message
        ctx.clear_errors();
        let mut args = Vec::with_capacity(length - 1);

        for i in 1..length {
            let parsed = ctx.parse(&value.array_member(i), i, None, None)?;
            args.push(parsed);
        }

        ctx.error(expected_types_error(overloads, &args));

        None
    }
}

/// The call of the function `name` of `ctx`'s functions with `args`, through
/// the first of its overloads whose parameters the arguments' types match.
pub fn create_compound_expression(name: &str, args: Vec<Expr>, ctx: &mut ParsingContext) -> ParseResult {
    let functions = Arc::clone(ctx.functions());
    let overloads = functions.get(name).map_or(&[][..], FunctionDef::overloads);
    create_compound_expression_from(overloads, args, ctx)
}
