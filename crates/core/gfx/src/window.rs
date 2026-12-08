//! The windows that window targets present to.

use std::sync::Arc;

pub use raw_window_handle;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

/// A native window, by its handle and its display's: what a backend makes
/// the surface that a window target presents to with. The handles must stay
/// valid while a target uses them.
pub trait Window: HasWindowHandle + HasDisplayHandle + Send + Sync {}

impl<T: HasWindowHandle + HasDisplayHandle + Send + Sync + ?Sized> Window for T {}

/// `window` with its Win32 module instance (`GWLP_HINSTANCE`) filled in when
/// it hands out a Win32 handle without one: `wgpu`'s Vulkan backend requires
/// `hinstance` to create a Win32 surface even though `raw-window-handle`
/// leaves it optional.
#[must_use]
pub fn with_win32_hinstance(window: Arc<dyn Window>) -> Arc<dyn Window> {
    #[cfg(windows)]
    {
        Arc::new(win32::WindowWithHinstance(window))
    }
    #[cfg(not(windows))]
    {
        window
    }
}

/// Whether `window` has an area to present to, as far as its window system
/// says: a Win32 window doesn't while it is minimized or its client area is
/// empty. Other window systems give a client no such state, so their windows
/// always have one, and the extent of a window's surface, where the graphics
/// API reports it, says the rest.
#[must_use]
pub fn has_area(window: &dyn Window) -> bool {
    match window.window_handle().map(|handle| handle.as_raw()) {
        #[cfg(windows)]
        Ok(raw_window_handle::RawWindowHandle::Win32(handle)) => win32::has_area(handle.hwnd.get()),
        _ => true,
    }
}

// FFI to user32's queries of a window.
#[cfg(windows)]
#[expect(unsafe_code, reason = "user32's window queries and raw window handles are FFI")]
mod win32 {
    use std::num::NonZeroIsize;
    use std::sync::Arc;

    use raw_window_handle::{
        DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, WindowHandle,
    };

    use super::Window;

    /// `RECT`.
    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn IsIconic(window: isize) -> i32;
        fn GetClientRect(window: isize, rect: *mut Rect) -> i32;
        #[cfg(target_pointer_width = "64")]
        fn GetWindowLongPtrW(window: isize, index: i32) -> isize;
        #[cfg(target_pointer_width = "32")]
        fn GetWindowLongW(window: isize, index: i32) -> isize;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(module_name: *const u16) -> isize;
    }

    /// Whether `window` is neither minimized nor of an empty client area. A
    /// window that the queries fail for, such as a destroyed one, has none.
    pub(super) fn has_area(window: isize) -> bool {
        let mut rect = Rect::default();
        // SAFETY: plain queries of a window, which fail for a handle that
        // names none, into a local `RECT`.
        let (iconic, queried) = unsafe { (IsIconic(window), GetClientRect(window, &raw mut rect)) };
        iconic == 0 && queried != 0 && rect.right > rect.left && rect.bottom > rect.top
    }

    /// The module instance of `window`, or the current process's module when
    /// the window reports none.
    fn hinstance(window: isize) -> Option<NonZeroIsize> {
        const GWLP_HINSTANCE: i32 = -6;
        #[cfg(target_pointer_width = "64")]
        // SAFETY: a plain query of the window handle.
        let raw = unsafe { GetWindowLongPtrW(window, GWLP_HINSTANCE) };
        #[cfg(target_pointer_width = "32")]
        // SAFETY: a plain query of the window handle.
        let raw = unsafe { GetWindowLongW(window, GWLP_HINSTANCE) };
        NonZeroIsize::new(raw).or_else(|| {
            // SAFETY: querying the current process's module handle takes null.
            NonZeroIsize::new(unsafe { GetModuleHandleW(core::ptr::null()) })
        })
    }

    pub(super) struct WindowWithHinstance(pub(super) Arc<dyn Window>);

    impl HasDisplayHandle for WindowWithHinstance {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            self.0.display_handle()
        }
    }

    impl HasWindowHandle for WindowWithHinstance {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let handle = self.0.window_handle()?;
            if let RawWindowHandle::Win32(mut win32) = handle.as_raw()
                && win32.hinstance.is_none()
                && let Some(instance) = hinstance(win32.hwnd.get())
            {
                win32.hinstance = Some(instance);
                // SAFETY: the handle is `self.0`'s live window, with its own
                // module instance populated.
                return Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(win32)) });
            }
            Ok(handle)
        }
    }
}
