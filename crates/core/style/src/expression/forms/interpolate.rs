use crate::color::{Color, ColorSpace};
use crate::conversion::Convertible;
use crate::expression::interpolator::{CubicBezierInterpolator, ExponentialInterpolator, Interpolator};
use crate::expression::parse::{ParseResult, ParsingContext};
use crate::expression::stops::{Stops, covering_stops, parse_stop_pairs};
#[cfg(not(target_family = "wasm"))]
use crate::expression::type_;
use crate::expression::type_::Type;
use crate::expression::value::{Value, type_of};
use crate::expression::{EvalResult, EvaluationContext, EvaluationError, EvaluationResult, Expr, Node};
use crate::feature::Value as FeatureValue;
use crate::padding::Padding;
use crate::range::Range;
use crate::types::{ColorArray, NumberArray, VariableAnchorOffsetCollection};

/// The type of an interpolation's outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InterpolateOutput {
    Number,
    Color,
    NumberArray,
    ColorArray,
    Padding,
    ProjectionDefinition,
    VariableAnchorOffsetCollection,
    Array,
}

impl InterpolateOutput {
    fn expression_type(self) -> Type {
        match self {
            InterpolateOutput::Number => Type::Number,
            InterpolateOutput::Color => Type::Color,
            InterpolateOutput::NumberArray => Type::NumberArray,
            InterpolateOutput::ColorArray => Type::ColorArray,
            InterpolateOutput::Padding => Type::Padding,
            InterpolateOutput::ProjectionDefinition => Type::ProjectionDefinition,
            InterpolateOutput::VariableAnchorOffsetCollection => Type::VariableAnchorOffsetCollection,
            InterpolateOutput::Array => Type::array(Type::Value),
        }
    }

    fn holds(self, v: &Value) -> bool {
        matches!(
            (self, v),
            (InterpolateOutput::Number, Value::Number(_))
                | (InterpolateOutput::Color, Value::Color(_))
                | (InterpolateOutput::NumberArray, Value::NumberArray(_))
                | (InterpolateOutput::ColorArray, Value::ColorArray(_))
                | (InterpolateOutput::Padding, Value::Padding(_))
                | (InterpolateOutput::ProjectionDefinition, Value::ProjectionDefinition(_))
                | (InterpolateOutput::VariableAnchorOffsetCollection, Value::VariableAnchorOffsetCollection(_))
                | (InterpolateOutput::Array, Value::Array(_))
        )
    }
}

fn interpolate_float(a: f32, b: f32, t: f64) -> f32 {
    (f64::from(a) * (1.0 - t) + f64::from(b) * t) as f32
}

/// Linear interpolation from `a` to `b`.
fn interpolate_double(a: f64, b: f64, t: f64) -> f64 {
    a * (1.0 - t) + b * t
}

/// `["interpolate", interpolation, input, label, output, ...]` and its color
/// space variants.
#[derive(Clone, PartialEq)]
pub struct Interpolate {
    ty: Type,
    interpolator: Interpolator,
    color_space: ColorSpace,
    input: Expr,
    stops: Stops,
    output: InterpolateOutput,
}

/// The stops an input falls between.
enum Located<'a> {
    At(&'a Expr),
    Between(&'a Expr, &'a Expr, f64),
}

impl Interpolate {
    pub(crate) fn ty(&self) -> &Type {
        &self.ty
    }

    #[must_use]
    pub(crate) fn input(&self) -> &Expr {
        &self.input
    }

    #[must_use]
    pub fn stop_count(&self) -> usize {
        self.stops.len()
    }

    pub fn each_stop(&self, mut visit: impl FnMut(f64, &Expr)) {
        for (k, v) in self.stops.iter() {
            visit(k, v);
        }
    }

    /// The inputs of the stops, in order.
    pub(crate) fn stop_inputs(&self) -> impl Iterator<Item = f64> + '_ {
        self.stops.iter().map(|(input, _)| input)
    }

    /// Return the smallest range of stops that covers the interval
    /// [lower, upper].
    #[must_use]
    pub fn covering_stops(&self, lower: f64, upper: f64) -> Range<f64> {
        covering_stops(&self.stops, lower, upper)
    }

    #[must_use]
    pub fn interpolation_factor(&self, input_levels: Range<f64>, input_value: f64) -> f64 {
        self.interpolator.interpolation_factor(input_levels, input_value)
    }

    pub(crate) fn operator(&self) -> &'static str {
        match self.color_space {
            ColorSpace::Lab => "interpolate-lab",
            ColorSpace::Hcl => "interpolate-hcl",
            ColorSpace::Oklch => "interpolate-oklch",
            ColorSpace::Oklab => "interpolate-oklab",
            ColorSpace::Rgb => "interpolate",
        }
    }

    pub(crate) fn each_child<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        visit(&self.input);
        for v in self.stops.values() {
            visit(v);
        }
    }

    /// The stop outputs the input selects, and how far it is between them.
    fn locate(&self, params: &EvaluationContext<'_>) -> EvalResult<Located<'_>> {
        let x = self.input.eval_num(params)?;
        if x.is_nan() {
            return Err(EvaluationError::new(crate::error::diag_str!("invalid input", "Input is not a number.")));
        }

        if self.stops.is_empty() {
            return Err(EvaluationError::new(crate::error::diag_str!(
                "invalid stops",
                "No stops in exponential curve."
            )));
        }

        let it = self.stops.upper_bound(x);
        if it == self.stops.len() {
            return Ok(Located::At(self.stops.output(self.stops.len() - 1)));
        }
        if it == 0 {
            return Ok(Located::At(self.stops.output(0)));
        }
        let t = self.interpolation_factor(Range::new(self.stops.key(it - 1), self.stops.key(it)), x);
        let (lower, upper) = (self.stops.output(it - 1), self.stops.output(it));
        Ok(if t == 0.0 {
            Located::At(lower)
        } else if t == 1.0 {
            Located::At(upper)
        } else {
            Located::Between(lower, upper, t)
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn eval_num(&self, params: &EvaluationContext<'_>) -> EvalResult<f64> {
        match self.locate(params)? {
            Located::At(output) => output.eval_num(params),
            Located::Between(lower, upper, t) => {
                Ok(interpolate_double(lower.eval_num(params)?, upper.eval_num(params)?, t))
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn eval_color(&self, params: &EvaluationContext<'_>) -> EvalResult<Color> {
        match self.locate(params)? {
            Located::At(output) => output.eval_color(params),
            Located::Between(lower, upper, t) => {
                let (lower, upper) = (lower.eval_color(params)?, upper.eval_color(params)?);
                Ok(Color::interpolate(&lower, &upper, t, self.color_space))
            }
        }
    }

    pub(crate) fn evaluate(&self, params: &EvaluationContext<'_>) -> EvaluationResult {
        let (lower_expr, upper_expr, t) = match self.locate(params)? {
            Located::At(output) => return output.evaluate(params),
            Located::Between(lower, upper, t) => (lower, upper, t),
        };
        let lower = lower_expr.evaluate(params)?;
        let upper = upper_expr.evaluate(params)?;

        if !self.output.holds(&lower) {
            return Err(EvaluationError::type_mismatch(&self.output.expression_type(), &lower));
        }
        if !self.output.holds(&upper) {
            return Err(EvaluationError::type_mismatch(&self.output.expression_type(), &upper));
        }
        self.interpolate_outputs(&lower, &upper, t)
    }

    fn interpolate_outputs(&self, lower: &Value, upper: &Value, t: f64) -> EvaluationResult {
        Ok(match (lower, upper) {
            (Value::Number(a), Value::Number(b)) => Value::Number(interpolate_double(*a, *b, t)),
            (Value::Color(a), Value::Color(b)) => Value::Color(Color::interpolate(a, b, t, self.color_space)),
            (Value::NumberArray(a), Value::NumberArray(b)) => match NumberArray::interpolate_checked(a, b, t) {
                Ok(v) => Value::NumberArray(v),
                Err(e) => return Err(EvaluationError::new(e)),
            },
            (Value::ColorArray(a), Value::ColorArray(b)) => {
                match ColorArray::interpolate_in_space(a, b, t, self.color_space) {
                    Ok(v) => Value::ColorArray(v),
                    Err(e) => return Err(EvaluationError::new(e)),
                }
            }
            (Value::Padding(a), Value::Padding(b)) => Value::Padding(Padding::new(
                interpolate_float(a.top, b.top, t),
                interpolate_float(a.right, b.right, t),
                interpolate_float(a.bottom, b.bottom, t),
                interpolate_float(a.left, b.left, t),
            )),
            (Value::ProjectionDefinition(a), Value::ProjectionDefinition(b)) => {
                Value::ProjectionDefinition(crate::interpolate::interpolate(a, b, t))
            }
            (Value::VariableAnchorOffsetCollection(a), Value::VariableAnchorOffsetCollection(b)) => {
                // The offsets are f32. Collections whose anchors differ fail
                // to evaluate.
                match VariableAnchorOffsetCollection::interpolate(a, b, t) {
                    Ok(v) => Value::VariableAnchorOffsetCollection(v),
                    Err(e) => return Err(EvaluationError::new(e)),
                }
            }
            (Value::Array(a), Value::Array(b)) => {
                debug_assert_eq!(a.len(), b.len());
                if a.is_empty() {
                    return Ok(Value::Array(Vec::new()));
                }
                let mut result = Vec::with_capacity(a.len());
                for i in 0..a.len().min(b.len()) {
                    let (ai, bi) = (&a[i], &b[i]);
                    let (Value::Number(ai), Value::Number(bi)) = (ai, bi) else {
                        let item = if matches!(ai, Value::Number(_)) { bi } else { ai };
                        return Err(EvaluationError::type_mismatch(&Type::Number, item));
                    };
                    result.push(Value::Number(interpolate_double(*ai, *bi, t)));
                }
                Value::Array(result)
            }
            _ => return Err(EvaluationError::type_mismatch(&type_of(lower), upper)),
        })
    }

    pub(crate) fn serialize_args(&self, serialized: &mut Vec<FeatureValue>) {
        let mut interp = Vec::new();
        match &self.interpolator {
            Interpolator::Exponential(exponential) if exponential.base == 1.0 => {
                interp.push(FeatureValue::String("linear".to_owned()));
            }
            Interpolator::Exponential(exponential) => {
                interp.push(FeatureValue::String("exponential".to_owned()));
                interp.push(FeatureValue::Double(exponential.base));
            }
            Interpolator::CubicBezier(cubic_bezier) => {
                interp.push(FeatureValue::String("cubic-bezier".to_owned()));
                for pt in cubic_bezier.control_points() {
                    interp.push(FeatureValue::Double(pt));
                }
            }
        }
        serialized.push(FeatureValue::Array(interp));
        serialized.push(self.input.serialize());
        for (k, v) in self.stops.iter() {
            serialized.push(FeatureValue::Double(k));
            serialized.push(v.serialize());
        }
    }
}

pub(crate) fn parse_interpolate(
    color_space: ColorSpace,
    value: &Convertible<'_>,
    ctx: &mut ParsingContext,
) -> ParseResult {
    debug_assert!(value.is_array());

    let length = value.array_length();

    if length < 2 {
        ctx.error_str(crate::error::diag_str!("invalid expression", "Expected an interpolation type expression."));
        return None;
    }

    let interp = value.array_member(1);
    if !interp.is_array() || interp.array_length() == 0 {
        ctx.error_str(crate::error::diag_str!("invalid expression", "Expected an interpolation type expression."));
        return None;
    }

    let interp_name = interp.array_member(0).to_string();
    let interpolator: Interpolator = match interp_name.as_deref() {
        Some("linear") => ExponentialInterpolator::new(1.0).into(),
        Some("exponential") => {
            let base = (interp.array_length() >= 2).then(|| interp.array_member(1).to_double()).flatten();
            let Some(base) = base else {
                ctx.error_str_at2(
                    crate::error::diag_str!("invalid expression", "Exponential interpolation requires a numeric base."),
                    1,
                    1,
                );
                return None;
            };
            ExponentialInterpolator::new(base).into()
        }
        Some("cubic-bezier") => {
            let mut pts = [0.0; 4];
            let mut valid = interp.array_length() == 5;
            if valid {
                for (i, slot) in pts.iter_mut().enumerate() {
                    if let Some(v) = interp.array_member(i + 1).to_double()
                        && (0.0..=1.0).contains(&v)
                    {
                        *slot = v;
                    } else {
                        valid = false;
                        break;
                    }
                }
            }
            if !valid {
                ctx.error_str_at(
                    crate::error::diag_str!(
                        "invalid expression",
                        "Cubic bezier interpolation requires four numeric arguments with values between 0 and 1."
                    ),
                    1,
                );
                return None;
            }
            CubicBezierInterpolator::new(pts[0], pts[1], pts[2], pts[3]).into()
        }
        _ => {
            ctx.error_at2(
                crate::error::diag!(
                    "invalid expression",
                    "Unknown interpolation type {}",
                    interp_name.as_deref().unwrap_or("")
                ),
                1,
                0,
            );
            return None;
        }
    };

    if length - 1 < 4 {
        ctx.error_expected_at_least(4, length - 1);
        return None;
    }

    // [interpolation, interp_type, input, 2 * (n pairs)...]
    if !(length - 1).is_multiple_of(2) {
        ctx.error_str(crate::error::diag_str!("invalid argument count", "Expected an even number of arguments."));
        return None;
    }

    let input = ctx.parse(&value.array_member(2), 2, Some(Type::Number), None)?;

    let mut stops = Stops::new();
    let mut output_type = if color_space == ColorSpace::Rgb {
        ctx.expected_non_value()
    } else {
        Some(if ctx.expected() == Some(Type::ColorArray) { Type::ColorArray } else { Type::Color })
    };

    parse_stop_pairs(value, 3, "interpolate", &mut stops, &mut output_type, ctx)?;

    let Some(output_type) = output_type else {
        ctx.error_expected_at_least(4, length - 1);
        return None;
    };

    create_interpolate(output_type, interpolator, color_space, input, stops, ctx)
}

pub(crate) fn create_interpolate(
    ty: Type,
    interpolator: Interpolator,
    color_space: ColorSpace,
    input: Expr,
    stops: Stops,
    ctx: &mut ParsingContext,
) -> ParseResult {
    debug_assert!(color_space == ColorSpace::Rgb || matches!(ty, Type::Color | Type::ColorArray));
    let output = match &ty {
        Type::Number => InterpolateOutput::Number,
        Type::Color => InterpolateOutput::Color,
        Type::NumberArray => InterpolateOutput::NumberArray,
        Type::ColorArray => InterpolateOutput::ColorArray,
        Type::Padding => InterpolateOutput::Padding,
        Type::ProjectionDefinition => InterpolateOutput::ProjectionDefinition,
        Type::VariableAnchorOffsetCollection => InterpolateOutput::VariableAnchorOffsetCollection,
        Type::Array(array_type) if array_type.item_type == Type::Number && array_type.n.is_some() => {
            InterpolateOutput::Array
        }
        _ => {
            ctx.error(crate::error::diag!("type error", "Type {} is not interpolatable.", type_::to_string(&ty)));
            return None;
        }
    };
    Some(Expr::new(Node::Interpolate(Box::new(Interpolate { ty, interpolator, color_space, input, stops, output }))))
}
