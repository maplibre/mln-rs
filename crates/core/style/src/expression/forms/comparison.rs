use std::cmp::Ordering;

use crate::conversion::Convertible;
use crate::expression::forms::assertion::Assertion;
#[cfg(not(target_arch = "wasm32"))]
use crate::expression::functions::builtin::{feature_value_eq, read_feature};
use crate::expression::locale::collator::Collator;
use crate::expression::parse::{ParseResult, ParsingContext};
#[cfg(not(target_family = "wasm"))]
use crate::expression::type_;
use crate::expression::type_::Type;
use crate::expression::value::Value;
#[cfg(not(target_family = "wasm"))]
use crate::expression::value::type_of;
use crate::expression::{EvalResult, EvaluationContext, EvaluationError, Expr, Node};

fn is_comparable_type(op: CmpOp, t: &Type) -> bool {
    if matches!(op, CmpOp::Eq | CmpOp::Ne) {
        *t == Type::String || *t == Type::Number || *t == Type::Boolean || *t == Type::Null || *t == Type::Value
    } else {
        *t == Type::String || *t == Type::Number || *t == Type::Value
    }
}

/// A comparison operator.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CmpOp {
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
}

impl CmpOp {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            CmpOp::Eq => "==",
            CmpOp::Ne => "!=",
            CmpOp::Lt => "<",
            CmpOp::Gt => ">",
            CmpOp::Le => "<=",
            CmpOp::Ge => ">=",
        }
    }

    /// Whether `ordering` satisfies the operator; `None` (unordered, a NaN)
    /// satisfies only `!=`.
    fn holds(self, ordering: Option<Ordering>) -> bool {
        match ordering {
            None => self == CmpOp::Ne,
            Some(o) => match self {
                CmpOp::Eq => o.is_eq(),
                CmpOp::Ne => o.is_ne(),
                CmpOp::Lt => o.is_lt(),
                CmpOp::Gt => o.is_gt(),
                CmpOp::Le => o.is_le(),
                CmpOp::Ge => o.is_ge(),
            },
        }
    }
}

/// How a comparison reads its operands, from their static types.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Operands {
    Numbers,
    Strings,
    Booleans,
    /// Either side is a value of any type (or null): compared as values,
    /// and ordered only if both turn out strings or both numbers.
    Values,
    /// Strings compared with the collator operand.
    Collated,
}

/// `["==", a, b]` and the other comparisons, with an optional collator.
#[derive(Clone, PartialEq)]
pub(crate) struct Comparison {
    op: CmpOp,
    #[cfg(not(target_arch = "wasm32"))]
    operands: Operands,
    lhs: Expr,
    rhs: Expr,
    collator: Option<Expr>,
}

impl Comparison {
    pub(crate) fn new_expr(op: CmpOp, lhs: Expr, rhs: Expr, collator: Option<Expr>) -> Expr {
        #[cfg(not(target_arch = "wasm32"))]
        let operands = {
            let (lhs_type, rhs_type) = (lhs.ty(), rhs.ty());
            debug_assert!(is_comparable_type(op, &lhs_type) && is_comparable_type(op, &rhs_type));
            match (&lhs_type, &rhs_type) {
                _ if collator.is_some() => Operands::Collated,
                (Type::Number, Type::Number) => Operands::Numbers,
                (Type::String, Type::String) => Operands::Strings,
                (Type::Boolean, Type::Boolean) => Operands::Booleans,
                _ => Operands::Values,
            }
        };
        Expr::new(Node::Comparison(Box::new(Comparison {
            op,
            #[cfg(not(target_arch = "wasm32"))]
            operands,
            lhs,
            rhs,
            collator,
        })))
    }

    /// The operand and the literal of an equality between an expression
    /// and a literal, compared without a collator.
    pub(crate) fn as_equality(&self) -> Option<(&Expr, &Value)> {
        if self.op != CmpOp::Eq || self.collator.is_some() {
            return None;
        }
        match (self.lhs.literal_value(), self.rhs.literal_value()) {
            (None, Some(value)) => Some((&self.lhs, value)),
            (Some(value), None) => Some((&self.rhs, value)),
            _ => None,
        }
    }

    pub(crate) fn operator(&self) -> &'static str {
        self.op.as_str()
    }

    pub(crate) fn each_child<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        visit(&self.lhs);
        visit(&self.rhs);
        if let Some(collator) = &self.collator {
            visit(collator);
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn eval_bool(&self, params: &EvaluationContext<'_>) -> EvalResult<bool> {
        let a = self.lhs.evaluate_ref(params)?;
        let b = self.rhs.evaluate_ref(params)?;
        if let Some(collator) = &self.collator
            && let (Value::String(a_str), Value::String(b_str)) = (&*a, &*b)
        {
            let collator = collator.evaluate_ref(params)?;
            let Value::Collator(collator_value) = &*collator else {
                return Err(EvaluationError::type_mismatch(&Type::Collator, &collator));
            };
            return Ok(self.op.holds(Some(Collator::compare(collator_value, a_str, b_str))));
        }
        self.compare_values(&a, &b)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn eval_bool(&self, params: &EvaluationContext<'_>) -> EvalResult<bool> {
        match self.operands {
            Operands::Numbers => {
                let (a, b) = (self.lhs.eval_num(params)?, self.rhs.eval_num(params)?);
                Ok(self.op.holds(a.partial_cmp(&b)))
            }
            Operands::Strings => {
                let a = self.lhs.eval_str(params)?;
                let b = self.rhs.eval_str(params)?;
                Ok(self.op.holds(Some(a.cmp(&b))))
            }
            Operands::Booleans => {
                let (a, b) = (self.lhs.eval_bool(params)?, self.rhs.eval_bool(params)?);
                Ok(self.op.holds(Some(a.cmp(&b))))
            }
            Operands::Values => {
                if let Some(equal) = self.feature_equality(params) {
                    return equal.map(|equal| equal == (self.op == CmpOp::Eq));
                }
                let a = self.lhs.evaluate_ref(params)?;
                let b = self.rhs.evaluate_ref(params)?;
                self.compare_values(&a, &b)
            }
            Operands::Collated => {
                let a = self.lhs.evaluate_ref(params)?;
                let b = self.rhs.evaluate_ref(params)?;
                let (Value::String(a), Value::String(b)) = (&*a, &*b) else {
                    // An equality between a value and a string that turns
                    // out not to be strings compares them as values.
                    return self.compare_values(&a, &b);
                };
                let Some(collator) = &self.collator else {
                    return Ok(self.op.holds(Some(a.cmp(b))));
                };
                let collator = collator.evaluate_ref(params)?;
                let Value::Collator(collator_value) = &*collator else {
                    return Err(EvaluationError::type_mismatch(&Type::Collator, &collator));
                };
                Ok(self.op.holds(Some(Collator::compare(collator_value, a, b))))
            }
        }
    }

    /// For `==` or `!=` between a feature's property or id and a literal:
    /// whether the two are equal, reading a string property without copying
    /// it. `None` for another comparison.
    #[cfg(not(target_arch = "wasm32"))]
    fn feature_equality(&self, params: &EvaluationContext<'_>) -> Option<EvalResult<bool>> {
        if !matches!(self.op, CmpOp::Eq | CmpOp::Ne) {
            return None;
        }
        let (input, literal) = match (self.lhs.literal_value(), self.rhs.literal_value()) {
            (None, Some(literal)) => (&self.lhs, literal),
            (Some(literal), None) => (&self.rhs, literal),
            _ => return None,
        };
        read_feature(input, params, |value| feature_value_eq(value, literal))
    }

    fn compare_values(&self, a: &Value, b: &Value) -> EvalResult<bool> {
        match self.op {
            CmpOp::Eq => Ok(a == b),
            CmpOp::Ne => Ok(a != b),
            _ => match (a, b) {
                (Value::Number(a), Value::Number(b)) => Ok(self.op.holds(a.partial_cmp(b))),
                (Value::String(a), Value::String(b)) => Ok(self.op.holds(Some(a.cmp(b)))),
                _ => Err(EvaluationError::new(crate::error::diag!(
                    "type error",
                    r#"Expected arguments for "{}" to be (string, string) or (number, number), but found ({}, {}) instead."#,
                    self.op.as_str(),
                    type_::to_string(&type_of(a)),
                    type_::to_string(&type_of(b))
                ))),
            },
        }
    }
}

pub(crate) fn parse_comparison(op: CmpOp, value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
    let length = value.array_length();

    if length != 3 && length != 4 {
        ctx.error_str(crate::error::diag_str!("invalid argument count", "Expected two or three arguments."));
        return None;
    }

    let parse_side = |idx: usize, ctx: &mut ParsingContext| -> Option<(Expr, Type)> {
        let side = ctx.parse(&value.array_member(idx), idx, Some(Type::Value), None)?;
        let ty = side.ty();
        if !is_comparable_type(op, &ty) {
            ctx.error_at(
                crate::error::diag!(
                    "type error",
                    r#""{}" comparisons are not supported for type '{}'."#,
                    op.as_str(),
                    type_::to_string(&ty)
                ),
                idx,
            );
            return None;
        }
        Some((side, ty))
    };

    let (mut lhs, lhs_type) = parse_side(1, ctx)?;
    let (mut rhs, rhs_type) = parse_side(2, ctx)?;

    if lhs_type != rhs_type && lhs_type != Type::Value && rhs_type != Type::Value {
        ctx.error(crate::error::diag!(
            "type error",
            "Cannot compare types '{}' and '{}'.",
            type_::to_string(&lhs_type),
            type_::to_string(&rhs_type)
        ));
        return None;
    }

    if !matches!(op, CmpOp::Eq | CmpOp::Ne) {
        // typing rules specific to less/greater than operators
        if lhs_type == Type::Value && rhs_type != Type::Value {
            // (value, T)
            lhs = Assertion::new_expr(rhs_type.clone(), vec![lhs]);
        } else if lhs_type != Type::Value && rhs_type == Type::Value {
            // (T, value)
            rhs = Assertion::new_expr(lhs_type.clone(), vec![rhs]);
        }
    }

    if length == 4 {
        if lhs_type != Type::String && rhs_type != Type::String && lhs_type != Type::Value && rhs_type != Type::Value {
            ctx.error_str(crate::error::diag_str!("type error", "Cannot use collator to compare non-string types."));
            return None;
        }
        let collator_parse_result = ctx.parse(&value.array_member(3), 3, Some(Type::Collator), None)?;
        return Some(Comparison::new_expr(op, lhs, rhs, Some(collator_parse_result)));
    }

    Some(Comparison::new_expr(op, lhs, rhs, None))
}
