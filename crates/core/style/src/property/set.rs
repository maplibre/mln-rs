//! The values a property holds on its way from the style to the screen.
//!
//! [`TransitionableValue`] is a value as the style sets it,
//! [`TransitioningValue`] is one moving from an earlier value, and
//! [`Evaluated`] is one evaluated at a zoom. A property set's struct holds
//! these through `property::stage`, and `derive(PropertySet)` writes the code
//! that moves it between them.

use std::fmt::Debug;
use std::time::Duration;

use crate::collections::VecSet;
use crate::constants::DEFAULT_STYLE_TRANSITION_EASE;
use crate::expression::{
    CubicBezierInterpolator, Dependency, global_state_refs_intersect, host_function_refs_intersect,
};
use crate::interpolate::Interpolate;
use crate::property::evaluated::{Evaluated, Evaluation};
use crate::property::evaluation::PropertyEvaluationParameters;
use crate::property::transition::{GlobalStateChange, PropertyTransition, TransitionParameters};
use crate::property::value::StyleValue;
use crate::time::Instant;
use crate::unitbezier::UnitBezier;

/// A value, and the values it transitions from.
#[derive(Clone, Debug, Default)]
pub struct TransitioningValue<V> {
    /// The value transitioned from, along with its timing and easing, until
    /// the transition ends: evaluating after that drops it. Kept behind `Box`
    /// so non-transitioning properties don't carry timing fields.
    prior: Option<Box<Prior<V>>>,
    value: V,
}

/// Timing and easing of a running transition (non-generic so every property
/// type shares its setup and progress calculation).
#[derive(Clone, Debug)]
struct TransitionTiming {
    easing: UnitBezier,
    /// When the transition from `prior` was set up; `None` without a clock,
    /// where it has already ended.
    start: Option<Instant>,
    /// How long after `start` the transition begins.
    delay: Duration,
    /// How long it lasts once it has begun.
    duration: Duration,
}

impl TransitionTiming {
    /// The timing of `transition`, eased by `easing` or
    /// [`DEFAULT_STYLE_TRANSITION_EASE`], or `None` when it sets no timing.
    #[inline(never)]
    fn new(
        transition: &PropertyTransition,
        easing: Option<CubicBezierInterpolator>,
        now: Option<Instant>,
    ) -> Option<Self> {
        transition.is_defined().then(|| {
            let easing = easing.map_or_else(
                || {
                    let [x1, y1, x2, y2] = DEFAULT_STYLE_TRANSITION_EASE;
                    UnitBezier::new(x1, y1, x2, y2)
                },
                |easing| easing.bezier,
            );
            TransitionTiming {
                easing,
                start: now,
                delay: transition.delay.unwrap_or_default(),
                duration: transition.duration.unwrap_or_default(),
            }
        })
    }

    #[inline(never)]
    fn progress(&self, now: Option<Instant>, refs: ValueRefs<'_>) -> PriorProgress {
        let is_data_driven = match refs {
            ValueRefs::Expression(base) => crate::property::value::expr_is_data_driven(base),
            ValueRefs::None | ValueRefs::ColorRamp(_) => false,
        };
        if is_data_driven {
            return PriorProgress::Ended;
        }
        let (Some(now), Some(start)) = (now, self.start) else {
            return PriorProgress::Ended;
        };
        let Some(running) = now.saturating_duration_since(start).checked_sub(self.delay) else {
            return PriorProgress::Delayed;
        };
        if running < self.duration {
            PriorProgress::Interpolate(self.easing.solve(running.div_duration_f64(self.duration), 1e-6))
        } else {
            PriorProgress::Ended
        }
    }
}

/// The value a transition comes from, and how and when it eases from it.
#[derive(Clone, Debug)]
struct Prior<V> {
    value: TransitioningValue<V>,
    timing: TransitionTiming,
}

/// Type-erased, vtable-free reference to whatever expression or color ramp a
/// [`StyleValue`] holds, for dependency and reference collection.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub enum ValueRefs<'a> {
    None,
    Expression(&'a crate::property::expression::PropertyExpressionBase),
    ColorRamp(&'a crate::property::color_ramp::ColorRampPropertyValue),
}

impl ValueRefs<'_> {
    #[inline(never)]
    #[must_use]
    pub fn dependencies(self) -> Dependency {
        match self {
            ValueRefs::None => Dependency::NONE,
            ValueRefs::Expression(base) => base.dependencies(),
            ValueRefs::ColorRamp(ramp) => ramp.dependencies(),
        }
    }

    #[inline(never)]
    pub fn extend_refs(self, refs: &mut VecSet<String>, host: bool) {
        let add = match (self, host) {
            (ValueRefs::None, _) => None,
            (ValueRefs::Expression(base), false) => base.global_state_refs(),
            (ValueRefs::Expression(base), true) => base.host_function_refs(),
            (ValueRefs::ColorRamp(ramp), false) => ramp.global_state_refs(),
            (ValueRefs::ColorRamp(ramp), true) => ramp.host_function_refs(),
        };
        extend_refs(refs, add);
    }
}

/// Adds every string in `add` to `refs`. Outlined so `#[derive(PropertySet)]`
/// calls one helper per field instead of duplicating the loop for each
/// property.
#[inline(never)]
pub fn extend_refs(refs: &mut VecSet<String>, add: Option<&VecSet<String>>) {
    if let Some(add) = add {
        for item in add {
            refs.insert(item.clone());
        }
    }
}

#[doc(hidden)]
#[inline(never)]
pub fn expr_dependencies(base: Option<&crate::property::expression::PropertyExpressionBase>) -> Dependency {
    base.map_or(Dependency::NONE, crate::property::expression::PropertyExpressionBase::dependencies)
}

#[doc(hidden)]
#[inline(never)]
pub fn extend_expr_refs(
    refs: &mut VecSet<String>,
    base: Option<&crate::property::expression::PropertyExpressionBase>,
    host: bool,
) {
    if let Some(base) = base {
        extend_refs(refs, if host { base.host_function_refs() } else { base.global_state_refs() });
    }
}

/// Progress of a running transition.
enum PriorProgress {
    Ended,
    Delayed,
    Interpolate(f64),
}

#[inline(never)]
fn needs_evaluate(refs: ValueRefs<'_>, has_transition: bool, parameters: &PropertyEvaluationParameters) -> bool {
    if parameters.layer_changed || parameters.has_crossfade || has_transition {
        return true;
    }
    let (dependencies, host_refs, gs_refs) = match refs {
        ValueRefs::None => return false,
        ValueRefs::Expression(base) => (base.dependencies(), base.host_function_refs(), base.global_state_refs()),
        ValueRefs::ColorRamp(ramp) => (ramp.dependencies(), ramp.host_function_refs(), ramp.global_state_refs()),
    };
    (parameters.zoom_changed && dependencies.intersects(Dependency::ZOOM))
        || (parameters.camera_changed && dependencies.intersects(Dependency::CAMERA))
        || (parameters.host_changed
            && dependencies.intersects(Dependency::HOST)
            && host_function_refs_intersect(host_refs, parameters.invalidated_host_functions.as_deref()))
        || (parameters.global_state_changed
            && dependencies.intersects(Dependency::GLOBAL_STATE)
            && global_state_refs_intersect(gs_refs, parameters.changed_global_state_keys.as_deref()))
}

#[inline(never)]
fn transition_timing(options: &PropertyTransition, params: &TransitionParameters) -> Option<TransitionTiming> {
    TransitionTiming::new(&options.merged(&params.transition), params.easing, params.now)
}

#[inline(never)]
fn keep_prior_on_global_state(refs: ValueRefs<'_>, is_image: bool, params: &TransitionParameters) -> bool {
    let Some(change) = &params.global_state_change else {
        return false;
    };
    change.state_only
        && !match refs {
            ValueRefs::Expression(base) => crate::property::value::expr_transitions_on_global_state_change(
                base,
                is_image,
                Some(&change.changed_keys),
            ),
            ValueRefs::None | ValueRefs::ColorRamp(_) => false,
        }
}

/// Outlined `Default::default()` helper for property sets so `LayerStyle::new`,
/// `copy_without_paint`, and `Wire::read` share one instance per set.
#[doc(hidden)]
#[cfg_attr(target_arch = "wasm32", inline(never))]
#[must_use]
pub fn default_set<T: Default>() -> T {
    T::default()
}

/// Outlined `Clone::clone()` helper for property sets.
#[doc(hidden)]
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub fn clone_set<T: Clone>(value: &T) -> T {
    value.clone()
}

impl<V: StyleValue> TransitioningValue<V> {
    #[must_use]
    pub fn new(value: V) -> Self {
        TransitioningValue { prior: None, value }
    }

    /// A transition from `prior` that starts at `now`, or one that has
    /// already ended for `None`, eased by `easing` or
    /// [`DEFAULT_STYLE_TRANSITION_EASE`].
    #[cfg(test)]
    pub(crate) fn with_prior(
        value: V,
        prior: TransitioningValue<V>,
        transition: &PropertyTransition,
        easing: Option<CubicBezierInterpolator>,
        now: Option<Instant>,
    ) -> Self {
        let prior =
            TransitionTiming::new(transition, easing, now).map(|timing| Box::new(Prior { value: prior, timing }));
        TransitioningValue { prior, value }
    }

    /// The value at `parameters.now`, as `evaluation` says, with `default`
    /// for an undefined value. A transition that has ended, or that ends in
    /// a data-driven value, drops the value it came from.
    ///
    /// Not inlined: the property sets call these once
    /// per property, so inlining copies them into every call.
    #[inline(never)]
    pub fn evaluate(
        &mut self,
        evaluation: Evaluation<V::Type>,
        parameters: &PropertyEvaluationParameters,
        default: V::Type,
    ) -> Evaluated<V::Type>
    where
        V::Type: Interpolate,
    {
        let final_value = self.value.evaluate(evaluation, parameters, default.clone());
        let Some(prior) = self.prior.as_deref_mut() else {
            return final_value;
        };
        let progress = prior.timing.progress(parameters.now, self.value.value_refs());
        if matches!(progress, PriorProgress::Ended) {
            // Transitions to data-driven properties are not supported: snap
            // to the data-driven value, so that layout sees the expression
            // and populates vertex buffers from it.
            self.prior = None;
            return final_value;
        }
        let prior_value = prior.value.evaluate(evaluation, parameters, default);
        match progress {
            PriorProgress::Interpolate(t) => prior_value.interpolate(&final_value, t),
            PriorProgress::Delayed | PriorProgress::Ended => prior_value,
        }
    }

    pub fn has_transition(&self) -> bool {
        self.prior.is_some()
    }

    pub fn is_undefined(&self) -> bool {
        self.value.is_undefined()
    }

    /// Keeps every step that reads a key changed by `change` on the state from
    /// before it, so that a new transition starts from what this one shows.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn retain_prior_global_state(&mut self, change: &GlobalStateChange) {
        self.value.retain_prior_global_state(change);
        if let Some(prior) = &mut self.prior {
            prior.value.retain_prior_global_state(change);
        }
    }

    pub fn value(&self) -> &V {
        &self.value
    }

    /// Evaluates the value if it may have changed since `previous`, or
    /// copies `previous`.
    #[inline(never)]
    pub fn evaluate_with_previous(
        &mut self,
        evaluation: Evaluation<V::Type>,
        parameters: &PropertyEvaluationParameters,
        default: V::Type,
        previous: &Evaluated<V::Type>,
    ) -> Evaluated<V::Type>
    where
        V::Type: Interpolate,
    {
        if needs_evaluate(self.value.value_refs(), self.has_transition(), parameters) {
            self.evaluate(evaluation, parameters, default)
        } else {
            previous.clone()
        }
    }
}

/// A value as the style sets it, and how it transitions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TransitionableValue<V> {
    pub value: V,
    pub(crate) options: PropertyTransition,
}

impl<V: StyleValue> TransitionableValue<V> {
    /// A value that transitions with the style's default transition.
    #[must_use]
    pub fn new(value: V) -> Self {
        TransitionableValue { value, options: PropertyTransition::default() }
    }

    /// The value, in transition from `prior` as `params` and the value's
    /// own options say.
    #[inline(never)]
    pub fn transition(&self, params: &TransitionParameters, mut prior: TransitioningValue<V>) -> TransitioningValue<V> {
        if let Some(change) = &params.global_state_change {
            prior.retain_prior_global_state(change);
            if keep_prior_on_global_state(
                self.value.value_refs(),
                <V::Type as crate::expression::ValueConverter>::IS_IMAGE,
                params,
            ) {
                return prior;
            }
        }
        let prior = transition_timing(&self.options, params).map(|timing| Box::new(Prior { value: prior, timing }));
        TransitioningValue { prior, value: self.value.clone() }
    }
}

/// What an overridable property's override reads: whether a formatted
/// section sets a text color.
pub trait OverridableSection {
    fn has_text_color(&self) -> bool;
}

impl OverridableSection for crate::expression::formatted::FormattedSection {
    fn has_text_color(&self) -> bool {
        self.text_color.is_some()
    }
}

impl OverridableSection for crate::expression::forms::format::FormatExpressionSection {
    fn has_text_color(&self) -> bool {
        self.text_color.is_some()
    }
}

#[cfg(test)]
#[path = "set_test.rs"]
mod tests;
