//! Runtime-defined style layer types, properties, and values.
//!
//! Built-in and Rust extension layer types implement
//! [`StyleLayerType`](crate::layer::StyleLayerType) at compile time. A dynamic
//! layer type ([`DynamicStyleLayerType`]) implements
//! [`ErasedStyleLayerType`] directly from a validated runtime property schema
//! ([`DynamicLayerDesc`]), reusing [`PropertyValue`], [`TransitionableValue`],
//! [`TransitioningValue`], and [`Evaluated`] so transitions, global state, and
//! `Wire` serialization match static layer types.

use std::any::Any;
use std::sync::Arc;

use crate::collections::VecSet;
use crate::color::Color;
use crate::conversion::to_value::make_transition_style_property;
use crate::conversion::{Converter, Convertible, Error as ConversionError};
use crate::expression::{Dependency, EvaluationContext, Functions, ValueConverter};
use crate::feature::{Value, ValueObject};
use crate::geo::LatLng;
use crate::layer::{
    ErasedLayerStyle, ErasedStyleLayerType, FontStack, LayerBase, LayerTypeInfo, PropertyScope, SourceKind,
};
use crate::once::OnceCell;
use crate::property::evaluated::Evaluated;
use crate::property::evaluation::PropertyEvaluationParameters;
use crate::property::expression::PropertyExpressionBase;
use crate::property::set::{TransitionableValue, TransitioningValue};
use crate::property::table::{Kind, PropertyInfo, SetPropertyError, StyleProperty};
use crate::property::transition::{PropertyTransition, TransitionParameters};
use crate::property::value::{PropertyValue, StyleValue};
use crate::sort;
use crate::types::Rotation;

/// Maximum number of properties (paint + layout) in a dynamic layer type.
pub const MAX_DYNAMIC_PROPERTIES: usize = 256;

/// Maximum number of data-driven paint properties (`u64` `constants_mask`).
pub const MAX_DYNAMIC_DATA_DRIVEN_PAINT: usize = 64;

/// Matches a dynamic value enum (`Self`) on its kind and evaluates `$body`
/// with `$v` bound to whichever variant's value it holds.
///
/// - `each_kind!(value, v => body)` passes through the body's result. `String`
///   and `Enum` hold the same type, so they share an arm.
/// - `each_kind!((a, b), B, (x, y) => body, _ => fallback)` matches `a` and
///   `b` (of enum `B`) on the same kind, and evaluates `fallback` when their
///   kinds differ.
macro_rules! each_kind {
    ($value:expr, $v:ident => $body:expr) => {
        match $value {
            Self::Float($v) => $body,
            Self::Bool($v) => $body,
            Self::Color($v) => $body,
            Self::Vec2($v) => $body,
            Self::LatLng($v) => $body,
            Self::Rotation($v) => $body,
            Self::String($v) | Self::Enum($v) => $body,
        }
    };
    ($pair:expr, $other:ident, ($a:ident, $b:ident) => $body:expr, _ => $fallback:expr) => {
        match $pair {
            (Self::Float($a), $other::Float($b)) => $body,
            (Self::Bool($a), $other::Bool($b)) => $body,
            (Self::Color($a), $other::Color($b)) => $body,
            (Self::Vec2($a), $other::Vec2($b)) => $body,
            (Self::LatLng($a), $other::LatLng($b)) => $body,
            (Self::Rotation($a), $other::Rotation($b)) => $body,
            (Self::String($a), $other::String($b)) | (Self::Enum($a), $other::Enum($b)) => $body,
            _ => $fallback,
        }
    };
}

/// A dynamic property's type and default value.
#[derive(Clone, Debug, PartialEq)]
pub enum DynamicDefault {
    Float(f32),
    Bool(bool),
    Color(Color),
    Vec2([f32; 2]),
    LatLng(LatLng),
    Rotation(Rotation),
    String(&'static str),
    Enum { variants: &'static [&'static str], default: u32 },
}

impl DynamicDefault {
    /// Whether values of this type interpolate between stops/transitions.
    #[must_use]
    pub fn is_interpolated(&self) -> bool {
        match self {
            DynamicDefault::Float(_) => f32::INTERPOLATED,
            DynamicDefault::Bool(_) => bool::INTERPOLATED,
            DynamicDefault::Color(_) => Color::INTERPOLATED,
            DynamicDefault::Vec2(_) => <[f32; 2]>::INTERPOLATED,
            DynamicDefault::LatLng(_) => LatLng::INTERPOLATED,
            DynamicDefault::Rotation(_) => Rotation::INTERPOLATED,
            DynamicDefault::String(_) | DynamicDefault::Enum { .. } => String::INTERPOLATED,
        }
    }

    /// Whether a paint property of this type can be bound as a vertex attribute
    /// in dynamic paint binders (`Float`, `Color`, `Vec2`, `Rotation`, `Enum`,
    /// or `Bool`).
    #[must_use]
    pub fn supports_paint_binder(&self) -> bool {
        matches!(
            self,
            DynamicDefault::Float(_)
                | DynamicDefault::Color(_)
                | DynamicDefault::Vec2(_)
                | DynamicDefault::Rotation(_)
                | DynamicDefault::Enum { .. }
                | DynamicDefault::Bool(_)
        )
    }

    /// Whether a paint property of this type transitions by default.
    #[must_use]
    pub fn default_transitions(&self) -> bool {
        matches!(
            self,
            DynamicDefault::Float(_)
                | DynamicDefault::Color(_)
                | DynamicDefault::Vec2(_)
                | DynamicDefault::LatLng(_)
                | DynamicDefault::Rotation(_)
        )
    }

    /// An undefined [`DynamicPropertyValue`] matching this default's type.
    #[must_use]
    pub fn undefined_value(&self) -> DynamicPropertyValue {
        match self {
            DynamicDefault::Float(_) => DynamicPropertyValue::Float(PropertyValue::Undefined),
            DynamicDefault::Bool(_) => DynamicPropertyValue::Bool(PropertyValue::Undefined),
            DynamicDefault::Color(_) => DynamicPropertyValue::Color(PropertyValue::Undefined),
            DynamicDefault::Vec2(_) => DynamicPropertyValue::Vec2(PropertyValue::Undefined),
            DynamicDefault::LatLng(_) => DynamicPropertyValue::LatLng(PropertyValue::Undefined),
            DynamicDefault::Rotation(_) => DynamicPropertyValue::Rotation(PropertyValue::Undefined),
            DynamicDefault::String(_) => DynamicPropertyValue::String(PropertyValue::Undefined),
            DynamicDefault::Enum { .. } => DynamicPropertyValue::Enum(PropertyValue::Undefined),
        }
    }

    /// An undefined [`DynamicTransitionable`] matching this default's type.
    #[must_use]
    pub fn undefined_transitionable(&self) -> DynamicTransitionable {
        match self {
            DynamicDefault::Float(_) => DynamicTransitionable::Float(TransitionableValue::default()),
            DynamicDefault::Bool(_) => DynamicTransitionable::Bool(TransitionableValue::default()),
            DynamicDefault::Color(_) => DynamicTransitionable::Color(TransitionableValue::default()),
            DynamicDefault::Vec2(_) => DynamicTransitionable::Vec2(TransitionableValue::default()),
            DynamicDefault::LatLng(_) => DynamicTransitionable::LatLng(TransitionableValue::default()),
            DynamicDefault::Rotation(_) => DynamicTransitionable::Rotation(TransitionableValue::default()),
            DynamicDefault::String(_) => DynamicTransitionable::String(TransitionableValue::default()),
            DynamicDefault::Enum { .. } => DynamicTransitionable::Enum(TransitionableValue::default()),
        }
    }

    /// A default constant [`DynamicEvaluated`] matching this default's value.
    #[must_use]
    pub fn default_evaluated(&self) -> DynamicEvaluated {
        match self {
            DynamicDefault::Float(v) => DynamicEvaluated::Float(Evaluated::Constant(*v)),
            DynamicDefault::Bool(v) => DynamicEvaluated::Bool(Evaluated::Constant(*v)),
            DynamicDefault::Color(v) => DynamicEvaluated::Color(Evaluated::Constant(*v)),
            DynamicDefault::Vec2(v) => DynamicEvaluated::Vec2(Evaluated::Constant(*v)),
            DynamicDefault::LatLng(v) => DynamicEvaluated::LatLng(Evaluated::Constant(*v)),
            DynamicDefault::Rotation(v) => DynamicEvaluated::Rotation(Evaluated::Constant(*v)),
            DynamicDefault::String(v) => DynamicEvaluated::String(Evaluated::Constant((*v).to_owned())),
            DynamicDefault::Enum { variants, default } => {
                let s = variants.get(*default as usize).copied().unwrap_or_default();
                DynamicEvaluated::Enum(Evaluated::Constant(s.to_owned()))
            }
        }
    }
}

/// Which stages of a dynamic layer read the file a resource property's URL
/// names ([`DynamicPropertyDesc::resource`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ResourceUse(u32);

impl ResourceUse {
    pub const NONE: Self = Self(0);
    /// Drawing reads the file: a tile lays out without waiting for it, and
    /// its features draw once it has loaded.
    pub const DRAW: Self = Self(1 << 0);
    /// The tile's layout reads the file, so the tile waits for it, as for
    /// its glyphs and images.
    pub const LAYOUT: Self = Self(1 << 1);
    pub const ALL: Self = Self(Self::DRAW.0 | Self::LAYOUT.0);

    #[must_use]
    pub const fn from_bits(bits: u32) -> Option<Self> {
        if bits & !Self::ALL.0 == 0 { Some(Self(bits)) } else { None }
    }

    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether drawing reads the file.
    #[must_use]
    pub const fn draws(self) -> bool {
        self.contains(Self::DRAW)
    }

    /// Whether the tile's layout reads the file.
    #[must_use]
    pub const fn lays_out(self) -> bool {
        self.contains(Self::LAYOUT)
    }
}

impl core::ops::BitOr for ResourceUse {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

impl core::ops::BitOrAssign for ResourceUse {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// How a dynamic layer uses the file named by a resource property.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResourceSpec {
    pub usage: ResourceUse,
    /// Plugin-defined format tag passed to `decode_resource` and included in
    /// the resource cache key.
    pub kind: u32,
}

/// Description of one property on a [`DynamicStyleLayerType`].
#[derive(Clone, Debug, PartialEq)]
pub struct DynamicPropertyDesc {
    /// Style-spec property name (kebab-case).
    pub name: &'static str,
    pub scope: PropertyScope,
    /// Whether the property accepts feature-dependent expressions.
    pub data_driven: bool,
    pub default: DynamicDefault,
    /// Shader vertex attribute name for dynamic paint binders; valid on
    /// `Paint` + `data_driven` + (`Float` | `Color` | `Vec2` | `Rotation` |
    /// `Enum` | `Bool`).
    pub attribute: Option<&'static str>,
    /// Whether any change to this paint property requires tile relayout.
    pub paint_lays_out: bool,
    /// Set when the property's value is the URL of a file the layer loads: a
    /// `String` layout property of a geometry layer whose empty value names
    /// no file.
    pub resource: Option<ResourceSpec>,
    /// Whether this paint property interpolates across style transitions.
    pub transitions: bool,
}

impl DynamicPropertyDesc {
    fn property_info(&self) -> PropertyInfo {
        let info = match self.scope {
            PropertyScope::Paint => PropertyInfo::paint(self.name),
            PropertyScope::Layout => PropertyInfo::layout(self.name),
        };
        let info = if self.data_driven { info.data_driven() } else { info };
        if self.default.is_interpolated() { info.interpolated() } else { info }
    }
}

/// Schema of a runtime-defined style layer type.
#[derive(Clone, Debug)]
pub struct DynamicLayerDesc {
    pub info: LayerTypeInfo,
    pub properties: Vec<DynamicPropertyDesc>,
    /// Whether tile buckets for this layer report content elevation for
    /// high-pitch tile cover and LOD horizons.
    pub reports_content_elevation: bool,
}

/// Why a [`DynamicLayerDesc`] failed validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DynamicLayerError {
    EmptyLayerName,
    TooManyProperties(usize),
    TooManyDataDrivenPaintProperties(usize),
    EmptyPropertyName,
    DuplicatePropertyName(String),
    TransitionNameCollision(String),
    EmptyEnumVariants(String),
    DuplicateEnumVariant { property: String, variant: String },
    InvalidEnumDefault { property: String, default: u32, count: usize },
    InvalidAttribute { property: String, reason: &'static str },
    DuplicateAttributeName(String),
    InvalidResource { property: String, reason: &'static str },
}

impl std::fmt::Display for DynamicLayerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        #[cfg(target_family = "wasm")]
        {
            let _ = self;
            f.write_str("invalid dynamic layer")
        }
        #[cfg(not(target_family = "wasm"))]
        match self {
            Self::EmptyLayerName => f.write_str("dynamic layer type name must not be empty"),
            Self::TooManyProperties(n) => {
                write!(f, "dynamic layer type has {n} properties, exceeding the limit of {MAX_DYNAMIC_PROPERTIES}")
            }
            Self::TooManyDataDrivenPaintProperties(n) => write!(
                f,
                "dynamic layer type has {n} data-driven paint properties, exceeding the limit of {MAX_DYNAMIC_DATA_DRIVEN_PAINT}"
            ),
            Self::EmptyPropertyName => f.write_str("dynamic property name must not be empty"),
            Self::DuplicatePropertyName(name) => write!(f, "duplicate dynamic property name '{name}'"),
            Self::TransitionNameCollision(name) => {
                write!(f, "property '{name}' collides with a paint property transition name")
            }
            Self::EmptyEnumVariants(name) => write!(f, "enum property '{name}' must declare at least one variant"),
            Self::DuplicateEnumVariant { property, variant } => {
                write!(f, "enum property '{property}' has duplicate variant '{variant}'")
            }
            Self::InvalidEnumDefault { property, default, count } => {
                write!(f, "enum property '{property}' default {default} is out of range for {count} variants")
            }
            Self::InvalidAttribute { property, reason } => {
                write!(f, "invalid attribute on property '{property}': {reason}")
            }
            Self::DuplicateAttributeName(name) => write!(f, "duplicate paint attribute name '{name}'"),
            Self::InvalidResource { property, reason } => {
                write!(f, "invalid resource property '{property}': {reason}")
            }
        }
    }
}

impl std::error::Error for DynamicLayerError {}

#[inline]
fn err_str(s: &str) -> String {
    #[cfg(all(target_family = "wasm", not(test)))]
    {
        let _ = s;
        String::new()
    }
    #[cfg(not(all(target_family = "wasm", not(test))))]
    {
        s.to_owned()
    }
}

#[inline]
const fn err_reason(reason: &'static str) -> &'static str {
    #[cfg(all(target_family = "wasm", not(test)))]
    {
        let _ = reason;
        ""
    }
    #[cfg(not(all(target_family = "wasm", not(test))))]
    {
        reason
    }
}

/// Validates `desc` without allocating leaked state.
pub fn validate_dynamic_layer_desc(desc: &DynamicLayerDesc) -> Result<(), DynamicLayerError> {
    if desc.info.name.is_empty() {
        return Err(DynamicLayerError::EmptyLayerName);
    }
    if desc.properties.len() > MAX_DYNAMIC_PROPERTIES {
        return Err(DynamicLayerError::TooManyProperties(desc.properties.len()));
    }

    let mut data_driven_paint = 0usize;

    for (i, prop) in desc.properties.iter().enumerate() {
        let prior = &desc.properties[..i];
        if prop.name.is_empty() {
            return Err(DynamicLayerError::EmptyPropertyName);
        }
        if prior.iter().any(|p| p.name == prop.name) {
            return Err(DynamicLayerError::DuplicatePropertyName(err_str(prop.name)));
        }
        if prop.scope == PropertyScope::Paint && prop.data_driven {
            data_driven_paint += 1;
        }
        if let DynamicDefault::Enum { variants, default } = &prop.default {
            if variants.is_empty() {
                return Err(DynamicLayerError::EmptyEnumVariants(err_str(prop.name)));
            }
            if (*default as usize) >= variants.len() {
                return Err(DynamicLayerError::InvalidEnumDefault {
                    property: err_str(prop.name),
                    default: *default,
                    count: variants.len(),
                });
            }
            for (j, &variant) in variants.iter().enumerate() {
                if variants[..j].contains(&variant) {
                    return Err(DynamicLayerError::DuplicateEnumVariant {
                        property: err_str(prop.name),
                        variant: err_str(variant),
                    });
                }
            }
        }
        if prop.resource.is_some() {
            validate_resource(desc, prop)?;
        }
        if let Some(attr) = prop.attribute {
            let reason = if attr.is_empty() {
                Some(err_reason("attribute name must not be empty"))
            } else if prop.scope != PropertyScope::Paint {
                Some(err_reason("attributes are only supported on paint properties"))
            } else if !prop.data_driven {
                Some(err_reason("attributes require a data-driven paint property"))
            } else if !prop.default.supports_paint_binder() {
                Some(err_reason("attributes are not supported on String or LatLng paint properties"))
            } else {
                None
            };
            if let Some(reason) = reason {
                return Err(DynamicLayerError::InvalidAttribute { property: err_str(prop.name), reason });
            }
            if prior.iter().any(|p| p.attribute == Some(attr)) {
                return Err(DynamicLayerError::DuplicateAttributeName(err_str(attr)));
            }
        }
    }

    if data_driven_paint > MAX_DYNAMIC_DATA_DRIVEN_PAINT {
        return Err(DynamicLayerError::TooManyDataDrivenPaintProperties(data_driven_paint));
    }

    // Reject any property named `<paint>-transition` where `<paint>` is also a
    // paint property of this layer type.
    for prop in &desc.properties {
        if let Some(base) = prop.name.strip_suffix("-transition")
            && desc.properties.iter().any(|p| p.scope == PropertyScope::Paint && p.name == base)
        {
            return Err(DynamicLayerError::TransitionNameCollision(err_str(prop.name)));
        }
    }

    Ok(())
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn validate_resource(desc: &DynamicLayerDesc, prop: &DynamicPropertyDesc) -> Result<(), DynamicLayerError> {
    let Some(spec) = prop.resource else {
        return Ok(());
    };
    let paint = prop.scope == PropertyScope::Paint;
    let reason = if spec.usage.is_empty() {
        err_reason("resource properties must name at least one stage")
    } else if !matches!(prop.default, DynamicDefault::String(_)) {
        err_reason("resource properties hold a URL string")
    } else if paint && spec.usage != ResourceUse::DRAW {
        err_reason("only drawing reads a paint resource property")
    } else if paint && prop.data_driven {
        err_reason("paint resource properties name one file for the layer")
    } else if !paint && desc.info.source != SourceKind::Geometry {
        err_reason("layout resource properties need a geometry layer")
    } else if prop.attribute.is_some() || prop.paint_lays_out {
        err_reason("resource properties take no attribute and don't lay out paint")
    } else if prop.transitions {
        err_reason("resource properties do not support transitions")
    } else {
        return Ok(());
    };
    Err(DynamicLayerError::InvalidResource { property: err_str(prop.name), reason })
}

/// A validated, process-lifetime dynamic style layer type.
#[derive(Debug)]
pub struct DynamicStyleLayerType {
    info: LayerTypeInfo,
    paint_properties: Vec<DynamicPropertyDesc>,
    layout_properties: Vec<DynamicPropertyDesc>,
    /// `(name, scope, scope_slot)` sorted by `name`.
    by_name: Vec<(&'static str, PropertyScope, usize)>,
    reports_content_elevation: bool,
    self_ref: OnceCell<&'static Self>,
}

impl DynamicStyleLayerType {
    /// Whether the layout of the type's tiles reads files
    /// ([`ResourceUse::lays_out`]).
    #[must_use]
    pub fn lays_out_resources(&self) -> bool {
        self.layout_properties.iter().any(|prop| prop.resource.is_some_and(|spec| spec.usage.lays_out()))
    }

    /// Validates `desc` and leaks a process-lifetime [`DynamicStyleLayerType`].
    /// Validation runs before allocation/leaking so errors never leak.
    pub fn leak(desc: DynamicLayerDesc) -> Result<&'static Self, DynamicLayerError> {
        validate_dynamic_layer_desc(&desc)?;

        let mut paint_properties = Vec::new();
        let mut layout_properties = Vec::new();
        let mut by_name = Vec::with_capacity(desc.properties.len());

        for prop in desc.properties {
            let name = prop.name;
            match prop.scope {
                PropertyScope::Paint => {
                    let slot = paint_properties.len();
                    paint_properties.push(prop);
                    by_name.push((name, PropertyScope::Paint, slot));
                }
                PropertyScope::Layout => {
                    let slot = layout_properties.len();
                    layout_properties.push(prop);
                    by_name.push((name, PropertyScope::Layout, slot));
                }
            }
        }
        sort::sort_by_key(&mut by_name, |&(name, _, _)| name);

        let leaked: &'static Self = Box::leak(Box::new(DynamicStyleLayerType {
            info: desc.info,
            paint_properties,
            layout_properties,
            by_name,
            reports_content_elevation: desc.reports_content_elevation,
            self_ref: OnceCell::new(),
        }));
        let _ = leaked.self_ref.set(leaked);
        Ok(leaked)
    }

    fn static_ref(&self) -> &'static Self {
        // Every `DynamicStyleLayerType` is created via `leak`, which sets `self_ref`.
        // Fallback avoids panicking without runtime `OnceLock` initialization.
        static EMPTY: DynamicStyleLayerType = DynamicStyleLayerType {
            info: LayerTypeInfo { name: "", source: SourceKind::None, from_json: false },
            paint_properties: Vec::new(),
            layout_properties: Vec::new(),
            by_name: Vec::new(),
            reports_content_elevation: false,
            self_ref: OnceCell::new(),
        };
        self.self_ref.get().copied().unwrap_or(&EMPTY)
    }

    #[must_use]
    pub fn info(&self) -> LayerTypeInfo {
        self.info
    }

    /// Paint properties in 0-based declaration order.
    #[must_use]
    pub fn paint_properties(&self) -> &[DynamicPropertyDesc] {
        &self.paint_properties
    }

    /// Layout properties in 0-based declaration order.
    #[must_use]
    pub fn layout_properties(&self) -> &[DynamicPropertyDesc] {
        &self.layout_properties
    }

    #[must_use]
    pub fn paint_property(&self, slot: usize) -> Option<&DynamicPropertyDesc> {
        self.paint_properties.get(slot)
    }

    #[must_use]
    pub fn layout_property(&self, slot: usize) -> Option<&DynamicPropertyDesc> {
        self.layout_properties.get(slot)
    }

    /// Looks up a property by style-spec name, returning its scope and 0-based
    /// index within that scope.
    #[must_use]
    pub fn find_property(&self, name: &str) -> Option<(PropertyScope, usize)> {
        let idx = self.by_name.binary_search_by_key(&name, |&(n, _, _)| n).ok()?;
        let (_, scope, slot) = self.by_name[idx];
        Some((scope, slot))
    }

    /// Resolves `name` to `(scope, slot, is_transition)`.
    fn resolve(&self, name: &str) -> Option<(PropertyScope, usize, bool)> {
        if let Some((scope, slot)) = self.find_property(name) {
            return Some((scope, slot, false));
        }
        let base = name.strip_suffix("-transition")?;
        let (scope, slot) = self.find_property(base)?;
        (scope == PropertyScope::Paint).then_some((scope, slot, true))
    }

    #[must_use]
    pub fn default_paint(&self) -> Vec<DynamicTransitionable> {
        let mut out = Vec::with_capacity(self.paint_properties.len());
        for prop in &self.paint_properties {
            out.push(prop.default.undefined_transitionable());
        }
        out
    }

    #[must_use]
    pub fn default_layout(&self) -> Vec<DynamicPropertyValue> {
        let mut out = Vec::with_capacity(self.layout_properties.len());
        for prop in &self.layout_properties {
            out.push(prop.default.undefined_value());
        }
        out
    }

    #[must_use]
    pub fn default_evaluated_paint(&self) -> DynamicEvaluatedPaint {
        let mut values = Vec::with_capacity(self.paint_properties.len());
        for prop in &self.paint_properties {
            values.push(prop.default.default_evaluated());
        }
        DynamicEvaluatedPaint { values }
    }
}

/// One dynamic property's style value (undefined, constant, or expression).
#[derive(Debug)]
pub enum DynamicPropertyValue {
    Float(PropertyValue<f32>),
    Bool(PropertyValue<bool>),
    Color(PropertyValue<Color>),
    Vec2(PropertyValue<[f32; 2]>),
    LatLng(PropertyValue<LatLng>),
    Rotation(PropertyValue<Rotation>),
    String(PropertyValue<String>),
    Enum(PropertyValue<String>),
}

impl PartialEq for DynamicPropertyValue {
    #[inline(never)]
    fn eq(&self, other: &Self) -> bool {
        each_kind!((self, other), Self, (a, b) => a == b, _ => false)
    }
}

impl Clone for DynamicPropertyValue {
    #[inline(never)]
    fn clone(&self) -> Self {
        match self {
            Self::Float(v) => Self::Float(v.clone()),
            Self::Bool(v) => Self::Bool(v.clone()),
            Self::Color(v) => Self::Color(v.clone()),
            Self::Vec2(v) => Self::Vec2(v.clone()),
            Self::LatLng(v) => Self::LatLng(v.clone()),
            Self::Rotation(v) => Self::Rotation(v.clone()),
            Self::String(v) => Self::String(v.clone()),
            Self::Enum(v) => Self::Enum(v.clone()),
        }
    }
}

impl DynamicPropertyValue {
    /// Converts a style JSON value for `desc`.
    #[inline(never)]
    pub fn convert(
        desc: &DynamicPropertyDesc,
        value: &Convertible<'_>,
        functions: &Arc<Functions>,
    ) -> Result<Self, ConversionError> {
        let info = desc.property_info();
        let converted = match &desc.default {
            DynamicDefault::Float(_) => PropertyValue::<f32>::convert(value, &info, functions).map(Self::Float),
            DynamicDefault::Bool(_) => PropertyValue::<bool>::convert(value, &info, functions).map(Self::Bool),
            DynamicDefault::Color(_) => PropertyValue::<Color>::convert(value, &info, functions).map(Self::Color),
            DynamicDefault::Vec2(_) => PropertyValue::<[f32; 2]>::convert(value, &info, functions).map(Self::Vec2),
            DynamicDefault::LatLng(_) => PropertyValue::<LatLng>::convert(value, &info, functions).map(Self::LatLng),
            DynamicDefault::Rotation(_) => {
                PropertyValue::<Rotation>::convert(value, &info, functions).map(Self::Rotation)
            }
            DynamicDefault::String(_) => PropertyValue::<String>::convert(value, &info, functions).map(Self::String),
            DynamicDefault::Enum { variants, .. } => {
                let converted = PropertyValue::<String>::convert(value, &info, functions)?;
                if let PropertyValue::Constant(ref s) = converted
                    && !variants.contains(&s.as_str())
                {
                    #[cfg(target_family = "wasm")]
                    return Err(ConversionError::new("invalid enum value"));
                    #[cfg(not(target_family = "wasm"))]
                    return Err(ConversionError::new(format!("invalid value '{s}' for enum property '{}'", desc.name)));
                }
                Ok(Self::Enum(converted))
            }
        }?;
        #[cfg(target_family = "wasm")]
        if (desc.paint_lays_out || desc.resource.is_some()) && converted.dependencies().intersects(Dependency::CAMERA) {
            return Err(ConversionError::new("camera expressions not supported"));
        }
        #[cfg(not(target_family = "wasm"))]
        {
            if desc.paint_lays_out && converted.dependencies().intersects(Dependency::CAMERA) {
                return Err(ConversionError::new(
                    "camera expressions are only supported in non-data-driven paint properties",
                ));
            }
            if desc.resource.is_some() && converted.dependencies().intersects(Dependency::CAMERA) {
                // A URL that followed the camera would load files as it moves.
                return Err(ConversionError::new("a resource property's URL can't depend on the camera"));
            }
        }
        Ok(converted)
    }

    /// Whether a string resource property's evaluated URL can originate from
    /// untrusted tile feature data rather than style-authored literals.
    ///
    /// A style expression that branches on feature properties (such as `match`
    /// or `case`) is still style-trusted when every possible output is a
    /// style-authored literal.
    #[must_use]
    pub fn url_from_tile_data(&self) -> bool {
        let Self::String(PropertyValue::Expression(expression)) = self else {
            return false;
        };
        if expression.is_feature_constant() {
            return false;
        }
        expression.possible_outputs().iter().any(Option::is_none)
    }

    fn expr_base(&self) -> Option<&PropertyExpressionBase> {
        each_kind!(self, v => v.as_expression().map(|e| &**e))
    }

    #[must_use]
    pub fn style_property(&self) -> StyleProperty {
        each_kind!(self, v => v.style_property())
    }

    #[must_use]
    pub fn is_undefined(&self) -> bool {
        each_kind!(self, v => v.is_undefined())
    }

    #[must_use]
    pub fn is_data_driven(&self) -> bool {
        self.expr_base().is_some_and(crate::property::value::expr_is_data_driven)
    }

    #[must_use]
    pub fn has_data_driven_property_difference(&self, other: &Self) -> bool {
        (self.is_data_driven() || other.is_data_driven()) && self != other
    }

    #[must_use]
    pub fn dependencies(&self) -> Dependency {
        self.expr_base().map_or(Dependency::NONE, PropertyExpressionBase::dependencies)
    }

    #[must_use]
    pub fn global_state_refs(&self) -> Option<&VecSet<String>> {
        self.expr_base().and_then(PropertyExpressionBase::global_state_refs)
    }

    #[must_use]
    pub fn host_function_refs(&self) -> Option<&VecSet<String>> {
        self.expr_base().and_then(PropertyExpressionBase::host_function_refs)
    }
}

/// One dynamic paint property's value and transition options.
#[derive(Debug, PartialEq)]
pub enum DynamicTransitionable {
    Float(TransitionableValue<PropertyValue<f32>>),
    Bool(TransitionableValue<PropertyValue<bool>>),
    Color(TransitionableValue<PropertyValue<Color>>),
    Vec2(TransitionableValue<PropertyValue<[f32; 2]>>),
    LatLng(TransitionableValue<PropertyValue<LatLng>>),
    Rotation(TransitionableValue<PropertyValue<Rotation>>),
    String(TransitionableValue<PropertyValue<String>>),
    Enum(TransitionableValue<PropertyValue<String>>),
}

impl Clone for DynamicTransitionable {
    #[inline(never)]
    fn clone(&self) -> Self {
        match self {
            Self::Float(v) => Self::Float(v.clone()),
            Self::Bool(v) => Self::Bool(v.clone()),
            Self::Color(v) => Self::Color(v.clone()),
            Self::Vec2(v) => Self::Vec2(v.clone()),
            Self::LatLng(v) => Self::LatLng(v.clone()),
            Self::Rotation(v) => Self::Rotation(v.clone()),
            Self::String(v) => Self::String(v.clone()),
            Self::Enum(v) => Self::Enum(v.clone()),
        }
    }
}

impl DynamicTransitionable {
    #[inline(never)]
    #[must_use]
    pub fn style_property(&self, transition: bool) -> StyleProperty {
        if transition {
            return make_transition_style_property(self.options());
        }
        each_kind!(self, v => v.value.style_property())
    }

    #[must_use]
    pub(crate) fn options(&self) -> &PropertyTransition {
        each_kind!(self, v => &v.options)
    }

    #[inline(never)]
    fn set_options(&mut self, options: PropertyTransition) {
        each_kind!(self, v => v.options = options);
    }

    #[inline(never)]
    fn value_eq(&self, value: &DynamicPropertyValue) -> bool {
        each_kind!((self, value), DynamicPropertyValue, (a, b) => a.value == *b, _ => false)
    }

    #[inline(never)]
    fn set_value(&mut self, value: DynamicPropertyValue) {
        each_kind!((self, value), DynamicPropertyValue, (a, b) => a.value = b, _ => {});
    }

    #[must_use]
    pub fn has_data_driven_property_difference(&self, other: &Self) -> bool {
        let dd = |v: &Self| v.expr_base().is_some_and(crate::property::value::expr_is_data_driven);
        (dd(self) || dd(other)) && self.value_differs(other)
    }

    #[must_use]
    pub fn value_differs(&self, other: &Self) -> bool {
        each_kind!((self, other), Self, (a, b) => a.value != b.value, _ => true)
    }

    fn expr_base(&self) -> Option<&PropertyExpressionBase> {
        each_kind!(self, v => v.value.as_expression().map(|e| &**e))
    }

    #[must_use]
    pub fn dependencies(&self) -> Dependency {
        self.expr_base().map_or(Dependency::NONE, PropertyExpressionBase::dependencies)
    }

    #[must_use]
    pub fn global_state_refs(&self) -> Option<&VecSet<String>> {
        self.expr_base().and_then(PropertyExpressionBase::global_state_refs)
    }

    #[must_use]
    pub fn host_function_refs(&self) -> Option<&VecSet<String>> {
        self.expr_base().and_then(PropertyExpressionBase::host_function_refs)
    }

    #[inline(never)]
    #[must_use]
    pub fn untransitioned(&self) -> DynamicTransitioning {
        match self {
            Self::Float(v) => DynamicTransitioning::Float(TransitioningValue::new(v.value.clone())),
            Self::Bool(v) => DynamicTransitioning::Bool(TransitioningValue::new(v.value.clone())),
            Self::Color(v) => DynamicTransitioning::Color(TransitioningValue::new(v.value.clone())),
            Self::Vec2(v) => DynamicTransitioning::Vec2(TransitioningValue::new(v.value.clone())),
            Self::LatLng(v) => DynamicTransitioning::LatLng(TransitioningValue::new(v.value.clone())),
            Self::Rotation(v) => DynamicTransitioning::Rotation(TransitioningValue::new(v.value.clone())),
            Self::String(v) => DynamicTransitioning::String(TransitioningValue::new(v.value.clone())),
            Self::Enum(v) => DynamicTransitioning::Enum(TransitioningValue::new(v.value.clone())),
        }
    }

    #[must_use]
    pub fn transitioned(&self, parameters: &TransitionParameters, prior: DynamicTransitioning) -> DynamicTransitioning {
        match (self, prior) {
            (Self::Float(v), DynamicTransitioning::Float(p)) => {
                DynamicTransitioning::Float(v.transition(parameters, p))
            }
            (Self::Bool(v), DynamicTransitioning::Bool(p)) => DynamicTransitioning::Bool(v.transition(parameters, p)),
            (Self::Color(v), DynamicTransitioning::Color(p)) => {
                DynamicTransitioning::Color(v.transition(parameters, p))
            }
            (Self::Vec2(v), DynamicTransitioning::Vec2(p)) => DynamicTransitioning::Vec2(v.transition(parameters, p)),
            (Self::LatLng(v), DynamicTransitioning::LatLng(p)) => {
                DynamicTransitioning::LatLng(v.transition(parameters, p))
            }
            (Self::Rotation(v), DynamicTransitioning::Rotation(p)) => {
                DynamicTransitioning::Rotation(v.transition(parameters, p))
            }
            (Self::String(v), DynamicTransitioning::String(p)) => {
                DynamicTransitioning::String(v.transition(parameters, p))
            }
            (Self::Enum(v), DynamicTransitioning::Enum(p)) => DynamicTransitioning::Enum(v.transition(parameters, p)),
            _ => self.untransitioned(),
        }
    }
}

/// One dynamic paint property in transition.
#[derive(Clone, Debug)]
pub enum DynamicTransitioning {
    Float(TransitioningValue<PropertyValue<f32>>),
    Bool(TransitioningValue<PropertyValue<bool>>),
    Color(TransitioningValue<PropertyValue<Color>>),
    Vec2(TransitioningValue<PropertyValue<[f32; 2]>>),
    LatLng(TransitioningValue<PropertyValue<LatLng>>),
    Rotation(TransitioningValue<PropertyValue<Rotation>>),
    String(TransitioningValue<PropertyValue<String>>),
    Enum(TransitioningValue<PropertyValue<String>>),
}

impl DynamicTransitioning {
    #[must_use]
    pub fn has_transition(&self) -> bool {
        each_kind!(self, v => v.has_transition())
    }

    #[must_use]
    pub fn dependencies(&self) -> Dependency {
        let base = each_kind!(self, v => v.value().as_expression().map(|e| &**e));
        base.map_or(Dependency::NONE, PropertyExpressionBase::dependencies)
    }

    pub fn evaluate_with_previous(
        &mut self,
        default: &DynamicDefault,
        parameters: &PropertyEvaluationParameters,
        previous: &DynamicEvaluated,
    ) -> DynamicEvaluated {
        match (self, default, previous) {
            (Self::Float(u), DynamicDefault::Float(d), DynamicEvaluated::Float(p)) => {
                DynamicEvaluated::Float(u.evaluate_with_previous(Evaluated::plain, parameters, *d, p))
            }
            (Self::Bool(u), DynamicDefault::Bool(d), DynamicEvaluated::Bool(p)) => {
                DynamicEvaluated::Bool(u.evaluate_with_previous(Evaluated::plain, parameters, *d, p))
            }
            (Self::Color(u), DynamicDefault::Color(d), DynamicEvaluated::Color(p)) => {
                DynamicEvaluated::Color(u.evaluate_with_previous(Evaluated::plain, parameters, *d, p))
            }
            (Self::Vec2(u), DynamicDefault::Vec2(d), DynamicEvaluated::Vec2(p)) => {
                DynamicEvaluated::Vec2(u.evaluate_with_previous(Evaluated::plain, parameters, *d, p))
            }
            (Self::LatLng(u), DynamicDefault::LatLng(d), DynamicEvaluated::LatLng(p)) => {
                DynamicEvaluated::LatLng(u.evaluate_with_previous(Evaluated::plain, parameters, *d, p))
            }
            (Self::Rotation(u), DynamicDefault::Rotation(d), DynamicEvaluated::Rotation(p)) => {
                DynamicEvaluated::Rotation(u.evaluate_with_previous(Evaluated::plain, parameters, *d, p))
            }
            (Self::String(u), DynamicDefault::String(d), DynamicEvaluated::String(p)) => {
                DynamicEvaluated::String(u.evaluate_with_previous(Evaluated::plain, parameters, (*d).to_owned(), p))
            }
            (Self::Enum(u), DynamicDefault::Enum { variants, default: idx }, DynamicEvaluated::Enum(p)) => {
                let def = variants.get(*idx as usize).copied().unwrap_or_default().to_owned();
                let mut eval = u.evaluate_with_previous(Evaluated::plain, parameters, def.clone(), p);
                if let Evaluated::Constant(ref mut s) = eval
                    && !variants.contains(&s.as_str())
                {
                    *s = def;
                }
                DynamicEvaluated::Enum(eval)
            }
            _ => default.default_evaluated(),
        }
    }
}

/// One dynamic paint property evaluated for a frame.
#[derive(Debug, PartialEq, mln_wire::Wire)]
pub enum DynamicEvaluated {
    Float(Evaluated<f32>),
    Bool(Evaluated<bool>),
    Color(Evaluated<Color>),
    Vec2(Evaluated<[f32; 2]>),
    LatLng(Evaluated<LatLng>),
    Rotation(Evaluated<Rotation>),
    String(Evaluated<String>),
    Enum(Evaluated<String>),
}

impl Clone for DynamicEvaluated {
    #[inline(never)]
    fn clone(&self) -> Self {
        match self {
            Self::Float(v) => Self::Float(v.clone()),
            Self::Bool(v) => Self::Bool(v.clone()),
            Self::Color(v) => Self::Color(v.clone()),
            Self::Vec2(v) => Self::Vec2(v.clone()),
            Self::LatLng(v) => Self::LatLng(v.clone()),
            Self::Rotation(v) => Self::Rotation(v.clone()),
            Self::String(v) => Self::String(v.clone()),
            Self::Enum(v) => Self::Enum(v.clone()),
        }
    }
}

impl DynamicEvaluated {
    fn expr_base(&self) -> Option<&PropertyExpressionBase> {
        each_kind!(self, v => v.expression_base())
    }

    #[must_use]
    pub fn is_constant(&self) -> bool {
        self.expr_base().is_none()
    }

    #[must_use]
    pub fn dependencies(&self) -> Dependency {
        self.expr_base().map_or(Dependency::NONE, PropertyExpressionBase::dependencies)
    }

    #[must_use]
    pub fn global_state_refs(&self) -> Option<&VecSet<String>> {
        self.expr_base().and_then(PropertyExpressionBase::global_state_refs)
    }

    #[must_use]
    pub fn host_function_refs(&self) -> Option<&VecSet<String>> {
        self.expr_base().and_then(PropertyExpressionBase::host_function_refs)
    }

    #[must_use]
    pub fn as_float(&self) -> Option<&Evaluated<f32>> {
        match self {
            Self::Float(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_bool(&self) -> Option<&Evaluated<bool>> {
        match self {
            Self::Bool(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_color(&self) -> Option<&Evaluated<Color>> {
        match self {
            Self::Color(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_vec2(&self) -> Option<&Evaluated<[f32; 2]>> {
        match self {
            Self::Vec2(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_lat_lng(&self) -> Option<&Evaluated<LatLng>> {
        match self {
            Self::LatLng(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_rotation(&self) -> Option<&Evaluated<Rotation>> {
        match self {
            Self::Rotation(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_string(&self) -> Option<&Evaluated<String>> {
        match self {
            Self::String(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_enum(&self) -> Option<&Evaluated<String>> {
        match self {
            Self::Enum(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn uniform_float(&self) -> Option<f32> {
        self.as_float().map(|v| *v.uniform())
    }

    #[must_use]
    pub fn uniform_bool(&self) -> Option<bool> {
        self.as_bool().map(|v| *v.uniform())
    }

    #[must_use]
    pub fn uniform_color(&self) -> Option<Color> {
        self.as_color().map(|v| *v.uniform())
    }

    #[must_use]
    pub fn uniform_vec2(&self) -> Option<[f32; 2]> {
        self.as_vec2().map(|v| *v.uniform())
    }

    #[must_use]
    pub fn uniform_lat_lng(&self) -> Option<LatLng> {
        self.as_lat_lng().map(|v| *v.uniform())
    }

    #[must_use]
    pub fn uniform_rotation(&self) -> Option<Rotation> {
        self.as_rotation().map(|v| *v.uniform())
    }

    #[must_use]
    pub fn uniform_str(&self) -> Option<&str> {
        match self {
            Self::String(v) | Self::Enum(v) => Some(v.uniform().as_str()),
            _ => None,
        }
    }

    #[must_use]
    pub fn constant_float(&self) -> Option<f32> {
        self.as_float().and_then(Evaluated::constant)
    }

    #[must_use]
    pub fn constant_color(&self) -> Option<Color> {
        self.as_color().and_then(Evaluated::constant)
    }

    #[must_use]
    pub fn constant_or_float(&self, default: f32) -> f32 {
        self.constant_float().unwrap_or(default)
    }

    #[must_use]
    pub fn constant_or_color(&self, default: Color) -> Color {
        self.constant_color().unwrap_or(default)
    }

    /// Resolves a uniform enum value against `variants`, falling back to
    /// `default` when not found. Returns `None` if this value is not `Enum`.
    #[must_use]
    pub fn enum_index(&self, variants: &[&str], default: u32) -> Option<u32> {
        let s = self.as_enum()?.uniform().as_str();
        Some(variants.iter().position(|&v| v == s).map_or(default, |idx| idx as u32))
    }

    /// Evaluates a float property against a feature context (for `hit()`).
    #[must_use]
    pub fn evaluate_float(&self, context: &EvaluationContext<'_>) -> Option<f32> {
        self.as_float().map(|v| v.evaluate(context))
    }

    /// Evaluates a bool property against a feature context (for `hit()`).
    #[must_use]
    pub fn evaluate_bool(&self, context: &EvaluationContext<'_>) -> Option<bool> {
        self.as_bool().map(|v| v.evaluate(context))
    }

    /// Evaluates a color property against a feature context (for `hit()`).
    #[must_use]
    pub fn evaluate_color(&self, context: &EvaluationContext<'_>) -> Option<Color> {
        self.as_color().map(|v| v.evaluate(context))
    }

    /// Evaluates a vec2 property against a feature context (for `hit()`).
    #[must_use]
    pub fn evaluate_vec2(&self, context: &EvaluationContext<'_>) -> Option<[f32; 2]> {
        self.as_vec2().map(|v| v.evaluate(context))
    }

    #[must_use]
    pub fn evaluate_rotation(&self, context: &EvaluationContext<'_>) -> Option<Rotation> {
        self.as_rotation().map(|v| v.evaluate(context))
    }

    /// Evaluates a string property against a feature context (for `hit()`).
    #[must_use]
    pub fn evaluate_string(&self, context: &EvaluationContext<'_>) -> Option<String> {
        match self {
            Self::String(v) | Self::Enum(v) => Some(v.evaluate(context)),
            _ => None,
        }
    }

    /// Evaluates an enum property against a feature context, returning the
    /// variant index (or `default` if the evaluated string is not in `variants`).
    #[must_use]
    pub fn evaluate_enum_index(&self, context: &EvaluationContext<'_>, variants: &[&str], default: u32) -> Option<u32> {
        let s = self.as_enum()?.evaluate(context);
        Some(variants.iter().position(|&v| v == s).map_or(default, |idx| idx as u32))
    }
}

/// The transitioning paint values of a [`DynamicLayerStyle`], indexed by
/// 0-based paint slot.
#[derive(Clone, Debug, Default)]
pub struct DynamicTransitioningPaint {
    pub values: Vec<DynamicTransitioning>,
}

impl DynamicTransitioningPaint {
    #[must_use]
    pub fn has_transition(&self) -> bool {
        self.values.iter().any(DynamicTransitioning::has_transition)
    }

    #[must_use]
    pub fn dependencies(&self) -> Dependency {
        self.values.iter().fold(Dependency::NONE, |acc, v| acc | v.dependencies())
    }

    #[must_use]
    pub fn evaluate_with_previous(
        &mut self,
        layer_type: &DynamicStyleLayerType,
        parameters: &PropertyEvaluationParameters,
        previous: &DynamicEvaluatedPaint,
    ) -> DynamicEvaluatedPaint {
        let props = layer_type.paint_properties();
        let len = self.values.len().min(props.len());
        let mut values = Vec::with_capacity(len);
        let mut slot = 0;
        while slot < len {
            let desc = &props[slot];
            let uneval = &mut self.values[slot];
            let val = if let Some(prev) = previous.values.get(slot) {
                uneval.evaluate_with_previous(&desc.default, parameters, prev)
            } else {
                let fallback = desc.default.default_evaluated();
                uneval.evaluate_with_previous(&desc.default, parameters, &fallback)
            };
            values.push(val);
            slot += 1;
        }
        DynamicEvaluatedPaint { values }
    }
}

/// The evaluated paint values of a [`DynamicLayerStyle`] for one frame,
/// indexed by 0-based paint slot.
#[derive(Clone, Debug, Default, PartialEq, mln_wire::Wire)]
pub struct DynamicEvaluatedPaint {
    pub values: Vec<DynamicEvaluated>,
}

impl DynamicEvaluatedPaint {
    #[must_use]
    pub fn get(&self, slot: usize) -> Option<&DynamicEvaluated> {
        self.values.get(slot)
    }

    /// Bit `i` is set when the `i`-th data-driven paint property is constant.
    #[must_use]
    pub fn constants_mask(&self, layer_type: &DynamicStyleLayerType) -> u64 {
        let mut mask = 0u64;
        let mut dd_index = 0u32;
        let props = layer_type.paint_properties();
        let len = props.len().min(self.values.len());
        let mut i = 0;
        while i < len {
            if props[i].data_driven {
                if self.values[i].is_constant() {
                    mask |= 1u64 << dd_index;
                }
                dd_index += 1;
            }
            i += 1;
        }
        mask
    }

    #[must_use]
    pub fn dependencies(&self) -> Dependency {
        self.values.iter().fold(Dependency::NONE, |acc, v| acc | v.dependencies())
    }

    pub fn collect_global_state_refs(&self, refs: &mut VecSet<String>) {
        for value in &self.values {
            crate::property::set::extend_refs(refs, value.global_state_refs());
        }
    }

    pub fn collect_host_function_refs(&self, refs: &mut VecSet<String>) {
        for value in &self.values {
            crate::property::set::extend_refs(refs, value.host_function_refs());
        }
    }
}

/// The style data of a layer whose type is a [`DynamicStyleLayerType`].
#[derive(Clone)]
pub struct DynamicLayerStyle {
    pub(crate) base: LayerBase,
    /// Layout properties in 0-based declaration order.
    pub layout: Vec<DynamicPropertyValue>,
    /// Paint properties in 0-based declaration order.
    pub paint: Vec<DynamicTransitionable>,
    layer_type: &'static DynamicStyleLayerType,
}

impl std::fmt::Debug for DynamicLayerStyle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicLayerStyle")
            .field("type", &self.layer_type.info.name)
            .field("base", &self.base)
            .field("layout", &self.layout)
            .field("paint", &self.paint)
            .finish()
    }
}

impl DynamicLayerStyle {
    #[must_use]
    pub fn new(layer_type: &'static DynamicStyleLayerType, layer_id: String, source_id: String) -> Self {
        DynamicLayerStyle {
            base: LayerBase::new(layer_id, source_id),
            layout: layer_type.default_layout(),
            paint: layer_type.default_paint(),
            layer_type,
        }
    }

    #[must_use]
    pub fn dynamic_type(&self) -> &'static DynamicStyleLayerType {
        self.layer_type
    }

    #[must_use]
    pub fn recover(style: &Arc<dyn ErasedLayerStyle>) -> Option<Arc<Self>> {
        let any: Arc<dyn Any + Send + Sync> = Arc::<dyn ErasedLayerStyle>::clone(style);
        any.downcast().ok()
    }

    #[must_use]
    pub fn recover_ref(style: &dyn ErasedLayerStyle) -> Option<&Self> {
        let any: &dyn Any = style;
        any.downcast_ref()
    }

    #[must_use]
    pub fn untransitioned_paint(&self) -> DynamicTransitioningPaint {
        let mut values = Vec::with_capacity(self.paint.len());
        for prop in &self.paint {
            values.push(prop.untransitioned());
        }
        DynamicTransitioningPaint { values }
    }

    #[must_use]
    pub fn transitioned_paint(
        &self,
        parameters: &TransitionParameters,
        prior: DynamicTransitioningPaint,
    ) -> DynamicTransitioningPaint {
        let mut prior_iter = prior.values.into_iter();
        let len = self.paint.len().min(self.layer_type.paint_properties.len());
        let mut values = Vec::with_capacity(len);
        for i in 0..len {
            let prop = &self.paint[i];
            let desc = &self.layer_type.paint_properties[i];
            let next = match prior_iter.next() {
                Some(p) if desc.transitions => prop.transitioned(parameters, p),
                _ => prop.untransitioned(),
            };
            values.push(next);
        }
        DynamicTransitioningPaint { values }
    }
    fn for_each_layout_expr(&self, visit: &mut dyn FnMut(&PropertyExpressionBase)) {
        for value in &self.layout {
            if let Some(base) = value.expr_base() {
                visit(base);
            }
        }
        let len = self.layer_type.paint_properties.len().min(self.paint.len());
        for i in 0..len {
            if self.layer_type.paint_properties[i].paint_lays_out
                && let Some(base) = self.paint[i].expr_base()
            {
                visit(base);
            }
        }
    }
}

impl std::ops::Deref for DynamicLayerStyle {
    type Target = LayerBase;
    fn deref(&self) -> &LayerBase {
        &self.base
    }
}

impl std::ops::DerefMut for DynamicLayerStyle {
    fn deref_mut(&mut self) -> &mut LayerBase {
        &mut self.base
    }
}

impl ErasedLayerStyle for DynamicLayerStyle {
    fn base(&self) -> &LayerBase {
        &self.base
    }

    fn info(&self) -> LayerTypeInfo {
        self.layer_type.info
    }

    fn layout_difference(&self, other: &dyn ErasedLayerStyle) -> bool {
        let Some(other) = DynamicLayerStyle::recover_ref(other) else {
            return true;
        };
        if !std::ptr::eq(self.layer_type, other.layer_type) {
            return true;
        }
        if self.layer_type.info.source != SourceKind::Geometry {
            return false;
        }
        if self.base.filter != other.base.filter || self.base.visibility != other.base.visibility {
            return true;
        }
        if self.layout != other.layout {
            return true;
        }
        self.layer_type.paint_properties.iter().enumerate().any(|(slot, desc)| {
            let (Some(a), Some(b)) = (self.paint.get(slot), other.paint.get(slot)) else {
                return true;
            };
            (desc.data_driven && a.has_data_driven_property_difference(b))
                || (desc.paint_lays_out && a.value_differs(b))
        })
    }

    fn layout_dependencies(&self) -> Dependency {
        let mut deps = self.base.filter_dependencies();
        self.for_each_layout_expr(&mut |base| deps |= base.dependencies());
        deps
    }

    fn collect_layout_global_state_refs(&self, refs: &mut VecSet<String>) {
        self.base.collect_filter_global_state_refs(refs);
        self.for_each_layout_expr(&mut |base| crate::property::set::extend_refs(refs, base.global_state_refs()));
    }

    fn collect_layout_host_function_refs(&self, refs: &mut VecSet<String>) {
        self.base.collect_filter_host_function_refs(refs);
        self.for_each_layout_expr(&mut |base| crate::property::set::extend_refs(refs, base.host_function_refs()));
    }

    fn populate_font_stack(&self, _out: &mut VecSet<FontStack>) {}

    fn populate_resource_urls(&self, out: &mut VecSet<String>) {
        fn push_resource(out: &mut VecSet<String>, desc: &DynamicPropertyDesc, value: &PropertyValue<String>) {
            let (Some(_), DynamicDefault::String(default)) = (desc.resource, &desc.default) else {
                return;
            };
            match value {
                PropertyValue::Constant(url) => {
                    if !url.is_empty() {
                        out.insert(url.clone());
                    }
                    return;
                }
                PropertyValue::Expression(expression) => {
                    for url in expression.possible_outputs() {
                        if let Some(url) = url
                            && !url.is_empty()
                        {
                            out.insert(url);
                        }
                    }
                }
                PropertyValue::Undefined => {}
            }
            if !default.is_empty() {
                out.insert((*default).to_owned());
            }
        }
        let layer_type = self.dynamic_type();
        let paint_props = layer_type.paint_properties();
        let paint_len = paint_props.len().min(self.paint.len());
        let mut i = 0;
        while i < paint_len {
            if let DynamicTransitionable::String(value) = &self.paint[i] {
                push_resource(out, &paint_props[i], &value.value);
            }
            i += 1;
        }
        let layout_props = layer_type.layout_properties();
        let layout_len = layout_props.len().min(self.layout.len());
        let mut i = 0;
        while i < layout_len {
            if let DynamicPropertyValue::String(value) = &self.layout[i] {
                push_resource(out, &layout_props[i], value);
            }
            i += 1;
        }
    }

    fn content_elevation(&self) -> Option<&PropertyValue<f32>> {
        None
    }

    fn reports_bucket_elevation(&self) -> bool {
        self.layer_type.reports_content_elevation
    }

    fn layer_type(&self) -> &'static dyn ErasedStyleLayerType {
        self.layer_type
    }

    fn property(&self, name: &str) -> StyleProperty {
        let Some((scope, slot, transition)) = self.layer_type.resolve(name) else {
            return StyleProperty::default();
        };
        match scope {
            PropertyScope::Paint => {
                self.paint.get(slot).map_or_else(StyleProperty::default, |p| p.style_property(transition))
            }
            PropertyScope::Layout => {
                self.layout.get(slot).map_or_else(StyleProperty::default, DynamicPropertyValue::style_property)
            }
        }
    }

    fn serialize_properties(&self, out: &mut ValueObject) {
        #[inline(never)]
        fn insert(out: &mut ValueObject, key: &'static str, name: String, prop: StyleProperty) {
            if prop.kind() == Kind::Undefined {
                return;
            }
            let value = prop.into_value();
            if let Some(Value::Object(existing)) = out.get_mut(key) {
                if !existing.contains_key(&name) {
                    existing.insert(name, value);
                }
            } else {
                let mut inner = ValueObject::new();
                inner.insert(name, value);
                out.insert(key.to_owned(), Value::Object(inner));
            }
        }

        let paint_len = self.layer_type.paint_properties.len().min(self.paint.len());
        for i in 0..paint_len {
            let name = self.layer_type.paint_properties[i].name;
            let prop = &self.paint[i];
            insert(out, "paint", name.to_owned(), prop.style_property(false));
            let transition = prop.style_property(true);
            if transition.kind() != Kind::Undefined {
                insert(out, "paint", [name, "-transition"].concat(), transition);
            }
        }
        let layout_len = self.layer_type.layout_properties.len().min(self.layout.len());
        for i in 0..layout_len {
            insert(
                out,
                "layout",
                self.layer_type.layout_properties[i].name.to_owned(),
                self.layout[i].style_property(),
            );
        }
    }

    fn copy_without_paint(&self, id: &str) -> Arc<dyn ErasedLayerStyle> {
        let mut copy = self.clone();
        copy.base.id = id.to_owned();
        copy.paint = self.layer_type.default_paint();
        Arc::new(copy)
    }
}

#[inline(never)]
fn make_dynamic_mut(style: &mut Arc<dyn ErasedLayerStyle>) -> Option<&mut DynamicLayerStyle> {
    if Arc::get_mut(style).is_none() {
        let copy = DynamicLayerStyle::recover_ref(&**style)?.clone();
        *style = Arc::new(copy);
    }
    let style_mut: &mut dyn ErasedLayerStyle = Arc::get_mut(style)?;
    let any: &mut dyn Any = style_mut;
    any.downcast_mut()
}

impl ErasedStyleLayerType for DynamicStyleLayerType {
    fn info(&self) -> LayerTypeInfo {
        self.info
    }

    fn create(&self, id: &str, source: &str) -> Arc<dyn ErasedLayerStyle> {
        Arc::new(DynamicLayerStyle::new(self.static_ref(), id.to_owned(), source.to_owned()))
    }

    fn set_property(
        &self,
        style: &mut Arc<dyn ErasedLayerStyle>,
        name: &str,
        scope: Option<PropertyScope>,
        value: &Convertible<'_>,
        functions: &Arc<Functions>,
    ) -> Result<(), SetPropertyError> {
        let Some(current) = DynamicLayerStyle::recover_ref(&**style) else {
            return Err(SetPropertyError::Unknown);
        };
        if !std::ptr::eq(current.layer_type, self.static_ref()) {
            return Err(SetPropertyError::Unknown);
        }
        let Some((prop_scope, slot, transition)) = self.resolve(name) else {
            return Err(SetPropertyError::Unknown);
        };
        if scope.is_some_and(|expected| expected != prop_scope) {
            return Err(SetPropertyError::Unknown);
        }

        match prop_scope {
            PropertyScope::Paint => {
                let Some(desc) = self.paint_properties.get(slot) else {
                    return Err(SetPropertyError::Unknown);
                };
                let Some(cur) = current.paint.get(slot) else {
                    return Err(SetPropertyError::Unknown);
                };
                if transition {
                    let mut error = ConversionError::default();
                    let Some(options) = <PropertyTransition as Converter>::convert(value, &mut error) else {
                        return Err(SetPropertyError::Invalid(error));
                    };
                    if *cur.options() != options
                        && let Some(style_mut) = make_dynamic_mut(style)
                        && let Some(slot_mut) = style_mut.paint.get_mut(slot)
                    {
                        slot_mut.set_options(options);
                    }
                } else {
                    let converted =
                        DynamicPropertyValue::convert(desc, value, functions).map_err(SetPropertyError::Invalid)?;
                    if !cur.value_eq(&converted)
                        && let Some(style_mut) = make_dynamic_mut(style)
                        && let Some(slot_mut) = style_mut.paint.get_mut(slot)
                    {
                        slot_mut.set_value(converted);
                    }
                }
                Ok(())
            }
            PropertyScope::Layout => {
                let Some(desc) = self.layout_properties.get(slot) else {
                    return Err(SetPropertyError::Unknown);
                };
                let Some(cur) = current.layout.get(slot) else {
                    return Err(SetPropertyError::Unknown);
                };
                let converted =
                    DynamicPropertyValue::convert(desc, value, functions).map_err(SetPropertyError::Invalid)?;
                if *cur != converted
                    && let Some(style_mut) = make_dynamic_mut(style)
                    && let Some(slot_mut) = style_mut.layout.get_mut(slot)
                {
                    *slot_mut = converted;
                }
                Ok(())
            }
        }
    }

    fn mutate_base(&self, style: &mut Arc<dyn ErasedLayerStyle>, f: &mut dyn FnMut(&mut LayerBase)) {
        if let Some(style_mut) = make_dynamic_mut(style)
            && std::ptr::eq(style_mut.layer_type, self.static_ref())
        {
            f(&mut style_mut.base);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::feature::PropertyMap;
    use crate::registry::StyleRegistry;
    use crate::style::Style;
    use crate::tests::util::StubGeometryTileFeature;
    use crate::time::Instant;

    fn prop(name: &'static str, scope: PropertyScope, default: DynamicDefault) -> DynamicPropertyDesc {
        let transitions = default.default_transitions();
        DynamicPropertyDesc {
            name,
            scope,
            data_driven: false,
            default,
            attribute: None,
            paint_lays_out: false,
            resource: None,
            transitions,
        }
    }

    fn base_desc(properties: Vec<DynamicPropertyDesc>) -> DynamicLayerDesc {
        DynamicLayerDesc {
            info: LayerTypeInfo { name: "test:dynamic", source: SourceKind::Geometry, from_json: true },
            properties,
            reports_content_elevation: false,
        }
    }

    #[test]
    fn validation_rejects_invalid_descriptors() {
        let too_many_props: Vec<DynamicPropertyDesc> = (0..=MAX_DYNAMIC_PROPERTIES)
            .map(|i| {
                prop(Box::leak(format!("p-{i}").into_boxed_str()), PropertyScope::Layout, DynamicDefault::Float(0.0))
            })
            .collect();
        let too_many_dd: Vec<DynamicPropertyDesc> = (0..=MAX_DYNAMIC_DATA_DRIVEN_PAINT)
            .map(|i| DynamicPropertyDesc {
                name: Box::leak(format!("dd-{i}").into_boxed_str()),
                scope: PropertyScope::Paint,
                data_driven: true,
                default: DynamicDefault::Float(0.0),
                attribute: None,
                paint_lays_out: false,
                resource: None,
                transitions: true,
            })
            .collect();
        let resource = |scope, default| DynamicPropertyDesc {
            data_driven: true,
            resource: Some(ResourceSpec { usage: ResourceUse::DRAW, kind: 0 }),
            ..prop("model", scope, default)
        };
        let invalid_resource = |reason| DynamicLayerError::InvalidResource { property: "model".to_owned(), reason };

        let cases: [(&str, DynamicLayerDesc, DynamicLayerError); 20] = [
            (
                "empty layer name",
                DynamicLayerDesc {
                    info: LayerTypeInfo { name: "", source: SourceKind::None, from_json: true },
                    properties: vec![],
                    reports_content_elevation: false,
                },
                DynamicLayerError::EmptyLayerName,
            ),
            (
                "empty property name",
                base_desc(vec![prop("", PropertyScope::Paint, DynamicDefault::Float(1.0))]),
                DynamicLayerError::EmptyPropertyName,
            ),
            (
                "duplicate property name across scopes",
                base_desc(vec![
                    prop("radius", PropertyScope::Paint, DynamicDefault::Float(1.0)),
                    prop("radius", PropertyScope::Layout, DynamicDefault::Float(2.0)),
                ]),
                DynamicLayerError::DuplicatePropertyName("radius".to_owned()),
            ),
            (
                "transition name collision",
                base_desc(vec![
                    prop("radius", PropertyScope::Paint, DynamicDefault::Float(1.0)),
                    prop("radius-transition", PropertyScope::Layout, DynamicDefault::Float(2.0)),
                ]),
                DynamicLayerError::TransitionNameCollision("radius-transition".to_owned()),
            ),
            (
                "too many properties",
                base_desc(too_many_props),
                DynamicLayerError::TooManyProperties(MAX_DYNAMIC_PROPERTIES + 1),
            ),
            (
                "too many data-driven paint properties",
                base_desc(too_many_dd),
                DynamicLayerError::TooManyDataDrivenPaintProperties(MAX_DYNAMIC_DATA_DRIVEN_PAINT + 1),
            ),
            (
                "empty enum variants",
                base_desc(vec![prop("mode", PropertyScope::Paint, DynamicDefault::Enum { variants: &[], default: 0 })]),
                DynamicLayerError::EmptyEnumVariants("mode".to_owned()),
            ),
            (
                "duplicate enum variant",
                base_desc(vec![prop(
                    "mode",
                    PropertyScope::Paint,
                    DynamicDefault::Enum { variants: &["a", "a"], default: 0 },
                )]),
                DynamicLayerError::DuplicateEnumVariant { property: "mode".to_owned(), variant: "a".to_owned() },
            ),
            (
                "enum default out of range",
                base_desc(vec![prop(
                    "mode",
                    PropertyScope::Paint,
                    DynamicDefault::Enum { variants: &["a", "b"], default: 2 },
                )]),
                DynamicLayerError::InvalidEnumDefault { property: "mode".to_owned(), default: 2, count: 2 },
            ),
            (
                "attribute on non-data-driven property",
                base_desc(vec![DynamicPropertyDesc {
                    attribute: Some("a_r"),
                    ..prop("radius", PropertyScope::Paint, DynamicDefault::Float(1.0))
                }]),
                DynamicLayerError::InvalidAttribute {
                    property: "radius".to_owned(),
                    reason: "attributes require a data-driven paint property",
                },
            ),
            (
                "attribute on unsupported type",
                base_desc(vec![DynamicPropertyDesc {
                    data_driven: true,
                    attribute: Some("a_label"),
                    ..prop("label", PropertyScope::Paint, DynamicDefault::String("x"))
                }]),
                DynamicLayerError::InvalidAttribute {
                    property: "label".to_owned(),
                    reason: "attributes are not supported on String or LatLng paint properties",
                },
            ),
            (
                "empty attribute name",
                base_desc(vec![DynamicPropertyDesc {
                    data_driven: true,
                    attribute: Some(""),
                    ..prop("radius", PropertyScope::Paint, DynamicDefault::Float(1.0))
                }]),
                DynamicLayerError::InvalidAttribute {
                    property: "radius".to_owned(),
                    reason: "attribute name must not be empty",
                },
            ),
            (
                "duplicate attribute name",
                base_desc(vec![
                    DynamicPropertyDesc {
                        data_driven: true,
                        attribute: Some("a_val"),
                        ..prop("radius", PropertyScope::Paint, DynamicDefault::Float(1.0))
                    },
                    DynamicPropertyDesc {
                        data_driven: true,
                        attribute: Some("a_val"),
                        ..prop("width", PropertyScope::Paint, DynamicDefault::Float(2.0))
                    },
                ]),
                DynamicLayerError::DuplicateAttributeName("a_val".to_owned()),
            ),
            (
                "resource with empty usage",
                base_desc(vec![DynamicPropertyDesc {
                    resource: Some(ResourceSpec { usage: ResourceUse::NONE, kind: 0 }),
                    ..resource(PropertyScope::Layout, DynamicDefault::String(""))
                }]),
                invalid_resource("resource properties must name at least one stage"),
            ),
            (
                "resource that isn't a string",
                base_desc(vec![resource(PropertyScope::Layout, DynamicDefault::Float(0.0))]),
                invalid_resource("resource properties hold a URL string"),
            ),
            (
                "data-driven resource in paint",
                base_desc(vec![resource(PropertyScope::Paint, DynamicDefault::String(""))]),
                invalid_resource("paint resource properties name one file for the layer"),
            ),
            (
                "resource in paint that layout reads",
                base_desc(vec![DynamicPropertyDesc {
                    data_driven: false,
                    resource: Some(ResourceSpec { usage: ResourceUse::LAYOUT.union(ResourceUse::DRAW), kind: 0 }),
                    ..resource(PropertyScope::Paint, DynamicDefault::String(""))
                }]),
                invalid_resource("only drawing reads a paint resource property"),
            ),
            (
                "resource on a layer without geometry",
                DynamicLayerDesc {
                    info: LayerTypeInfo { name: "test:dynamic", source: SourceKind::Raster, from_json: true },
                    properties: vec![resource(PropertyScope::Layout, DynamicDefault::String(""))],
                    reports_content_elevation: false,
                },
                invalid_resource("layout resource properties need a geometry layer"),
            ),
            (
                "resource with an attribute",
                base_desc(vec![DynamicPropertyDesc {
                    attribute: Some("a_model"),
                    ..resource(PropertyScope::Layout, DynamicDefault::String(""))
                }]),
                invalid_resource("resource properties take no attribute and don't lay out paint"),
            ),
            (
                "resource with transitions enabled",
                base_desc(vec![DynamicPropertyDesc {
                    data_driven: false,
                    transitions: true,
                    ..resource(PropertyScope::Paint, DynamicDefault::String(""))
                }]),
                invalid_resource("resource properties do not support transitions"),
            ),
        ];

        for (label, desc, expected) in cases {
            assert_eq!(DynamicStyleLayerType::leak(desc).unwrap_err(), expected, "case: {label}");
        }
    }

    fn all_types_layer_type() -> &'static DynamicStyleLayerType {
        static LAYER_TYPE: OnceCell<&'static DynamicStyleLayerType> = OnceCell::new();
        LAYER_TYPE.get_or_init(|| {
            DynamicStyleLayerType::leak(DynamicLayerDesc {
                info: LayerTypeInfo { name: "test:all-types", source: SourceKind::Geometry, from_json: true },
                properties: vec![
                    DynamicPropertyDesc {
                        data_driven: true,
                        attribute: Some("a_radius"),
                        ..prop("p-float", PropertyScope::Paint, DynamicDefault::Float(4.0))
                    },
                    prop("p-bool", PropertyScope::Paint, DynamicDefault::Bool(false)),
                    DynamicPropertyDesc {
                        data_driven: true,
                        attribute: Some("a_color"),
                        ..prop("p-color", PropertyScope::Paint, DynamicDefault::Color(Color::red()))
                    },
                    prop("p-vec2", PropertyScope::Paint, DynamicDefault::Vec2([1.0, 2.0])),
                    prop("p-latlng", PropertyScope::Paint, DynamicDefault::LatLng(LatLng::new(10.0, 20.0).unwrap())),
                    prop("p-rot", PropertyScope::Paint, DynamicDefault::Rotation(Rotation::new(0.0))),
                    prop("p-str", PropertyScope::Paint, DynamicDefault::String("hi")),
                    DynamicPropertyDesc {
                        data_driven: true,
                        ..prop(
                            "p-enum",
                            PropertyScope::Paint,
                            DynamicDefault::Enum { variants: &["flat", "raised"], default: 0 },
                        )
                    },
                    DynamicPropertyDesc {
                        paint_lays_out: true,
                        ..prop("p-layout-paint", PropertyScope::Paint, DynamicDefault::Float(1.0))
                    },
                    prop("l-size", PropertyScope::Layout, DynamicDefault::Float(8.0)),
                ],
                reports_content_elevation: false,
            })
            .unwrap()
        })
    }

    fn registry_with(layer_type: &'static DynamicStyleLayerType) -> Arc<StyleRegistry> {
        let types: [&'static dyn ErasedStyleLayerType; 1] = [layer_type];
        Arc::new(StyleRegistry::new(Functions::with_builtins(), types, [], [], []))
    }

    #[test]
    fn style_json_parsing_serialization_wire_and_layout_diff_work_for_dynamic_layers() {
        let layer_type = all_types_layer_type();
        let registry = registry_with(layer_type);
        let style_json = r##"{
            "version": 8,
            "sources": {},
            "layers": [{
                "id": "dyn-1",
                "type": "test:all-types",
                "source": "src",
                "layout": { "l-size": 12 },
                "paint": {
                    "p-float": 10,
                    "p-float-transition": { "duration": 200 },
                    "p-bool": true,
                    "p-color": "#00ff00",
                    "p-vec2": [3, 4],
                    "p-latlng": [45, -122],
                    "p-rot": 90,
                    "p-str": "hello",
                    "p-enum": "raised"
                }
            }]
        }"##;
        let style = Style::from_json(&registry, style_json).unwrap();
        let layer = style.layer("dyn-1").unwrap();
        let dyn_style = DynamicLayerStyle::recover(layer.style()).unwrap();
        assert_eq!(dyn_style.dynamic_type().info().name, "test:all-types");
        assert_eq!(layer_type.resolve("p-float"), Some((PropertyScope::Paint, 0, false)));
        assert_eq!(layer_type.resolve("l-size"), Some((PropertyScope::Layout, 0, false)));

        // Property readback & serialization.
        assert_ne!(dyn_style.property("p-float").kind(), Kind::Undefined);
        assert_ne!(dyn_style.property("p-float-transition").kind(), Kind::Undefined);
        assert_eq!(dyn_style.property("unknown").kind(), Kind::Undefined);

        let mut serialized = ValueObject::new();
        dyn_style.serialize_properties(&mut serialized);
        let Some(Value::Object(paint_obj)) = serialized.get("paint") else {
            panic!("expected serialized paint object");
        };
        assert!(paint_obj.contains_key("p-float"));
        assert!(paint_obj.contains_key("p-float-transition"));
        assert!(paint_obj.contains_key("p-enum"));
        let Some(Value::Object(layout_obj)) = serialized.get("layout") else {
            panic!("expected serialized layout object");
        };
        assert!(layout_obj.contains_key("l-size"));

        // copy_without_paint resets paint while preserving layout.
        let no_paint = dyn_style.copy_without_paint("dyn-copy");
        let no_paint_dyn = DynamicLayerStyle::recover(&no_paint).unwrap();
        assert_eq!(no_paint_dyn.base.id, "dyn-copy");
        assert_eq!(no_paint_dyn.property("p-float").kind(), Kind::Undefined);
        assert_ne!(no_paint_dyn.property("l-size").kind(), Kind::Undefined);

        // Wire roundtrip.
        let mut w = mln_wire::Writer::new();
        <crate::wire::SharedLayer as mln_wire::shared::Kind>::write(dyn_style.as_ref(), &mut w);
        let bytes = w.finish().unwrap();
        let mut reg_ref: &StyleRegistry = &registry;
        let mut r = mln_wire::Reader::new(&bytes).with_context(&mut reg_ref);
        let decoded = <crate::wire::SharedLayer as mln_wire::shared::Kind>::read(&mut r).unwrap();
        let decoded_dyn = DynamicLayerStyle::recover(&decoded).unwrap();
        assert_eq!(decoded_dyn.layout, dyn_style.layout);
        assert_eq!(decoded_dyn.paint, dyn_style.paint);

        // Invalid enum constant is rejected.
        let bad_enum = r#"{
            "version": 8,
            "sources": {},
            "layers": [{
                "id": "dyn-bad",
                "type": "test:all-types",
                "source": "src",
                "paint": { "p-enum": "invalid-variant" }
            }]
        }"#;
        let bad_style = Style::from_json(&registry, bad_enum).unwrap();
        let bad_layer = bad_style.layer("dyn-bad").unwrap();
        assert_eq!(bad_layer.style().property("p-enum").kind(), Kind::Undefined);

        // layout_difference reacts to layout, data-driven paint, and paint_lays_out, not plain paint.
        let mut updated = layer.clone();
        assert!(updated.set_property("p-bool", &Convertible::from(&serde_json::json!(false)), None).is_none());
        assert!(!dyn_style.layout_difference(updated.style().as_ref()));

        assert!(updated.set_property("p-layout-paint", &Convertible::from(&serde_json::json!(5.0)), None).is_none());
        assert!(dyn_style.layout_difference(updated.style().as_ref()));

        let mut dd_updated = layer.clone();
        assert!(
            dd_updated.set_property("p-float", &Convertible::from(&serde_json::json!(["get", "r"])), None).is_none()
        );
        assert!(dyn_style.layout_difference(dd_updated.style().as_ref()));

        // Scope mismatches are rejected for dynamic layer properties too.
        let mut scoped = layer.clone();
        assert!(
            scoped
                .set_property("p-bool", &Convertible::from(&serde_json::json!(false)), Some(PropertyScope::Layout))
                .is_some()
        );
        assert!(
            scoped
                .set_property(
                    "p-float-transition",
                    &Convertible::from(&serde_json::json!({"duration": 100})),
                    Some(PropertyScope::Layout),
                )
                .is_some()
        );
        assert!(
            scoped
                .set_property("l-size", &Convertible::from(&serde_json::json!(12.0)), Some(PropertyScope::Paint))
                .is_some()
        );
        assert!(
            scoped
                .set_property("p-bool", &Convertible::from(&serde_json::json!(false)), Some(PropertyScope::Paint))
                .is_none()
        );
        assert!(
            scoped
                .set_property("l-size", &Convertible::from(&serde_json::json!(12.0)), Some(PropertyScope::Layout))
                .is_none()
        );
    }

    fn eval_params(now: Instant) -> PropertyEvaluationParameters {
        PropertyEvaluationParameters { now: Some(now), ..PropertyEvaluationParameters::new(0.0) }
    }

    #[test]
    fn a_paint_resource_switches_urls_at_once_and_cant_follow_the_camera() {
        let layer_type = DynamicStyleLayerType::leak(DynamicLayerDesc {
            info: LayerTypeInfo { name: "test:paint-resource", source: SourceKind::None, from_json: true },
            properties: vec![DynamicPropertyDesc {
                resource: Some(ResourceSpec { usage: ResourceUse::DRAW, kind: 3 }),
                ..prop("model", PropertyScope::Paint, DynamicDefault::String(""))
            }],
            reports_content_elevation: false,
        })
        .unwrap();
        let registry = registry_with(layer_type);
        let style_of = |model: &str| {
            let json = format!(
                r#"{{"version": 8, "sources": {{}}, "transition": {{"duration": 1000}},
                    "layers": [{{"id": "l", "type": "test:paint-resource", "paint": {{"model": {model}}}}}]}}"#
            );
            DynamicLayerStyle::recover(Style::from_json(&registry, &json).unwrap().layer("l").unwrap().style()).unwrap()
        };

        let t0 = Instant::now();
        let parameters = TransitionParameters {
            now: Some(t0),
            transition: PropertyTransition::with_duration(Duration::from_millis(1000)),
            easing: None,
            global_state_change: None,
        };
        let car = style_of(r#""car.glb""#);
        let truck = style_of(r#"["step", ["zoom"], "truck.glb", 10, "car.glb"]"#);
        let mut transitioned = truck.transitioned_paint(&parameters, car.untransitioned_paint());
        assert!(!transitioned.has_transition(), "the URL switches at once");
        let evaluated = transitioned.evaluate_with_previous(
            layer_type,
            &eval_params(t0 + Duration::from_millis(1)),
            &layer_type.default_evaluated_paint(),
        );
        assert_eq!(evaluated.get(0).and_then(DynamicEvaluated::uniform_str), Some("truck.glb"));

        let pitched = style_of(r#"["case", [">", ["pitch"], 30], "car.glb", "truck.glb"]"#);
        assert_eq!(
            pitched.paint[0],
            DynamicTransitionable::String(TransitionableValue::default()),
            "camera URLs are refused"
        );
    }

    #[test]
    fn transitions_constants_mask_and_feature_evaluation_use_held_clock() {
        let layer_type = all_types_layer_type();
        let registry = registry_with(layer_type);
        let json_a = r##"{
            "version": 8,
            "sources": {},
            "layers": [{
                "id": "l",
                "type": "test:all-types",
                "source": "s",
                "paint": {
                    "p-float": 0,
                    "p-float-transition": { "duration": 1000 },
                    "p-color": "#ff0000",
                    "p-enum": ["get", "mode"]
                }
            }]
        }"##;
        let json_b = r#"{
            "version": 8,
            "sources": {},
            "layers": [{
                "id": "l",
                "type": "test:all-types",
                "source": "s",
                "paint": {
                    "p-float": 100,
                    "p-float-transition": { "duration": 1000 },
                    "p-color": ["get", "color"],
                    "p-enum": ["get", "mode"]
                }
            }]
        }"#;
        let style_a =
            DynamicLayerStyle::recover(Style::from_json(&registry, json_a).unwrap().layer("l").unwrap().style())
                .unwrap();
        let style_b =
            DynamicLayerStyle::recover(Style::from_json(&registry, json_b).unwrap().layer("l").unwrap().style())
                .unwrap();

        let t0 = Instant::now();
        let default_eval = layer_type.default_evaluated_paint();
        let mut uneval = style_a.untransitioned_paint();
        let eval_t0 = uneval.evaluate_with_previous(layer_type, &eval_params(t0), &default_eval);
        assert_eq!(eval_t0.get(0).and_then(DynamicEvaluated::uniform_float), Some(0.0));
        // p-float (dd bit 0) constant, p-color (dd bit 1) constant, p-enum (dd bit 2) data-driven.
        assert_eq!(eval_t0.constants_mask(layer_type), 0b011);

        let trans_params = TransitionParameters {
            now: Some(t0),
            transition: PropertyTransition::with_duration(Duration::from_millis(1000)),
            easing: None,
            global_state_change: None,
        };
        let mut transitioned = style_b.transitioned_paint(&trans_params, uneval);
        assert!(transitioned.has_transition());

        // Midpoint at t0 + 500ms -> ~50.0.
        let eval_mid =
            transitioned.evaluate_with_previous(layer_type, &eval_params(t0 + Duration::from_millis(500)), &eval_t0);
        let mid_float = eval_mid.get(0).and_then(DynamicEvaluated::uniform_float).unwrap();
        assert!((mid_float - 50.0).abs() < 1.0, "expected midpoint near 50, got {mid_float}");
        // p-color is now data-driven so only bit 0 (p-float) is constant.
        assert_eq!(eval_mid.constants_mask(layer_type), 0b001);

        // End of transition at t0 + 1000ms -> 100.0 and no active transition.
        let eval_end =
            transitioned.evaluate_with_previous(layer_type, &eval_params(t0 + Duration::from_millis(1000)), &eval_mid);
        assert_eq!(eval_end.get(0).and_then(DynamicEvaluated::uniform_float), Some(100.0));
        assert!(!transitioned.has_transition());

        // Feature evaluation of p-enum: known variant resolves to index, unknown falls back to default (0).
        let mut props_known = PropertyMap::new();
        props_known.insert("mode".to_owned(), Value::String("raised".to_owned()));
        let f_known = StubGeometryTileFeature::new(props_known);
        let ctx_known = EvaluationContext::with_zoom_feature(0.0, Some(&f_known));
        let variants = ["flat", "raised"];
        assert_eq!(eval_end.get(7).and_then(|v| v.evaluate_enum_index(&ctx_known, &variants, 0)), Some(1));

        let mut props_bad = PropertyMap::new();
        props_bad.insert("mode".to_owned(), Value::String("bogus".to_owned()));
        let f_bad = StubGeometryTileFeature::new(props_bad);
        let ctx_bad = EvaluationContext::with_zoom_feature(0.0, Some(&f_bad));
        assert_eq!(eval_end.get(7).and_then(|v| v.evaluate_enum_index(&ctx_bad, &variants, 0)), Some(0));
    }

    #[test]
    fn transitions_disabled_snaps_immediately_and_reports_content_elevation() {
        let layer_type = DynamicStyleLayerType::leak(DynamicLayerDesc {
            info: LayerTypeInfo { name: "test:snap-and-elev", source: SourceKind::Geometry, from_json: true },
            properties: vec![
                DynamicPropertyDesc {
                    name: "snap-val",
                    scope: PropertyScope::Paint,
                    data_driven: false,
                    default: DynamicDefault::Float(0.0),
                    attribute: None,
                    paint_lays_out: false,
                    resource: None,
                    transitions: false,
                },
                DynamicPropertyDesc {
                    name: "smooth-val",
                    scope: PropertyScope::Paint,
                    data_driven: false,
                    default: DynamicDefault::Float(0.0),
                    attribute: None,
                    paint_lays_out: false,
                    resource: None,
                    transitions: true,
                },
            ],
            reports_content_elevation: true,
        })
        .unwrap();
        let registry = registry_with(layer_type);
        let style_a = Style::from_json(
            &registry,
            r#"{"version":8,"sources":{},"layers":[{"id":"l","type":"test:snap-and-elev","source":"s","paint":{"snap-val":0,"smooth-val":0}}]}"#,
        )
        .unwrap();
        let style_b = Style::from_json(
            &registry,
            r#"{"version":8,"sources":{},"layers":[{"id":"l","type":"test:snap-and-elev","source":"s","paint":{"snap-val":100,"smooth-val":100}}]}"#,
        )
        .unwrap();
        let layer_a = style_a.layer("l").unwrap();
        assert!(layer_a.style().reports_bucket_elevation());

        let dyn_a = DynamicLayerStyle::recover(layer_a.style()).unwrap();
        let dyn_b = DynamicLayerStyle::recover(style_b.layer("l").unwrap().style()).unwrap();

        let t0 = Instant::now();
        let default_eval = layer_type.default_evaluated_paint();
        let mut uneval = dyn_a.untransitioned_paint();
        let eval_t0 = uneval.evaluate_with_previous(layer_type, &eval_params(t0), &default_eval);

        let trans_params = TransitionParameters {
            now: Some(t0),
            transition: PropertyTransition::with_duration(Duration::from_millis(1000)),
            easing: None,
            global_state_change: None,
        };
        let mut transitioned = dyn_b.transitioned_paint(&trans_params, uneval);
        let eval_mid =
            transitioned.evaluate_with_previous(layer_type, &eval_params(t0 + Duration::from_millis(500)), &eval_t0);
        // `snap-val` has transitions: false, so it snaps to 100 immediately.
        assert_eq!(eval_mid.get(0).and_then(DynamicEvaluated::uniform_float), Some(100.0));
        // `smooth-val` interpolates to ~50 at midpoint.
        let smooth_mid = eval_mid.get(1).and_then(DynamicEvaluated::uniform_float).unwrap();
        assert!((smooth_mid - 50.0).abs() < 1.0, "expected midpoint near 50, got {smooth_mid}");
    }
}
