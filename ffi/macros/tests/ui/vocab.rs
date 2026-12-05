//! A stand-in for ffi/runtime/src/vocab.rs, the binding vocabulary that the
//! macros' code names as `crate::vocab`, without the crates it depends on.
//! Each case includes it with `#[path = "../vocab.rs"] mod vocab;`.

#![allow(dead_code)]

use core::marker::PhantomData;

pub trait FfiType: sealed::Sealed {
    const NULLABLE: bool;
}

pub mod sealed {
    pub trait Sealed {}
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Json(pub String);

#[derive(Clone, Debug, Default)]
pub struct Wake;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativePointer(*mut ());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeId<T>(T);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebObject(u32);

/// Stands in for `mln_runtime::Completion`.
pub struct Completion<T>(PhantomData<T>);

pub struct Started<T> {
    pub object: T,
    pub ready: Completion<()>,
}

/// Stands in for `mln_style::error::ErrorKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    InvalidArgument,
}

/// Stands in for `mln_style::error::Error`.
#[derive(Debug)]
pub struct Error(String);

impl Error {
    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

pub trait Enumeration: Copy + 'static {
    const VALUES: &'static [Self];

    fn value(self) -> u32;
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
ffi_types!(true: String, &str, Json, ErrorKind);
// A platform object's none is null or 0, as the vocabulary's is.
ffi_types!(true: NativePointer, NativeId<u32>, NativeId<u64>, WebObject);
ffi_types!(false: Wake);

impl<T: FfiType> sealed::Sealed for Option<T> {}
impl<T: FfiType> FfiType for Option<T> {
    const NULLABLE: bool = true;
}

impl<T: FfiType> sealed::Sealed for Vec<T> {}
impl<T: FfiType> FfiType for Vec<T> {
    const NULLABLE: bool = false;
}

impl<T: FfiType> sealed::Sealed for &[T] {}
impl<T: FfiType> FfiType for &[T] {
    const NULLABLE: bool = false;
}

impl<T: FfiType> sealed::Sealed for Result<T, Error> {}
impl<T: FfiType> FfiType for Result<T, Error> {
    const NULLABLE: bool = false;
}

impl<T: FfiType> sealed::Sealed for Started<T> {}
impl<T: FfiType> FfiType for Started<T> {
    const NULLABLE: bool = false;
}

impl<T: FfiType> sealed::Sealed for Completion<T> {}
impl<T: FfiType> FfiType for Completion<T> {
    const NULLABLE: bool = false;
}

pub const fn assert_ffi_type<T: FfiType + ?Sized>() {}

pub const fn assert_object<T: Clone + Send + Sync + 'static>() {}

pub const fn assert_default<T: Default>() {}
