use crate::conversion::Convertible;
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::stops::{Stops, covering_stops, parse_stop_pairs};
use crate::expression::type_::Type;
use crate::expression::{EvalResult, EvaluationContext, EvaluationError, Expr, Node, Output};
use crate::feature::Value as FeatureValue;
use crate::range::Range;

/// `["step", input, output, label, output, ...]`.
#[derive(Clone, PartialEq)]
pub struct Step {
    ty: Type,
    input: Expr,
    stops: Stops,
}

impl Step {
    /// A step over `input`, whose type is a number or an error.
    #[must_use]
    pub fn new_expr(ty: Type, input: Expr, stops: Stops) -> Expr {
        Expr::new(Node::Step(Box::new(Step { ty, input, stops })))
    }

    pub(crate) fn ty(&self) -> &Type {
        &self.ty
    }

    #[must_use]
    pub(crate) fn input(&self) -> &Expr {
        &self.input
    }

    #[must_use]
    pub fn covering_stops(&self, lower: f64, upper: f64) -> Range<f64> {
        covering_stops(&self.stops, lower, upper)
    }

    /// The inputs of the stops, in order.
    pub(crate) fn stop_inputs(&self) -> impl Iterator<Item = f64> + '_ {
        self.stops.iter().map(|(input, _)| input)
    }

    pub(crate) fn parse(value: &Convertible<'_>, ctx: &mut ParsingContext) -> ParseResult {
        debug_assert!(value.is_array());

        let length = value.array_length();

        if length - 1 < 4 {
            ctx.error_expected_at_least(4, length - 1);
            return None;
        }

        // [step, input, firstOutput_value, 2 * (n pairs)...]
        if !(length - 1).is_multiple_of(2) {
            ctx.error_str("Expected an even number of arguments.");
            return None;
        }

        let input = ctx.parse(&value.array_member(1), 1, Some(Type::Number), None)?;

        let mut stops = Stops::new();
        let mut output_type = ctx.expected_non_value();

        // consume the first output value, which doesn't have a corresponding
        // input value, before proceeding into the "stops" loop below.
        let first_output = ctx.parse(&value.array_member(2), 2, output_type.clone(), None)?;
        if output_type.is_none() {
            output_type = Some(first_output.ty());
        }
        stops.emplace(f64::NEG_INFINITY, first_output);

        parse_stop_pairs(value, 3, "step", &mut stops, &mut output_type, ctx)?;

        let Some(output_type) = output_type else {
            ctx.error_expected_at_least(4, length - 1);
            return None;
        };

        Some(Step::new_expr(output_type, input, stops))
    }

    #[inline(never)]
    fn select(&self, params: &EvaluationContext<'_>) -> EvalResult<&Expr> {
        let x = self.input.eval_num(params)?;
        if x.is_nan() {
            return Err(EvaluationError::new(crate::error::diag_str!("invalid input", "Input is not a number.")));
        }

        if self.stops.is_empty() {
            return Err(EvaluationError::new(crate::error::diag_str!("invalid step", "No stops in step curve.")));
        }

        let it = self.stops.upper_bound(x);
        Ok(self.stops.output(it.saturating_sub(1)))
    }

    /// The output of the last stop at or below the input.
    pub(crate) fn eval<'e, T: Output<'e>>(&'e self, params: &EvaluationContext<'_>) -> EvalResult<T> {
        T::eval(self.select(params)?, params)
    }

    pub(crate) fn each_child<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        visit(&self.input);
        self.each_output(visit);
    }

    pub(crate) fn each_output<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        self.stops.values().for_each(visit);
    }

    pub(crate) fn serialize_args(&self, serialized: &mut Vec<FeatureValue>) {
        serialized.push(self.input.serialize());
        for (i, (k, v)) in self.stops.iter().enumerate() {
            // The base output's label is -infinity, which isn't written.
            if i > 0 {
                serialized.push(FeatureValue::Double(k));
            }
            serialized.push(v.serialize());
        }
    }
}
