//! The mechanics that the generated code shares.
//!
//! No library thread ever runs a host's code or touches its objects: a
//! completion's result and a stream's items reach the host on the
//! `GMainContext` that was thread-default where the call was made
//! ([`dispatch`]), which runs the `GAsyncReadyCallback` or emits the signal.
//! Values cross by copy.
//!
//! - [`dispatch`]: work posted to a host's main context.
//! - [`task`]: a completion as a `GTask` of an `_async` and `_finish` pair.
//! - [`stream`]: a stream callback's calls as the signals of a
//!   `MapLibreStream`.
//! - [`object`]: an object's handle, and the one `GObject` of each.
//! - [`options`]: options as a `GObject`'s properties.
//! - [`signal`]: a host's wake as the `wake` signal of a `MapLibreSignal`.
//! - [`value`]: the binding vocabulary's values in `GLib`'s types.

pub(crate) mod dispatch;
pub(crate) mod object;
pub(crate) mod options;
pub(crate) mod signal;
pub(crate) mod stream;
pub(crate) mod task;
pub(crate) mod value;

use core::fmt;

use glib::translate::IntoGlibPtr as _;
use mln_style::error::Error;

/// The log targets of the binding's own events, which the library's log
/// handler routes as it does the library's (ffi/runtime's `logging`).
pub(crate) mod log_target {
    /// A panic that an export caught where it had no `GError` to report it.
    pub(crate) const CRASH: &str = "mln_gobject::crash";
}

/// A `GError` location, as an export takes it.
pub(crate) type ErrorOut = *mut *mut glib::ffi::GError;

/// What an export returns when it fails: zero, `FALSE` or `NULL`.
pub(crate) trait Fallback {
    fn fallback() -> Self;
}

macro_rules! fallback_zero {
    ($($ty:ty),*) => {
        $(impl Fallback for $ty {
            fn fallback() -> Self {
                Self::default()
            }
        })*
    };
}

fallback_zero!((), bool, u8, u16, u32, u64, i8, i16, i32, i64, f32, f64, usize);

impl<T> Fallback for *mut T {
    fn fallback() -> Self {
        core::ptr::null_mut()
    }
}

impl<T> Fallback for *const T {
    fn fallback() -> Self {
        core::ptr::null()
    }
}

/// Runs an export's `call`, with the library's log bridge installed: its
/// value, or, when it fails or panics, its error in `error` and
/// [`Fallback::fallback`] as the value.
///
/// # Safety
///
/// `error` is null or a valid `GError` location that holds null, as `GLib`'s
/// conventions have it.
pub(crate) unsafe fn export<T: Fallback, E: Into<Failure>>(error: ErrorOut, call: impl FnOnce() -> Result<T, E>) -> T {
    mln_ffi_runtime::logging::install();
    let result = mln_engine::exec::panic::catch(|| call().map_err(Into::into))
        .unwrap_or_else(|message| Err(Failure::Library(mln_ffi_runtime::panicked(&message))));
    match result {
        Ok(value) => value,
        Err(failure) => {
            // SAFETY: as the caller vouches.
            unsafe { set_error(error, failure) };
            T::fallback()
        }
    }
}

/// Why an export failed: the library's error, or a `GError` of the
/// binding's own, such as a task's cancellation.
#[derive(Debug)]
pub(crate) enum Failure {
    Library(Error),
    Glib(glib::Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Library(error)
    }
}

impl From<glib::Error> for Failure {
    fn from(error: glib::Error) -> Self {
        Self::Glib(error)
    }
}

impl From<object::WrongThread> for Failure {
    fn from(error: object::WrongThread) -> Self {
        Self::Glib(glib::Error::new(crate::generated::errors::ErrorCode::WrongThread, &error.0))
    }
}

impl From<Failure> for glib::Error {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Library(error) => to_glib(&error),
            Failure::Glib(error) => error,
        }
    }
}

/// Runs an export's `call`, which can't fail but for a panic, which is
/// logged: its value, or [`Fallback::fallback`] after a panic.
pub(crate) fn export_infallible<T: Fallback>(call: impl FnOnce() -> T) -> T {
    mln_ffi_runtime::logging::install();
    mln_engine::exec::panic::catch(call).unwrap_or_else(|message| {
        let error = mln_ffi_runtime::panicked(&message);
        tracing::error!(target: log_target::CRASH, error = error.message.as_str(), "A panic in the library was caught");
        T::fallback()
    })
}

/// Writes `failure` to `error`, as `MAPLIBRE_ERROR` of its kind, unless the
/// caller ignores errors.
///
/// # Safety
///
/// As for [`export`].
pub(crate) unsafe fn set_error(error: ErrorOut, failure: impl Into<Failure>) {
    if !error.is_null() {
        // SAFETY: the caller vouches for the location, which GLib's
        // conventions have hold null.
        unsafe { *error = glib::Error::from(failure.into()).into_glib_ptr() };
    }
}

/// `error` as a `GError` of `MAPLIBRE_ERROR`, with the code of its kind.
pub(crate) fn to_glib(error: &Error) -> glib::Error {
    glib::Error::new(crate::generated::errors::code(error.kind), &error.message)
}

/// How an error names the value that it is about: an argument, or a field or
/// item within one, as `camera.center` or `tags[2]`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Name<'a> {
    Arg(&'a str),
    Field(&'a Name<'a>, &'a str),
    Item(&'a Name<'a>, usize),
}

impl Name<'_> {
    /// The name of the field `field` of this value.
    pub(crate) fn field<'a>(&'a self, field: &'a str) -> Name<'a> {
        Name::Field(self, field)
    }
}

impl fmt::Display for Name<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Name::Arg(name) => f.write_str(name),
            Name::Field(owner, field) => write!(f, "{owner}.{field}"),
            Name::Item(list, index) => write!(f, "{list}[{index}]"),
        }
    }
}
