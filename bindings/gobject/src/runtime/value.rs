//! The binding vocabulary's values in `GLib`'s types, as the exports take and
//! return them: text as UTF-8 `gchar*`, bytes as `GBytes`, lists as arrays
//! with their length, and JSON as a `GVariant`.
//!
//! A JSON value is the `GVariant` that holds the same data: an object is an
//! `a{sv}`, in its members' order, an array an `av`, a number an `x` when
//! it's an integer that fits one, a `t` when only a `guint64` holds it, and
//! a `d` otherwise, a string an `s`, a boolean a `b`, and `null` a `mv`
//! that holds nothing. A host's `GVariant` may also hold the other basic
//! types, arrays and tuples of any type, dictionaries of string keys and
//! maybes, which become the JSON value of the data they hold.

use core::ffi::{CStr, c_char};

use glib::translate::{FromGlibPtrNone as _, IntoGlibPtr as _};
use glib::{Variant, VariantClass, VariantTy};
use mln_ffi_runtime::vocab::{Enumeration, Json, NativeId, NativePointer};
use mln_style::error::{Error, ErrorKind};
use serde_json::{Map, Number, Value};

use super::Name;

/// The text at `pointer`, a UTF-8 string that the caller lends.
///
/// # Safety
///
/// `pointer` is null or a NUL-terminated string.
pub(crate) unsafe fn text(pointer: *const c_char, name: Name<'_>) -> Result<String, Error> {
    // SAFETY: as the caller vouches.
    unsafe { optional_text(pointer, name) }?.ok_or_else(|| Error::invalid_argument(format!("{name} must not be NULL")))
}

/// The text at `pointer`, or none for null.
///
/// # Safety
///
/// As for [`text`].
pub(crate) unsafe fn optional_text(pointer: *const c_char, name: Name<'_>) -> Result<Option<String>, Error> {
    if pointer.is_null() {
        return Ok(None);
    }
    // SAFETY: as the caller vouches.
    let text = unsafe { CStr::from_ptr(pointer) };
    text.to_str()
        .map(|text| Some(text.to_owned()))
        .map_err(|_| Error::invalid_argument(format!("{name} isn't valid UTF-8")))
}

/// `text` as a string that the caller frees with `g_free()`.
pub(crate) fn text_out(text: &str) -> *mut c_char {
    glib::GString::from(text).into_glib_ptr()
}

/// The bytes that `bytes` holds.
///
/// # Safety
///
/// `bytes` is null or a live `GBytes`.
pub(crate) unsafe fn bytes(bytes: *mut glib::ffi::GBytes, name: Name<'_>) -> Result<Vec<u8>, Error> {
    if bytes.is_null() {
        return Err(Error::invalid_argument(format!("{name} must not be NULL")));
    }
    // SAFETY: as the caller vouches.
    Ok(unsafe { glib::Bytes::from_glib_none(bytes) }.to_vec())
}

/// `bytes` as a `GBytes` that the caller unrefs.
#[expect(dead_code, reason = "the library returns no bytes yet")]
pub(crate) fn bytes_out(bytes: Vec<u8>) -> *mut glib::ffi::GBytes {
    glib::Bytes::from_owned(bytes).into_glib_ptr()
}

/// The `count` values at `pointer`, which the caller lends.
///
/// # Safety
///
/// `pointer` is null or points to `count` values of `T`.
pub(crate) unsafe fn list<T: Copy>(pointer: *const T, count: usize, name: Name<'_>) -> Result<Vec<T>, Error> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if pointer.is_null() {
        return Err(Error::invalid_argument(format!("{name} must not be NULL when its length isn't 0")));
    }
    // SAFETY: as the caller vouches.
    Ok(unsafe { core::slice::from_raw_parts(pointer, count) }.to_vec())
}

/// The strings of `strv`, a `NULL`-terminated array of UTF-8 strings that
/// the caller lends, or none for null.
///
/// # Safety
///
/// `strv` is null or a `NULL`-terminated array of NUL-terminated strings.
pub(crate) unsafe fn text_list(strv: *const *const c_char, name: Name<'_>) -> Result<Vec<String>, Error> {
    let mut texts = Vec::new();
    if strv.is_null() {
        return Ok(texts);
    }
    for index in 0.. {
        // SAFETY: as the caller vouches, up to and including the `NULL`.
        let item = unsafe { *strv.add(index) };
        if item.is_null() {
            break;
        }
        // SAFETY: as the caller vouches.
        texts.push(unsafe { text(item, Name::Item(&name, index)) }?);
    }
    Ok(texts)
}

/// The JSON value of `variant`.
///
/// # Safety
///
/// `variant` is null or a live `GVariant`.
pub(crate) unsafe fn json(variant: *mut glib::ffi::GVariant, name: Name<'_>) -> Result<Json, Error> {
    if variant.is_null() {
        return Err(Error::invalid_argument(format!("{name} must not be NULL")));
    }
    // SAFETY: as the caller vouches.
    let variant = unsafe { Variant::from_glib_none(variant) };
    variant_json(&variant, name)
}

/// The JSON value of `variant`.
pub(crate) fn variant_json(variant: &Variant, name: Name<'_>) -> Result<Json, Error> {
    let value = decode(variant, name)?;
    Ok(Json(value.to_string()))
}

/// `json` as a floating `GVariant`, which the caller sinks.
pub(crate) fn json_out(json: &Json) -> Result<*mut glib::ffi::GVariant, Error> {
    Ok(json_variant(json)?.into_glib_ptr())
}

/// `json` as a `GVariant`.
pub(crate) fn json_variant(json: &Json) -> Result<Variant, Error> {
    let value: Value = serde_json::from_str(&json.0)
        .map_err(|error| Error::failed(format!("the library returned JSON that doesn't parse: {error}")))?;
    Ok(encode(&value))
}

/// The JSON value of `variant`, or none for null.
///
/// # Safety
///
/// As for [`json`].
#[expect(dead_code, reason = "the surface takes no optional JSON yet")]
pub(crate) unsafe fn optional_json(variant: *mut glib::ffi::GVariant, name: Name<'_>) -> Result<Option<Json>, Error> {
    if variant.is_null() {
        return Ok(None);
    }
    // SAFETY: as the caller vouches.
    unsafe { json(variant, name) }.map(Some)
}

/// The `GVariant` that the caller lends, which a record keeps.
///
/// # Safety
///
/// As for [`json`].
pub(crate) unsafe fn variant(variant: *mut glib::ffi::GVariant, name: Name<'_>) -> Result<Variant, Error> {
    // SAFETY: as the caller vouches.
    unsafe { optional_variant(variant) }.ok_or_else(|| Error::invalid_argument(format!("{name} must not be NULL")))
}

/// The `GVariant` that the caller lends, or none for null.
///
/// # Safety
///
/// As for [`json`].
pub(crate) unsafe fn optional_variant(variant: *mut glib::ffi::GVariant) -> Option<Variant> {
    // SAFETY: as the caller vouches; this takes a reference, and sinks a
    // floating one.
    (!variant.is_null()).then(|| unsafe { Variant::from_glib_none(variant) })
}

/// `json` as a record's `GVariant`: `null` for JSON that doesn't parse,
/// which the library never returns.
pub(crate) fn json_field(json: &Json) -> Variant {
    json_variant(json).unwrap_or_else(|_| Variant::from_none(VariantTy::VARIANT))
}

/// The `GBytes` that the caller lends, which a record keeps.
///
/// # Safety
///
/// `bytes` is null or a live `GBytes`.
pub(crate) unsafe fn gbytes(bytes: *mut glib::ffi::GBytes, name: Name<'_>) -> Result<glib::Bytes, Error> {
    if bytes.is_null() {
        return Err(Error::invalid_argument(format!("{name} must not be NULL")));
    }
    // SAFETY: as the caller vouches.
    Ok(unsafe { glib::Bytes::from_glib_none(bytes) })
}

/// `values` as an array that the caller frees with `g_free()`, with its
/// length in `count`.
///
/// # Safety
///
/// `count` is null or writable.
pub(crate) unsafe fn list_out<T: Copy>(values: &[T], count: *mut usize) -> *mut T {
    if !count.is_null() {
        // SAFETY: as the caller vouches.
        unsafe { count.write(values.len()) };
    }
    if values.is_empty() {
        return core::ptr::null_mut();
    }
    // SAFETY: the allocation holds `values.len()` values of `T`, which the
    // copy fills.
    unsafe {
        let array = glib::ffi::g_malloc_n(values.len(), size_of::<T>()).cast::<T>();
        core::ptr::copy_nonoverlapping(values.as_ptr(), array, values.len());
        array
    }
}

/// The values of a record's list, which the caller borrows, with their
/// length in `count`.
///
/// # Safety
///
/// `count` is null or writable.
pub(crate) unsafe fn lend_list<T>(values: &[T], count: *mut usize) -> *const T {
    if !count.is_null() {
        // SAFETY: as the caller vouches.
        unsafe { count.write(values.len()) };
    }
    values.as_ptr()
}

/// `texts` as a `NULL`-terminated array that the caller frees with
/// `g_strfreev()`.
#[expect(dead_code, reason = "the library returns no list of strings yet")]
pub(crate) fn text_list_out(texts: Vec<String>) -> *mut *mut c_char {
    glib::StrV::from(texts).into_raw()
}

/// The enum value `value` of `E`, which a host passes as its integer.
pub(crate) fn enumeration<E: Enumeration>(value: i32, name: Name<'_>) -> Result<E, Error> {
    u32::try_from(value)
        .ok()
        .and_then(E::from_value)
        .ok_or_else(|| Error::invalid_argument(format!("{name} has no value {value}")))
}

/// The integer of the enum value `value`.
pub(crate) fn enumeration_out<E: Enumeration>(value: E) -> i32 {
    value.value() as i32
}

/// Checks that `bits` set no bit but `known`'s, which a flags type's values
/// name.
pub(crate) fn flags(bits: u32, known: u32, name: Name<'_>) -> Result<u32, Error> {
    let unknown = bits & !known;
    if unknown != 0 {
        return Err(Error::invalid_argument(format!("{name} has unknown bits {unknown:#x}")));
    }
    Ok(bits)
}

/// The boxed value at `pointer`, which the caller lends.
///
/// # Safety
///
/// `pointer` is null or points to a live `T`.
pub(crate) unsafe fn boxed<'a, T>(pointer: *const T, name: Name<'_>) -> Result<&'a T, Error> {
    // SAFETY: as the caller vouches.
    unsafe { optional_boxed(pointer) }.ok_or_else(|| Error::invalid_argument(format!("{name} must not be NULL")))
}

/// The boxed value at `pointer`, or none for null.
///
/// # Safety
///
/// As for [`boxed`].
pub(crate) unsafe fn optional_boxed<'a, T>(pointer: *const T) -> Option<&'a T> {
    // SAFETY: as the caller vouches.
    unsafe { pointer.as_ref() }
}

/// Checks that a record's list of `len` items fits its `capacity`.
#[expect(dead_code, reason = "the surface's records take no list with a capacity yet")]
pub(crate) fn fits_capacity(len: usize, capacity: impl TryInto<usize>, name: Name<'_>) -> Result<(), Error> {
    let capacity = capacity.try_into().unwrap_or(usize::MAX);
    if len > capacity {
        return Err(Error::invalid_argument(format!("{name} holds {len} items, more than its {capacity}")));
    }
    Ok(())
}

fn encode(value: &Value) -> Variant {
    match value {
        Value::Null => Variant::from_none(VariantTy::VARIANT),
        Value::Bool(value) => Variant::from(*value),
        Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                Variant::from(integer)
            } else if let Some(integer) = number.as_u64() {
                Variant::from(integer)
            } else {
                Variant::from(number.as_f64().unwrap_or_default())
            }
        }
        Value::String(text) => Variant::from(text.as_str()),
        Value::Array(items) => Variant::array_from_iter_with_type(
            VariantTy::VARIANT,
            items.iter().map(|item| Variant::from_variant(&encode(item))),
        ),
        Value::Object(members) => Variant::array_from_iter_with_type(
            VariantTy::VARDICT.element(),
            members.iter().map(|(key, member)| {
                Variant::from_dict_entry(&Variant::from(key.as_str()), &Variant::from_variant(&encode(member)))
            }),
        ),
    }
}

fn decode(variant: &Variant, name: Name<'_>) -> Result<Value, Error> {
    let number = |value: Option<Number>| {
        value
            .map(Value::Number)
            .ok_or_else(|| Error::invalid_argument(format!("{name} holds a number that isn't finite")))
    };
    Ok(match variant.classify() {
        VariantClass::Boolean => Value::Bool(variant.get::<bool>().unwrap_or_default()),
        VariantClass::Byte => Value::from(variant.get::<u8>().unwrap_or_default()),
        VariantClass::Int16 => Value::from(variant.get::<i16>().unwrap_or_default()),
        VariantClass::Uint16 => Value::from(variant.get::<u16>().unwrap_or_default()),
        VariantClass::Int32 | VariantClass::Handle => Value::from(variant.get::<i32>().unwrap_or_default()),
        VariantClass::Uint32 => Value::from(variant.get::<u32>().unwrap_or_default()),
        VariantClass::Int64 => Value::from(variant.get::<i64>().unwrap_or_default()),
        VariantClass::Uint64 => Value::from(variant.get::<u64>().unwrap_or_default()),
        VariantClass::Double => number(Number::from_f64(variant.get::<f64>().unwrap_or_default()))?,
        VariantClass::String | VariantClass::ObjectPath | VariantClass::Signature => {
            Value::String(variant.str().unwrap_or_default().to_owned())
        }
        VariantClass::Variant => match variant.as_variant() {
            Some(inner) => decode(&inner, name)?,
            None => Value::Null,
        },
        VariantClass::Maybe => match variant.as_maybe() {
            Some(inner) => decode(&inner, name)?,
            None => Value::Null,
        },
        VariantClass::Array if variant.type_().element().is_dict_entry() => {
            let mut members = Map::new();
            for entry in variant.iter() {
                let key = entry.child_value(0);
                let Some(key) = key.str() else {
                    return Err(Error::invalid_argument(format!(
                        "{name} holds a dictionary whose keys aren't strings"
                    )));
                };
                members.insert(key.to_owned(), decode(&entry.child_value(1), Name::Field(&name, key))?);
            }
            Value::Object(members)
        }
        VariantClass::Array | VariantClass::Tuple => Value::Array(
            variant
                .iter()
                .enumerate()
                .map(|(index, item)| decode(&item, Name::Item(&name, index)))
                .collect::<Result<_, _>>()?,
        ),
        _ => {
            return Err(Error::invalid_argument(format!("{name} holds a {} with no JSON value", variant.type_())));
        }
    })
}

/// The platform object's pointer `pointer`, which may not be null.
pub(crate) fn native_pointer(pointer: glib::ffi::gpointer, name: Name<'_>) -> Result<NativePointer, Error> {
    NativePointer::new(pointer).ok_or_else(|| Error::invalid_argument(format!("{name} must not be NULL")))
}

/// The platform object's ID `id`, which may not be 0.
pub(crate) fn native_id<T: Copy + Default + PartialEq>(id: T, name: Name<'_>) -> Result<NativeId<T>, Error> {
    NativeId::new(id).ok_or_else(|| Error::invalid_argument(format!("{name} must not be 0")))
}

/// The code of `MAPLIBRE_ERROR` of `kind`.
pub(crate) fn error_kind_out(kind: ErrorKind) -> i32 {
    crate::generated::errors::code(kind) as i32
}

/// The surface's values of a mirror's list `items`, named `name`, each
/// decoded by `decode` with its own name.
pub(crate) fn decode_list<T, U>(
    items: &[T],
    name: Name<'_>,
    mut decode: impl FnMut(&T, Name<'_>) -> Result<U, Error>,
) -> Result<Vec<U>, Error> {
    items.iter().enumerate().map(|(index, item)| decode(item, Name::Item(&name, index))).collect()
}

/// Copies of the `count` boxed values that the pointers at `pointer` point
/// to, which the caller lends.
///
/// # Safety
///
/// `pointer` is null or points to `count` pointers, each null or to a live
/// `T`.
pub(crate) unsafe fn boxed_list<T: Clone>(
    pointer: *const *const T,
    count: usize,
    name: Name<'_>,
) -> Result<Vec<T>, Error> {
    // SAFETY: as the caller vouches.
    let pointers = unsafe { list(pointer, count, name) }?;
    pointers
        .into_iter()
        .enumerate()
        // SAFETY: as the caller vouches.
        .map(|(index, item)| unsafe { boxed(item, Name::Item(&name, index)) }.cloned())
        .collect()
}

/// Pointers to the values of a record's list, which the caller borrows, in
/// an array that the caller frees with `g_free()`, with their length in
/// `count`.
///
/// # Safety
///
/// `count` is null or writable.
pub(crate) unsafe fn lend_pointers<T>(values: &[T], count: *mut usize) -> *mut *const T {
    let pointers: Vec<*const T> = values.iter().map(core::ptr::from_ref).collect();
    // SAFETY: as the caller vouches.
    unsafe { list_out(&pointers, count) }
}

/// `pointers`, which the caller owns, as an array that the caller frees with
/// `g_free()`, with their length in `count`.
///
/// # Safety
///
/// `count` is null or writable.
pub(crate) unsafe fn pointers_out<T>(pointers: &[*mut T], count: *mut usize) -> *mut *mut T {
    // SAFETY: as the caller vouches.
    unsafe { list_out(pointers, count) }
}
