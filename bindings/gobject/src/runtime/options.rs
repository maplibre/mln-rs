//! Options as a `GObject`'s properties.
//!
//! A generated options class has a property for each of its fields that a
//! host gives, whose value the class's [`Store`] keeps until a call decodes
//! the options, or that the library set in options that it returns. A field that is optional by its bit, such as a limit that
//! none leaves to the library, also has a `<name>-set` property, as GTK's
//! `GtkTextTag` has for its own: setting the field sets it, and setting it
//! to `FALSE` unsets the field, which then holds its default.

use glib::prelude::*;
use mln_ffi_runtime::vocab::Json;
use mln_style::error::Error;
use parking_lot::Mutex;

use super::Name;

/// What a property of an options class stands for: the value of a field,
/// or whether a field that is optional by its bit is set, by the field's
/// slot in the [`Store`].
#[derive(Clone, Copy, Debug)]
pub(crate) enum Property {
    Value(usize),
    IsSet(usize),
}

/// The values that a host gave an options object's fields, by slot: none
/// for a field left at its default.
pub(crate) struct Store(Mutex<Vec<Option<glib::Value>>>);

impl Store {
    /// A store of `fields` fields, each at its default.
    pub(crate) fn new(fields: usize) -> Self {
        Self(Mutex::new(vec![None; fields]))
    }

    /// Sets the property that `property` stands for to `value`, as
    /// `set_property` does.
    pub(crate) fn set(&self, property: Property, value: &glib::Value) {
        let mut values = self.0.lock();
        match property {
            Property::Value(slot) => {
                if let Some(stored) = values.get_mut(slot) {
                    *stored = Some(value.clone());
                }
            }
            Property::IsSet(slot) => {
                if !value.get::<bool>().unwrap_or_default()
                    && let Some(stored) = values.get_mut(slot)
                {
                    *stored = None;
                }
            }
        }
    }

    /// The value of the property that `property` stands for, as `property`
    /// reads it: `pspec`'s default for a field left at its default.
    pub(crate) fn get(&self, property: Property, pspec: &glib::ParamSpec) -> glib::Value {
        let values = self.0.lock();
        match property {
            Property::Value(slot) => {
                values.get(slot).cloned().flatten().unwrap_or_else(|| pspec.default_value().clone())
            }
            Property::IsSet(slot) => values.get(slot).is_some_and(Option::is_some).to_value(),
        }
    }

    /// Sets the field in `slot` to `value`, as the library returned it.
    pub(crate) fn put(&self, slot: usize, value: glib::Value) {
        if let Some(stored) = self.0.lock().get_mut(slot) {
            *stored = Some(value);
        }
    }

    /// The value of the field in `slot`, or none for its default.
    pub(crate) fn value(&self, slot: usize) -> Option<glib::Value> {
        self.0.lock().get(slot).cloned().flatten()
    }
}

/// The value of a property of `T`, the type that its `ParamSpec` holds.
pub(crate) fn get<'a, T: glib::value::FromValue<'a>>(value: &'a glib::Value, name: Name<'_>) -> Result<T, Error> {
    value.get::<T>().map_err(|_| Error::invalid_argument(format!("{name} holds a value of the wrong type")))
}

/// The number of a property that holds a wider integer than its field.
#[expect(dead_code, reason = "the surface's options hold no 16-bit or `usize` number yet")]
pub(crate) fn number<T: TryFrom<i128>>(value: &glib::Value, name: Name<'_>) -> Result<T, Error> {
    let wide = if let Ok(number) = value.get::<u32>() {
        i128::from(number)
    } else if let Ok(number) = value.get::<i32>() {
        i128::from(number)
    } else {
        i128::from(get::<u64>(value, name)?)
    };
    T::try_from(wide).map_err(|_| Error::invalid_argument(format!("{name} is out of range: {wide}")))
}

/// The text of a string property that may not be `NULL`.
pub(crate) fn text(value: &glib::Value, name: Name<'_>) -> Result<String, Error> {
    get::<Option<String>>(value, name)?.ok_or_else(|| Error::invalid_argument(format!("{name} must not be NULL")))
}

/// The strings of a `GStrv` property: none for `NULL`.
pub(crate) fn text_list(value: &glib::Value, name: Name<'_>) -> Result<Vec<String>, Error> {
    let strings = get::<glib::StrV>(value, name)?;
    Ok(strings.iter().map(ToString::to_string).collect())
}

/// The JSON value of a `GVariant` property that may not be `NULL`.
#[expect(dead_code, reason = "the surface's options hold no JSON yet")]
pub(crate) fn json(value: &glib::Value, name: Name<'_>) -> Result<Json, Error> {
    optional_json(value, name)?.ok_or_else(|| Error::invalid_argument(format!("{name} must not be NULL")))
}

/// The JSON value of a `GVariant` property, or none for `NULL`.
pub(crate) fn optional_json(value: &glib::Value, name: Name<'_>) -> Result<Option<Json>, Error> {
    get::<Option<glib::Variant>>(value, name)?.map(|variant| super::value::variant_json(&variant, name)).transpose()
}

/// The items of an array `GVariant` property: none for `NULL`.
pub(crate) fn list<T: FromVariant>(value: &glib::Value, name: Name<'_>) -> Result<Vec<T>, Error> {
    Ok(optional_list(value, name)?.unwrap_or_default())
}

/// The items of an array `GVariant` property, or none for `NULL`.
pub(crate) fn optional_list<T: FromVariant>(value: &glib::Value, name: Name<'_>) -> Result<Option<Vec<T>>, Error> {
    let Some(variant) = get::<Option<glib::Variant>>(value, name)? else { return Ok(None) };
    variant.get::<Vec<T>>().map(Some).ok_or_else(|| {
        Error::invalid_argument(format!("{name} must be an array of the type {}", Vec::<T>::static_variant_type()))
    })
}

/// The numbers of an `ad` property, as `f32`s.
#[expect(dead_code, reason = "the surface's options hold no list of numbers yet")]
pub(crate) fn float_list(value: &glib::Value, name: Name<'_>) -> Result<Vec<f32>, Error> {
    Ok(list::<f64>(value, name)?.into_iter().map(|number| number as f32).collect())
}

/// The bytes of a `GBytes` property: none for `NULL`.
pub(crate) fn bytes(value: &glib::Value, name: Name<'_>) -> Result<Vec<u8>, Error> {
    Ok(get::<Option<glib::Bytes>>(value, name)?.map(|bytes| bytes.to_vec()).unwrap_or_default())
}

/// The `ParamSpec` of a property of the enum type `ty`, whose default is
/// `default`, or the type's first value when it has none.
pub(crate) fn enum_spec(name: &str, ty: glib::Type, default: Option<i32>) -> glib::ParamSpec {
    let class = glib::EnumClass::with_type(ty);
    let first = class.as_ref().and_then(|class| class.values().first().map(glib::EnumValue::value));
    let default = default
        .filter(|default| class.as_ref().is_some_and(|class| class.value(*default).is_some()))
        .or(first)
        .unwrap_or_default();
    // SAFETY: `ty` is an enum type, one of whose values `default` is, and
    // the spec's name and flags are valid; the spec is sunk as it's wrapped.
    unsafe {
        glib::translate::from_glib_none(glib::gobject_ffi::g_param_spec_enum(
            glib::translate::ToGlibPtr::to_glib_none(name).0,
            core::ptr::null(),
            core::ptr::null(),
            glib::translate::IntoGlib::into_glib(ty),
            default,
            glib::ParamFlags::READWRITE.bits(),
        ))
    }
}

/// The `ParamSpec` of a property of the flags type `ty`, whose default is
/// `default`.
pub(crate) fn flags_spec(name: &str, ty: glib::Type, default: u32) -> glib::ParamSpec {
    // SAFETY: `ty` is a flags type, and the spec's name and flags are valid;
    // the spec is sunk as it's wrapped.
    unsafe {
        glib::translate::from_glib_none(glib::gobject_ffi::g_param_spec_flags(
            glib::translate::ToGlibPtr::to_glib_none(name).0,
            core::ptr::null(),
            core::ptr::null(),
            glib::translate::IntoGlib::into_glib(ty),
            default,
            glib::ParamFlags::READWRITE.bits(),
        ))
    }
}

/// The integer of an enum property's value.
pub(crate) fn enum_value(value: &glib::Value, name: Name<'_>) -> Result<i32, Error> {
    glib::EnumValue::from_value(value)
        .map(|(_, value)| value.value())
        .ok_or_else(|| Error::invalid_argument(format!("{name} holds a value of the wrong type")))
}

/// The value of the enum type `ty` whose integer is `value`.
#[expect(dead_code, reason = "the surface returns no options that hold an enum yet")]
pub(crate) fn enum_out(ty: glib::Type, value: i32) -> glib::Value {
    glib::EnumClass::with_type(ty).and_then(|class| class.to_value(value)).unwrap_or_else(|| glib::Value::from_type(ty))
}

/// The value of the flags type `ty` whose bits are `bits`.
#[expect(dead_code, reason = "the surface returns no options that hold flags yet")]
pub(crate) fn flags_out(ty: glib::Type, bits: u32) -> glib::Value {
    glib::FlagsClass::with_type(ty).and_then(|class| class.to_value(bits)).unwrap_or_else(|| glib::Value::from_type(ty))
}

/// The bits of a flags property's value.
pub(crate) fn flags_value(value: &glib::Value, name: Name<'_>) -> Result<u32, Error> {
    if !value.type_().is_a(glib::Type::FLAGS) {
        return Err(Error::invalid_argument(format!("{name} holds a value of the wrong type")));
    }
    // SAFETY: the value holds flags.
    Ok(unsafe { glib::gobject_ffi::g_value_get_flags(glib::translate::ToGlibPtr::to_glib_none(value).0) })
}
