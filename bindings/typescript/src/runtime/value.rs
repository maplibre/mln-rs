//! The binding vocabulary's values in JavaScript's types.
//!
//! - `boolean`; an integer of up to 32 bits or a float as a `number`, which
//!   an integer must hold exactly; a 64-bit integer as a `bigint`.
//! - Text as a `string`, bytes as a `Uint8Array`, JSON as the value that
//!   `JSON.parse` makes of it, and lists as arrays.
//! - An optional value is `undefined` or `null` when it's none.
//! - A platform object's pointer, or a 64-bit ID, as a `bigint`; a 32-bit ID
//!   as a `number`.
//! - An enum's value as its kebab-case string, which its generated table
//!   names.
//! - A web object as the JavaScript object itself, which only a browser's
//!   backend takes or gives.
//!
//! A value of the wrong type throws a `TypeError` that names it; one of the
//! right type that the library can't take throws a `MapLibreError` with
//! kind "invalid-argument".

use core::ffi::c_void;

use mln_ffi_runtime::vocab::{Enumeration, Json, NativeId, NativePointer, WebObject};
use mln_style::error::Error;

use super::{Cx, JsResult, Kind, Name, Throw, Value, throw};

/// A value that the generated code decodes from JavaScript.
pub(crate) trait Decode: Sized {
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self>;
}

/// A value that the generated code encodes into JavaScript.
pub(crate) trait Encode {
    fn encode(self, cx: &mut Cx) -> JsResult<Value>;
}

/// `value`, which `name` names, as a `T`.
pub(crate) fn decode<T: Decode>(cx: &mut Cx, value: &Value, name: Name<'_>) -> JsResult<T> {
    T::decode(cx, *value, name)
}

/// `value` in JavaScript's type.
pub(crate) fn encode<T: Encode>(cx: &mut Cx, value: T) -> JsResult<Value> {
    value.encode(cx)
}

/// `undefined`.
pub(crate) fn undefined(cx: &mut Cx) -> JsResult<Value> {
    cx.undefined()
}

/// `undefined`, as a completion of no value resolves with it.
pub(crate) fn undefined_of(cx: &mut Cx, (): ()) -> JsResult<Value> {
    cx.undefined()
}

/// The `TypeError` of `name`, which isn't `expected`.
pub(crate) fn type_error(cx: &mut Cx, name: Name<'_>, expected: &str) -> Throw {
    cx.type_error(&format!("{name} must be {expected}"))
}

fn invalid(cx: &mut Cx, message: String) -> Throw {
    throw(cx, Error::invalid_argument(message))
}

/// Checks that `value` is an object, as a record is.
pub(crate) fn object(cx: &mut Cx, value: &Value, name: Name<'_>, expected: &str) -> JsResult<()> {
    if cx.kind(*value)? == Kind::Object && !cx.is_array(*value)? { Ok(()) } else { Err(type_error(cx, name, expected)) }
}

/// The field `key` of `value`: `undefined` when `value` is none, as options
/// that the caller left out are.
pub(crate) fn field(cx: &mut Cx, value: &Value, key: &str) -> JsResult<Value> {
    match cx.kind(*value)? {
        Kind::Undefined | Kind::Null => cx.undefined(),
        Kind::Object | Kind::Function => cx.get(*value, key),
        _ => Err(cx.type_error(&format!("an object with `{key}` must be an object"))),
    }
}

/// The `kind` of a union's value.
pub(crate) fn kind(cx: &mut Cx, value: &Value, name: Name<'_>, expected: &str) -> JsResult<String> {
    object(cx, value, name, expected)?;
    let kind = cx.get(*value, "kind")?;
    if cx.kind(kind)? != Kind::String {
        return Err(type_error(cx, name, expected));
    }
    cx.string_of(kind)
}

/// A new object.
pub(crate) fn new_object(cx: &mut Cx) -> JsResult<Value> {
    cx.object()
}

/// Sets the property `key` of `object` to the string `value`.
pub(crate) fn set(cx: &mut Cx, object: &Value, key: &str, value: &str) -> JsResult<()> {
    let value = cx.string(value)?;
    cx.set(*object, key, value)
}

/// Sets the property `key` of `object` to `value`.
pub(crate) fn set_value(cx: &mut Cx, object: &Value, key: &str, value: Value) -> JsResult<()> {
    cx.set(*object, key, value)
}

/// `value` decoded by `decode`, or none when it's `undefined` or `null`.
pub(crate) fn optional<T>(
    cx: &mut Cx,
    value: &Value,
    decode: impl FnOnce(&mut Cx, &Value) -> JsResult<T>,
) -> JsResult<Option<T>> {
    match cx.kind(*value)? {
        Kind::Undefined | Kind::Null => Ok(None),
        _ => decode(cx, value).map(Some),
    }
}

/// `value` encoded by `encode`, or `undefined` when it's none.
pub(crate) fn encode_optional<T>(
    cx: &mut Cx,
    value: Option<T>,
    encode: impl FnOnce(&mut Cx, T) -> JsResult<Value>,
) -> JsResult<Value> {
    match value {
        Some(value) => encode(cx, value),
        None => cx.undefined(),
    }
}

/// The items of `value`, an array, each decoded by `item`.
pub(crate) fn list<T>(
    cx: &mut Cx,
    value: &Value,
    name: Name<'_>,
    mut item: impl FnMut(&mut Cx, &Value, Name<'_>) -> JsResult<T>,
) -> JsResult<Vec<T>> {
    if !cx.is_array(*value)? {
        return Err(type_error(cx, name, "an array"));
    }
    let length = cx.array_length(*value)?;
    let mut items = Vec::with_capacity(length as usize);
    for index in 0..length {
        let value = cx.get_index(*value, index)?;
        items.push(item(cx, &value, Name::Item(&name, index as usize))?);
    }
    Ok(items)
}

/// `items` as an array, each encoded by `item`.
pub(crate) fn encode_list<T>(
    cx: &mut Cx,
    items: Vec<T>,
    mut item: impl FnMut(&mut Cx, T) -> JsResult<Value>,
) -> JsResult<Value> {
    let array = cx.array(items.len())?;
    for (index, value) in items.into_iter().enumerate() {
        let value = item(cx, value)?;
        cx.set_index(array, index as u32, value)?;
    }
    Ok(array)
}

/// The value of the enum `E` that `value`, one of `names`' strings, names.
pub(crate) fn enumeration<E: Enumeration>(
    cx: &mut Cx,
    value: &Value,
    name: Name<'_>,
    names: &[(&str, u32)],
) -> JsResult<E> {
    let text: String = decode(cx, value, name)?;
    names
        .iter()
        .find(|(known, _)| *known == text)
        .and_then(|(_, raw)| E::from_value(*raw))
        .ok_or_else(|| invalid(cx, format!("{name} has no value \"{text}\"")))
}

/// The enum value `value` as its string of `names`.
pub(crate) fn encode_enumeration<E: Enumeration>(cx: &mut Cx, value: E, names: &[(&str, u32)]) -> JsResult<Value> {
    let raw = value.value();
    match names.iter().find(|(_, known)| *known == raw) {
        Some((text, _)) => cx.string(text),
        None => Err(throw(cx, Error::failed(format!("the library returned an unknown enum value {raw}")))),
    }
}

/// Checks that `bits` set no bit but `known`'s, which a flags type's values
/// name.
pub(crate) fn flags<T>(cx: &mut Cx, bits: T, known: T, name: Name<'_>) -> JsResult<T>
where
    T: Copy + Default + PartialEq + core::ops::BitAnd<Output = T> + core::ops::Not<Output = T> + core::fmt::LowerHex,
{
    let unknown = bits & !known;
    if unknown != T::default() {
        return Err(invalid(cx, format!("{name} has unknown bits {unknown:#x}")));
    }
    Ok(bits)
}

/// Checks that a list of `len` items fits `capacity`, the most that C
/// holds inline.
#[expect(dead_code, reason = "the surface's records take no list that C holds inline from the host yet")]
pub(crate) fn fits_capacity(cx: &mut Cx, len: usize, capacity: impl TryInto<usize>, name: Name<'_>) -> JsResult<()> {
    let capacity = capacity.try_into().unwrap_or(usize::MAX);
    if len > capacity {
        return Err(invalid(cx, format!("{name} holds {len} items, more than its {capacity}")));
    }
    Ok(())
}

/// Checks that a list of `len` items that the library returned fits
/// `capacity`, as C reads it.
pub(crate) fn within_capacity(cx: &mut Cx, len: usize, capacity: impl TryInto<usize>, name: &str) -> JsResult<()> {
    let capacity = capacity.try_into().unwrap_or(usize::MAX);
    if len > capacity {
        let message = format!("the library returned {len} items of {name}, more than its {capacity}");
        return Err(throw(cx, Error::failed(message)));
    }
    Ok(())
}

impl Decode for bool {
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
        if cx.kind(value)? != Kind::Boolean {
            return Err(type_error(cx, name, "a boolean"));
        }
        cx.bool_of(value)
    }
}

impl Encode for bool {
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        cx.boolean(self)
    }
}

/// A number's value, which `name` names.
fn number(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<f64> {
    if cx.kind(value)? != Kind::Number {
        return Err(type_error(cx, name, "a number"));
    }
    cx.f64_of(value)
}

/// Integers that JavaScript holds as a `number`.
macro_rules! numbers {
    ($($int:ty),*) => {$(
        impl Decode for $int {
            fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
                let number = number(cx, value, name)?;
                if number.fract() != 0.0 || number < f64::from(<$int>::MIN) || number > f64::from(<$int>::MAX) {
                    let message = format!(
                        "{name} must be an integer from {} to {}, not {number}",
                        <$int>::MIN,
                        <$int>::MAX
                    );
                    return Err(cx.range_error(&message));
                }
                Ok(number as $int)
            }
        }

        impl Encode for $int {
            fn encode(self, cx: &mut Cx) -> JsResult<Value> {
                cx.number(f64::from(self))
            }
        }
    )*};
}

numbers!(u8, u16, u32, i8, i16, i32);

impl Decode for usize {
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
        let number = number(cx, value, name)?;
        if number.fract() != 0.0 || !(0.0..=9_007_199_254_740_991.0).contains(&number) {
            return Err(cx.range_error(&format!("{name} must be a safe integer of at least 0, not {number}")));
        }
        Ok(number as usize)
    }
}

impl Encode for usize {
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        cx.number(self as f64)
    }
}

impl Decode for f64 {
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
        number(cx, value, name)
    }
}

impl Encode for f64 {
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        cx.number(self)
    }
}

impl Decode for f32 {
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
        number(cx, value, name).map(|number| number as f32)
    }
}

impl Encode for f32 {
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        cx.number(f64::from(self))
    }
}

impl Decode for i64 {
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
        if cx.kind(value)? != Kind::BigInt {
            return Err(type_error(cx, name, "a bigint"));
        }
        match cx.i64_of(value)? {
            (value, true) => Ok(value),
            (_, false) => Err(cx.range_error(&format!("{name} must fit a signed 64-bit integer"))),
        }
    }
}

impl Encode for i64 {
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        cx.bigint_i64(self)
    }
}

impl Decode for u64 {
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
        if cx.kind(value)? != Kind::BigInt {
            return Err(type_error(cx, name, "a bigint"));
        }
        match cx.u64_of(value)? {
            (value, true) => Ok(value),
            (_, false) => Err(cx.range_error(&format!("{name} must fit an unsigned 64-bit integer"))),
        }
    }
}

impl Encode for u64 {
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        cx.bigint_u64(self)
    }
}

impl Decode for String {
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
        if cx.kind(value)? != Kind::String {
            return Err(type_error(cx, name, "a string"));
        }
        cx.string_of(value)
    }
}

impl Encode for String {
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        cx.string(&self)
    }
}

impl Encode for &str {
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        cx.string(self)
    }
}

impl Decode for Vec<u8> {
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
        match cx.bytes_of(value)? {
            Some(bytes) => Ok(bytes),
            None => Err(type_error(cx, name, "a Uint8Array")),
        }
    }
}

impl Encode for Vec<u8> {
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        cx.bytes(&self)
    }
}

/// `JSON`'s function `function`.
fn json_function(cx: &mut Cx, function: &str) -> JsResult<(Value, Value)> {
    let global = cx.global()?;
    let json = cx.get(global, "JSON")?;
    let function = cx.get(json, function)?;
    Ok((json, function))
}

impl Decode for Json {
    /// `value` as JSON text, through `JSON.stringify`; a value that JSON
    /// can't hold, such as a function, isn't JSON.
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
        let (json, stringify) = json_function(cx, "stringify")?;
        let text = cx.call(stringify, json, &[value]).map_err(|_| type_error(cx, name, "a JSON value"))?;
        if cx.kind(text)? != Kind::String {
            return Err(type_error(cx, name, "a JSON value"));
        }
        cx.string_of(text).map(Json)
    }
}

impl Encode for Json {
    /// JSON text as a value, through `JSON.parse`.
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        let (json, parse) = json_function(cx, "parse")?;
        let text = cx.string(&self.0)?;
        cx.call(parse, json, &[text])
    }
}

impl Decode for NativePointer {
    /// A platform object's pointer, from its address as a `bigint`, which is
    /// never 0.
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
        let address = u64::decode(cx, value, name)?;
        let address = usize::try_from(address).map_err(|_| invalid(cx, format!("{name} isn't an address")))?;
        NativePointer::new(core::ptr::with_exposed_provenance_mut::<c_void>(address))
            .ok_or_else(|| invalid(cx, format!("{name} must not be 0")))
    }
}

impl Encode for NativePointer {
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        cx.bigint_u64(self.as_ptr().expose_provenance() as u64)
    }
}

impl<T: Decode + Copy + Default + PartialEq> Decode for NativeId<T> {
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
        let id = T::decode(cx, value, name)?;
        NativeId::new(id).ok_or_else(|| invalid(cx, format!("{name} must not be 0")))
    }
}

impl<T: Encode + Copy + Default + PartialEq> Encode for NativeId<T> {
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        self.get().encode(cx)
    }
}

impl Decode for WebObject {
    /// A JavaScript object that the call lends the library, which only a
    /// browser's backend holds.
    fn decode(cx: &mut Cx, value: Value, name: Name<'_>) -> JsResult<Self> {
        if cx.kind(value)? != Kind::Object {
            return Err(type_error(cx, name, "an object"));
        }
        cx.lend(value, name)
    }
}

impl Encode for WebObject {
    /// The JavaScript object that the library lends.
    fn encode(self, cx: &mut Cx) -> JsResult<Value> {
        cx.web_object(self)
    }
}
