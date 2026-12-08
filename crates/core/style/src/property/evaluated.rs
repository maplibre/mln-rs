//! A property's value for a frame: what is left of it once the zoom, the
//! global state and the time are known.

use std::sync::Arc;

use crate::collections::VecSet;
use crate::expression::{Dependency, EvaluationContext, ValueConverter};
use crate::interpolate::Interpolate;
use crate::property::evaluation::PropertyEvaluationParameters;
use crate::property::expression::{PropertyExpression, PropertyExpressionBase, read_expression_arc};
use crate::property::value::PropertyValue;

/// A value that fades from one image or dash array to the next while the
/// zoom crosses an integer.
#[derive(Clone, Debug, Default, PartialEq, mln_wire::Wire)]
pub struct Faded<T> {
    pub from: T,
    pub to: T,
}

/// How a property's value evaluates for a frame, with a default for an
/// undefined value or an expression that gives no value: one of
/// [`Evaluated::plain`], [`Evaluated::integer_zoom`],
/// [`Evaluated::cross_faded`] and [`Evaluated::cross_faded_per_feature`].
///
/// A function rather than an enum, so that only the value types that cross-fade
/// compile the cross-fade code.
pub type Evaluation<T> = fn(&PropertyValue<T>, &PropertyEvaluationParameters, T) -> Evaluated<T>;

/// A property's value for a frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Evaluated<T> {
    /// The same for every feature.
    Constant(T),
    /// The same for every feature, fading between two values.
    CrossFaded(Faded<T>),
    /// Different for each feature: the expression evaluates for each, with
    /// `default` where it gives no value.
    PerFeature { expression: PropertyExpression<T>, default: T },
}

#[inline(never)]
fn write_per_feature_base(base: &PropertyExpressionBase, w: &mut mln_wire::Writer<'_>) {
    mln_wire::Wire::write(base, w);
}

impl<T: mln_wire::Wire> Evaluated<T> {
    /// Reads an `Evaluated<T>` into `self` if decoding succeeds, avoiding
    /// `mln_wire::read_into` monomorphizations in `#[derive(PropertySet)]`.
    #[doc(hidden)]
    #[inline(never)]
    pub fn read_into_wire(&mut self, r: &mut mln_wire::Reader<'_>) {
        if let Some(value) = <Self as mln_wire::Wire>::read(r) {
            *self = value;
        }
    }

    /// Reads a constant `T` directly into `Evaluated::Constant(v)`, avoiding
    /// repeating the match in `#[derive(PropertySet)]`.
    #[doc(hidden)]
    #[inline(never)]
    pub fn read_constant_into_wire(&mut self, r: &mut mln_wire::Reader<'_>) {
        if let Evaluated::Constant(v) = self {
            mln_wire::read_into(v, r);
        }
    }
}

impl<T: mln_wire::Wire> mln_wire::Wire for Evaluated<T> {
    #[inline(never)]
    fn write(&self, w: &mut mln_wire::Writer<'_>) {
        match self {
            Evaluated::Constant(v) => {
                mln_wire::write_tag(w, 0);
                v.write(w);
            }
            Evaluated::CrossFaded(faded) => {
                mln_wire::write_tag(w, 1);
                faded.from.write(w);
                faded.to.write(w);
            }
            Evaluated::PerFeature { expression, default } => {
                mln_wire::write_tag(w, 2);
                default.write(w);
                write_per_feature_base(expression, w);
            }
        }
    }

    #[inline(never)]
    fn read(r: &mut mln_wire::Reader<'_>) -> Option<Self> {
        let tag = r.tag()?;
        if tag > 2 {
            return r.fail_tag();
        }
        let first = T::read(r)?;
        match tag {
            0 => Some(Evaluated::Constant(first)),
            1 => Some(Evaluated::CrossFaded(Faded { from: first, to: T::read(r)? })),
            _ => Some(Evaluated::PerFeature {
                expression: PropertyExpression::from_arc(read_expression_arc(r)?),
                default: first,
            }),
        }
    }
}

impl<T: Default> Default for Evaluated<T> {
    fn default() -> Self {
        Evaluated::Constant(T::default())
    }
}

#[inline(never)]
fn needs_per_feature(deps: Dependency, parameters: &PropertyEvaluationParameters) -> bool {
    deps.intersects(Dependency::FEATURE | Dependency::IMAGE | Dependency::ELEVATION)
        || (deps.intersects(Dependency::TILE) && parameters.canonical.is_none())
}

#[inline(never)]
fn eval_context(parameters: &PropertyEvaluationParameters, z: f64) -> EvaluationContext<'_> {
    EvaluationContext::new(z)
        .with_global_state(parameters.global_state.as_deref())
        .with_camera(parameters.camera)
        .with_canonical_tile_id(parameters.canonical.as_ref())
}

#[inline(never)]
fn prepare_per_feature_arc(
    base: &Arc<PropertyExpressionBase>,
    parameters: &PropertyEvaluationParameters,
    integer_zoom: bool,
) -> Arc<PropertyExpressionBase> {
    let mut cloned = Arc::clone(base);
    let inner = Arc::make_mut(&mut cloned);
    inner.set_use_integer_zoom(integer_zoom);
    inner.capture_global_state(parameters.global_state.clone());
    cloned
}

enum EvalPlan {
    PerFeature(Arc<PropertyExpressionBase>),
    AtZoom(f64),
}

#[inline(never)]
fn plan_eval(
    base: &Arc<PropertyExpressionBase>,
    parameters: &PropertyEvaluationParameters,
    integer_zoom: bool,
) -> EvalPlan {
    if needs_per_feature(base.dependencies(), parameters) {
        return EvalPlan::PerFeature(prepare_per_feature_arc(base, parameters, integer_zoom));
    }
    let z = if integer_zoom { parameters.z.floor() } else { parameters.z };
    EvalPlan::AtZoom(z)
}

#[cfg(target_arch = "wasm32")]
enum EvalStep {
    PerFeature(Arc<PropertyExpressionBase>),
    Value(Option<crate::expression::Value>),
}

#[cfg(target_arch = "wasm32")]
#[inline(never)]
fn plan_eval_value(
    base: &Arc<PropertyExpressionBase>,
    parameters: &PropertyEvaluationParameters,
    integer_zoom: bool,
) -> EvalStep {
    match plan_eval(base, parameters, integer_zoom) {
        EvalPlan::PerFeature(base) => EvalStep::PerFeature(base),
        EvalPlan::AtZoom(z) => EvalStep::Value(base.evaluate_value(&eval_context(parameters, z))),
    }
}

enum EnumEvaluated {
    Constant(u8),
    PerFeature(Arc<PropertyExpressionBase>),
}

#[inline(never)]
fn eval_enum_property(
    value: crate::property::table::EnumValueRef<'_>,
    names: &'static str,
    parameters: &PropertyEvaluationParameters,
    default: u8,
    integer_zoom: bool,
) -> EnumEvaluated {
    let base = match value {
        crate::property::table::EnumValueRef::Undefined => return EnumEvaluated::Constant(default),
        crate::property::table::EnumValueRef::Constant(v) => return EnumEvaluated::Constant(v),
        crate::property::table::EnumValueRef::Expression(base) => base,
    };
    match plan_eval(base, parameters, integer_zoom) {
        EvalPlan::PerFeature(base) => EnumEvaluated::PerFeature(base),
        EvalPlan::AtZoom(z) => {
            EnumEvaluated::Constant(base.evaluate_enum(&eval_context(parameters, z), names, default))
        }
    }
}

#[inline(never)]
fn eval_enum_evaluated(
    expr: Option<&PropertyExpressionBase>,
    context: &EvaluationContext<'_>,
    names: &'static str,
    uniform: u8,
) -> u8 {
    match expr {
        Some(base) => base.evaluate_enum(context, names, uniform),
        None => uniform,
    }
}

#[inline(never)]
fn cross_fade_from_z(parameters: &PropertyEvaluationParameters) -> f64 {
    let z = parameters.z;
    if z > parameters.zoom_history.last_integer_zoom { z - 1.0 } else { z + 1.0 }
}

#[inline(never)]
fn needs_cross_faded_per_feature(base: &PropertyExpressionBase) -> bool {
    !base.is_feature_constant() || !base.is_runtime_constant()
}

#[inline(never)]
fn needs_cross_faded_or_per_feature(base: &PropertyExpressionBase, parameters: &PropertyEvaluationParameters) -> bool {
    !base.is_feature_constant() || (base.dependencies().intersects(Dependency::TILE) && parameters.canonical.is_none())
}

#[inline(never)]
fn floor_zoom_context(parameters: &PropertyEvaluationParameters) -> EvaluationContext<'_> {
    EvaluationContext::new(parameters.z.floor())
        .with_camera(parameters.camera)
        .with_canonical_tile_id(parameters.canonical.as_ref())
}

impl<T: Clone + Default + ValueConverter> Evaluated<T> {
    fn from_enum_eval(evaluated: EnumEvaluated, default: T) -> Self {
        match evaluated {
            EnumEvaluated::Constant(idx) => Evaluated::Constant(T::from_enum_u8(idx).unwrap_or(default)),
            EnumEvaluated::PerFeature(base) => {
                Evaluated::PerFeature { expression: PropertyExpression::from_arc(base), default }
            }
        }
    }

    /// To one value for every feature, or for a data-driven property, to an
    /// expression for each feature when the value reads the feature or the
    /// elevation, which differs across each feature's extrusion.
    pub fn plain(value: &PropertyValue<T>, parameters: &PropertyEvaluationParameters, default: T) -> Self {
        if let Some(names) = T::ENUM_NAMES {
            let evaluated = eval_enum_property(value.as_enum_ref(), names, parameters, default.to_enum_u8(), false);
            Self::from_enum_eval(evaluated, default)
        } else {
            Self::uniform_or_per_feature(value, parameters, default, false)
        }
    }

    /// As [`Evaluated::plain`], at the integer zoom below.
    pub fn integer_zoom(value: &PropertyValue<T>, parameters: &PropertyEvaluationParameters, default: T) -> Self {
        if let Some(names) = T::ENUM_NAMES {
            let evaluated = eval_enum_property(value.as_enum_ref(), names, parameters, default.to_enum_u8(), true);
            Self::from_enum_eval(evaluated, default)
        } else {
            Self::uniform_or_per_feature(value, parameters, default, true)
        }
    }

    #[inline(never)]
    fn uniform_or_per_feature(
        value: &PropertyValue<T>,
        parameters: &PropertyEvaluationParameters,
        default: T,
        integer_zoom: bool,
    ) -> Self {
        let expression = match value {
            PropertyValue::Undefined => return Evaluated::Constant(default),
            PropertyValue::Constant(constant) => return Evaluated::Constant(constant.clone()),
            PropertyValue::Expression(expression) => expression,
        };
        #[cfg(target_arch = "wasm32")]
        match plan_eval_value(expression.as_arc(), parameters, integer_zoom) {
            EvalStep::PerFeature(base) => {
                Evaluated::PerFeature { expression: PropertyExpression::from_arc(base), default }
            }
            EvalStep::Value(val) => {
                let resolved = val
                    .as_ref()
                    .and_then(T::from_expression_value)
                    .or_else(|| expression.default_value().and_then(T::from_expression_value))
                    .unwrap_or(default);
                Evaluated::Constant(resolved)
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        match plan_eval(expression.as_arc(), parameters, integer_zoom) {
            EvalPlan::PerFeature(base) => {
                Evaluated::PerFeature { expression: PropertyExpression::from_arc(base), default }
            }
            EvalPlan::AtZoom(z) => {
                let value = expression.evaluate(&eval_context(parameters, z), default);
                Evaluated::Constant(value)
            }
        }
    }

    /// To the values at two zooms to fade between: `line-dasharray` and
    /// `background-pattern`.
    #[inline(never)]
    pub fn cross_faded(value: &PropertyValue<T>, parameters: &PropertyEvaluationParameters, default: T) -> Self {
        let expression = match value {
            PropertyValue::Undefined => return Evaluated::CrossFaded(Faded { from: default.clone(), to: default }),
            PropertyValue::Constant(constant) => {
                return Evaluated::CrossFaded(Faded { from: constant.clone(), to: constant.clone() });
            }
            PropertyValue::Expression(expression) => expression,
        };
        let from_z = cross_fade_from_z(parameters);
        let from = expression.evaluate(&eval_context(parameters, from_z), T::default());
        let to = expression.evaluate(&eval_context(parameters, parameters.z), T::default());
        Evaluated::CrossFaded(Faded { from, to })
    }

    /// As [`Evaluated::cross_faded`], or to an expression for each feature when
    /// the value reads the feature or the images: the patterns.
    #[inline(never)]
    pub fn cross_faded_per_feature(
        value: &PropertyValue<T>,
        parameters: &PropertyEvaluationParameters,
        default: T,
    ) -> Self {
        let value = match value {
            PropertyValue::Undefined => default,
            PropertyValue::Constant(constant) => constant.clone(),
            PropertyValue::Expression(expression) => {
                if needs_cross_faded_per_feature(expression) {
                    return Self::per_feature(expression, parameters, false, default);
                }
                expression.evaluate(&floor_zoom_context(parameters), T::default())
            }
        };
        Evaluated::CrossFaded(Faded { from: value.clone(), to: value })
    }

    /// As [`Evaluated::cross_faded`], or to an expression for each feature
    /// when the value reads the feature: `line-dasharray`.
    pub fn cross_faded_or_per_feature(
        value: &PropertyValue<T>,
        parameters: &PropertyEvaluationParameters,
        default: T,
    ) -> Self {
        if let PropertyValue::Expression(expression) = value
            && needs_cross_faded_or_per_feature(expression, parameters)
        {
            return Self::per_feature(expression, parameters, false, default);
        }
        Self::cross_faded(value, parameters, default)
    }

    fn per_feature(
        expression: &PropertyExpression<T>,
        parameters: &PropertyEvaluationParameters,
        integer_zoom: bool,
        default: T,
    ) -> Self {
        let base = prepare_per_feature_arc(expression.as_arc(), parameters, integer_zoom);
        Evaluated::PerFeature { expression: PropertyExpression::from_arc(base), default }
    }
}

impl<T> Evaluated<T> {
    #[must_use]
    pub fn is_constant(&self) -> bool {
        !matches!(self, Evaluated::PerFeature { .. })
    }

    /// The value for every feature: the constant, the faded-to value, or for
    /// a value that differs by feature, the default.
    #[must_use]
    pub fn uniform(&self) -> &T {
        match self {
            Evaluated::Constant(value) => value,
            Evaluated::CrossFaded(faded) => &faded.to,
            Evaluated::PerFeature { default, .. } => default,
        }
    }

    /// The value, if it is the same for every feature and doesn't fade.
    #[must_use]
    pub fn constant(&self) -> Option<T>
    where
        T: Clone,
    {
        match self {
            Evaluated::Constant(value) => Some(value.clone()),
            Evaluated::CrossFaded(_) | Evaluated::PerFeature { .. } => None,
        }
    }

    /// The value if it is the same for every feature and doesn't fade, or
    /// `default`.
    #[must_use]
    pub fn constant_or(&self, default: &T) -> T
    where
        T: Clone,
    {
        self.constant().unwrap_or_else(|| default.clone())
    }

    /// The values to fade between for every feature: the same value twice
    /// for a constant, or for a value that differs by feature, the default
    /// twice.
    #[must_use]
    pub fn faded(&self) -> Faded<&T> {
        match self {
            Evaluated::Constant(value) | Evaluated::PerFeature { default: value, .. } => {
                Faded { from: value, to: value }
            }
            Evaluated::CrossFaded(faded) => Faded { from: &faded.from, to: &faded.to },
        }
    }

    /// The expression of a value that differs by feature.
    #[must_use]
    pub fn expression(&self) -> Option<&PropertyExpression<T>> {
        match self {
            Evaluated::PerFeature { expression, .. } => Some(expression),
            Evaluated::Constant(_) | Evaluated::CrossFaded(_) => None,
        }
    }

    /// Type-erased expression base for a value that differs by feature.
    #[doc(hidden)]
    #[must_use]
    pub fn expression_base(&self) -> Option<&PropertyExpressionBase> {
        match self {
            Evaluated::PerFeature { expression, .. } => Some(expression),
            Evaluated::Constant(_) | Evaluated::CrossFaded(_) => None,
        }
    }

    #[must_use]
    pub fn dependencies(&self) -> Dependency {
        self.expression().map_or(Dependency::NONE, |expression| expression.dependencies())
    }

    #[must_use]
    pub fn global_state_refs(&self) -> Option<&VecSet<String>> {
        let expression = self.expression()?;
        expression.global_state_refs()
    }

    #[must_use]
    pub fn host_function_refs(&self) -> Option<&VecSet<String>> {
        let expression = self.expression()?;
        expression.host_function_refs()
    }
}

impl<T: Clone + ValueConverter> Evaluated<T> {
    /// The value for the feature in `context`.
    #[must_use]
    pub fn evaluate(&self, context: &EvaluationContext<'_>) -> T {
        if let Some(names) = T::ENUM_NAMES {
            let uniform = self.uniform();
            let idx = eval_enum_evaluated(self.expression_base(), context, names, uniform.to_enum_u8());
            return T::from_enum_u8(idx).unwrap_or_else(|| uniform.clone());
        }
        self.evaluate_non_enum(context)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn evaluate_non_enum(&self, context: &EvaluationContext<'_>) -> T {
        match self {
            Evaluated::Constant(value) => value.clone(),
            Evaluated::CrossFaded(faded) => faded.to.clone(),
            Evaluated::PerFeature { expression, default } => expression.evaluate(context, default.clone()),
        }
    }

    /// The values to fade between for the feature in `context`: for an
    /// expression that reads the zoom, its values at the integer zooms
    /// around the context's.
    #[must_use]
    pub fn evaluate_faded(&self, context: &EvaluationContext<'_>) -> Faded<T> {
        match self {
            Evaluated::Constant(value) => Faded { from: value.clone(), to: value.clone() },
            Evaluated::CrossFaded(faded) => faded.clone(),
            Evaluated::PerFeature { expression, default } => {
                if expression.is_zoom_constant() {
                    let value = expression.evaluate(context, default.clone());
                    Faded { from: value.clone(), to: value }
                } else {
                    let zoom = context.zoom.unwrap_or_default().floor();
                    let from =
                        expression.evaluate(&EvaluationContext { zoom: Some(zoom), ..*context }, default.clone());
                    let to =
                        expression.evaluate(&EvaluationContext { zoom: Some(zoom + 1.0), ..*context }, default.clone());
                    Faded { from, to }
                }
            }
        }
    }
}

/// Interpolates two constants. Anything else, including a cross-fade, keeps
/// the value transitioned from until the transition ends.
impl<T: Clone + Interpolate> Interpolate for Evaluated<T> {
    fn interpolate(&self, to: &Self, t: f64) -> Self {
        match (self, to) {
            (Evaluated::Constant(a), Evaluated::Constant(b)) => Evaluated::Constant(a.interpolate(b, t)),
            _ => self.clone(),
        }
    }
}
