//! A property's value for a frame: what is left of it once the zoom, the
//! global state and the time are known.

use crate::collections::VecSet;
use crate::expression::{Dependency, EvaluationContext, ValueConverter};
use crate::interpolate::Interpolate;
use crate::property::evaluation::PropertyEvaluationParameters;
use crate::property::expression::PropertyExpression;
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
#[derive(Clone, Debug, PartialEq, mln_wire::Wire)]
pub enum Evaluated<T> {
    /// The same for every feature.
    Constant(T),
    /// The same for every feature, fading between two values.
    CrossFaded(Faded<T>),
    /// Different for each feature: the expression evaluates for each, with
    /// `default` where it gives no value.
    PerFeature { expression: PropertyExpression<T>, default: T },
    /// On its way from one value to another, at least one of which differs
    /// by feature, which the draws mix for each feature.
    Transition(Box<Transition<T>>),
}

/// A transition between two values of a property, at least one of which
/// differs by feature: the share of the way from `from` to `to`, eased.
#[derive(Clone, Debug, PartialEq, mln_wire::Wire)]
pub struct Transition<T> {
    pub from: Evaluated<T>,
    pub to: Evaluated<T>,
    pub progress: f32,
}

impl<T: Default> Default for Evaluated<T> {
    fn default() -> Self {
        Evaluated::Constant(T::default())
    }
}

impl<T: Clone + Default + ValueConverter> Evaluated<T> {
    /// To one value for every feature, or for a data-driven property, to an
    /// expression for each feature when the value reads the feature or the
    /// elevation, which differs across each feature's extrusion.
    pub fn plain(value: &PropertyValue<T>, parameters: &PropertyEvaluationParameters, default: T) -> Self {
        Self::uniform_or_per_feature(value, parameters, default, false)
    }

    /// As [`Evaluated::plain`], at the integer zoom below.
    pub fn integer_zoom(value: &PropertyValue<T>, parameters: &PropertyEvaluationParameters, default: T) -> Self {
        Self::uniform_or_per_feature(value, parameters, default, true)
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
        let deps = expression.dependencies();
        let needs_tile = deps.intersects(Dependency::TILE) && parameters.canonical.is_none();
        if deps.intersects(Dependency::FEATURE | Dependency::IMAGE | Dependency::ELEVATION) || needs_tile {
            return Self::per_feature(expression, parameters, integer_zoom, default);
        }
        let z = if integer_zoom { parameters.z.floor() } else { parameters.z };
        let context = EvaluationContext::new(z)
            .with_global_state(parameters.global_state.as_deref())
            .with_camera(parameters.camera)
            .with_canonical_tile_id(parameters.canonical.as_ref());
        Evaluated::Constant(expression.evaluate(&context, default))
    }

    /// To the values at two zooms to fade between: `line-dasharray` and
    /// `background-pattern`.
    #[inline(never)]
    pub fn cross_faded(value: &PropertyValue<T>, parameters: &PropertyEvaluationParameters, default: T) -> Self {
        let expression = match value {
            PropertyValue::Undefined => return Self::cross_fade(parameters, default.clone(), default.clone(), default),
            PropertyValue::Constant(constant) => {
                return Self::cross_fade(parameters, constant.clone(), constant.clone(), constant.clone());
            }
            PropertyValue::Expression(expression) => expression,
        };
        let global_state = parameters.global_state.as_deref();
        let camera = parameters.camera;
        let canonical = parameters.canonical.as_ref();
        let at = |z: f64| {
            expression.evaluate(
                &EvaluationContext::new(z)
                    .with_global_state(global_state)
                    .with_camera(camera)
                    .with_canonical_tile_id(canonical),
                T::default(),
            )
        };
        let z = parameters.z;
        Self::cross_fade(parameters, at(z - 1.0), at(z), at(z + 1.0))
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
                if !expression.is_feature_constant() || !expression.is_runtime_constant() {
                    return Self::per_feature(expression, parameters, false, default);
                }
                expression.evaluate(
                    &EvaluationContext::new(parameters.z.floor())
                        .with_camera(parameters.camera)
                        .with_canonical_tile_id(parameters.canonical.as_ref()),
                    T::default(),
                )
            }
        };
        Self::cross_fade(parameters, value.clone(), value.clone(), value)
    }

    /// As [`Evaluated::cross_faded`], or to an expression for each feature
    /// when the value reads the feature: `line-dasharray`.
    pub fn cross_faded_or_per_feature(
        value: &PropertyValue<T>,
        parameters: &PropertyEvaluationParameters,
        default: T,
    ) -> Self {
        if let PropertyValue::Expression(expression) = value
            && (!expression.is_feature_constant()
                || (expression.dependencies().intersects(Dependency::TILE) && parameters.canonical.is_none()))
        {
            return Self::per_feature(expression, parameters, false, default);
        }
        Self::cross_faded(value, parameters, default)
    }

    /// Fades to `mid` from `min` when zooming in, or from `max` when zooming
    /// out.
    fn cross_fade(parameters: &PropertyEvaluationParameters, min: T, mid: T, max: T) -> Self {
        let from = if parameters.z > parameters.zoom_history.last_integer_zoom { min } else { max };
        Evaluated::CrossFaded(Faded { from, to: mid })
    }

    fn per_feature(
        expression: &PropertyExpression<T>,
        parameters: &PropertyEvaluationParameters,
        integer_zoom: bool,
        default: T,
    ) -> Self {
        let mut expression = expression.clone();
        expression.set_use_integer_zoom(integer_zoom);
        expression.capture_global_state(parameters.global_state.clone());
        Evaluated::PerFeature { expression, default }
    }
}

impl<T> Evaluated<T> {
    #[must_use]
    pub fn is_constant(&self) -> bool {
        !matches!(self, Evaluated::PerFeature { .. } | Evaluated::Transition(_))
    }

    /// The value, or of a transition, the value it goes to: for what can't
    /// mix each feature's values, such as plugin layers' draws.
    #[must_use]
    pub fn settled(self) -> Self {
        match self {
            Evaluated::Transition(transition) => transition.to,
            value => value,
        }
    }

    /// The share of the way a transition between values that differ by
    /// feature has come; `None` for any other value.
    #[must_use]
    pub fn transition_progress(&self) -> Option<f32> {
        match self {
            Evaluated::Transition(transition) => Some(transition.progress),
            _ => None,
        }
    }

    /// The value for every feature: the constant, the faded-to value, or for
    /// a value that differs by feature, the default. A transition's is the
    /// value it comes from, which the draws of buckets laid out before it
    /// began show until their tiles are laid out again.
    #[must_use]
    pub fn uniform(&self) -> &T {
        match self {
            Evaluated::Constant(value) => value,
            Evaluated::CrossFaded(faded) => &faded.to,
            Evaluated::PerFeature { default, .. } => default,
            Evaluated::Transition(transition) => transition.from.uniform(),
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
            Evaluated::CrossFaded(_) | Evaluated::PerFeature { .. } | Evaluated::Transition(_) => None,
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

    /// The value a draw's block holds for a property it doesn't read from
    /// rows: [`constant_or`](Self::constant_or), or of a transition, the
    /// constant it comes from, or else the one it goes to, which the draws
    /// of buckets laid out without the values that differ by feature show
    /// until their tiles are laid out again.
    #[must_use]
    pub fn uniform_or(&self, default: &T) -> T
    where
        T: Clone,
    {
        match self {
            Evaluated::Transition(transition) => {
                transition.from.constant().or_else(|| transition.to.constant()).unwrap_or_else(|| default.clone())
            }
            _ => self.constant_or(default),
        }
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
            Evaluated::Transition(transition) => transition.to.faded(),
        }
    }

    /// The expression of a value that differs by feature; of a transition,
    /// the expression it goes to.
    #[must_use]
    pub fn expression(&self) -> Option<&PropertyExpression<T>> {
        match self {
            Evaluated::PerFeature { expression, .. } => Some(expression),
            Evaluated::Constant(_) | Evaluated::CrossFaded(_) => None,
            Evaluated::Transition(transition) => transition.to.expression(),
        }
    }

    #[must_use]
    pub fn dependencies(&self) -> Dependency {
        match self {
            Evaluated::Transition(transition) => transition.from.dependencies() | transition.to.dependencies(),
            _ => self.expression().map_or(Dependency::NONE, |expression| expression.dependencies()),
        }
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

impl<T: Clone + ValueConverter + Interpolate> Evaluated<T> {
    /// The value for the feature in `context` as the draws show it: of a
    /// transition, the way from its first end's to its second's that it has
    /// come.
    #[must_use]
    pub fn evaluate_shown(&self, context: &EvaluationContext<'_>) -> T {
        match self {
            Evaluated::Transition(transition) => transition
                .from
                .evaluate_shown(context)
                .interpolate(&transition.to.evaluate_shown(context), f64::from(transition.progress)),
            value => value.evaluate(context),
        }
    }
}

impl<T: Clone + ValueConverter> Evaluated<T> {
    /// The value for the feature in `context`.
    #[must_use]
    pub fn evaluate(&self, context: &EvaluationContext<'_>) -> T {
        match self {
            Evaluated::Constant(value) => value.clone(),
            Evaluated::CrossFaded(faded) => faded.to.clone(),
            Evaluated::PerFeature { expression, default } => expression.evaluate(context, default.clone()),
            // What reads one value takes the value the transition goes to;
            // a query reads the one the draws show (`evaluate_shown`).
            Evaluated::Transition(transition) => transition.to.evaluate(context),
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
            Evaluated::Transition(transition) => transition.to.evaluate_faded(context),
        }
    }
}

/// Interpolates two constants, and makes a [`Transition`] of a constant or
/// a value that differs by feature to another, at least one of which
/// differs by feature, which the draws mix for each feature. A transition
/// to the value a running one goes to keeps running, and one to another
/// value starts from where that one has come, which keeps running too: a
/// transition from a transition. The draws mix two deep: a transition from
/// one from a third starts from where the third went. A value the draws
/// can't mix, as a cross-fade, holds until the transition ends, or gives
/// way at once to one that differs by feature.
impl<T: Clone + Interpolate + PartialEq> Interpolate for Evaluated<T> {
    fn interpolate(&self, to: &Self, t: f64) -> Self {
        let from = match self {
            Evaluated::Transition(transition) if transition.to == *to => return self.clone(),
            Evaluated::Transition(transition) => match &transition.from {
                Evaluated::Transition(earlier) => Evaluated::Transition(Box::new(Transition {
                    from: earlier.to.clone(),
                    to: transition.to.clone(),
                    progress: transition.progress,
                })),
                _ => self.clone(),
            },
            from => from.clone(),
        };
        if from == *to {
            return to.clone();
        }
        match (&from, to) {
            (Evaluated::Constant(a), Evaluated::Constant(b)) => Evaluated::Constant(a.interpolate(b, t)),
            (
                Evaluated::Constant(_) | Evaluated::PerFeature { .. } | Evaluated::Transition(_),
                Evaluated::Constant(_) | Evaluated::PerFeature { .. },
            ) => Evaluated::Transition(Box::new(Transition { from, to: to.clone(), progress: t as f32 })),
            (_, Evaluated::PerFeature { .. }) => to.clone(),
            _ => self.clone(),
        }
    }
}
