//! The binding vocabulary: the types that the binding surface ([`crate::api`])
//! is made of, besides its own annotated items.
//!
//! A field, parameter or result of the surface has a type that implements
//! [`FfiType`]: a primitive, `String` (or `&str` in a parameter), [`Json`],
//! the platform objects [`NativePointer`], [`NativeId`] and [`WebObject`],
//! [`ErrorKind`] as a record's `Option<ErrorKind>` field, [`Wake`] as an
//! options field, `Option` and `Vec`
//! of such types (`&[T]` in a parameter, and `Vec<u8>`
//! or `&[u8]` for bytes), `Result<_, Error>`, [`Completion`] and
//! [`Started`] in a returned result, and the surface's annotated items, whose attribute
//! macros implement it, an object also as `&Object` in a parameter. The
//! trait is sealed, and the macros check every type against it as the crate
//! compiles.

use core::ffi::c_void;
use core::fmt;
use core::num::NonZeroU32;
use core::ptr::NonNull;
use std::sync::Arc;

pub use mln_runtime::Completion;
pub use mln_style::error::{Error, ErrorKind};

/// A type that the binding surface can carry across languages.
pub trait FfiType: sealed::Sealed {
    /// Whether the type can hold "none" itself, as empty text or a null
    /// handle, so that `Option<Self>` needs no presence bit. An empty list is
    /// a list.
    const NULLABLE: bool;
}

/// An object that a constructor or method returns at once, with the
/// completion of the work that makes it ready.
///
/// The caller holds the object from the start, so it can release it before
/// it's ready, and learns when it's ready, or why it never will be, from
/// `ready`.
#[derive(Debug)]
pub struct Started<T> {
    pub object: T,
    pub ready: Completion<()>,
}

/// Text that holds one JSON value.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Json(pub String);

/// A pointer to a platform object of the host's, such as a window or a
/// texture, or to a function that the library calls, such as a plugin's
/// entry function, which is never null: null is an `Option<NativePointer>`'s
/// none.
///
/// The adapter that makes one, or the host through it, vouches that it
/// points to what its field names: an object of that type, which the host
/// keeps alive for as long as the field's docs say and the library may use
/// from its own threads, or a function of that signature and ABI. An adapter
/// whose host can't name such an object or function, as a browser's
/// JavaScript can't, refuses one as unsupported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NativePointer(NonNull<c_void>);

// SAFETY: the pointer names a platform object that the adapter vouches the
// library may use from any of its threads, or a function, which any thread
// may call; the surface itself never dereferences or calls it.
#[expect(unsafe_code, reason = "a platform object's pointer crosses the library's threads")]
unsafe impl Send for NativePointer {}
// SAFETY: as for `Send`; nothing here changes the object.
#[expect(unsafe_code, reason = "a platform object's pointer crosses the library's threads")]
unsafe impl Sync for NativePointer {}

impl NativePointer {
    /// The pointer, or `None` for null.
    #[must_use]
    pub fn new(pointer: *mut c_void) -> Option<Self> {
        NonNull::new(pointer).map(Self)
    }

    /// The pointer.
    #[must_use]
    pub const fn as_non_null(self) -> NonNull<c_void> {
        self.0
    }

    /// The pointer, as a raw pointer.
    #[must_use]
    pub const fn as_ptr(self) -> *mut c_void {
        self.0.as_ptr()
    }
}

/// An integer that names a platform object, such as an X11 `Window` or an
/// OpenGL texture name: a `u32` or a `u64`, and never 0, which names none and
/// is an `Option<NativeId>`'s none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NativeId<T>(T);

impl<T: Copy + Default + PartialEq> NativeId<T> {
    /// The ID, or `None` for 0.
    #[must_use]
    pub fn new(id: T) -> Option<Self> {
        (id != T::default()).then_some(Self(id))
    }

    /// The ID.
    #[must_use]
    pub const fn get(self) -> T {
        self.0
    }
}

/// A JavaScript object of the web host's, by the nonzero ID that the host
/// gave it, which C calls `mln_web_object`. 0 names none, and is an
/// `Option<WebObject>`'s none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WebObject(NonZeroU32);

impl WebObject {
    /// The object of `id`, or `None` for 0, which names none.
    #[must_use]
    pub const fn new(id: u32) -> Option<Self> {
        match NonZeroU32::new(id) {
            Some(id) => Some(Self(id)),
            None => None,
        }
    }

    /// The object's ID.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

/// A host's wake: what the library calls, from any thread, when it has work
/// ready for the host, which C calls `mln_wake`. Off by default, when it
/// calls nothing. One call can stand for several pieces of ready work.
///
/// A wake that queues its calls, as C's does on a delivery queue, can let
/// the library withdraw a call that the queue holds once the host takes the
/// work it announces ([`Wake::queued`]), so that the host isn't woken for
/// work it already took.
#[derive(Clone, Default)]
pub struct Wake(Option<Arc<WakeCalls>>);

/// What a wake that calls something calls.
struct WakeCalls {
    notify: Box<dyn Fn() + Send + Sync>,
    withdraw: Option<Box<dyn Fn() -> bool + Send + Sync>>,
}

impl Wake {
    /// The wake that calls `wake`, which returns quickly and doesn't block.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(WakeCalls { notify: Box::new(wake), withdraw: None })))
    }

    /// The wake that calls `wake`, which queues a call of the host's, and
    /// whose `withdraw` withdraws the call that the queue holds and hasn't
    /// run, so that it runs nothing. `withdraw` returns whether it withdrew
    /// one; a call to `wake` after it puts the work back.
    pub fn queued(
        wake: impl Fn() + Send + Sync + 'static,
        withdraw: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        Self(Some(Arc::new(WakeCalls { notify: Box::new(wake), withdraw: Some(Box::new(withdraw)) })))
    }

    /// The wake that calls nothing.
    #[must_use]
    pub const fn off() -> Self {
        Self(None)
    }

    /// Whether the wake calls nothing.
    #[must_use]
    pub const fn is_off(&self) -> bool {
        self.0.is_none()
    }

    /// The runtime's form of the wake, or none for a wake that calls
    /// nothing. The host's calls live as long as the runtime keeps it, or a
    /// clone of this wake lives.
    pub(crate) fn runtime(&self) -> Option<mln_runtime::Wake> {
        let calls = Arc::clone(self.0.as_ref()?);
        Some(Arc::new(move || (calls.notify)()))
    }

    /// The wake, without keeping the host's calls alive: it calls them while
    /// the runtime, or a clone of this wake, keeps them.
    pub(crate) fn downgrade(&self) -> WeakWake {
        WeakWake(self.0.as_ref().map(Arc::downgrade))
    }

    /// Tells the host that work is ready.
    pub fn notify(&self) {
        if let Some(calls) = &self.0 {
            (calls.notify)();
        }
    }
}

/// A [`Wake`] that doesn't keep the host's calls alive, from
/// [`Wake::downgrade`], so that the runtime's retirement of the wake lets
/// them go.
#[derive(Default)]
pub(crate) struct WeakWake(Option<std::sync::Weak<WakeCalls>>);

impl WeakWake {
    /// Runs `take`, which takes the work that the wake announces, with the
    /// wake's queued call withdrawn first, so that the call doesn't wake the
    /// host for work it already took: work that comes after the withdraw
    /// queues it again. A `take` that fails leaves the call as it was. A
    /// wake that the runtime retired withdraws nothing.
    pub(crate) fn answer<T>(&self, take: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        let calls = self.0.as_ref().and_then(std::sync::Weak::upgrade);
        let withdrawn = calls.as_ref().and_then(|calls| calls.withdraw.as_ref()).is_some_and(|withdraw| withdraw());
        drop(calls);
        let taken = take();
        if taken.is_err()
            && withdrawn
            && let Some(calls) = self.0.as_ref().and_then(std::sync::Weak::upgrade)
        {
            (calls.notify)();
        }
        taken
    }
}

impl fmt::Debug for Wake {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Wake").field("off", &self.is_off()).finish()
    }
}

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
ffi_types!(true: String, &str, Json, ErrorKind);
// A platform object's none is null or 0, which names no object.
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

impl<T: FfiType> sealed::Sealed for Completion<T> {}
impl<T: FfiType> FfiType for Completion<T> {
    const NULLABLE: bool = false;
}

impl<T: FfiType> sealed::Sealed for Started<T> {}
impl<T: FfiType> FfiType for Started<T> {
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
