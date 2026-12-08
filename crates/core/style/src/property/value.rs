use std::fmt::Debug;
use std::sync::Arc;

use crate::collections::VecSet;
use crate::conversion::to_value::{ValueFactory, make_style_property};
use crate::conversion::{Converter, Convertible, Error};
use crate::expression::{Dependency, Functions, ValueConverter, global_state_refs_intersect};
use crate::property::convert::convert_property_value_for_info;
use crate::property::evaluated::{Evaluated, Evaluation};
use crate::property::evaluation::PropertyEvaluationParameters;
use crate::property::expression::PropertyExpression;
use crate::property::table::{EnumValueRef, FieldValueRef, PropertyInfo, StyleProperty};
use crate::property::transition::GlobalStateChange;

/// A style property's value: undefined (the default), a constant or an
/// expression.
#[derive(Debug, Default)]
pub enum PropertyValue<T> {
    #[default]
    Undefined,
    Constant(T),
    Expression(PropertyExpression<T>),
}

// Clone and PartialEq are written out rather than derived so that they can be
// `#[inline(never)]`: a layer's impl, its property sets and the transitions
// clone and compare one per property, and a derive inlined there copies the
// match into every one of them, which costs code size (the browser build's
// wasm most) for no speed that style mutation needs.
impl<T: Clone> Clone for PropertyValue<T> {
    #[inline(never)]
    fn clone(&self) -> Self {
        match self {
            PropertyValue::Undefined => PropertyValue::Undefined,
            PropertyValue::Constant(v) => PropertyValue::Constant(v.clone()),
            PropertyValue::Expression(e) => PropertyValue::Expression(e.clone()),
        }
    }
}

impl<T: PartialEq> PartialEq for PropertyValue<T> {
    #[inline(never)]
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (PropertyValue::Undefined, PropertyValue::Undefined) => true,
            (PropertyValue::Constant(a), PropertyValue::Constant(b)) => a == b,
            (PropertyValue::Expression(a), PropertyValue::Expression(b)) => a == b,
            _ => false,
        }
    }
}

impl<T> From<PropertyExpression<T>> for PropertyValue<T> {
    fn from(expression: PropertyExpression<T>) -> Self {
        PropertyValue::Expression(expression)
    }
}

impl<T> PropertyValue<T> {
    pub fn is_constant(&self) -> bool {
        matches!(self, PropertyValue::Constant(_))
    }

    pub fn is_expression(&self) -> bool {
        matches!(self, PropertyValue::Expression(_))
    }

    /// The constant, or `None` when the value isn't a constant.
    pub fn as_constant(&self) -> Option<&T> {
        match self {
            PropertyValue::Constant(t) => Some(t),
            _ => None,
        }
    }

    /// The expression, or `None` when the value isn't an expression.
    pub fn as_expression(&self) -> Option<&PropertyExpression<T>> {
        match self {
            PropertyValue::Expression(e) => Some(e),
            _ => None,
        }
    }

    /// The expression, or `None` when the value isn't an expression.
    pub fn as_expression_mut(&mut self) -> Option<&mut PropertyExpression<T>> {
        match self {
            PropertyValue::Expression(e) => Some(e),
            _ => None,
        }
    }
}

impl<T: ValueConverter> PropertyValue<T> {
    #[inline]
    pub(crate) fn as_enum_ref(&self) -> EnumValueRef<'_> {
        match self {
            PropertyValue::Undefined => EnumValueRef::Undefined,
            PropertyValue::Constant(v) => EnumValueRef::Constant(v.to_enum_u8()),
            PropertyValue::Expression(ex) => EnumValueRef::Expression(ex.as_arc()),
        }
    }
}

#[inline(never)]
pub(crate) fn expr_is_data_driven(base: &crate::property::expression::PropertyExpressionBase) -> bool {
    !base.is_feature_constant() || base.dependencies().intersects(Dependency::ELEVATION | Dependency::TILE)
}

#[inline(never)]
pub(crate) fn expr_transitions_on_global_state_change(
    base: &crate::property::expression::PropertyExpressionBase,
    is_image: bool,
    changed_keys: Option<&VecSet<String>>,
) -> bool {
    !is_image
        && !expr_is_data_driven(base)
        && base.dependencies().intersects(Dependency::GLOBAL_STATE)
        && global_state_refs_intersect(base.global_state_refs(), changed_keys)
}

#[inline(never)]
pub(crate) fn expr_retain_prior_global_state(
    base: &mut crate::property::expression::PropertyExpressionBase,
    is_image: bool,
    change: &GlobalStateChange,
) {
    if expr_transitions_on_global_state_change(base, is_image, Some(&change.changed_keys)) {
        base.pin_global_state(Arc::clone(&change.prior_state));
    }
}

/// A style value a property holds: a [`PropertyValue`], or a
/// [`ColorRampPropertyValue`](crate::property::color_ramp::ColorRampPropertyValue).
pub trait StyleValue: Clone + Default + Debug + PartialEq + 'static {
    /// What the value evaluates to.
    type Type: Clone + Debug + Default + ValueConverter;

    /// Converts a style JSON value for the property `info`, parsing
    /// expressions against `functions`.
    fn convert(value: &Convertible<'_>, info: &PropertyInfo, functions: &Arc<Functions>) -> Result<Self, Error>;

    fn style_property(&self) -> StyleProperty;

    /// The value for a frame, with `default` for an undefined value.
    fn evaluate(
        &self,
        evaluation: Evaluation<Self::Type>,
        parameters: &PropertyEvaluationParameters,
        default: Self::Type,
    ) -> Evaluated<Self::Type>;

    fn is_undefined(&self) -> bool;

    /// Whether the value may differ by feature, or across a feature's
    /// extrusion by elevation: the buckets lay out its values.
    fn is_data_driven(&self) -> bool;

    fn dependencies(&self) -> Dependency;

    fn global_state_refs(&self) -> Option<&VecSet<String>>;

    fn host_function_refs(&self) -> Option<&VecSet<String>> {
        None
    }

    #[doc(hidden)]
    fn value_refs(&self) -> crate::property::set::ValueRefs<'_> {
        crate::property::set::ValueRefs::None
    }

    #[doc(hidden)]
    fn as_field_value(&self) -> FieldValueRef<'_> {
        FieldValueRef::Dyn(self)
    }

    /// Whether the values differ and either may differ by feature.
    fn has_data_driven_property_difference(&self, other: &Self) -> bool {
        (self.is_data_driven() || other.is_data_driven()) && self != other
    }

    /// Whether both values are constants, and differ.
    fn constant_differs(&self, _other: &Self) -> bool {
        false
    }

    /// Whether a change of the keys in `changed_keys` transitions the value
    /// rather than snapping it.
    fn transitions_on_global_state_change(&self, _changed_keys: Option<&VecSet<String>>) -> bool {
        false
    }

    /// Keeps the value reading the global state from before `change`, if it
    /// transitions on it.
    fn retain_prior_global_state(&mut self, _change: &GlobalStateChange) {}
}

impl<T> StyleValue for PropertyValue<T>
where
    T: Converter + ValueConverter + ValueFactory + Clone + Debug + Default + PartialEq + 'static,
{
    type Type = T;

    #[inline]
    fn convert(value: &Convertible<'_>, info: &PropertyInfo, functions: &Arc<Functions>) -> Result<Self, Error> {
        convert_property_value_for_info(value, info, functions)
    }

    fn style_property(&self) -> StyleProperty {
        make_style_property(self)
    }

    fn evaluate(
        &self,
        evaluation: Evaluation<T>,
        parameters: &PropertyEvaluationParameters,
        default: T,
    ) -> Evaluated<T> {
        evaluation(self, parameters, default)
    }

    fn is_undefined(&self) -> bool {
        matches!(self, PropertyValue::Undefined)
    }

    fn is_data_driven(&self) -> bool {
        match self {
            PropertyValue::Undefined | PropertyValue::Constant(_) => false,
            PropertyValue::Expression(fn_) => expr_is_data_driven(fn_),
        }
    }

    fn dependencies(&self) -> Dependency {
        match self {
            PropertyValue::Undefined | PropertyValue::Constant(_) => Dependency::NONE,
            PropertyValue::Expression(ex) => ex.dependencies(),
        }
    }

    fn global_state_refs(&self) -> Option<&VecSet<String>> {
        match self {
            PropertyValue::Undefined | PropertyValue::Constant(_) => None,
            PropertyValue::Expression(ex) => ex.global_state_refs(),
        }
    }

    fn host_function_refs(&self) -> Option<&VecSet<String>> {
        match self {
            PropertyValue::Undefined | PropertyValue::Constant(_) => None,
            PropertyValue::Expression(ex) => ex.host_function_refs(),
        }
    }

    fn value_refs(&self) -> crate::property::set::ValueRefs<'_> {
        match self {
            PropertyValue::Undefined | PropertyValue::Constant(_) => crate::property::set::ValueRefs::None,
            PropertyValue::Expression(ex) => crate::property::set::ValueRefs::Expression(ex),
        }
    }

    fn as_field_value(&self) -> FieldValueRef<'_> {
        if let Some(names) = T::ENUM_NAMES {
            FieldValueRef::Enum(self.as_enum_ref(), names)
        } else {
            FieldValueRef::Dyn(self)
        }
    }

    fn constant_differs(&self, other: &Self) -> bool {
        match (self, other) {
            (PropertyValue::Constant(a), PropertyValue::Constant(b)) => a != b,
            _ => false,
        }
    }

    /// A value that reads a changed key transitions unless it differs by
    /// feature or is a pattern image: images are never interpolated, so a
    /// transition would only delay the image the tiles are laid out with.
    fn transitions_on_global_state_change(&self, changed_keys: Option<&VecSet<String>>) -> bool {
        match self {
            PropertyValue::Undefined | PropertyValue::Constant(_) => false,
            PropertyValue::Expression(ex) => expr_transitions_on_global_state_change(ex, T::IS_IMAGE, changed_keys),
        }
    }

    fn retain_prior_global_state(&mut self, change: &GlobalStateChange) {
        if let PropertyValue::Expression(ex) = self {
            expr_retain_prior_global_state(ex, T::IS_IMAGE, change);
        }
    }
}
