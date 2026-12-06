//! The stages of a property set: what its fields hold from the style's
//! values to a feature's. A set is one struct, generic over the stage, that
//! derives [`PropertySet`]:
//!
//! ```ignore
//! #[derive(Clone, Debug, Default, PartialEq, PropertySet)]
//! #[property_set(paint)]
//! pub struct DotPaintProperties<S: Stage = Transitionable> {
//!     #[property(data_driven, default = 5.0_f32)]
//!     pub dot_radius: S::Of<f32>,
//! }
//! ```
//!
//! A paint set goes from [`Transitionable`] through [`Transitioning`] to
//! [`PossiblyEvaluated`], and a layout set from [`Unevaluated`] to
//! [`PossiblyEvaluated`] and [`Evaluated`].

/// Derives a property set's stages: see `mln_style_derive` for its
/// attributes.
pub use mln_style_derive::PropertySet;

use crate::color::Color;
use crate::property::color_ramp::ColorRampPropertyValue;
use crate::property::value::PropertyValue;
use crate::property::{evaluated, set};

/// What a field of a property set holds at one stage.
pub trait Stage {
    /// A property whose values evaluate to `T`.
    type Of<T>;
    /// A `color_ramp` property.
    type ColorRamp;
    /// A value derived from another property, not set by the style.
    type Derived<T>;
}

/// Paint, as the style sets it: each value with its transition options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Transitionable;

/// Paint, in transition from earlier values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Transitioning;

/// Paint or layout, evaluated at a zoom: a value, or one per feature.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PossiblyEvaluated;

/// Layout, as the style sets it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unevaluated;

/// Layout, evaluated for one feature.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Evaluated;

impl Stage for Transitionable {
    type Of<T> = set::Transitionable<PropertyValue<T>>;
    type ColorRamp = set::Transitionable<ColorRampPropertyValue>;
    type Derived<T> = ();
}

impl Stage for Transitioning {
    type Of<T> = set::Transitioning<PropertyValue<T>>;
    type ColorRamp = set::Transitioning<ColorRampPropertyValue>;
    type Derived<T> = set::Transitioning<PropertyValue<T>>;
}

impl Stage for PossiblyEvaluated {
    type Of<T> = evaluated::Evaluated<T>;
    type ColorRamp = evaluated::Evaluated<Color>;
    type Derived<T> = evaluated::Evaluated<T>;
}

impl Stage for Unevaluated {
    type Of<T> = PropertyValue<T>;
    type ColorRamp = ();
    type Derived<T> = ();
}

impl Stage for Evaluated {
    type Of<T> = T;
    type ColorRamp = ();
    type Derived<T> = ();
}

#[cfg(test)]
#[path = "stage_test.rs"]
mod tests;
