//! The binding vocabulary: the types that the binding surface ([`crate::api`])
//! is made of, besides its own annotated items.
//!
//! A field, parameter or result of the surface has a type that implements
//! [`FfiType`]: a primitive, `String` (or `&str` in a parameter), [`Json`],
//! `Option` and `Vec` of such types, `Result<_, Error>` and
//! [`Completion`] in a returned result, and the surface's annotated items,
//! whose attribute macros implement it. The trait is sealed, and the macros
//! check every type against it as the crate compiles.

pub use mln_runtime::Completion;
use mln_style::error::Error;

/// A type that the binding surface can carry across languages.
pub trait FfiType: sealed::Sealed {
    /// Whether the type can hold "none" itself, as empty text, an empty list
    /// or a null handle, so that `Option<Self>` needs no presence bit.
    const NULLABLE: bool;
}

/// Text that holds one JSON value.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Json(pub String);

/// An enumeration of the binding surface: its values, and the ABI value of
/// each.
pub trait Enumeration: Copy + 'static {
    /// Every value, in declaration order.
    const VALUES: &'static [Self];

    /// The value's ABI value.
    fn value(self) -> u32;

    /// The value whose ABI value is `value`.
    fn from_value(value: u32) -> Option<Self> {
        Self::VALUES.iter().copied().find(|known| known.value() == value)
    }
}

pub(crate) mod sealed {
    /// Keeps [`super::FfiType`] to the vocabulary and the annotated items.
    pub trait Sealed {}
}

macro_rules! ffi_types {
    ($nullable:literal: $($ty:ty),* $(,)?) => {
        $(
            impl sealed::Sealed for $ty {}
            impl FfiType for $ty {
                const NULLABLE: bool = $nullable;
            }
        )*
    };
}

ffi_types!(false: (), bool, u8, u16, u32, u64, i8, i16, i32, i64, f32, f64, usize);
ffi_types!(true: String, &str, Json);

impl<T: FfiType> sealed::Sealed for Option<T> {}
impl<T: FfiType> FfiType for Option<T> {
    const NULLABLE: bool = true;
}

impl<T: FfiType> sealed::Sealed for Vec<T> {}
impl<T: FfiType> FfiType for Vec<T> {
    const NULLABLE: bool = true;
}

impl<T: FfiType> sealed::Sealed for &[T] {}
impl<T: FfiType> FfiType for &[T] {
    const NULLABLE: bool = true;
}

impl<T: FfiType> sealed::Sealed for Result<T, Error> {}
impl<T: FfiType> FfiType for Result<T, Error> {
    const NULLABLE: bool = false;
}

impl<T: FfiType> sealed::Sealed for Completion<T> {}
impl<T: FfiType> FfiType for Completion<T> {
    const NULLABLE: bool = false;
}

/// Checks, as a constant, that `T` is of the vocabulary.
#[doc(hidden)]
pub const fn assert_ffi_type<T: FfiType + ?Sized>() {}

/// Checks, as a constant, that an object can be shared across threads and
/// languages.
#[doc(hidden)]
pub const fn assert_object<T: Clone + Send + Sync + 'static>() {}

/// Checks, as a constant, that options have defaults.
#[doc(hidden)]
pub const fn assert_default<T: Default>() {}
