//! The binding vocabulary's values in Python's types, and the checks that
//! the generated conversions share.
//!
//! A value of the wrong Python type raises `TypeError`, and a value that the
//! surface can't take, such as an integer out of its type's range, a null
//! pointer or an unknown enum value, `mln.errors.InvalidArgumentError`, a
//! `ValueError`, each naming the value. JSON crosses as
//! Python values through the `json` module, bytes as `bytes`, lists as
//! tuples from any iterable but text, a platform object as its nonzero
//! integer, and a web object not at all: it exists only in a browser.

// The surface uses some of the vocabulary so far.
#![expect(
    dead_code,
    reason = "conversions of the whole binding vocabulary, which the generated code uses as its surface needs"
)]

use core::ffi::c_void;

use mln_ffi_runtime::vocab::{Enumeration, Json, NativeId, NativePointer, WebObject};
use mln_style::error::Error;
use pyo3::BoundObject;
use pyo3::exceptions::{PyOverflowError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::pybacked::{PyBackedBytes, PyBackedStr};
use pyo3::types::{IntoPyDict, PyByteArray, PyBytes, PyString, PyTuple, PyType};

use super::{Name, raise};

/// Checks that `value` is an instance of `class`, which `expected` names.
/// Fails with `FailedError` when a list of `len` items that a value holds
/// is longer than its `capacity`, as C holds it inline: the surface keeps
/// such lists within their capacities, and every binding reads the same
/// list. `name` names the list.
pub(crate) fn within_capacity(py: Python<'_>, len: usize, capacity: impl TryInto<usize>, name: &str) -> PyResult<()> {
    let capacity = capacity.try_into().unwrap_or(usize::MAX);
    if len > capacity {
        return Err(raise(
            py,
            Error::failed(format!("{name} holds {len} items, more than its capacity of {capacity}")),
        ));
    }
    Ok(())
}

/// Fails with `ValueError` when a list of `len` items that the host gives
/// is longer than its `capacity`, as C holds it inline: every binding takes
/// the same lists. `name` names the list.
#[expect(dead_code, reason = "the surface's records take no list that C holds inline from the host yet")]
pub(crate) fn fits_capacity(len: usize, capacity: impl TryInto<usize>, name: Name<'_>) -> PyResult<()> {
    let capacity = capacity.try_into().unwrap_or(usize::MAX);
    if len > capacity {
        return Err(PyValueError::new_err(format!("{name} holds {len} items, more than its capacity of {capacity}")));
    }
    Ok(())
}

pub(crate) fn instance(value: &Bound<'_, PyAny>, class: &Bound<'_, PyType>, name: Name<'_>) -> PyResult<()> {
    if value.is_instance(class)? {
        return Ok(());
    }
    Err(type_error(value, name, &class.name()?.to_string()))
}

/// The `TypeError` of `value`, which `name` names and should be `expected`.
pub(crate) fn type_error(value: &Bound<'_, PyAny>, name: Name<'_>, expected: &str) -> PyErr {
    let actual = value.get_type().name().map_or_else(|_| "?".to_owned(), |actual| actual.to_string());
    PyTypeError::new_err(format!("{name} must be {expected}, not {actual}"))
}

/// `value` as a `T`, with an error that names it: an integer out of `T`'s
/// range is an invalid argument rather than Python's `OverflowError`.
pub(crate) fn extract<'py, T: FromPyObjectOwned<'py>>(value: &Bound<'py, PyAny>, name: Name<'_>) -> PyResult<T> {
    value.extract::<T>().map_err(|error| {
        let py = value.py();
        let error: PyErr = error.into();
        let message = format!("{name}: {}", error.value(py));
        if error.is_instance_of::<PyOverflowError>(py) {
            raise(py, Error::invalid_argument(message))
        } else {
            PyErr::from_type(error.get_type(py), message)
        }
    })
}

/// The attribute `field` of a record's Python object.
pub(crate) fn field<'py>(value: &Bound<'py, PyAny>, field: &str) -> PyResult<Bound<'py, PyAny>> {
    value.getattr(PyString::intern(value.py(), field))
}

/// `value` decoded by `decode`, or `None` for Python's `None`.
pub(crate) fn optional<'py, T>(
    value: &Bound<'py, PyAny>,
    decode: impl FnOnce(&Bound<'py, PyAny>) -> PyResult<T>,
) -> PyResult<Option<T>> {
    if value.is_none() { Ok(None) } else { decode(value).map(Some) }
}

/// An argument that defaults to `None`, decoded by `decode` when it is
/// given and isn't `None`.
pub(crate) fn optional_arg<'py, T>(
    value: Option<&Bound<'py, PyAny>>,
    decode: impl FnOnce(&Bound<'py, PyAny>) -> PyResult<T>,
) -> PyResult<Option<T>> {
    value.map_or(Ok(None), |value| optional(value, decode))
}

/// A primitive or text as its Python value.
pub(crate) fn encode<'py, T: IntoPyObject<'py>>(py: Python<'py>, value: T) -> PyResult<Bound<'py, PyAny>> {
    Ok(value.into_pyobject(py).map_err(Into::into)?.into_any().into_bound())
}

/// `value` encoded by `encode`, or `None`.
pub(crate) fn encode_optional<'py, T>(
    py: Python<'py>,
    value: Option<T>,
    encode: impl FnOnce(Python<'py>, T) -> PyResult<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    match value {
        Some(value) => encode(py, value),
        None => Ok(py.None().into_bound(py)),
    }
}

/// Text that the call keeps.
pub(crate) fn text(value: &Bound<'_, PyAny>, name: Name<'_>) -> PyResult<String> {
    extract::<String>(value, name)
}

/// Text that the call borrows, without a copy.
pub(crate) fn lent_text(value: &Bound<'_, PyAny>, name: Name<'_>) -> PyResult<PyBackedStr> {
    extract::<PyBackedStr>(value, name)
}

/// Bytes, from `bytes` or `bytearray`, which the call borrows without a copy
/// of `bytes`.
pub(crate) fn lent_bytes(value: &Bound<'_, PyAny>, name: Name<'_>) -> PyResult<PyBackedBytes> {
    if value.is_instance_of::<PyBytes>() || value.is_instance_of::<PyByteArray>() {
        return extract::<PyBackedBytes>(value, name);
    }
    Err(type_error(value, name, "bytes"))
}

/// Bytes that the call keeps.
pub(crate) fn bytes(value: &Bound<'_, PyAny>, name: Name<'_>) -> PyResult<Vec<u8>> {
    lent_bytes(value, name).map(|bytes| bytes.to_vec())
}

/// Bytes as `bytes`.
#[expect(clippy::unnecessary_wraps, reason = "an encoding fails as any other value's can")]
pub(crate) fn encode_bytes(py: Python<'_>, value: impl AsRef<[u8]>) -> PyResult<Bound<'_, PyAny>> {
    Ok(PyBytes::new(py, value.as_ref()).into_any())
}

/// A Python value as JSON text, through `json.dumps`, which rejects what JSON
/// can't hold, such as NaN.
pub(crate) fn json(value: &Bound<'_, PyAny>, name: Name<'_>) -> PyResult<Json> {
    let py = value.py();
    let dumps = py.import("json")?.getattr("dumps")?;
    let kwargs = [("allow_nan", false)].into_py_dict(py)?;
    let text = dumps.call((value,), Some(&kwargs)).map_err(|error| {
        let message = format!("{name} isn't a JSON value: {}", error.value(py));
        raise(py, Error::invalid_argument(message))
    })?;
    Ok(Json(text.extract()?))
}

/// JSON text as a Python value, through `json.loads`.
pub(crate) fn encode_json<'py>(py: Python<'py>, value: &Json) -> PyResult<Bound<'py, PyAny>> {
    py.import("json")?.call_method1("loads", (value.0.as_str(),))
}

/// The value of the enum `E` that `value`, an integer, names.
pub(crate) fn enumeration<E: Enumeration>(value: &Bound<'_, PyAny>, name: Name<'_>) -> PyResult<E> {
    let raw = extract::<u32>(value, name)?;
    E::from_value(raw).ok_or_else(|| raise(value.py(), Error::invalid_argument(format!("{name} has no value {raw}"))))
}

/// The enum value `value` as an instance of its `IntEnum`, `class`.
pub(crate) fn encode_enumeration<'py, E: Enumeration>(
    class: &Bound<'py, PyType>,
    value: E,
) -> PyResult<Bound<'py, PyAny>> {
    class.call1((value.value(),))
}

/// Checks that `bits` set no bit but `known`'s, which a flags type's values
/// name.
pub(crate) fn flags<T>(py: Python<'_>, bits: T, known: T, name: Name<'_>) -> PyResult<T>
where
    T: Copy + Default + PartialEq + core::ops::BitAnd<Output = T> + core::ops::Not<Output = T> + core::fmt::LowerHex,
{
    let unknown = bits & !known;
    if unknown != T::default() {
        return Err(raise(py, Error::invalid_argument(format!("{name} has unknown bits {unknown:#x}"))));
    }
    Ok(bits)
}

/// A platform object's pointer, from its address, which is never 0.
pub(crate) fn native_pointer(value: &Bound<'_, PyAny>, name: Name<'_>) -> PyResult<NativePointer> {
    let address = extract::<usize>(value, name)?;
    NativePointer::new(core::ptr::with_exposed_provenance_mut::<c_void>(address))
        .ok_or_else(|| raise(value.py(), Error::invalid_argument(format!("{name} must not be 0"))))
}

/// A platform object's pointer as its address.
pub(crate) fn encode_native_pointer(py: Python<'_>, value: NativePointer) -> PyResult<Bound<'_, PyAny>> {
    Ok(value.as_ptr().expose_provenance().into_pyobject(py)?.into_any())
}

/// An integer that names a platform object, which is never 0.
pub(crate) fn native_id<'py, T>(value: &Bound<'py, PyAny>, name: Name<'_>) -> PyResult<NativeId<T>>
where
    T: FromPyObjectOwned<'py> + Copy + Default + PartialEq,
{
    let id = extract::<T>(value, name)?;
    NativeId::new(id).ok_or_else(|| raise(value.py(), Error::invalid_argument(format!("{name} must not be 0"))))
}

/// An integer that names a platform object.
pub(crate) fn encode_native_id<'py, T>(py: Python<'py>, value: NativeId<T>) -> PyResult<Bound<'py, PyAny>>
where
    T: IntoPyObject<'py> + Copy + Default + PartialEq,
{
    Ok(value.get().into_pyobject(py).map_err(Into::into)?.into_any().into_bound())
}

/// A web object, which exists only in a browser, where Python doesn't run.
pub(crate) fn web_object(value: &Bound<'_, PyAny>, name: Name<'_>) -> PyResult<WebObject> {
    Err(raise(value.py(), Error::unsupported(format!("{name} is a web object, which Python can't hold"))))
}

/// A web object, which Python can't hold.
pub(crate) fn encode_web_object(py: Python<'_>, _: WebObject) -> PyResult<Bound<'_, PyAny>> {
    Err(raise(py, Error::unsupported("a web object can't cross into Python")))
}

/// The items of `value`, any iterable but text and bytes, each decoded by
/// `item`.
pub(crate) fn list<'py, T>(
    value: &Bound<'py, PyAny>,
    name: Name<'_>,
    mut item: impl FnMut(&Bound<'py, PyAny>, Name<'_>) -> PyResult<T>,
) -> PyResult<Vec<T>> {
    if value.is_instance_of::<PyString>() || value.is_instance_of::<PyBytes>() {
        return Err(type_error(value, name, "an iterable of items"));
    }
    let items = value.try_iter().map_err(|_| type_error(value, name, "an iterable of items"))?;
    items.enumerate().map(|(index, value)| item(&value?, Name::Item(&name, index))).collect()
}

/// `items` as a tuple, each encoded by `item`.
pub(crate) fn encode_list<'py, T>(
    py: Python<'py>,
    items: Vec<T>,
    mut item: impl FnMut(Python<'py>, T) -> PyResult<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let items = items.into_iter().map(|value| item(py, value)).collect::<PyResult<Vec<_>>>()?;
    PyTuple::new(py, items).map(Bound::into_any)
}
