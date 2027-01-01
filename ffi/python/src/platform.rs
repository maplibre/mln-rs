//! Python native extensions lend named capsules for platform objects. The
//! capsule name and the descriptor layout are those of the platform header.
use std::ffi::{CStr, c_void};

use mln_runtime::host::{platform, types as abi};
use pyo3::prelude::*;
use pyo3::types::PyCapsule;

use super::RendererError;

type Descriptor<'py> = &'py Bound<'py, PyCapsule>;

pub(super) fn address(capsule: Descriptor<'_>, name: &CStr) -> PyResult<usize> {
    Ok(capsule.pointer_checked(Some(name))?.as_ptr() as usize)
}

fn invoke(py: Python<'_>, action: impl FnOnce(*mut abi::mln_diagnostic) -> abi::mln_status + Send) -> PyResult<()> {
    let mut diagnostic = abi::mln_diagnostic { size: size_of::<abi::mln_diagnostic>() as u32, message: [0; 4096] };
    let status = py.detach(|| action(&raw mut diagnostic));
    if status != abi::MLN_STATUS_OK {
        // SAFETY: every platform error writes a terminated diagnostic.
        let message = unsafe { CStr::from_ptr(diagnostic.message.as_ptr()) };
        return Err(RendererError::new_err((status, message.to_string_lossy().into_owned())));
    }
    Ok(())
}

#[pyfunction]
fn apple_frame_pacer(py: Python<'_>, view: Descriptor<'_>, limit: u32) -> PyResult<u64> {
    let view = address(view, c"mln_apple_view")?;
    let mut id = 0;
    // SAFETY: the capsule lends a live NSView or UIView on the UI thread.
    invoke(py, |diag| unsafe {
        platform::mln_apple_frame_pacer_create(view as *mut c_void, limit, &raw mut id, diag)
    })?;
    Ok(id)
}

#[pyfunction]
fn create_gpu_device(py: Python<'_>, options: Option<Descriptor<'_>>) -> PyResult<u64> {
    let options = options.map(|v| address(v, c"mln_gpu_device_options")).transpose()?.unwrap_or_default();
    let mut id = 0;
    // SAFETY: the named capsule lends the options for this call. Null selects defaults.
    invoke(py, |diag| unsafe {
        platform::mln_gpu_device_create(options as *const abi::mln_gpu_device_options, &raw mut id, diag)
    })?;
    Ok(id)
}

#[pyfunction]
fn wrap_gpu_device(py: Python<'_>, descriptor: Descriptor<'_>) -> PyResult<u64> {
    let descriptor = address(descriptor, c"mln_gpu_device_descriptor")?;
    let mut id = 0;
    // SAFETY: the capsule lends the descriptor and its callbacks follow the header contract.
    invoke(py, |diag| unsafe {
        platform::mln_gpu_device_wrap(descriptor as *const abi::mln_gpu_device_descriptor, &raw mut id, diag)
    })?;
    Ok(id)
}

#[pyfunction]
fn import_gpu_image(py: Python<'_>, frame: Descriptor<'_>) -> PyResult<u64> {
    let frame = address(frame, c"mln_gpu_image_frame")?;
    let mut id = 0;
    // SAFETY: the capsule lends the frame and retains the image until release.
    invoke(py, |diag| unsafe {
        platform::mln_gpu_image_import(frame as *const abi::mln_gpu_image_frame, &raw mut id, diag)
    })?;
    Ok(id)
}

#[pyfunction]
fn load_entry(py: Python<'_>, builder: u64, module: Descriptor<'_>) -> PyResult<()> {
    let module = address(module, c"mln_plugin_entry_point_module")?;
    // SAFETY: the capsule supplies the entry point and its module retention callbacks.
    invoke(py, |diag| unsafe {
        platform::mln_registry_load_entry(builder, module as *const abi::mln_plugin_entry_point_module, diag)
    })
}

#[pyfunction]
fn release_frame(py: Python<'_>, frame: u64, completion: Descriptor<'_>) -> PyResult<()> {
    let sync = address(completion, c"mln_gpu_sync")?;
    // SAFETY: the capsule lends a live consumer sync through submission.
    invoke(py, |diag| unsafe { platform::mln_acquired_frame_release(frame, sync as *const abi::mln_gpu_sync, diag) })
}

#[pyfunction]
fn native_context(py: Python<'_>, device: u64, output: Descriptor<'_>) -> PyResult<()> {
    let out = address(output, c"mln_gpu_device_native_context")?;
    // SAFETY: the capsule lends an exclusive, size-prefixed output.
    invoke(py, |diag| unsafe {
        platform::mln_gpu_device_get_native_context(device, out as *mut abi::mln_gpu_device_native_context, diag)
    })
}

struct View {
    scope: *mut c_void,
    frame: bool,
}

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: this scope belongs to exactly one successful begin.
        unsafe {
            if self.frame {
                platform::mln_acquired_frame_view_end(self.scope);
            } else {
                platform::mln_gpu_texture_view_end(self.scope);
            }
        }
    }
}

#[pyfunction]
fn with_texture<'py>(
    py: Python<'py>,
    handle: u64,
    frame: bool,
    kind: u32,
    output: Descriptor<'py>,
    visit: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let name = if frame { c"mln_acquired_frame_texture" } else { c"mln_gpu_texture_info" };
    let out = address(output, name)?;
    let mut scope = 0;
    invoke(py, |diag| {
        let mut ptr = std::ptr::null_mut();
        let begin = if frame { platform::mln_acquired_frame_view_begin } else { platform::mln_gpu_texture_view_begin };
        // SAFETY: ptr is exclusive output storage for the borrowed view.
        let status = unsafe { begin(handle, &raw mut ptr, diag) };
        scope = ptr as usize;
        status
    })?;
    let _view = View { scope: scope as *mut c_void, frame };
    // SAFETY: the capsule lends an exclusive sized output. The view pins its contents through visit.
    invoke(py, |diag| unsafe {
        if frame {
            platform::mln_acquired_frame_get_texture(handle, kind, out as *mut abi::mln_acquired_frame_texture, diag)
        } else {
            platform::mln_gpu_texture_get_info(handle, kind, out as *mut abi::mln_gpu_texture_info, diag)
        }
    })?;
    visit.call1((output,))
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(apple_frame_pacer, m)?)?;
    m.add_function(wrap_pyfunction!(create_gpu_device, m)?)?;
    m.add_function(wrap_pyfunction!(wrap_gpu_device, m)?)?;
    m.add_function(wrap_pyfunction!(import_gpu_image, m)?)?;
    m.add_function(wrap_pyfunction!(with_texture, m)?)?;
    m.add_function(wrap_pyfunction!(native_context, m)?)?;
    m.add_function(wrap_pyfunction!(release_frame, m)?)?;
    m.add_function(wrap_pyfunction!(load_entry, m)?)?;
    Ok(())
}
