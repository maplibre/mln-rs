//! The values that cross between Kotlin and the library, as bytes.
//!
//! A call's arguments, its result, a stream's item and a callback's
//! arguments and result each cross as one byte array, which the binding's
//! Kotlin (`Encoder` and `Decoder`) reads and writes the same way: numbers
//! little-endian at their width, a `Boolean` as a byte, text as its UTF-8
//! after its length (a `u32`), a list or bytes as their count and then each
//! item, an optional value as a byte that is 1 when the value follows, an
//! enum as its value (a `u32`), flags as their bits, a union as its
//! variant's index and then its payload, and a record or options as their
//! fields in order. An object crosses as its handle in the binding's table
//! ([`super::object`]). What Kotlin hands the library to call, such as a
//! completion, a stream's sink, a callback or a wake, crosses as its index
//! in the call's array of references, which [`Reader`] holds.

use jni::objects::{Global, JObject};
use mln_ffi_runtime::vocab::{Enumeration, Json, NativeId, NativePointer, Wake, WebObject};
use mln_style::error::{Error, ErrorKind};

use super::object::Object;
use super::{Failure, host, object};

/// A value that Kotlin gives the library.
pub(crate) trait Decode: Sized {
    fn decode(reader: &mut Reader) -> Result<Self, Failure>;
}

/// A value that the library gives Kotlin.
pub(crate) trait Encode {
    fn encode(&self, writer: &mut Writer);
}

/// The bytes of a call's arguments, or of a callback's result, and the
/// references that they name.
pub(crate) struct Reader {
    bytes: Vec<u8>,
    position: usize,
    refs: Vec<Option<Global<JObject<'static>>>>,
}

impl Reader {
    pub(crate) fn new(bytes: Vec<u8>, refs: Vec<Option<Global<JObject<'static>>>>) -> Self {
        Self { bytes, position: 0, refs }
    }

    /// The next value.
    pub(crate) fn read<T: Decode>(&mut self) -> Result<T, Failure> {
        T::decode(self)
    }

    /// The next `N` bytes.
    fn take<const N: usize>(&mut self) -> Result<[u8; N], Failure> {
        let end = self.position.checked_add(N).filter(|end| *end <= self.bytes.len());
        let Some(end) = end else { return Err(truncated()) };
        let mut taken = [0; N];
        taken.copy_from_slice(&self.bytes[self.position..end]);
        self.position = end;
        Ok(taken)
    }

    /// The next count of a list, text or bytes.
    fn count(&mut self) -> Result<usize, Failure> {
        Ok(u32::decode(self)? as usize)
    }

    /// The next `count` bytes.
    fn slice(&mut self, count: usize) -> Result<&[u8], Failure> {
        let start = self.position;
        let end = start.checked_add(count).filter(|end| *end <= self.bytes.len()).ok_or_else(truncated)?;
        self.position = end;
        Ok(&self.bytes[start..end])
    }

    /// The reference that the next index names, which the call gives the
    /// library once.
    pub(crate) fn reference(&mut self) -> Result<Global<JObject<'static>>, Failure> {
        let index = self.count()?;
        self.refs
            .get_mut(index)
            .and_then(Option::take)
            .ok_or_else(|| Failure::from(Error::failed(format!("the call has no reference {index}"))))
    }

    /// The object that the next handle names.
    pub(crate) fn object<T: Object>(&mut self) -> Result<T, Failure> {
        object::handle::<T>(i64::decode(self)?)?.get()
    }

    /// The handle of the object that the next handle names.
    pub(crate) fn handle<T: Object>(&mut self) -> Result<std::sync::Arc<object::Handle<T>>, Failure> {
        object::handle::<T>(i64::decode(self)?)
    }

    /// The object that the next handle names, which the call consumes.
    #[expect(dead_code, reason = "no function of the surface consumes an object yet")]
    pub(crate) fn take_object<T: Object>(&mut self) -> Result<T, Failure> {
        object::handle::<T>(i64::decode(self)?)?.take()
    }

    /// An optional object of the next handle, which the call consumes.
    #[expect(dead_code, reason = "no function of the surface consumes an object yet")]
    pub(crate) fn take_optional_object<T: Object>(&mut self) -> Result<Option<T>, Failure> {
        if bool::decode(self)? { self.take_object().map(Some) } else { Ok(None) }
    }

    /// The completion that the next reference names.
    pub(crate) fn completion(&mut self) -> Result<host::Completion, Failure> {
        self.reference().map(host::Completion::new)
    }

    /// The stream sink that the next reference names.
    pub(crate) fn sink(&mut self) -> Result<host::Sink, Failure> {
        self.reference().map(host::Sink::new)
    }

    /// The synchronous callback that the next reference names.
    pub(crate) fn callback(&mut self) -> Result<host::Callback, Failure> {
        self.reference().map(host::Callback::new)
    }

    /// An enumeration's value.
    pub(crate) fn enumeration<E: Enumeration>(&mut self) -> Result<E, Failure> {
        let value = u32::decode(self)?;
        E::from_value(value).ok_or_else(|| {
            Error::invalid_argument(format!("{value} is not a value of {}", core::any::type_name::<E>())).into()
        })
    }

    /// A union's variant index.
    pub(crate) fn variant(&mut self) -> Result<u32, Failure> {
        u32::decode(self)
    }
}

/// The bytes of a call's result, a stream's item or a callback's arguments.
#[derive(Default)]
pub(crate) struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// A writer of `value` alone.
    pub(crate) fn of<T: Encode + ?Sized>(value: &T) -> Self {
        let mut writer = Self::new();
        value.encode(&mut writer);
        writer
    }

    /// Writes `value`.
    pub(crate) fn write<T: Encode + ?Sized>(&mut self, value: &T) {
        value.encode(self);
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    fn put(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    fn count(&mut self, count: usize) {
        // The binding's lists and texts hold fewer than 2^31 items, as a
        // Java array does.
        self.put(&(count as u32).to_le_bytes());
    }

    /// An enumeration's value.
    pub(crate) fn enumeration<E: Enumeration>(&mut self, value: E) {
        self.write(&value.value());
    }

    /// A union's variant index.
    pub(crate) fn variant(&mut self, index: u32) {
        self.write(&index);
    }

    /// An object that Kotlin gets lent: its handle in the table, and that of
    /// the object's owner, if any, whose Kotlin object it is.
    pub(crate) fn object<T: Object>(&mut self, object: &T, what: &'static str) {
        let (owner, handle) = object::lend(object.clone(), what);
        self.write(&owner);
        self.write(&handle);
    }

    /// An object that Kotlin gets to own, as a call's result or a
    /// callback's argument that it takes.
    pub(crate) fn owned_object<T: Object>(&mut self, object: &T, what: &'static str) {
        let (owner, handle) = object::own(object.clone(), what);
        self.write(&owner);
        self.write(&handle);
    }

    /// An optional object that Kotlin gets to own.
    pub(crate) fn owned_optional_object<T: Object>(&mut self, object: Option<&T>, what: &'static str) {
        self.write(&object.is_some());
        if let Some(object) = object {
            self.owned_object(object, what);
        }
    }
}

/// The failure of arguments that end too soon, which only a binding at odds
/// with its library makes.
fn truncated() -> Failure {
    Error::failed("the call's arguments end too soon: the binding and the library differ").into()
}

macro_rules! numbers {
    ($($ty:ty),*) => {$(
        impl Decode for $ty {
            fn decode(reader: &mut Reader) -> Result<Self, Failure> {
                reader.take().map(<$ty>::from_le_bytes)
            }
        }

        impl Encode for $ty {
            fn encode(&self, writer: &mut Writer) {
                writer.put(&self.to_le_bytes());
            }
        }
    )*};
}

numbers!(u8, i8, u16, i16, u32, i32, u64, i64, f32, f64);

impl Decode for usize {
    fn decode(reader: &mut Reader) -> Result<Self, Failure> {
        let value = u64::decode(reader)?;
        Self::try_from(value)
            .map_err(|_| Error::invalid_argument(format!("{value} is too large for this platform")).into())
    }
}

impl Encode for usize {
    fn encode(&self, writer: &mut Writer) {
        writer.write(&(*self as u64));
    }
}

impl Decode for bool {
    fn decode(reader: &mut Reader) -> Result<Self, Failure> {
        Ok(u8::decode(reader)? != 0)
    }
}

impl Encode for bool {
    fn encode(&self, writer: &mut Writer) {
        writer.write(&u8::from(*self));
    }
}

impl Decode for () {
    fn decode(_: &mut Reader) -> Result<Self, Failure> {
        Ok(())
    }
}

impl Encode for () {
    fn encode(&self, _: &mut Writer) {}
}

impl Decode for String {
    fn decode(reader: &mut Reader) -> Result<Self, Failure> {
        let count = reader.count()?;
        let bytes = reader.slice(count)?;
        Self::from_utf8(bytes.to_vec()).map_err(|_| Error::invalid_argument("text that isn't UTF-8").into())
    }
}

impl Encode for str {
    fn encode(&self, writer: &mut Writer) {
        writer.count(self.len());
        writer.put(self.as_bytes());
    }
}

impl Encode for String {
    fn encode(&self, writer: &mut Writer) {
        self.as_str().encode(writer);
    }
}

impl Decode for Json {
    fn decode(reader: &mut Reader) -> Result<Self, Failure> {
        String::decode(reader).map(Json)
    }
}

impl Encode for Json {
    fn encode(&self, writer: &mut Writer) {
        self.0.encode(writer);
    }
}

impl<T: Decode> Decode for Vec<T> {
    fn decode(reader: &mut Reader) -> Result<Self, Failure> {
        let count = reader.count()?;
        // Each item takes a byte at least, which bounds an allocation that a
        // wrong count would make.
        let mut items = Self::with_capacity(count.min(reader.bytes.len()));
        for _ in 0..count {
            items.push(T::decode(reader)?);
        }
        Ok(items)
    }
}

impl<T: Encode> Encode for [T] {
    fn encode(&self, writer: &mut Writer) {
        writer.count(self.len());
        for item in self {
            item.encode(writer);
        }
    }
}

impl<T: Encode> Encode for Vec<T> {
    fn encode(&self, writer: &mut Writer) {
        self.as_slice().encode(writer);
    }
}

impl<T: Decode> Decode for Option<T> {
    fn decode(reader: &mut Reader) -> Result<Self, Failure> {
        if bool::decode(reader)? { T::decode(reader).map(Some) } else { Ok(None) }
    }
}

impl<T: Encode> Encode for Option<T> {
    fn encode(&self, writer: &mut Writer) {
        writer.write(&self.is_some());
        if let Some(value) = self {
            value.encode(writer);
        }
    }
}

impl<T: Encode + ?Sized> Encode for &T {
    fn encode(&self, writer: &mut Writer) {
        (**self).encode(writer);
    }
}

impl Decode for NativePointer {
    fn decode(reader: &mut Reader) -> Result<Self, Failure> {
        let address = i64::decode(reader)?;
        Self::new(address as usize as *mut core::ffi::c_void)
            .ok_or_else(|| Error::invalid_argument("a native pointer is null").into())
    }
}

impl Encode for NativePointer {
    fn encode(&self, writer: &mut Writer) {
        writer.write(&(self.as_ptr() as usize as i64));
    }
}

impl<T: Decode + Copy + Default + PartialEq> Decode for NativeId<T> {
    fn decode(reader: &mut Reader) -> Result<Self, Failure> {
        Self::new(T::decode(reader)?).ok_or_else(|| Error::invalid_argument("a native ID is 0").into())
    }
}

impl<T: Encode + Copy + Default + PartialEq> Encode for NativeId<T> {
    fn encode(&self, writer: &mut Writer) {
        self.get().encode(writer);
    }
}

impl Decode for WebObject {
    fn decode(_: &mut Reader) -> Result<Self, Failure> {
        Err(Error::unsupported("a web object exists only in a browser").into())
    }
}

impl Encode for WebObject {
    fn encode(&self, writer: &mut Writer) {
        self.get().encode(writer);
    }
}

impl Decode for ErrorKind {
    fn decode(reader: &mut Reader) -> Result<Self, Failure> {
        let status = i32::decode(reader)?;
        crate::generated::errors::kind(status)
            .ok_or_else(|| Error::invalid_argument(format!("{status} is no error kind's status")).into())
    }
}

impl Encode for ErrorKind {
    fn encode(&self, writer: &mut Writer) {
        writer.write(&crate::generated::errors::status(*self));
    }
}

impl Decode for Wake {
    fn decode(reader: &mut Reader) -> Result<Self, Failure> {
        if !bool::decode(reader)? {
            return Ok(Self::off());
        }
        let target = reader.reference()?;
        Ok(host::wake(target))
    }
}
