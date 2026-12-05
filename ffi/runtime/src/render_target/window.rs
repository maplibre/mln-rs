//! The host's windows that window targets name, as the runtime takes them:
//! by their raw handles, with a reference of the session's own to a window
//! that the platform counts references to.

use core::ffi::c_void;
use core::ptr::NonNull;

use mln_style::error::Error;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, WindowHandle,
};

use crate::vocab::{NativeId, NativePointer};

/// A host's window, by its handles, which the host keeps valid while a
/// session uses them, as the target's docs say, or which the window's own
/// reference keeps alive.
pub(crate) struct HostWindow {
    window: RawWindowHandle,
    display: RawDisplayHandle,
    /// The session's own reference to the window, for a platform that counts
    /// them, which the window gives back as it drops.
    reference: Option<Reference>,
}

/// A reference to a window, and the platform's function that gives it back.
struct Reference {
    window: NonNull<c_void>,
    release: unsafe fn(NonNull<c_void>),
}

// SAFETY: the handles name the host's window and display, which the backends
// use from the session's thread as the platforms allow, and a platform that
// counts a window's references lets any thread give one back; the host's
// contract or the reference keeps them alive.
unsafe impl Send for HostWindow {}
// SAFETY: as for `Send`; nothing here changes the handles.
unsafe impl Sync for HostWindow {}

impl HasWindowHandle for HostWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: the host or the reference keeps the window alive while the
        // session uses it.
        Ok(unsafe { WindowHandle::borrow_raw(self.window) })
    }
}

impl HasDisplayHandle for HostWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: the host keeps the display alive while the session uses
        // it, and the platforms whose windows count references have a
        // display handle that names nothing.
        Ok(unsafe { DisplayHandle::borrow_raw(self.display) })
    }
}

impl Drop for HostWindow {
    fn drop(&mut self) {
        if let Some(Reference { window, release }) = self.reference.take() {
            // SAFETY: the reference that the window's constructor took.
            unsafe { release(window) };
        }
    }
}

/// An X11 window on `display`, through Xlib.
///
/// # Errors
///
/// Fails with `ErrorKind::InvalidArgument` for a window ID that Xlib's
/// `Window` can't hold, as on a platform whose `unsigned long` is 32 bits.
pub(crate) fn xlib(display: NativePointer, window: NativeId<u64>) -> Result<HostWindow, Error> {
    let window = core::ffi::c_ulong::try_from(window.get())
        .map_err(|_| Error::invalid_argument("the xlib_window target's window doesn't fit in an unsigned long"))?;
    Ok(HostWindow {
        window: RawWindowHandle::Xlib(raw_window_handle::XlibWindowHandle::new(window)),
        display: RawDisplayHandle::Xlib(raw_window_handle::XlibDisplayHandle::new(Some(display.as_non_null()), 0)),
        reference: None,
    })
}

/// A Wayland surface on `display`.
pub(crate) fn wayland(display: NativePointer, surface: NativePointer) -> HostWindow {
    HostWindow {
        window: RawWindowHandle::Wayland(raw_window_handle::WaylandWindowHandle::new(surface.as_non_null())),
        display: RawDisplayHandle::Wayland(raw_window_handle::WaylandDisplayHandle::new(display.as_non_null())),
        reference: None,
    }
}

/// A Win32 window, with the module that owns it, which Vulkan asks for.
///
/// # Errors
///
/// Fails with `ErrorKind::Unsupported` on a platform other than 64-bit
/// Windows.
pub(crate) fn win32(window: NativePointer) -> Result<HostWindow, Error> {
    #[cfg(all(windows, target_pointer_width = "64"))]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetWindowLongPtrW(window: isize, index: i32) -> isize;
        }
        const GWLP_HINSTANCE: i32 = -6;
        let hwnd = core::num::NonZeroIsize::new(window.as_non_null().as_ptr() as isize)
            .ok_or_else(|| Error::invalid_argument("a window is never null"))?;
        let mut handle = raw_window_handle::Win32WindowHandle::new(hwnd);
        // SAFETY: a plain query of the host's window.
        handle.hinstance = core::num::NonZeroIsize::new(unsafe { GetWindowLongPtrW(hwnd.get(), GWLP_HINSTANCE) });
        Ok(HostWindow {
            window: RawWindowHandle::Win32(handle),
            display: RawDisplayHandle::Windows(raw_window_handle::WindowsDisplayHandle::new()),
            reference: None,
        })
    }
    #[cfg(not(all(windows, target_pointer_width = "64")))]
    {
        let _ = window;
        Err(Error::unsupported("this platform has no Win32 windows"))
    }
}

/// An Android window, which the window takes a reference of its own to.
///
/// # Errors
///
/// Fails with `ErrorKind::Unsupported` on a platform other than Android.
#[cfg_attr(
    target_os = "android",
    expect(clippy::unnecessary_wraps, reason = "other platforms have no Android windows")
)]
pub(crate) fn android(window: NativePointer) -> Result<HostWindow, Error> {
    #[cfg(target_os = "android")]
    {
        #[link(name = "android")]
        unsafe extern "C" {
            fn ANativeWindow_acquire(window: *mut c_void);
            fn ANativeWindow_release(window: *mut c_void);
        }
        /// Gives back the reference that `android` took.
        unsafe fn release(window: NonNull<c_void>) {
            // SAFETY: the caller's contract.
            unsafe { ANativeWindow_release(window.as_ptr()) };
        }
        let window = window.as_non_null();
        // SAFETY: the host's live `ANativeWindow*`, as the target's docs
        // say; the reference is the window's from here on.
        unsafe { ANativeWindow_acquire(window.as_ptr()) };
        Ok(HostWindow {
            window: RawWindowHandle::AndroidNdk(raw_window_handle::AndroidNdkWindowHandle::new(window)),
            display: RawDisplayHandle::Android(raw_window_handle::AndroidDisplayHandle::new()),
            reference: Some(Reference { window, release }),
        })
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = window;
        Err(Error::unsupported("this platform has no Android windows"))
    }
}

/// An `OpenHarmony` window, which the window takes a reference of its own
/// to.
///
/// # Errors
///
/// Fails with `ErrorKind::InvalidArgument` for a pointer that `OpenHarmony`
/// finds is no `OHNativeWindow`, and with `ErrorKind::Unsupported` on another
/// platform.
pub(crate) fn ohos(window: NativePointer) -> Result<HostWindow, Error> {
    #[cfg(target_env = "ohos")]
    {
        #[link(name = "native_window")]
        unsafe extern "C" {
            fn OH_NativeWindow_NativeObjectReference(object: *mut c_void) -> i32;
            fn OH_NativeWindow_NativeObjectUnreference(object: *mut c_void) -> i32;
        }
        /// Gives back the reference that `ohos` took.
        unsafe fn release(window: NonNull<c_void>) {
            // SAFETY: the caller's contract.
            unsafe { OH_NativeWindow_NativeObjectUnreference(window.as_ptr()) };
        }
        let window = window.as_non_null();
        // SAFETY: the host's pointer, which OpenHarmony checks is a native
        // object; the reference is the window's from here on.
        if unsafe { OH_NativeWindow_NativeObjectReference(window.as_ptr()) } != 0 {
            return Err(Error::invalid_argument("the ohos_window target's window is no OHNativeWindow"));
        }
        Ok(HostWindow {
            window: RawWindowHandle::OhosNdk(raw_window_handle::OhosNdkWindowHandle::new(window)),
            display: RawDisplayHandle::Ohos(raw_window_handle::OhosDisplayHandle::new()),
            reference: Some(Reference { window, release }),
        })
    }
    #[cfg(not(target_env = "ohos"))]
    {
        let _ = window;
        Err(Error::unsupported("this platform has no OpenHarmony windows"))
    }
}
