//! The properties of a layer type, the light or the sky, as one table each,
//! and the generic access by style-spec name that the style JSON, the runtime
//! and the C API use.
//!
//! A table lists each property's name, whether it is paint or layout, and how
//! its value converts. A property's slot is its index in the table. The type
//! that holds the values implements `Properties`, which maps a slot to the
//! field that holds it, typed, so that reading, converting and comparing a
//! value needs no downcast.

use std::cmp::Ordering;
use std::sync::Arc;

use crate::collections::VecSet;
use crate::conversion::to_value::{enum_to_feature_value, make_transition_style_property, style_property_from_expr};
use crate::conversion::{Converter, Convertible, Error};
use crate::expression::{Dependency, Functions};
use crate::feature::{Value, ValueObject};
use crate::layer::PropertyScope;
use crate::property::convert::{EnumParsed, convert_enum_property_value_for_info};
use crate::property::expression::PropertyExpressionBase;
use crate::property::set::{TransitionableValue, ValueRefs};
use crate::property::transition::PropertyTransition;
use crate::property::value::StyleValue;
use crate::types::enum_name_at;

/// One property in a [`PropertyTable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropertyInfo {
    /// The style-spec name.
    pub(crate) name: &'static str,
    /// Packed scope and boolean flags:
    /// bit 0: Layout (0 = Paint, 1 = Layout)
    /// bit 1: `data_driven`
    /// bit 2: `tokens`
    /// bit 3: `overridable`
    /// bit 4: `cross_faded`
    /// bit 5: `interpolated`
    /// bit 6: `elevation`
    flags: u8,
}

impl PropertyInfo {
    const LAYOUT: u8 = 1 << 0;
    const DATA_DRIVEN: u8 = 1 << 1;
    const TOKENS: u8 = 1 << 2;
    const OVERRIDABLE: u8 = 1 << 3;
    const CROSS_FADED: u8 = 1 << 4;
    const INTERPOLATED: u8 = 1 << 5;
    const ELEVATION: u8 = 1 << 6;

    #[must_use]
    pub const fn paint(name: &'static str) -> Self {
        PropertyInfo { name, flags: 0 }
    }

    #[must_use]
    pub const fn layout(name: &'static str) -> Self {
        PropertyInfo { name, flags: Self::LAYOUT }
    }

    #[must_use]
    pub const fn data_driven(self) -> Self {
        PropertyInfo { flags: self.flags | Self::DATA_DRIVEN, ..self }
    }

    #[must_use]
    pub const fn tokens(self) -> Self {
        PropertyInfo { flags: self.flags | Self::TOKENS, ..self }
    }

    #[must_use]
    pub const fn overridable(self) -> Self {
        PropertyInfo { flags: self.flags | Self::OVERRIDABLE, ..self }
    }

    #[must_use]
    pub const fn cross_faded(self) -> Self {
        PropertyInfo { flags: self.flags | Self::CROSS_FADED, ..self }
    }

    #[must_use]
    pub const fn interpolated(self) -> Self {
        PropertyInfo { flags: self.flags | Self::INTERPOLATED, ..self }
    }

    #[must_use]
    pub const fn elevation(self) -> Self {
        PropertyInfo { flags: self.flags | Self::ELEVATION, ..self }
    }

    #[inline]
    pub(crate) const fn scope(&self) -> PropertyScope {
        if self.flags & Self::LAYOUT != 0 { PropertyScope::Layout } else { PropertyScope::Paint }
    }

    #[inline]
    pub(crate) const fn is_data_driven(&self) -> bool {
        self.flags & Self::DATA_DRIVEN != 0
    }

    #[inline]
    pub(crate) const fn has_tokens(&self) -> bool {
        self.flags & Self::TOKENS != 0
    }

    #[inline]
    pub(crate) const fn is_overridable(&self) -> bool {
        self.flags & Self::OVERRIDABLE != 0
    }

    #[inline]
    pub(crate) const fn is_cross_faded(&self) -> bool {
        self.flags & Self::CROSS_FADED != 0
    }

    #[inline]
    pub(crate) const fn is_interpolated(&self) -> bool {
        self.flags & Self::INTERPOLATED != 0
    }

    #[inline]
    pub(crate) const fn allows_elevation(&self) -> bool {
        self.flags & Self::ELEVATION != 0
    }

    #[doc(hidden)]
    #[must_use]
    pub const fn flags_bits(&self) -> u8 {
        self.flags
    }

    #[doc(hidden)]
    #[must_use]
    pub const fn from_raw(name: &'static str, flags: u8) -> Self {
        PropertyInfo { name, flags }
    }
}

/// `a.cmp(b)`, in a constant.
const fn compare_bytes(a: &[u8], b: &[u8]) -> Ordering {
    let mut i = 0;
    while i < a.len() && i < b.len() {
        if a[i] != b[i] {
            return if a[i] < b[i] { Ordering::Less } else { Ordering::Greater };
        }
        i += 1;
    }
    if a.len() < b.len() {
        Ordering::Less
    } else if a.len() > b.len() {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

/// Whether `name` is `"{base}-transition"`, in a constant.
const fn is_transition_of_bytes(name: &[u8], base: &[u8]) -> bool {
    const SUFFIX: &[u8] = b"-transition";
    if name.len() != base.len() + SUFFIX.len() {
        return false;
    }
    let mut i = 0;
    while i < base.len() {
        if name[i] != base[i] {
            return false;
        }
        i += 1;
    }
    let mut j = 0;
    while j < SUFFIX.len() {
        if name[base.len() + j] != SUFFIX[j] {
            return false;
        }
        j += 1;
    }
    true
}

/// Returns the `slot`-th NUL-terminated entry of `names` as bytes.
const fn nth_nul_bytes(names: &'static [u8], slot: usize) -> &'static [u8] {
    let mut start = 0;
    let mut current = 0;
    let mut i = 0;
    while i < names.len() {
        if names[i] == 0 {
            if current == slot {
                return names.split_at(i).0.split_at(start).1;
            }
            current += 1;
            start = i + 1;
        }
        i += 1;
    }
    b""
}

#[derive(Clone, Copy, Debug)]
enum SetTableRepr {
    Slice { properties: &'static [PropertyInfo], by_name: &'static [u8] },
    Packed { names: &'static str, flags: &'static [u8] },
}

/// The properties of one property set, with their slots in name order.
#[derive(Clone, Copy, Debug)]
pub struct SetTable {
    repr: SetTableRepr,
}

impl SetTable {
    pub const EMPTY: SetTable = SetTable { repr: SetTableRepr::Packed { names: "", flags: &[] } };

    /// `by_name` lists the slots of `properties` sorted by name.
    #[must_use]
    pub const fn new(properties: &'static [PropertyInfo], by_name: &'static [u8]) -> Self {
        SetTable { repr: SetTableRepr::Slice { properties, by_name } }
    }

    /// Compact NUL-delimited representation without pointer/length entries.
    #[doc(hidden)]
    #[must_use]
    pub const fn from_packed(names: &'static str, flags: &'static [u8]) -> Self {
        SetTable { repr: SetTableRepr::Packed { names, flags } }
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        match self.repr {
            SetTableRepr::Slice { properties, .. } => properties.len(),
            SetTableRepr::Packed { flags, .. } => flags.len(),
        }
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    const fn flags_at(&self, slot: usize) -> u8 {
        match self.repr {
            SetTableRepr::Slice { properties, .. } => properties[slot].flags,
            SetTableRepr::Packed { flags, .. } => flags[slot],
        }
    }

    const fn name_bytes_at(&self, slot: usize) -> &'static [u8] {
        match self.repr {
            SetTableRepr::Slice { properties, .. } => properties[slot].name.as_bytes(),
            SetTableRepr::Packed { names, .. } => nth_nul_bytes(names.as_bytes(), slot),
        }
    }

    /// The property in `slot`.
    fn info(&self, slot: usize) -> PropertyInfo {
        match self.repr {
            SetTableRepr::Slice { properties, .. } => properties[slot],
            SetTableRepr::Packed { names, flags } => {
                PropertyInfo::from_raw(names.split_terminator('\0').nth(slot).unwrap_or(""), flags[slot])
            }
        }
    }

    fn find(&self, name: &str) -> Option<usize> {
        match self.repr {
            SetTableRepr::Packed { names, .. } => names.split_terminator('\0').position(|n| n == name),
            SetTableRepr::Slice { properties, by_name } => {
                #[cfg(target_arch = "wasm32")]
                {
                    let _ = by_name;
                    properties.iter().position(|p| p.name == name)
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let name_of = |slot: u8| properties[usize::from(slot)].name;
                    let (&first, &last) = (by_name.first()?, by_name.last()?);
                    if name < name_of(first) || name > name_of(last) {
                        return None;
                    }
                    let index = by_name.binary_search_by(|&slot| name_of(slot).cmp(name)).ok()?;
                    Some(usize::from(by_name[index]))
                }
            }
        }
    }
}

/// The properties of one layer type, the light or the sky, in the style
/// spec's order: paint properties, then layout properties.
#[derive(Debug)]
pub struct PropertyTable {
    paint: SetTable,
    layout: SetTable,
}

impl PropertyTable {
    /// `by_name` lists the slots of `properties` sorted by name.
    #[must_use]
    pub const fn new(properties: &'static [PropertyInfo], by_name: &'static [u8]) -> Self {
        PropertyTable { paint: SetTable::new(properties, by_name), layout: SetTable::EMPTY }
    }

    /// Joins a layer type's paint table and layout table into one.
    ///
    /// # Panics
    ///
    /// If a property has the wrong scope, a paint and a layout property have
    /// the same name, or a layout property collides with a paint property's
    /// `<name>-transition`. In a constant this fails the build.
    #[must_use]
    pub const fn joined(paint: &SetTable, layout: &SetTable) -> Self {
        let mut i = 0;
        while i < paint.len() {
            assert!(paint.flags_at(i) & PropertyInfo::LAYOUT == 0, "a paint table has a layout property");
            i += 1;
        }
        let mut j = 0;
        while j < layout.len() {
            assert!(layout.flags_at(j) & PropertyInfo::LAYOUT != 0, "a layout table has a paint property");
            j += 1;
        }
        let mut i = 0;
        while i < paint.len() {
            let paint_name = paint.name_bytes_at(i);
            let mut j = 0;
            while j < layout.len() {
                let layout_name = layout.name_bytes_at(j);
                let order = compare_bytes(paint_name, layout_name);
                assert!(!matches!(order, Ordering::Equal), "a paint and a layout property have the same name");
                assert!(
                    !is_transition_of_bytes(layout_name, paint_name),
                    "a layout property collides with a paint property's transition"
                );
                j += 1;
            }
            i += 1;
        }
        PropertyTable { paint: *paint, layout: *layout }
    }

    /// The property in `slot`.
    #[must_use]
    pub(crate) fn info(&self, slot: usize) -> PropertyInfo {
        let paint = self.paint.len();
        if slot < paint { self.paint.info(slot) } else { self.layout.info(slot - paint) }
    }

    /// Every property, in slot order.
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = PropertyInfo> + '_ {
        let total = self.paint.len() + self.layout.len();
        (0..total).map(|slot| self.info(slot))
    }

    /// The slot of the property named `name`, restricted to `scope` when given.
    pub(crate) fn find(&self, name: &str, scope: Option<PropertyScope>) -> Option<usize> {
        let paint = self.paint.len();
        match scope {
            Some(PropertyScope::Paint) => self.paint.find(name),
            Some(PropertyScope::Layout) => self.layout.find(name).map(|slot| slot + paint),
            None => self.paint.find(name).or_else(|| self.layout.find(name).map(|slot| slot + paint)),
        }
    }

    /// The property that `name` sets: a property, or with `transition` true a
    /// paint property's `<name>-transition`.
    fn resolve(&self, name: &str, scope: Option<PropertyScope>) -> Option<(usize, bool)> {
        if let Some(slot) = self.find(name, scope) {
            return Some((slot, false));
        }
        if scope == Some(PropertyScope::Layout) {
            return None;
        }
        let slot = self.paint.find(name.strip_suffix("-transition")?)?;
        (self.paint.info(slot).scope() == PropertyScope::Paint).then_some((slot, true))
    }
}

/// Which differences of a property's values count for layout invalidation.
#[derive(Clone, Copy)]
pub struct DiffChecks {
    any: bool,
    data_driven: bool,
    constant: bool,
}

/// Type-erased read access to a non-enum [`StyleValue`] field so table
/// operations compile once instead of monomorphizing per `(owner, value_type)`.
pub trait DynStyleValue {
    fn dyn_style_property(&self) -> StyleProperty;
    fn dyn_eq_converted(
        &self,
        value: &Convertible<'_>,
        functions: &Arc<Functions>,
        info: &PropertyInfo,
    ) -> Result<bool, Error>;
    fn dyn_value_refs(&self) -> ValueRefs<'_>;
}

impl<V: StyleValue> DynStyleValue for V {
    fn dyn_style_property(&self) -> StyleProperty {
        self.style_property()
    }

    #[inline(never)]
    fn dyn_eq_converted(
        &self,
        value: &Convertible<'_>,
        functions: &Arc<Functions>,
        info: &PropertyInfo,
    ) -> Result<bool, Error> {
        Ok(*self == V::convert(value, info, functions)?)
    }

    fn dyn_value_refs(&self) -> ValueRefs<'_> {
        self.value_refs()
    }
}

/// Borrowed view of an enum `PropertyValue<E>` without monomorphizing per enum.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub enum EnumValueRef<'a> {
    Undefined,
    Constant(u8),
    Expression(&'a Arc<PropertyExpressionBase>),
}

/// Borrowed view of a property value field: enum values share one concrete
/// implementation without vtables; non-enum values dispatch via [`DynStyleValue`].
#[doc(hidden)]
#[derive(Clone, Copy)]
pub enum FieldValueRef<'a> {
    Dyn(&'a dyn DynStyleValue),
    Enum(EnumValueRef<'a>, &'static str),
}

fn enum_base_eq(a: &PropertyExpressionBase, b: &PropertyExpressionBase) -> bool {
    std::ptr::eq(a, b) || a.expression() == b.expression()
}

#[inline(never)]
fn enum_style_property(value: EnumValueRef<'_>, names: &'static str) -> StyleProperty {
    match value {
        EnumValueRef::Undefined => StyleProperty::default(),
        EnumValueRef::Constant(idx) => {
            StyleProperty::new(enum_to_feature_value(enum_name_at(idx, names)), Kind::Constant)
        }
        EnumValueRef::Expression(base) => style_property_from_expr(base),
    }
}

#[inline(never)]
fn enum_eq_converted(
    current: EnumValueRef<'_>,
    names: &'static str,
    value: &Convertible<'_>,
    functions: &Arc<Functions>,
    info: &PropertyInfo,
) -> Result<bool, Error> {
    let parsed = convert_enum_property_value_for_info(value, names, info, functions)?;
    Ok(match (current, parsed) {
        (EnumValueRef::Undefined, EnumParsed::Undefined) => true,
        (EnumValueRef::Constant(a), EnumParsed::Constant(b)) => a == b,
        (EnumValueRef::Expression(a), EnumParsed::Expression(b)) => enum_base_eq(a, &b),
        _ => false,
    })
}

#[inline(never)]
fn enum_value_differs(a: EnumValueRef<'_>, b: EnumValueRef<'_>, checks: DiffChecks) -> bool {
    let eq = match (a, b) {
        (EnumValueRef::Undefined, EnumValueRef::Undefined) => true,
        (EnumValueRef::Constant(x), EnumValueRef::Constant(y)) => x == y,
        (EnumValueRef::Expression(x), EnumValueRef::Expression(y)) => enum_base_eq(x, y),
        _ => false,
    };
    if eq {
        return false;
    }
    if checks.any {
        return true;
    }
    if checks.data_driven {
        let a_dd = matches!(a, EnumValueRef::Expression(e) if crate::property::value::expr_is_data_driven(e));
        let b_dd = matches!(b, EnumValueRef::Expression(e) if crate::property::value::expr_is_data_driven(e));
        if a_dd || b_dd {
            return true;
        }
    }
    checks.constant && matches!((a, b), (EnumValueRef::Constant(_), EnumValueRef::Constant(_)))
}

#[inline(never)]
fn value_differs_generic<V: StyleValue>(a: &V, b: &V, checks: DiffChecks) -> bool {
    (checks.any && a != b)
        || (checks.data_driven && a.has_data_driven_property_difference(b))
        || (checks.constant && a.constant_differs(b))
}

impl<'a> FieldValueRef<'a> {
    fn style_property(self) -> StyleProperty {
        match self {
            FieldValueRef::Dyn(v) => v.dyn_style_property(),
            FieldValueRef::Enum(v, names) => enum_style_property(v, names),
        }
    }

    fn value_refs(self) -> ValueRefs<'a> {
        match self {
            FieldValueRef::Dyn(v) => v.dyn_value_refs(),
            FieldValueRef::Enum(EnumValueRef::Expression(e), _) => ValueRefs::Expression(e),
            FieldValueRef::Enum(_, _) => ValueRefs::None,
        }
    }

    fn eq_converted(
        self,
        value: &Convertible<'_>,
        functions: &Arc<Functions>,
        info: &PropertyInfo,
    ) -> Result<bool, Error> {
        match self {
            FieldValueRef::Dyn(v) => v.dyn_eq_converted(value, functions, info),
            FieldValueRef::Enum(v, names) => enum_eq_converted(v, names, value, functions, info),
        }
    }
}

enum FieldRefInner<'a> {
    Paint(FieldValueRef<'a>, &'a PropertyTransition),
    Layout(FieldValueRef<'a>),
}

/// Shared reference to one property field in a table slot.
pub struct FieldRef<'a>(FieldRefInner<'a>);

impl<'a> FieldRef<'a> {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn paint<V: StyleValue>(field: &'a TransitionableValue<V>) -> Self {
        FieldRef(FieldRefInner::Paint(field.value.as_field_value(), &field.options))
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn layout<V: StyleValue>(field: &'a V) -> Self {
        FieldRef(FieldRefInner::Layout(field.as_field_value()))
    }

    #[cfg(test)]
    pub(crate) fn scope(&self) -> PropertyScope {
        match self.0 {
            FieldRefInner::Paint(_, _) => PropertyScope::Paint,
            FieldRefInner::Layout(_) => PropertyScope::Layout,
        }
    }

    fn value(&self) -> FieldValueRef<'a> {
        match self.0 {
            FieldRefInner::Paint(v, _) | FieldRefInner::Layout(v) => v,
        }
    }
}

/// Converts `value` and writes it into a layout property field.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub fn set_layout_field<V: StyleValue>(
    dst: &mut V,
    value: &Convertible<'_>,
    functions: &Arc<Functions>,
    info: &PropertyInfo,
) -> Result<(), Error> {
    *dst = V::convert(value, info, functions)?;
    Ok(())
}

/// Converts `value` and writes it into a paint property field.
#[inline]
pub fn set_paint_field<V: StyleValue>(
    dst: &mut TransitionableValue<V>,
    value: &Convertible<'_>,
    functions: &Arc<Functions>,
    info: &PropertyInfo,
) -> Result<(), Error> {
    set_layout_field(&mut dst.value, value, functions, info)
}

/// Writes `options` into a paint property field's transition.
pub fn set_paint_transition<V>(dst: &mut TransitionableValue<V>, options: PropertyTransition) {
    dst.options = options;
}

/// Compares two layout property fields under `checks`.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub fn layout_field_differs<V: StyleValue>(a: &V, b: &V, checks: DiffChecks) -> bool {
    if let (FieldValueRef::Enum(ea, _), FieldValueRef::Enum(eb, _)) = (a.as_field_value(), b.as_field_value()) {
        enum_value_differs(ea, eb, checks)
    } else {
        value_differs_generic(a, b, checks)
    }
}

/// Compares two paint property fields under `checks`.
#[inline]
pub fn paint_field_differs<V: StyleValue>(
    a: &TransitionableValue<V>,
    b: &TransitionableValue<V>,
    checks: DiffChecks,
) -> bool {
    layout_field_differs(&a.value, &b.value, checks)
}

/// Dependencies of one slot returned by [`FieldRef`].
#[inline(never)]
#[must_use]
pub fn field_dependencies(field: Option<FieldRef<'_>>) -> Dependency {
    field.map_or(Dependency::NONE, |f| f.value().value_refs().dependencies())
}

/// Extends `refs` with global-state (`host == false`) or host-function
/// (`host == true`) refs from one slot returned by [`FieldRef`].
#[inline(never)]
pub fn extend_field_refs(refs: &mut VecSet<String>, field: Option<FieldRef<'_>>, host: bool) {
    if let Some(f) = field {
        f.value().value_refs().extend_refs(refs, host);
    }
}

/// Object-safe read access to a [`Properties`] owner so table queries share
/// one implementation without per-call-site closure vtables.
pub(crate) trait PropertyRead {
    fn read_field(&self, slot: usize) -> Option<FieldRef<'_>>;
}

impl<S: Properties> PropertyRead for S {
    fn read_field(&self, slot: usize) -> Option<FieldRef<'_>> {
        self.field(slot)
    }
}

/// A type that holds the values of the properties in a table.
pub(crate) trait Properties: Clone + 'static {
    const TABLE: &'static PropertyTable;

    /// Borrows the field of the property in `slot`, or `None` past the end.
    fn field(&self, slot: usize) -> Option<FieldRef<'_>>;

    /// Converts and writes `value` into the property in `slot`.
    fn set_slot(
        &mut self,
        slot: usize,
        value: &Convertible<'_>,
        functions: &Arc<Functions>,
        info: &PropertyInfo,
    ) -> Result<(), Error>;

    /// Writes `options` into the transition of the paint property in `slot`.
    fn set_transition_slot(&mut self, slot: usize, options: PropertyTransition);

    /// Compares `self` and `other` at `slot` under `checks`.
    fn slot_differs(&self, other: &Self, slot: usize, checks: DiffChecks) -> bool {
        let _ = (other, slot, checks);
        false
    }
}

/// Why setting a property failed.
#[derive(Debug)]
pub enum SetPropertyError {
    /// The table has no property of that name.
    Unknown,
    /// The value doesn't convert.
    Invalid(Error),
}

/// The property `name` (or a paint property's `<name>-transition`) of `owner`,
/// undefined for a name the table lacks.
pub(crate) fn property<S: Properties>(owner: &S, name: &str) -> StyleProperty {
    property_dyn(owner, S::TABLE, name)
}

#[inline(never)]
fn property_dyn(owner: &dyn PropertyRead, table: &PropertyTable, name: &str) -> StyleProperty {
    match table.resolve(name, None) {
        Some((slot, transition)) => style_property_dyn(owner.read_field(slot), transition),
        None => StyleProperty::default(),
    }
}

#[inline(never)]
fn style_property_dyn(field: Option<FieldRef<'_>>, transition: bool) -> StyleProperty {
    match field.map(|f| f.0) {
        Some(FieldRefInner::Paint(_, options)) if transition => make_transition_style_property(options),
        Some(FieldRefInner::Paint(v, _) | FieldRefInner::Layout(v)) => v.style_property(),
        None => StyleProperty::default(),
    }
}

/// Where the owner of properties is kept, for [`set_property`] to read it
/// and to change it in place.
pub(crate) trait OwnerSlot<S> {
    /// The owner; `None` when the slot holds something else.
    fn get(&self) -> Option<&S>;

    /// Whether [`make_mut`](Self::make_mut) would have to clone the owner.
    fn is_shared(&self) -> bool;

    /// The owner, to change: copied first if it is shared.
    fn make_mut(&mut self) -> Option<&mut S>;
}

impl<S: Clone> OwnerSlot<S> for Arc<S> {
    fn get(&self) -> Option<&S> {
        Some(self)
    }

    fn is_shared(&self) -> bool {
        Arc::strong_count(self) > 1 || Arc::weak_count(self) > 0
    }

    #[inline(never)]
    fn make_mut(&mut self) -> Option<&mut S> {
        Some(Arc::make_mut(self))
    }
}

/// An owner that isn't shared, changed in place.
pub(crate) struct InPlace<'a, S>(pub(crate) &'a mut S);

impl<S> OwnerSlot<S> for InPlace<'_, S> {
    fn get(&self) -> Option<&S> {
        Some(self.0)
    }

    fn is_shared(&self) -> bool {
        false
    }

    fn make_mut(&mut self) -> Option<&mut S> {
        Some(self.0)
    }
}

#[inline(never)]
fn resolve_set(
    table: &PropertyTable,
    name: &str,
    scope: Option<PropertyScope>,
) -> Result<(usize, bool), SetPropertyError> {
    table.resolve(name, scope).ok_or(SetPropertyError::Unknown)
}

#[inline(never)]
fn check_transition(
    field: Option<FieldRef<'_>>,
    value: &Convertible<'_>,
) -> Result<Option<PropertyTransition>, SetPropertyError> {
    let Some(field) = field else {
        return Ok(None);
    };
    let FieldRef(FieldRefInner::Paint(_, current_options)) = field else {
        return Err(SetPropertyError::Unknown);
    };
    let mut error = Error::default();
    let Some(options) = <PropertyTransition as Converter>::convert(value, &mut error) else {
        return Err(SetPropertyError::Invalid(error));
    };
    Ok((*current_options != options).then_some(options))
}

#[inline(never)]
fn field_eq_converted(
    field: Option<FieldRef<'_>>,
    value: &Convertible<'_>,
    functions: &Arc<Functions>,
    info: &PropertyInfo,
) -> Result<bool, SetPropertyError> {
    let Some(field) = field else {
        return Ok(true);
    };
    field.value().eq_converted(value, functions, info).map_err(SetPropertyError::Invalid)
}

trait DynOwnerSlot {
    fn read_field(&self, slot: usize) -> Option<FieldRef<'_>>;
    fn set_slot(
        &mut self,
        slot: usize,
        value: &Convertible<'_>,
        functions: &Arc<Functions>,
        info: &PropertyInfo,
    ) -> Result<(), Error>;
    fn set_transition_slot(&mut self, slot: usize, options: PropertyTransition);
}

struct SlotAdapter<'a, S, O>(&'a mut O, std::marker::PhantomData<fn() -> S>);

impl<S: Properties, O: OwnerSlot<S>> DynOwnerSlot for SlotAdapter<'_, S, O> {
    fn read_field(&self, slot: usize) -> Option<FieldRef<'_>> {
        let o = self.0.get()?;
        o.field(slot)
    }

    fn set_slot(
        &mut self,
        slot: usize,
        value: &Convertible<'_>,
        functions: &Arc<Functions>,
        info: &PropertyInfo,
    ) -> Result<(), Error> {
        if let Some(target) = self.0.make_mut() {
            target.set_slot(slot, value, functions, info)?;
        }
        Ok(())
    }

    fn set_transition_slot(&mut self, slot: usize, options: PropertyTransition) {
        if let Some(target) = self.0.make_mut() {
            target.set_transition_slot(slot, options);
        }
    }
}

/// Sets the property `name` (or a paint property's `<name>-transition`) of
/// the owner in `owner` from a style JSON value, whose expressions parse
/// against `functions`. The owner is copied only if the value changes it and
/// it is shared.
pub(crate) fn set_property<S: Properties, O: OwnerSlot<S>>(
    owner: &mut O,
    name: &str,
    scope: Option<PropertyScope>,
    value: &Convertible<'_>,
    functions: &Arc<Functions>,
) -> Result<(), SetPropertyError> {
    let is_shared = owner.is_shared();
    set_property_dyn(
        &mut SlotAdapter::<S, O>(owner, std::marker::PhantomData),
        S::TABLE,
        is_shared,
        name,
        scope,
        value,
        functions,
    )
}

#[inline(never)]
fn set_property_dyn(
    owner: &mut dyn DynOwnerSlot,
    table: &PropertyTable,
    is_shared: bool,
    name: &str,
    scope: Option<PropertyScope>,
    value: &Convertible<'_>,
    functions: &Arc<Functions>,
) -> Result<(), SetPropertyError> {
    let (slot, transition) = resolve_set(table, name, scope)?;
    if transition {
        if let Some(options) = check_transition(owner.read_field(slot), value)? {
            owner.set_transition_slot(slot, options);
        }
        return Ok(());
    }
    let info = table.info(slot);
    if is_shared && field_eq_converted(owner.read_field(slot), value, functions, &info)? {
        return Ok(());
    }
    owner.set_slot(slot, value, functions, &info).map_err(SetPropertyError::Invalid)
}

#[inline(never)]
fn next_diff_slot(
    table: &PropertyTable,
    next_slot: &mut usize,
    section_overrides: bool,
) -> Option<(usize, DiffChecks)> {
    let total = table.paint.len() + table.layout.len();
    while *next_slot < total {
        let slot = *next_slot;
        *next_slot += 1;
        let info = table.info(slot);
        let checks = DiffChecks {
            any: info.scope() == PropertyScope::Layout || info.is_cross_faded(),
            data_driven: info.is_data_driven(),
            constant: section_overrides && info.is_overridable(),
        };
        if checks.any || checks.data_driven || checks.constant {
            return Some((slot, checks));
        }
    }
    None
}

/// Whether going from `a` to `b` changes a property that tiles are laid out
/// with: a layout property, a cross-faded paint property, a data-driven
/// paint property while either value differs by feature, or, with
/// `section_overrides`, an overridable paint property's constant.
pub(crate) fn layout_properties_differ<S: Properties>(a: &S, b: &S, section_overrides: bool) -> bool {
    let mut next_slot = 0;
    while let Some((slot, checks)) = next_diff_slot(S::TABLE, &mut next_slot, section_overrides) {
        if a.slot_differs(b, slot, checks) {
            return true;
        }
    }
    false
}

/// Each defined property of `owner` and paint property transition, in table
/// order, with its name and scope.
pub(crate) fn defined_properties<S: Properties>(owner: &S) -> Vec<(String, PropertyScope, StyleProperty)> {
    defined_properties_in(owner, S::TABLE)
}

/// `defined_properties` over `owner`, compiled once rather than for each owner.
#[inline(never)]
fn defined_properties_in(
    owner: &dyn PropertyRead,
    table: &PropertyTable,
) -> Vec<(String, PropertyScope, StyleProperty)> {
    let mut defined = Vec::new();
    let mut push = |slot: usize, info: PropertyInfo, transition: bool| {
        let property = style_property_dyn(owner.read_field(slot), transition);
        if property.kind() == Kind::Undefined {
            return;
        }
        let name = if transition { [info.name, "-transition"].concat() } else { info.name.to_owned() };
        defined.push((name, info.scope(), property));
    };
    let paint_len = table.paint.len();
    for slot in 0..paint_len {
        push(slot, table.paint.info(slot), false);
    }
    for slot in 0..paint_len {
        push(slot, table.paint.info(slot), true);
    }
    for offset in 0..table.layout.len() {
        push(paint_len + offset, table.layout.info(offset), false);
    }
    defined
}

/// Writes the defined properties of `owner` into a layer's style JSON `out`,
/// under "paint" and "layout". A key already there stays.
pub(crate) fn serialize_properties<S: Properties>(owner: &S, out: &mut ValueObject) {
    insert_properties(defined_properties(owner), out);
}

fn insert_properties(defined: Vec<(String, PropertyScope, StyleProperty)>, out: &mut ValueObject) {
    for (name, scope, property) in defined {
        let key = match scope {
            PropertyScope::Paint => "paint",
            PropertyScope::Layout => "layout",
        };
        if let Some(Value::Object(existing)) = out.get_mut(key) {
            if !existing.contains_key(&name) {
                existing.insert(name, property.value);
            }
        } else {
            let mut inner = ValueObject::new();
            inner.insert(name, property.value);
            out.insert(key.to_owned(), Value::Object(inner));
        }
    }
}

/// The names `S` accepts: each property, followed by its `-transition` for a
/// paint property.
pub(crate) fn names<S: Properties>() -> Vec<String> {
    let total = S::TABLE.paint.len() + S::TABLE.layout.len();
    let mut out = Vec::with_capacity(total + S::TABLE.paint.len());
    for slot in 0..total {
        let info = S::TABLE.info(slot);
        out.push(info.name.to_owned());
        if info.scope() == PropertyScope::Paint {
            out.push([info.name, "-transition"].concat());
        }
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    #[default]
    Undefined,
    Constant,
    Expression,
    Transition,
}

/// Generic representation of a style property.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleProperty {
    value: Value,
    kind: Kind,
}

impl StyleProperty {
    #[must_use]
    pub(crate) fn new(value: Value, kind: Kind) -> Self {
        StyleProperty { value, kind }
    }

    #[must_use]
    pub fn value(&self) -> &Value {
        &self.value
    }

    #[must_use]
    pub(crate) fn into_value(self) -> Value {
        self.value
    }

    #[must_use]
    pub fn kind(&self) -> Kind {
        self.kind
    }
}

#[cfg(test)]
#[path = "table_test.rs"]
mod tests;
