//! Native views and the layout of replies exchanged across Wasm memories.

use core::ffi::{c_char, c_void};

/// `MLN_DIAGNOSTIC_MESSAGE_CAPACITY` from `maplibre_native_c/base.h`.
pub const DIAGNOSTIC_MESSAGE_CAPACITY: usize = 4096;

/// `mln_status` (`int32_t`) from `maplibre_native_c/base.h`.
pub type Status = i32;

macro_rules! statuses {
    ($($name:ident = $value:expr,)*) => {
        $(pub const $name: Status = $value;)*
        /// Status declarations for language bindings.
        pub const STATUSES: &[(&str, Status)] = &[$((stringify!($name), $name)),*];
    };
}

statuses! {
    STATUS_OK = 0,
    STATUS_INVALID_ARGUMENT = -1,
    STATUS_INVALID_STATE = -2,
    STATUS_WRONG_THREAD = -3,
    STATUS_UNSUPPORTED = -4,
    STATUS_NATIVE_ERROR = -5,
    STATUS_CANCELLED = -6,
    STATUS_BUSY = -7,
    STATUS_TARGET_LOST = -8,
    STATUS_NOT_FOUND = -10,
    STATUS_ALREADY_EXISTS = -11,
}

/// `mln_buffer_view` from `maplibre_native_c/base.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BufferView {
    pub data: *const c_void,
    pub size: usize,
}

impl BufferView {
    pub const EMPTY: Self = Self { data: core::ptr::null(), size: 0 };

    #[must_use]
    pub const fn from_slice(bytes: &[u8]) -> Self {
        if bytes.is_empty() { Self::EMPTY } else { Self { data: bytes.as_ptr().cast(), size: bytes.len() } }
    }
}

/// `mln_diagnostic` from `maplibre_native_c/base.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Diagnostic {
    pub size: u32,
    pub message: [c_char; DIAGNOSTIC_MESSAGE_CAPACITY],
}

impl Default for Diagnostic {
    fn default() -> Self {
        Self::new()
    }
}

impl Diagnostic {
    #[must_use]
    pub const fn new() -> Self {
        Self { size: size_of::<Self>() as u32, message: [0; DIAGNOSTIC_MESSAGE_CAPACITY] }
    }
}

/// `mln_user_data_release` from `maplibre_native_c/base.h`.
pub type UserDataReleaseFn = Option<unsafe extern "C" fn(user_data: *mut c_void)>;

#[repr(C)]
#[derive(Default)]
pub struct ReplyBuffer {
    pub data: *const u8,
    pub length: usize,
    pub capacity: usize,
}

#[repr(C)]
#[derive(Default)]
pub struct Reply {
    pub message: ReplyBuffer,
    pub payload: ReplyBuffer,
}
