use crate::conversion::Convertible;
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::type_::Type;
use crate::expression::{EvalResult, EvaluationContext, Expr, Node, Output};

/// `["case", test, output, ..., otherwise]`.
#[derive(Clone, PartialEq)]
pub struct Case {
    ty: Type,
    branches: Box<[(Expr, Expr)]>,
    otherwise: Expr,
}

impl Case {
    /// A `case` of `ty`, with `(test, output)` branches.
    #[must_use]
    pub fn new_expr(ty: Type, branches: Vec<(Expr, Expr)>, otherwise: Expr) -> Expr {
        Expr::new(Node::Case(Box::new(Case { ty, branches: branches.into(), otherwise })))
    }

    pub(crate) fn ty(&self) -> &Type {
        &self.ty
    }

    pub(crate) fn parse(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
        debug_assert!(value.is_array());
        let length = value.array_length();
        if length < 4 {
            ctx.error_expected_at_least(3, length - 1);
            return None;
        }

        // Expect even-length array: ["case", 2 * (n pairs)..., otherwise]
        if !length.is_multiple_of(2) {
            ctx.error_str("Expected an odd number of arguments");
            return None;
        }

        let mut output_type = ctx.expected_non_value();

        let mut branches = Vec::with_capacity((length - 2) / 2);
        let mut i = 1;
        while i + 1 < length {
            let test = ctx.parse(&value.array_member(i), i, Some(Type::Boolean), None)?;
            let output = ctx.parse(&value.array_member(i + 1), i + 1, output_type.clone(), None)?;

            if output_type.is_none() {
                output_type = Some(output.ty());
            }

            branches.push((test, output));
            i += 2;
        }

        let otherwise = ctx.parse(&value.array_member(length - 1), length - 1, output_type.clone(), None)?;
        let output_type = output_type.unwrap_or_else(|| otherwise.ty());

        Some(Case::new_expr(output_type, branches, otherwise))
    }

    #[inline(never)]
    fn select(&self, params: &EvaluationContext<'_>) -> EvalResult<&Expr> {
        for (test, output) in &self.branches {
            if test.eval_bool(params)? {
                return Ok(output);
            }
        }
        Ok(&self.otherwise)
    }

    /// The output of the first branch whose test passes, or the fallback's.
    pub(crate) fn eval<'e, T: Output<'e>>(&'e self, params: &EvaluationContext<'_>) -> EvalResult<T> {
        T::eval(self.select(params)?, params)
    }

    pub(crate) fn each_child<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        for (test, output) in &self.branches {
            visit(test);
            visit(output);
        }
        visit(&self.otherwise);
    }

    /// Visits each output, the fallback last.
    pub(crate) fn each_output<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        for (_, output) in &self.branches {
            visit(output);
        }
        visit(&self.otherwise);
    }
}
