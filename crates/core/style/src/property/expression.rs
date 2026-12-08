use std::sync::Arc;

use mln_wire::shared;

use crate::collections::VecSet;
use crate::expression::value::from_expression_values;
use crate::expression::{
    Dependency, EvaluationContext, Expr, GlobalStateMap, Value, ValueConverter, ZoomCurve, collect_global_state_refs,
    collect_host_function_refs, find_zoom_curve_checked,
};
use crate::range::Range;
use crate::wire::SharedExpression;

fn collect_global_state_refs_shared(expression: &Expr) -> Option<Arc<VecSet<String>>> {
    if !expression.has(Dependency::GLOBAL_STATE) {
        return None;
    }
    let mut refs = VecSet::new();
    collect_global_state_refs(expression, &mut refs);
    Some(Arc::new(refs))
}

fn collect_host_function_refs_shared(expression: &Expr) -> Option<Arc<VecSet<String>>> {
    if !expression.has(Dependency::HOST) {
        return None;
    }
    let mut refs = VecSet::new();
    collect_host_function_refs(expression, &mut refs);
    Some(Arc::new(refs))
}

/// A shared expression plus its precomputed constness flags. The zoom curve
/// isn't cached, since it would borrow from the expression:
/// `zoom_curve` finds it each time.
#[derive(Clone, Debug)]
pub struct PropertyExpressionBase {
    expression: Arc<Expr>,
    captured_global_state: Option<Arc<GlobalStateMap>>,
    global_state_refs: Option<Arc<VecSet<String>>>,
    host_function_refs: Option<Arc<VecSet<String>>>,
    /// A legacy function's `default`, for values its expression can't
    /// convert to `T`, such as a string that names no enum value. Held as
    /// a value rather than a `T`, so that only one copy of the code that
    /// clones and sends it is compiled.
    default_value: Option<Value>,
    use_integer_zoom: bool,
    global_state_pinned: bool,
    is_zoom_constant: bool,
    is_feature_constant: bool,
    is_runtime_constant: bool,
}

impl PropertyExpressionBase {
    #[inline(never)]
    pub(crate) fn new(expression: Arc<Expr>) -> Self {
        Self::with_default_value(expression, None)
    }

    #[inline(never)]
    pub(crate) fn with_default_value(expression: Arc<Expr>, default_value: Option<Value>) -> Self {
        let global_state_refs = collect_global_state_refs_shared(expression.as_ref());
        let host_function_refs = collect_host_function_refs_shared(expression.as_ref());
        let is_zoom_constant = !expression.has(Dependency::ZOOM);
        let is_feature_constant = !expression.has(Dependency::FEATURE);
        let is_runtime_constant = !expression.has(
            Dependency::IMAGE | Dependency::GLOBAL_STATE | Dependency::CAMERA | Dependency::HOST | Dependency::TILE,
        );
        PropertyExpressionBase {
            expression,
            captured_global_state: None,
            global_state_refs,
            host_function_refs,
            default_value,
            use_integer_zoom: false,
            global_state_pinned: false,
            is_zoom_constant,
            is_feature_constant,
            is_runtime_constant,
        }
    }

    #[inline(never)]
    pub(crate) fn new_arc(expression: Arc<Expr>, default_value: Option<Value>) -> Arc<Self> {
        Arc::new(Self::with_default_value(expression, default_value))
    }

    #[must_use]
    pub(crate) fn default_value(&self) -> Option<&Value> {
        self.default_value.as_ref()
    }

    #[cfg(target_arch = "wasm32")]
    #[inline(never)]
    pub(crate) fn evaluate_value(&self, context: &EvaluationContext<'_>) -> Option<Value> {
        let effective = self.effective_context(context);
        self.expression.evaluate(&effective).ok()
    }

    #[inline(never)]
    pub(crate) fn evaluate_enum(&self, context: &EvaluationContext<'_>, names: &str, default: u8) -> u8 {
        #[cfg(target_arch = "wasm32")]
        let eval = self.evaluate_value(context).and_then(|v| match &v {
            Value::String(s) => crate::types::parse_enum_u8(s, names),
            _ => None,
        });
        #[cfg(not(target_arch = "wasm32"))]
        let eval = {
            let effective = self.effective_context(context);
            if self.expression.has_type(&crate::expression::Type::String) {
                self.expression.eval_str(&effective).ok().and_then(|s| crate::types::parse_enum_u8(&s, names))
            } else {
                self.expression.evaluate(&effective).ok().and_then(|v| match &v {
                    Value::String(s) => crate::types::parse_enum_u8(s, names),
                    _ => None,
                })
            }
        };
        if let Some(index) = eval {
            return index;
        }
        if let Some(Value::String(s)) = self.default_value.as_ref()
            && let Some(index) = crate::types::parse_enum_u8(s, names)
        {
            return index;
        }
        default
    }

    #[must_use]
    pub fn is_zoom_constant(&self) -> bool {
        self.is_zoom_constant
    }

    #[must_use]
    pub fn is_feature_constant(&self) -> bool {
        self.is_feature_constant
    }

    #[must_use]
    pub(crate) fn is_runtime_constant(&self) -> bool {
        self.is_runtime_constant
    }

    #[must_use]
    pub fn interpolation_factor(&self, input_levels: Range<f64>, input_value: f64) -> f32 {
        match self.zoom_curve() {
            None => {
                debug_assert!(false);
                0.0
            }
            Some(ZoomCurve::Interpolate(z)) => z.interpolation_factor(input_levels, input_value) as f32,
            Some(ZoomCurve::Step(_)) => 0.0,
        }
    }

    #[must_use]
    pub fn covering_stops(&self, lower: f64, upper: f64) -> Range<f64> {
        match self.zoom_curve() {
            None => {
                debug_assert!(false);
                Range::new(0.0, 0.0)
            }
            Some(ZoomCurve::Interpolate(z)) => z.covering_stops(lower, upper),
            Some(ZoomCurve::Step(z)) => z.covering_stops(lower, upper),
        }
    }

    /// The zooms of the stops of the expression's zoom curve, in order:
    /// between them, it moves only one way from one stop's value to the
    /// next's. Empty if it has no zoom curve.
    #[must_use]
    pub fn zoom_stops(&self) -> Vec<f64> {
        match self.zoom_curve() {
            None => Vec::new(),
            Some(ZoomCurve::Interpolate(curve)) => curve.stop_inputs().collect(),
            Some(ZoomCurve::Step(curve)) => curve.stop_inputs().collect(),
        }
    }

    #[must_use]
    pub fn expression(&self) -> &Expr {
        self.expression.as_ref()
    }

    /// The expression, as the `Arc` that values of the property share.
    #[must_use]
    pub fn shared_expression(&self) -> &Arc<Expr> {
        &self.expression
    }

    #[must_use]
    pub fn use_integer_zoom(&self) -> bool {
        self.use_integer_zoom
    }

    pub(crate) fn set_use_integer_zoom(&mut self, value: bool) {
        self.use_integer_zoom = value;
    }

    /// Capture a snapshot of the style's global state so that later
    /// evaluations (e.g. per-feature evaluation during tile layout or in
    /// paint property binders) can resolve `global-state` expressions without
    /// explicit plumbing. Only retained if the expression actually depends on
    /// it.
    pub fn capture_global_state(&mut self, global_state: Option<Arc<GlobalStateMap>>) {
        if self.expression.has(Dependency::GLOBAL_STATE) && !self.global_state_pinned {
            self.captured_global_state = global_state;
        }
    }

    /// Evaluate `global-state` with this snapshot even when the evaluation
    /// context carries a state of its own, so a value shown before a global
    /// state change keeps its look while it transitions out. The first pin
    /// wins: a value already showing an older state keeps showing it.
    pub(crate) fn pin_global_state(&mut self, global_state: Arc<GlobalStateMap>) {
        if self.global_state_pinned {
            return;
        }
        self.captured_global_state = Some(global_state);
        self.global_state_pinned = true;
    }

    #[must_use]
    pub(crate) fn captured_global_state(&self) -> Option<&Arc<GlobalStateMap>> {
        self.captured_global_state.as_ref()
    }

    /// None if the expression does not reference the global state.
    #[must_use]
    pub(crate) fn global_state_refs(&self) -> Option<&VecSet<String>> {
        self.global_state_refs.as_deref()
    }

    /// None if the expression does not call any host-dependent function.
    #[must_use]
    pub(crate) fn host_function_refs(&self) -> Option<&VecSet<String>> {
        self.host_function_refs.as_deref()
    }

    #[must_use]
    pub fn dependencies(&self) -> Dependency {
        self.expression.dependencies()
    }

    /// Resolves `global_state` onto `context` once (shared across every `T`).
    #[inline(never)]
    pub(crate) fn effective_context<'a>(&'a self, context: &EvaluationContext<'a>) -> EvaluationContext<'a> {
        match &self.captured_global_state {
            Some(captured) if self.global_state_pinned || context.global_state.is_none() => {
                context.with_global_state(Some(captured.as_ref()))
            }
            _ => *context,
        }
    }

    /// The expression's zoom curve (recomputed, see the struct comment).
    #[must_use]
    pub(crate) fn zoom_curve(&self) -> Option<ZoomCurve<'_>> {
        find_zoom_curve_checked(self.expression.as_ref())
    }
}

/// Crosses as the expression (shared, see wire.rs)
/// and what was set on it; the flags are derived from the expression again.
///
/// Not inlined: every `PropertyExpression<T>`, `PropertyValue<T>` and
/// `Evaluated<T>` reads and writes one, so inlined it would compile once per
/// value type.
impl mln_wire::Wire for PropertyExpressionBase {
    #[inline(never)]
    fn write(&self, w: &mut mln_wire::Writer<'_>) {
        shared::write::<SharedExpression>(&self.expression, w);
        self.captured_global_state.write(w);
        self.use_integer_zoom.write(w);
        self.global_state_pinned.write(w);
        self.default_value.write(w);
    }

    #[inline(never)]
    fn read(r: &mut mln_wire::Reader<'_>) -> Option<Self> {
        let mut base = PropertyExpressionBase::new(shared::read::<SharedExpression>(r)?);
        base.captured_global_state = mln_wire::Wire::read(r)?;
        base.use_integer_zoom = mln_wire::Wire::read(r)?;
        base.global_state_pinned = mln_wire::Wire::read(r)?;
        base.default_value = mln_wire::Wire::read(r)?;
        Some(base)
    }
}

#[inline(never)]
pub(crate) fn read_expression_arc(r: &mut mln_wire::Reader<'_>) -> Option<Arc<PropertyExpressionBase>> {
    <PropertyExpressionBase as mln_wire::Wire>::read(r).map(Arc::new)
}

#[inline(never)]
fn eq_expression_arc(a: &Arc<PropertyExpressionBase>, b: &Arc<PropertyExpressionBase>) -> bool {
    Arc::ptr_eq(a, b) || a.expression == b.expression
}

#[inline(never)]
fn with_default_arc(
    mut base: Arc<PropertyExpressionBase>,
    default_value: Option<Value>,
) -> Arc<PropertyExpressionBase> {
    Arc::make_mut(&mut base).default_value = default_value;
    base
}

#[derive(Debug)]
struct SharedExprBase(Arc<PropertyExpressionBase>);

impl Clone for SharedExprBase {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn clone(&self) -> Self {
        SharedExprBase(Arc::clone(&self.0))
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for SharedExprBase {
    #[inline(never)]
    fn drop(&mut self) {
        // Outlined so structs with dozens of `PropertyValue<T>` fields call one
        // shared helper per field instead of inlining `Arc::drop` each time.
    }
}

#[derive(Debug)]
pub struct PropertyExpression<T> {
    base: SharedExprBase,
    output: std::marker::PhantomData<fn() -> T>,
}

impl<T> Clone for PropertyExpression<T> {
    fn clone(&self) -> Self {
        PropertyExpression { base: self.base.clone(), output: std::marker::PhantomData }
    }
}

impl<T> mln_wire::Wire for PropertyExpression<T> {
    fn write(&self, w: &mut mln_wire::Writer<'_>) {
        self.base.0.write(w);
    }

    fn read(r: &mut mln_wire::Reader<'_>) -> Option<Self> {
        read_expression_arc(r).map(PropertyExpression::from_arc)
    }
}

impl<T> std::ops::Deref for PropertyExpression<T> {
    type Target = PropertyExpressionBase;
    fn deref(&self) -> &PropertyExpressionBase {
        &self.base.0
    }
}

impl<T> std::ops::DerefMut for PropertyExpression<T> {
    fn deref_mut(&mut self) -> &mut PropertyExpressionBase {
        Arc::make_mut(&mut self.base.0)
    }
}

impl<T> PropertyExpression<T> {
    #[must_use]
    pub fn new(expression: Arc<Expr>) -> Self {
        PropertyExpression::from_arc(PropertyExpressionBase::new_arc(expression, None))
    }

    #[must_use]
    pub fn from_expr(expression: Expr) -> Self {
        PropertyExpression::new(Arc::new(expression))
    }

    /// Wraps a shared `PropertyExpressionBase` with output type `T`.
    #[doc(hidden)]
    #[must_use]
    pub fn from_arc(base: Arc<PropertyExpressionBase>) -> Self {
        PropertyExpression { base: SharedExprBase(base), output: std::marker::PhantomData }
    }

    #[doc(hidden)]
    #[must_use]
    pub fn as_arc(&self) -> &Arc<PropertyExpressionBase> {
        &self.base.0
    }

    /// Evaluates to `default_value` where the expression fails or its value
    /// doesn't convert to `T`, rather than to the property's default.
    #[must_use]
    pub fn with_default(self, default_value: Option<T>) -> Self
    where
        T: ValueConverter,
    {
        PropertyExpression {
            base: SharedExprBase(with_default_arc(
                Arc::clone(&self.base.0),
                default_value.map(|d| d.to_expression_value()),
            )),
            output: std::marker::PhantomData,
        }
    }
}

impl<T: Clone + ValueConverter> PropertyExpression<T> {
    pub fn evaluate(&self, context: &EvaluationContext<'_>, final_default_value: T) -> T {
        T::evaluate_property(&self.base.0, context, final_default_value)
    }

    pub(crate) fn possible_outputs(&self) -> Vec<Option<T>> {
        from_expression_values::<T>(&self.base.0.expression.possible_outputs())
    }
}

impl<T> PartialEq for PropertyExpression<T> {
    fn eq(&self, other: &Self) -> bool {
        eq_expression_arc(&self.base.0, &other.base.0)
    }
}

#[cfg(test)]
#[path = "expression_test.rs"]
mod tests;
