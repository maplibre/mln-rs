//! Linear memory and instance object lifetimes.

use core::ffi::c_void;
use std::alloc::Layout;

use mln_runtime::host::{catch_and_log, web};

#[unsafe(no_mangle)]
extern "C" fn mln_web_object_release(object: u32) {
    catch_and_log(|| web::release(object));
}

/// Returns null for invalid layouts, zero-sized allocations or allocation failure.
#[must_use]
#[unsafe(no_mangle)]
extern "C" fn mln_web_alloc(size: usize, align: usize) -> *mut c_void {
    match Layout::from_size_align(size, align) {
        // SAFETY: the layout has a size.
        Ok(layout) if size != 0 => unsafe { std::alloc::alloc(layout) }.cast(),
        _ => core::ptr::null_mut(),
    }
}

/// # Safety
///
/// `pointer` is null or what `mln_web_alloc(size, align)` returned, not freed
/// yet.
#[unsafe(no_mangle)]
unsafe extern "C" fn mln_web_free(pointer: *mut c_void, size: usize, align: usize) {
    if pointer.is_null() {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(size, align) {
        // SAFETY: the caller's contract.
        unsafe { std::alloc::dealloc(pointer.cast(), layout) }
    }
}
