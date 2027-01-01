//! `CPython`'s stable ABI. Renderer workers only signal a nonblocking socket.
//! The event loop owns all Python objects and drains notices alongside replies.
#![cfg(all(any(unix, windows), feature = "extension"))]
#![expect(unsafe_code, reason = "Platform descriptors and mailbox wake registration")]

mod platform;

use std::ffi::c_void;
use std::io::Write as _;
#[cfg(unix)]
use std::os::fd::FromRawFd as _;
#[cfg(unix)]
use std::os::unix::net::UnixStream as WakeStream;
#[cfg(windows)]
use std::{net::TcpStream as WakeStream, os::windows::io::FromRawSocket as _};

use mln_rpc::{Call, api};
use mln_runtime::host::types::{self as abi, mln_wake};
use mln_runtime::host::{self, Application};
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyCapsule};

pyo3::create_exception!(_mln, RendererError, PyRuntimeError);

fn error(e: &host::Error) -> PyErr {
    RendererError::new_err((e.status(), e.to_string()))
}

#[pyfunction]
fn sync<'py>(
    py: Python<'py>,
    opcode: u32,
    handle: u64,
    request: &[u8],
    payload: &[u8],
) -> PyResult<Bound<'py, PyBytes>> {
    let call = Call { opcode, handle, request, payload };
    let bytes = py.detach(|| host::enter(|| api::dispatch::<Application>(call, Vec::new()))).map_err(|e| error(&e))?;
    Ok(PyBytes::new(py, &bytes))
}

#[pyfunction]
fn submit(
    py: Python<'_>,
    opcode: u32,
    handle: u64,
    request: &[u8],
    payload: &[u8],
    destination: (u64, u64, bool),
    graphics: Option<(Bound<'_, PyAny>, Option<Bound<'_, PyAny>>)>,
) -> PyResult<u64> {
    let call = Call { opcode, handle, request, payload };
    // Keep local descriptors and any capsules alive through the detached
    // submission. On rejection this function retains all wake registrations.
    let local_target;
    let local_options;
    let mut wakes = Vec::new();
    let descriptors = if let Some((target, options)) = &graphics {
        let target = if let Ok(capsule) = target.cast::<PyCapsule>() {
            platform::address(capsule, c"mln_render_target")?
        } else {
            let (width, height) = target.extract()?;
            local_target = abi::mln_render_target {
                size: size_of::<abi::mln_render_target>() as u32,
                kind: abi::MLN_RENDER_TARGET_KIND_OFFSCREEN,
                data: abi::mln_render_target_data {
                    offscreen: abi::mln_offscreen_target { logical_size: abi::mln_logical_size { width, height } },
                },
            };
            (&raw const local_target).addr()
        };
        let options = match options {
            None => 0,
            Some(value) => {
                if let Ok(capsule) = value.cast::<PyCapsule>() {
                    platform::address(capsule, c"mln_render_attach_options")?
                } else {
                    local_options = attach_options(value, &mut wakes)?;
                    (&raw const local_options).addr()
                }
            }
        };
        Some((target, options))
    } else {
        None
    };
    let mut id = 0;
    py.detach(|| {
        host::enter(|| {
            let out = if destination.2 { &raw mut id } else { std::ptr::null_mut() };
            let native = descriptors.map(|(target, options)| host::types::mln_render_input {
                target: target as *const host::types::mln_render_target,
                options: options as *const host::types::mln_render_attach_options,
            });
            let graphics = native.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
            // SAFETY: a RenderInput borrows native descriptors through submission.
            unsafe { host::submit(call, graphics, destination.0, destination.1, out) }
        })
    })
    .map_err(|e| error(&e))?;
    for writer in wakes {
        // Successful submission transferred the writer to release_user_data.
        std::mem::forget(writer);
    }
    // Native descriptors are borrowed until submission has returned.
    drop(graphics);
    Ok(id)
}

unsafe extern "C" fn notify(data: *mut c_void) {
    host::catch_and_log(|| {
        // SAFETY: the registration retains the writer through this callback.
        let mut stream = unsafe { &*data.cast::<WakeStream>() };
        // A full socket already has a wake pending.
        let _ = stream.write_all(&[1]);
    });
}

unsafe extern "C" fn release(data: *mut c_void) {
    // SAFETY: registration takes the box exactly once, until the last wake returns.
    host::catch_and_log(|| drop(unsafe { Box::from_raw(data.cast::<WakeStream>()) }));
}

/// Take the writing end of a nonblocking Python socket pair.
fn writer_stream(writer: &Bound<'_, PyAny>) -> PyResult<WakeStream> {
    // Call the built-in descriptor directly. An arbitrary object's detach()
    // could return a descriptor it doesn't own.
    let socket = writer.py().import("_socket")?.getattr("socket")?;
    let descriptor = socket.call_method1("detach", (writer,))?;
    if descriptor.eq(-1)? {
        return Err(PyRuntimeError::new_err("wake socket is closed"));
    }
    #[cfg(unix)]
    // SAFETY: socket.detach transfers the open descriptor to this registration.
    let write = unsafe { WakeStream::from_raw_fd(descriptor.extract()?) };
    #[cfg(windows)]
    // SAFETY: socket.socketpair creates connected TCP sockets on Windows.
    let write = unsafe { WakeStream::from_raw_socket(descriptor.extract()?) };
    Ok(write)
}

// The registration may fire and retire before a successful submit returns.
// Keep only the raw address for rollback on rejection.
struct PendingWake(*mut c_void);

impl Drop for PendingWake {
    fn drop(&mut self) {
        // SAFETY: on rejection, the registration never took ownership.
        unsafe { release(self.0) };
    }
}

fn wake(writer: Option<&Bound<'_, PyAny>>, pending: &mut Vec<PendingWake>) -> PyResult<mln_wake> {
    let Some(writer) = writer else {
        return Ok(mln_wake { callback: None, user_data: std::ptr::null_mut(), release_user_data: None, queue: 0 });
    };
    let user_data = Box::into_raw(Box::new(writer_stream(writer)?)).cast();
    pending.push(PendingWake(user_data));
    Ok(mln_wake { callback: Some(notify), user_data, release_user_data: Some(release), queue: 0 })
}

fn attach_options(
    value: &Bound<'_, PyAny>,
    pending: &mut Vec<PendingWake>,
) -> PyResult<abi::mln_render_attach_options> {
    type Writer<'py> = Option<Bound<'py, PyAny>>;
    let (caller, producer_sync_kinds, keep_depth, frame, redraw, driver): (
        bool,
        u32,
        bool,
        Writer<'_>,
        Writer<'_>,
        Writer<'_>,
    ) = value.extract()?;
    Ok(abi::mln_render_attach_options {
        size: size_of::<abi::mln_render_attach_options>() as u32,
        driver: if caller { abi::MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD } else { abi::MLN_RENDER_DRIVER_CORE_WORKER },
        producer_sync_kinds,
        frame_wake: wake(frame.as_ref(), pending)?,
        redraw_wake: wake(redraw.as_ref(), pending)?,
        driver_work_wake: wake(driver.as_ref(), pending)?,
        keep_depth,
    })
}

#[pyfunction]
fn mailbox(writer: &Bound<'_, PyAny>) -> PyResult<u64> {
    let mut pending = Vec::new();
    let wake = wake(Some(writer), &mut pending)?;
    // SAFETY: the registration takes ownership on success, through its last wake.
    let id = host::enter(|| unsafe { host::create_mailbox(&wake) }).map_err(|e| error(&e))?;
    for writer in pending {
        std::mem::forget(writer);
    }
    Ok(id)
}

#[pyfunction]
fn drain(py: Python<'_>, mailbox: u64) -> PyResult<(Bound<'_, PyBytes>, Bound<'_, PyBytes>)> {
    let (messages, bulk) =
        py.detach(|| host::enter(|| host::drain_mailbox(mailbox, Vec::new()))).map_err(|e| error(&e))?;
    Ok((PyBytes::new(py, &messages), PyBytes::new(py, &bulk)))
}

#[pyfunction]
fn dispose(py: Python<'_>, handle: u64) -> PyResult<()> {
    py.detach(|| host::enter(|| host::dispose(handle))).map_err(|e| error(&e))
}

#[pyfunction]
fn finalize(py: Python<'_>, handle: u64) {
    py.detach(|| host::finalize(handle));
}

#[pymodule(name = "_mln")]
fn python_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("RendererError", m.py().get_type::<RendererError>())?;
    m.add("compatibility_id", include!(concat!(env!("OUT_DIR"), "/compatibility.rs")))?;
    platform::register(m)?;
    m.add_function(wrap_pyfunction!(sync, m)?)?;
    m.add_function(wrap_pyfunction!(submit, m)?)?;
    m.add_function(wrap_pyfunction!(mailbox, m)?)?;
    m.add_function(wrap_pyfunction!(drain, m)?)?;
    m.add_function(wrap_pyfunction!(dispose, m)?)?;
    m.add_function(wrap_pyfunction!(finalize, m)?)?;
    Ok(())
}
