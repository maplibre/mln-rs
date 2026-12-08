//! The frames of a borrowed ring that the host acquires (`render_session.h`),
//! and their textures (`texture.h`).

use core::ffi::c_void;
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
use std::sync::Arc;
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
use std::sync::atomic::{AtomicU32, Ordering};

#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
use ::mln_runtime::{AcquiredFrame, ConsumerSync, FrameTexture, FrameTextureKind, FrameView};
#[cfg(not(target_family = "wasm"))]
use ::mln_runtime::{ExportedImage, FrameDepth, NativeTexture};
use ::mln_runtime::{GpuSync, SyncKind};
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
use mln_engine::exec::sync::Mutex;
use mln_style::error::ErrorKind;

use crate::error::Error;
#[cfg(not(target_family = "wasm"))]
use crate::generated::types::mln_dma_buf_plane;
use crate::generated::types::{
    mln_acquired_frame, mln_acquired_frame_info, mln_android_hardware_buffer_frame, mln_d3d12_texture_frame,
    mln_diagnostic, mln_dma_buf_frame, mln_dxgi_shared_texture_frame, mln_gpu_sync, mln_io_surface_frame,
    mln_metal_texture_frame, mln_opaque_fd_frame, mln_open_gl_texture_frame, mln_render_frame_result,
    mln_render_session, mln_status, mln_vulkan_texture_frame, mln_web_gl_texture_frame, mln_web_gpu_texture_frame,
};
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
use crate::handles::{HandleKind, HandleTable};
use crate::{abi, handles, render_session};

/// An acquired frame, until the host releases or discards it.
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
struct FrameObject {
    frame: Mutex<Held>,
    /// The views that keep the frame in place.
    views: AtomicU32,
    /// The scale factor that the session's map was created with, which the
    /// frame's view reports exactly.
    initial_scale_factor: f64,
    /// The planes of an exported dmabuf, which `mln_dma_buf_frame.planes`
    /// points into while the frame lives.
    #[cfg(not(target_family = "wasm"))]
    dma_buf_planes: Vec<mln_dma_buf_plane>,
    /// The web object handles of a WebGL2 frame's color and depth textures,
    /// kept alive until the frame and all its views end.
    #[cfg(all(target_family = "wasm", feature = "gl"))]
    web_gl_textures: (u32, u32),
}

#[cfg(all(target_family = "wasm", feature = "gl"))]
impl Drop for FrameObject {
    fn drop(&mut self) {
        if self.web_gl_textures.0 != 0 {
            crate::web::release(self.web_gl_textures.0);
        }
        if self.web_gl_textures.1 != 0 {
            crate::web::release(self.web_gl_textures.1);
        }
    }
}

/// What a frame's handle holds.
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
#[derive(Default)]
struct Held {
    /// The frame, until the host releases or discards it.
    frame: Option<AcquiredFrame>,
    /// A frame that the host discarded while a view was open on it, which
    /// the session takes back once the last view ends.
    discarded: Option<AcquiredFrame>,
}

#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
impl Held {
    fn as_ref(&self) -> Option<&AcquiredFrame> {
        self.frame.as_ref()
    }

    fn take(&mut self) -> Option<AcquiredFrame> {
        self.frame.take()
    }
}

#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
static FRAMES: HandleTable<FrameObject> = HandleTable::new(HandleKind::AcquiredFrame);

#[cfg(all(target_family = "wasm", feature = "gl"))]
#[inline]
fn unsupported(_message: impl Into<std::borrow::Cow<'static, str>>) -> Error {
    Error::kind(ErrorKind::Unsupported)
}

#[cfg(not(target_family = "wasm"))]
fn unsupported(message: impl Into<std::borrow::Cow<'static, str>>) -> Error {
    Error::new(ErrorKind::Unsupported, message)
}

#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
fn target_lost() -> Error {
    crate::error::c_err!(TargetLost, "the render session failed, or was detached, abandoned, or disposed")
}

#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
#[inline(never)]
fn with_frame_dyn(
    frame: mln_acquired_frame,
    require_live: bool,
    read: &mut dyn FnMut(&FrameObject, &AcquiredFrame) -> Result<(), Error>,
) -> Result<(), Error> {
    let object = FRAMES.get(frame)?;
    let held = object.frame.lock();
    let acquired =
        held.as_ref().ok_or_else(|| crate::error::c_err!(InvalidState, "acquired frame was already released"))?;
    if require_live && !acquired.session_live() {
        return Err(target_lost());
    }
    read(&object, acquired)
}

/// `mln_render_session_acquire_frame()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_render_session_acquire_frame(
    session: mln_render_session,
    out_frame: *mut mln_acquired_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(all(target_family = "wasm", not(feature = "gl")))]
    {
        export!(out_diagnostic, {
            // SAFETY: the caller's contract.
            unsafe { handles::out_handle(out_frame, "out_frame") }?;
            let object = render_session::resolve(session)?;
            let _ = object.session.acquire_frame()?;
            Ok(())
        })
    }
    #[cfg(any(not(target_family = "wasm"), feature = "gl"))]
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let out_frame = unsafe { handles::out_handle(out_frame, "out_frame") }?;
        let object = render_session::resolve(session)?;
        let Some(frame) = object.session.acquire_frame()? else {
            return Ok(());
        };
        #[cfg(not(target_family = "wasm"))]
        let dma_buf_planes = match frame.texture().map(|texture| &texture.kind) {
            Some(FrameTextureKind::Exported(ExportedImage::DmaBuf { planes, .. })) => planes
                .iter()
                .map(|plane| mln_dma_buf_plane { fd: plane.fd, offset: plane.offset, stride: plane.stride })
                .collect(),
            _ => Vec::new(),
        };
        #[cfg(all(target_family = "wasm", feature = "gl"))]
        let web_gl_textures = match frame.texture().map(|texture| &texture.kind) {
            Some(FrameTextureKind::WebGl { texture, depth, .. }) => (
                crate::web::insert(texture.raw().clone().into()),
                depth.as_ref().map_or(0, |depth| crate::web::insert(depth.raw().clone().into())),
            ),
            _ => (0, 0),
        };
        let frame = FrameObject {
            frame: Mutex::new(Held { frame: Some(frame), discarded: None }),
            views: AtomicU32::new(0),
            initial_scale_factor: object.initial_scale_factor,
            #[cfg(not(target_family = "wasm"))]
            dma_buf_planes,
            #[cfg(all(target_family = "wasm", feature = "gl"))]
            web_gl_textures,
        };
        // A frame that gets no handle drops, which gives it back.
        *out_frame = FRAMES.insert(Arc::new(frame))?;
        Ok(())
    })
}

/// `mln_acquired_frame_get_result()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_result(
    frame: mln_acquired_frame,
    out_result: *mut mln_render_frame_result,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(all(target_family = "wasm", not(feature = "gl")))]
    {
        let _ = frame;
        export!(out_diagnostic, non_null(out_result), {
            // SAFETY: the caller's contract.
            unsafe { abi::check_out_size(out_result) }?;
            Err(Error::kind(ErrorKind::InvalidArgument))
        })
    }
    #[cfg(any(not(target_family = "wasm"), feature = "gl"))]
    export!(out_diagnostic, non_null(out_result), {
        // SAFETY: the caller's contract.
        unsafe { abi::check_out_size(out_result) }?;
        with_frame_dyn(frame, false, &mut |object, acquired| {
            let result = render_session::frame_result(acquired.result(), object.initial_scale_factor);
            // SAFETY: the caller's contract.
            unsafe { abi::write_sized(out_result, &result) }
        })
    })
}

/// The texture of `acquired`.
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
fn frame_texture(acquired: &AcquiredFrame) -> Result<&FrameTexture, Error> {
    acquired.texture().ok_or_else(|| unsupported("the frame has no texture"))
}

/// `mln_acquired_frame_get_info()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_info(
    frame: mln_acquired_frame,
    out_info: *mut mln_acquired_frame_info,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(all(target_family = "wasm", not(feature = "gl")))]
    {
        let _ = frame;
        export!(out_diagnostic, non_null(out_info), {
            // SAFETY: the caller's contract.
            unsafe { abi::check_out_size(out_info) }?;
            Err(Error::kind(ErrorKind::InvalidArgument))
        })
    }
    #[cfg(any(not(target_family = "wasm"), feature = "gl"))]
    export!(out_diagnostic, non_null(out_info), {
        // SAFETY: the caller's contract.
        unsafe { abi::check_out_size(out_info) }?;
        with_frame_dyn(frame, false, &mut |object, acquired| {
            let texture = frame_texture(acquired)?;
            let scale_factor = acquired.result().view.as_ref().map_or(object.initial_scale_factor, |view| {
                crate::map::exact_scale_factor(object.initial_scale_factor, view.extent.scale_factor)
            });
            let info = mln_acquired_frame_info {
                size: size_of::<mln_acquired_frame_info>() as u32,
                width: texture.size.width,
                height: texture.size.height,
                scale_factor,
                slot: acquired.slot() as u32,
            };
            // SAFETY: the caller's contract.
            unsafe { abi::write_sized(out_info, &info) }
        })
    })
}

/// The info of `frame`, which must answer `mln_acquired_frame_get_info()`.
#[cfg(test)]
#[cfg(any(windows, target_os = "android"))]
pub(crate) fn frame_info(frame: mln_acquired_frame) -> mln_acquired_frame_info {
    let mut info = render_session::tests::sized::<mln_acquired_frame_info>();
    // SAFETY: a local output.
    let status = unsafe { mln_acquired_frame_get_info(frame, &raw mut info, core::ptr::null_mut()) };
    assert_eq!(status, crate::generated::types::MLN_STATUS_OK);
    info
}

/// `mln_acquired_frame_get_producer_sync()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_producer_sync(
    frame: mln_acquired_frame,
    out_sync: *mut mln_gpu_sync,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(all(target_family = "wasm", not(feature = "gl")))]
    {
        let _ = frame;
        export!(out_diagnostic, non_null(out_sync), {
            // SAFETY: the caller's contract.
            unsafe { abi::check_out_size(out_sync) }?;
            Err(Error::kind(ErrorKind::InvalidArgument))
        })
    }
    #[cfg(any(not(target_family = "wasm"), feature = "gl"))]
    export!(out_diagnostic, non_null(out_sync), {
        // SAFETY: the caller's contract.
        unsafe { abi::check_out_size(out_sync) }?;
        with_frame_dyn(frame, true, &mut |_, acquired| {
            // SAFETY: the caller's contract.
            unsafe { abi::write_sized(out_sync, &c_sync(acquired.producer_sync())) }
        })
    })
}

/// `sync` as the header's `mln_gpu_sync`.
pub(crate) fn c_sync(sync: GpuSync) -> mln_gpu_sync {
    mln_gpu_sync {
        size: size_of::<mln_gpu_sync>() as u32,
        kind: crate::gpu_device::sync_kind_value(sync.kind),
        handle: sync.handle,
        value: sync.value,
    }
}

/// The descriptor of a sync file that `handle` names, an `int` widened with
/// or without its sign: `None` for -1, as Vulkan exports for a semaphore
/// that is already signaled.
///
/// Fails with [`ErrorKind::InvalidArgument`] for another negative value, or
/// one that is no `int`.
#[cfg(not(target_family = "wasm"))]
fn sync_file_descriptor(handle: u64) -> Result<Option<i32>, Error> {
    let fd = i32::try_from(handle as i64).ok().or_else(|| (handle == u64::from(u32::MAX)).then_some(-1));
    match fd {
        Some(-1) => Ok(None),
        Some(fd) if fd >= 0 => Ok(Some(fd)),
        _ => Err(crate::error::c_err!(InvalidArgument, "a sync file's handle must be a file descriptor, or -1")),
    }
}

/// The kind of the host's consumer `sync`, a known one, and a sync file of
/// -1 as a finished read.
#[cfg(not(target_family = "wasm"))]
fn consumer_kind(sync: GpuSync) -> Result<GpuSync, Error> {
    if sync.kind == SyncKind::SyncFd && sync_file_descriptor(sync.handle)?.is_none() {
        return Ok(GpuSync::of(SyncKind::CpuComplete));
    }
    Ok(sync)
}

/// The host's consumer sync, which takes the sync file it names.
///
/// # Safety
///
/// A sync file's descriptor, which [`consumer_kind`] checked, is the host's
/// to hand over.
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
unsafe fn consumer_sync(sync: GpuSync) -> ConsumerSync {
    #[cfg(unix)]
    if sync.kind == SyncKind::SyncFd {
        use std::os::fd::FromRawFd as _;
        let file = sync_file_descriptor(sync.handle)
            .ok()
            .flatten()
            // SAFETY: the caller's contract.
            .map(|fd| unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) });
        return ConsumerSync { sync, sync_file: file };
    }
    ConsumerSync::of(sync)
}

/// `mln_acquired_frame_release()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_release(
    frame: mln_acquired_frame,
    consumer_completion: *const mln_gpu_sync,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        if frame == handles::NULL {
            return Err(crate::error::c_err!(InvalidArgument, "frame must be a live acquired frame handle"));
        }
        if consumer_completion.is_null() {
            return Err(crate::error::c_err!(InvalidArgument, "consumer_completion must not be null"));
        }
        // SAFETY: the caller's contract.
        let sync = unsafe { abi::read_sized(consumer_completion) }?;
        let kind = crate::gpu_device::sync_kind_of(sync.kind);
        if kind.is_some_and(|kind| kind.names_object() && kind != SyncKind::SyncFd) && sync.handle == 0 {
            return Err(crate::error::c_err!(InvalidArgument, "consumer synchronization must have a nonzero handle"));
        }
        #[cfg(all(target_family = "wasm", not(feature = "gl")))]
        {
            Err(Error::kind(ErrorKind::InvalidArgument))
        }
        #[cfg(any(not(target_family = "wasm"), feature = "gl"))]
        {
            // A sync file of -1 is a finished read, which every session takes.
            #[cfg(not(target_family = "wasm"))]
            let consumer =
                kind.map(|kind| consumer_kind(GpuSync { kind, handle: sync.handle, value: sync.value })).transpose()?;
            #[cfg(target_family = "wasm")]
            let consumer = kind.map(|kind| GpuSync { kind, handle: sync.handle, value: sync.value });
            let object = FRAMES.get(frame)?;
            let mut held = object.frame.lock();
            if object.views.load(Ordering::Acquire) != 0 {
                return Err(crate::error::c_err!(Busy, "acquired frame has active borrowed views"));
            }
            let acquired = held
                .as_ref()
                .ok_or_else(|| crate::error::c_err!(InvalidState, "acquired frame was already released"))?;
            let Some(consumer) = consumer.filter(|consumer| acquired.accepts(consumer.kind)) else {
                return Err(unsupported("render backend does not support this gpu sync kind"));
            };
            let Some(acquired) = held.take() else {
                return Err(crate::error::c_err!(InvalidState, "acquired frame was already released"));
            };
            drop(held);
            let _ = FRAMES.remove(frame);
            // SAFETY: the host hands over a sync file with a release that
            // succeeds, which this is from here on.
            let consumer = unsafe { consumer_sync(consumer) };
            acquired.release(consumer).map_err(|(_, _, error)| Error::from(error))
        }
    })
}

/// Gives up `frame` without a consumer sync, as
/// `mln_acquired_frame_discard()` does.
pub(crate) fn discard(frame: mln_acquired_frame) -> Result<(), Error> {
    #[cfg(all(target_family = "wasm", not(feature = "gl")))]
    {
        let _ = frame;
        Err(Error::kind(ErrorKind::InvalidArgument))
    }
    #[cfg(any(not(target_family = "wasm"), feature = "gl"))]
    {
        let object = FRAMES.get(frame)?;
        let mut held = object.frame.lock();
        let acquired =
            held.take().ok_or_else(|| crate::error::c_err!(InvalidState, "acquired frame was already released"))?;
        let _ = FRAMES.remove(frame);
        // A view keeps the frame's sync objects in place until it ends.
        if object.views.load(Ordering::Acquire) != 0 {
            held.discarded = Some(acquired);
            return Ok(());
        }
        drop(held);
        acquired.discard();
        Ok(())
    }
}

/// `mln_acquired_frame_discard()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_discard(
    frame: mln_acquired_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, { discard(frame) })
}

/// A view's scope: the frame it holds in place, and the session's count of
/// it.
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
struct ViewScope(Arc<FrameObject>, FrameView);

/// `mln_acquired_frame_view_begin()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_view_begin(
    frame: mln_acquired_frame,
    out_scope: *mut *mut c_void,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(all(target_family = "wasm", not(feature = "gl")))]
    {
        let _ = frame;
        export!(out_diagnostic, non_null(out_scope), { Err(Error::kind(ErrorKind::InvalidArgument)) })
    }
    #[cfg(any(not(target_family = "wasm"), feature = "gl"))]
    export!(out_diagnostic, {
        if out_scope.is_null() {
            return Err(crate::error::c_err!(InvalidArgument, "out_scope must not be null"));
        }
        let object = FRAMES.get(frame)?;
        let view = {
            let held = object.frame.lock();
            let acquired = held
                .as_ref()
                .ok_or_else(|| crate::error::c_err!(InvalidState, "acquired frame was already released"))?;
            // The session counts the view, and checks that it can still
            // render, in one step with an abandon's check of the count.
            let view = acquired.view()?;
            object.views.fetch_add(1, Ordering::AcqRel);
            view
        };
        let scope = Box::into_raw(Box::new(ViewScope(object, view)));
        // SAFETY: non-null, and the caller's contract.
        unsafe { out_scope.write(scope.cast()) };
        Ok(())
    })
}

/// `mln_acquired_frame_view_end()`.
///
/// # Safety
///
/// `scope` is null or a scope that `mln_acquired_frame_view_begin()` gave
/// and no call ended yet.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_view_end(scope: *mut c_void) {
    #[cfg(all(target_family = "wasm", not(feature = "gl")))]
    {
        let _ = scope;
    }
    #[cfg(any(not(target_family = "wasm"), feature = "gl"))]
    {
        if scope.is_null() {
            return;
        }
        // SAFETY: the caller's contract: a scope of `view_begin`, ended once.
        let ViewScope(object, view) = *unsafe { Box::from_raw(scope.cast::<ViewScope>()) };
        crate::export::catch_and_log(|| {
            let mut held = object.frame.lock();
            drop(view);
            let discarded = (object.views.fetch_sub(1, Ordering::AcqRel) == 1).then(|| held.discarded.take()).flatten();
            drop(held);
            if let Some(frame) = discarded {
                frame.discard();
            }
        });
    }
}

/// Constructs a texture or exported-image frame struct with its `size` set.
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
macro_rules! frame_record {
    ($ty:ident { $($field:ident $(: $value:expr)?),* $(,)? }) => {
        $ty { size: size_of::<$ty>() as u32, $($field $(: $value)?),* }
    };
}

#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
fn different_backend() -> Error {
    unsupported("the frame's texture is of a different render backend")
}

#[cfg(not(target_family = "wasm"))]
fn other_export() -> Error {
    unsupported("the frame's ring shares its textures in another way")
}

/// Checks `out_frame`, resolves the live frame's texture, constructs the
/// backend-specific struct via `build`, and writes it.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
unsafe fn get_frame_texture<T: abi::Versioned>(
    frame: mln_acquired_frame,
    out_frame: *mut T,
    out_diagnostic: *mut mln_diagnostic,
    build: impl FnOnce(&FrameObject, &FrameTexture) -> Result<T, Error>,
) -> mln_status {
    export!(out_diagnostic, non_null(out_frame), {
        // SAFETY: the caller's contract.
        unsafe { abi::check_out_size(out_frame) }?;
        let mut build = Some(build);
        with_frame_dyn(frame, true, &mut |object, acquired| {
            let texture = frame_texture(acquired)?;
            let Some(build) = build.take() else {
                return Err(crate::error::c_err!(InvalidState, "acquired frame was already released"));
            };
            let record = build(object, texture)?;
            // SAFETY: the caller's contract.
            unsafe { abi::write_sized(out_frame, &record) }
        })
    })
}

/// As [`get_frame_texture`], for an exported-ring image getter.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[cfg(not(target_family = "wasm"))]
unsafe fn get_exported_frame<T: abi::Versioned>(
    frame: mln_acquired_frame,
    out_frame: *mut T,
    out_diagnostic: *mut mln_diagnostic,
    build: impl FnOnce(&FrameObject, &ExportedImage, Option<&FrameDepth>) -> Result<T, Error>,
) -> mln_status {
    // SAFETY: the caller's contract.
    unsafe {
        get_frame_texture(frame, out_frame, out_diagnostic, |object, texture| {
            let FrameTextureKind::Exported(image) = &texture.kind else {
                return Err(unsupported("the frame's texture isn't of an exported ring"));
            };
            build(object, image, texture.depth.as_ref())
        })
    }
}

/// `mln_acquired_frame_get_vulkan_texture()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_vulkan_texture(
    frame: mln_acquired_frame,
    out_frame: *mut mln_vulkan_texture_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(target_family = "wasm")]
    {
        let _ = (frame, out_frame);
        // SAFETY: the caller's contract.
        unsafe { crate::export::unsupported(out_diagnostic) }
    }
    #[cfg(not(target_family = "wasm"))]
    // SAFETY: the caller's contract.
    unsafe {
        get_frame_texture(frame, out_frame, out_diagnostic, |_, texture| {
            let Some(&FrameTextureKind::Vulkan { image, view, device, format, layout }) = texture.native_kind() else {
                return Err(different_backend());
            };
            let (depth_image, depth_image_view, depth_format, depth_layout) = match &texture.depth {
                Some(FrameDepth { texture: NativeTexture::Vulkan { image, view, format, layout }, .. }) => {
                    (*image, *view, *format as u32, *layout as u32)
                }
                _ => (0, 0, 0, 0),
            };
            Ok(frame_record!(mln_vulkan_texture_frame {
                image,
                image_view: view,
                device: device as *mut c_void,
                format: format as u32,
                layout: layout as u32,
                depth_image,
                depth_image_view,
                depth_format,
                depth_layout,
            }))
        })
    }
}

/// `mln_acquired_frame_get_d3d12_texture()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_d3d12_texture(
    frame: mln_acquired_frame,
    out_frame: *mut mln_d3d12_texture_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(target_family = "wasm")]
    {
        let _ = (frame, out_frame);
        // SAFETY: the caller's contract.
        unsafe { crate::export::unsupported(out_diagnostic) }
    }
    #[cfg(not(target_family = "wasm"))]
    // SAFETY: the caller's contract.
    unsafe {
        get_frame_texture(frame, out_frame, out_diagnostic, |_, texture| {
            let Some(&FrameTextureKind::D3d12 { resource, device, format, state }) = texture.native_kind() else {
                return Err(different_backend());
            };
            let (depth_resource, depth_format, depth_state) = match &texture.depth {
                Some(FrameDepth { texture: NativeTexture::D3d12 { resource, format, state }, .. }) => {
                    (*resource as usize as *mut c_void, *format, *state)
                }
                _ => (core::ptr::null_mut(), 0, 0),
            };
            Ok(frame_record!(mln_d3d12_texture_frame {
                resource: resource as usize as *mut c_void,
                device: device as usize as *mut c_void,
                format,
                state,
                depth_resource,
                depth_format,
                depth_state,
            }))
        })
    }
}

/// `mln_acquired_frame_get_metal_texture()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_metal_texture(
    frame: mln_acquired_frame,
    out_frame: *mut mln_metal_texture_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(target_family = "wasm")]
    {
        let _ = (frame, out_frame);
        // SAFETY: the caller's contract.
        unsafe { crate::export::unsupported(out_diagnostic) }
    }
    #[cfg(not(target_family = "wasm"))]
    // SAFETY: the caller's contract.
    unsafe {
        get_frame_texture(frame, out_frame, out_diagnostic, |_, texture| {
            let Some(&FrameTextureKind::Metal { texture: object, device, pixel_format }) = texture.native_kind() else {
                return Err(different_backend());
            };
            let (depth_texture, depth_pixel_format) = match &texture.depth {
                Some(FrameDepth { texture: NativeTexture::Metal { texture, pixel_format }, .. }) => {
                    (*texture as usize as *mut c_void, *pixel_format)
                }
                _ => (core::ptr::null_mut(), 0),
            };
            Ok(frame_record!(mln_metal_texture_frame {
                texture: object as usize as *mut c_void,
                device: device as usize as *mut c_void,
                pixel_format,
                depth_texture,
                depth_pixel_format,
            }))
        })
    }
}

/// `mln_acquired_frame_get_open_gl_texture()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_open_gl_texture(
    frame: mln_acquired_frame,
    out_frame: *mut mln_open_gl_texture_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(target_family = "wasm")]
    {
        let _ = (frame, out_frame);
        // SAFETY: the caller's contract.
        unsafe { crate::export::unsupported(out_diagnostic) }
    }
    #[cfg(not(target_family = "wasm"))]
    // SAFETY: the caller's contract.
    unsafe {
        get_frame_texture(frame, out_frame, out_diagnostic, |_, texture| {
            let Some(&FrameTextureKind::OpenGl { texture: name, target }) = texture.native_kind() else {
                return Err(different_backend());
            };
            let (depth_texture, depth_internal_format) = match &texture.depth {
                Some(FrameDepth { texture: NativeTexture::OpenGl { texture, internal_format, .. }, .. }) => {
                    (*texture, *internal_format)
                }
                _ => (0, 0),
            };
            Ok(frame_record!(mln_open_gl_texture_frame { texture: name, target, depth_texture, depth_internal_format }))
        })
    }
}

/// `mln_acquired_frame_get_web_gl_texture()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_web_gl_texture(
    frame: mln_acquired_frame,
    out_frame: *mut mln_web_gl_texture_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(all(target_family = "wasm", not(feature = "gl")))]
    {
        let _ = (frame, out_frame);
        // SAFETY: the caller's contract.
        unsafe { crate::export::unsupported(out_diagnostic) }
    }
    #[cfg(any(not(target_family = "wasm"), feature = "gl"))]
    // SAFETY: the caller's contract.
    unsafe {
        get_frame_texture(frame, out_frame, out_diagnostic, |object, texture| {
            #[cfg(all(target_family = "wasm", feature = "gl"))]
            {
                let Some(&FrameTextureKind::WebGl { target, .. }) = texture.native_kind() else {
                    return Err(different_backend());
                };
                Ok(frame_record!(mln_web_gl_texture_frame {
                    texture: object.web_gl_textures.0,
                    target,
                    depth_texture: object.web_gl_textures.1,
                }))
            }
            #[cfg(not(all(target_family = "wasm", feature = "gl")))]
            {
                let _ = (object, texture);
                Err(different_backend())
            }
        })
    }
}

/// `mln_acquired_frame_get_web_gpu_texture()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_web_gpu_texture(
    frame: mln_acquired_frame,
    out_frame: *mut mln_web_gpu_texture_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(target_family = "wasm")]
    {
        let _ = (frame, out_frame);
        // SAFETY: the caller's contract.
        unsafe { crate::export::unsupported(out_diagnostic) }
    }
    #[cfg(not(target_family = "wasm"))]
    // SAFETY: the caller's contract.
    unsafe {
        get_frame_texture(frame, out_frame, out_diagnostic, |_, _| Err(different_backend()))
    }
}

/// `mln_acquired_frame_get_io_surface()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_io_surface(
    frame: mln_acquired_frame,
    out_frame: *mut mln_io_surface_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(target_family = "wasm")]
    {
        let _ = (frame, out_frame);
        // SAFETY: the caller's contract.
        unsafe { crate::export::unsupported(out_diagnostic) }
    }
    #[cfg(not(target_family = "wasm"))]
    // SAFETY: the caller's contract.
    unsafe {
        get_exported_frame(frame, out_frame, out_diagnostic, |_, image, _| {
            let &ExportedImage::IoSurface { surface } = image else {
                return Err(other_export());
            };
            Ok(frame_record!(mln_io_surface_frame { surface: surface as usize as *mut c_void }))
        })
    }
}

/// `mln_acquired_frame_get_dma_buf()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_dma_buf(
    frame: mln_acquired_frame,
    out_frame: *mut mln_dma_buf_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(target_family = "wasm")]
    {
        let _ = (frame, out_frame);
        // SAFETY: the caller's contract.
        unsafe { crate::export::unsupported(out_diagnostic) }
    }
    #[cfg(not(target_family = "wasm"))]
    // SAFETY: the caller's contract.
    unsafe {
        get_exported_frame(frame, out_frame, out_diagnostic, |object, image, _| {
            let ExportedImage::DmaBuf { fourcc, modifier, planes: listed } = image else {
                return Err(other_export());
            };
            Ok(frame_record!(mln_dma_buf_frame {
                fourcc: *fourcc,
                modifier: *modifier,
                planes: object.dma_buf_planes.as_ptr(),
                plane_count: listed.len(),
            }))
        })
    }
}

/// `mln_acquired_frame_get_opaque_fd()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_opaque_fd(
    frame: mln_acquired_frame,
    out_frame: *mut mln_opaque_fd_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(target_family = "wasm")]
    {
        let _ = (frame, out_frame);
        // SAFETY: the caller's contract.
        unsafe { crate::export::unsupported(out_diagnostic) }
    }
    #[cfg(not(target_family = "wasm"))]
    // SAFETY: the caller's contract.
    unsafe {
        get_exported_frame(frame, out_frame, out_diagnostic, |_, image, depth| {
            let &ExportedImage::OpaqueFd { fd, allocation_size, dedicated, format } = image else {
                return Err(other_export());
            };
            let (depth_fd, depth_allocation_size, depth_dedicated, depth_format) = match depth {
                Some(FrameDepth {
                    export: Some(ExportedImage::OpaqueFd { fd, allocation_size, dedicated, format }),
                    ..
                }) => (*fd, *allocation_size, *dedicated, *format),
                _ => (-1, 0, false, 0),
            };
            Ok(frame_record!(mln_opaque_fd_frame {
                fd,
                allocation_size,
                dedicated,
                format,
                depth_fd,
                depth_allocation_size,
                depth_dedicated,
                depth_format,
            }))
        })
    }
}

/// `mln_acquired_frame_get_android_hardware_buffer()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_android_hardware_buffer(
    frame: mln_acquired_frame,
    out_frame: *mut mln_android_hardware_buffer_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(target_family = "wasm")]
    {
        let _ = (frame, out_frame);
        // SAFETY: the caller's contract.
        unsafe { crate::export::unsupported(out_diagnostic) }
    }
    #[cfg(not(target_family = "wasm"))]
    // SAFETY: the caller's contract.
    unsafe {
        get_exported_frame(frame, out_frame, out_diagnostic, |_, image, _| {
            let &ExportedImage::AndroidHardwareBuffer { buffer } = image else {
                return Err(other_export());
            };
            Ok(frame_record!(mln_android_hardware_buffer_frame { buffer: buffer as usize as *mut c_void }))
        })
    }
}

/// `mln_acquired_frame_get_dxgi_shared_texture()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_acquired_frame_get_dxgi_shared_texture(
    frame: mln_acquired_frame,
    out_frame: *mut mln_dxgi_shared_texture_frame,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    #[cfg(target_family = "wasm")]
    {
        let _ = (frame, out_frame);
        // SAFETY: the caller's contract.
        unsafe { crate::export::unsupported(out_diagnostic) }
    }
    #[cfg(not(target_family = "wasm"))]
    // SAFETY: the caller's contract.
    unsafe {
        get_exported_frame(frame, out_frame, out_diagnostic, |_, image, _| {
            let &ExportedImage::DxgiSharedTexture { handle, format } = image else {
                return Err(other_export());
            };
            Ok(frame_record!(mln_dxgi_shared_texture_frame { format, handle: handle as usize as *mut c_void }))
        })
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::os::fd::{IntoRawFd as _, OwnedFd};

    use super::*;

    fn sync_file(handle: u64) -> GpuSync {
        GpuSync { kind: SyncKind::SyncFd, handle, value: 0 }
    }

    #[test]
    fn a_sync_file_of_minus_one_is_a_finished_read() {
        // -1, widened with and without its sign.
        for handle in [u64::MAX, u64::from(u32::MAX)] {
            assert_eq!(GpuSync::of(SyncKind::CpuComplete), consumer_kind(sync_file(handle)).unwrap());
        }
        // Another negative value, or one that is no `int`.
        for handle in [(-2i64) as u64, 0x8000_0000, u64::from(u32::MAX) - 1, 1 << 40] {
            assert!(consumer_kind(sync_file(handle)).is_err(), "{handle:#x}");
        }
        let (reader, _writer) = std::io::pipe().unwrap();
        let fd = OwnedFd::from(reader).into_raw_fd();
        let sync = consumer_kind(sync_file(fd as u64)).unwrap();
        assert_eq!(sync_file(fd as u64), sync);
        // SAFETY: the descriptor is the test's to hand over.
        let consumer = unsafe { consumer_sync(sync) };
        assert_eq!(Some(fd), consumer.sync_file.as_ref().map(std::os::fd::AsRawFd::as_raw_fd));
    }
}

#[cfg(test)]
#[cfg(windows)]
mod windows_tests {
    use super::*;
    use crate::generated::types::{
        MLN_FRAME_DEMAND_FORCE, MLN_GPU_DEVICE_OPTION_BACKEND, MLN_GPU_EXPORT_KIND_DXGI_SHARED_HANDLE,
        MLN_GPU_EXPORT_KIND_FLAG_DXGI_SHARED_HANDLE, MLN_GPU_EXPORT_KIND_FLAG_OPAQUE_FD, MLN_GPU_SYNC_CPU_COMPLETE,
        MLN_RENDER_BACKEND_VULKAN, MLN_RENDER_RESULT_RENDERED, MLN_RENDER_TARGET_KIND_EXPORTED_RING, MLN_STATUS_OK,
        MLN_STATUS_UNSUPPORTED, mln_exported_ring_target, mln_gpu_device_capabilities, mln_gpu_device_options,
        mln_logical_size, mln_render_session_capabilities, mln_render_target, mln_render_target_data,
    };
    use crate::gpu_device::{mln_gpu_device_create, mln_gpu_device_get_capabilities, mln_gpu_device_release};
    use crate::map::mln_map_set_style_json;
    use crate::map::tests::{create_map, options, release_map, view};
    use crate::render_session::mln_render_session_get_capabilities;
    use crate::render_session::tests::{attach_options, demand, release_session, sized, wait_for_result};
    use crate::render_target::mln_map_attach;
    use crate::runtime::tests::{Waiter, create, release};

    const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    // An exported ring on a Vulkan device that shares D3D11 textures hands
    // each frame's texture over through the DXGI getter alone.
    #[test]
    fn a_dxgi_ring_frame_has_its_shared_texture() {
        let mut device_options = sized::<mln_gpu_device_options>();
        device_options.fields = MLN_GPU_DEVICE_OPTION_BACKEND;
        device_options.backend = MLN_RENDER_BACKEND_VULKAN;
        let mut device = 0;
        // SAFETY: local arguments.
        if unsafe { mln_gpu_device_create(&raw const device_options, &raw mut device, NO_DIAGNOSTIC) } != MLN_STATUS_OK
        {
            eprintln!("skipped: no Vulkan device");
            return;
        }
        let mut capabilities = sized::<mln_gpu_device_capabilities>();
        // SAFETY: local arguments.
        unsafe { mln_gpu_device_get_capabilities(device, &raw mut capabilities, NO_DIAGNOSTIC) };
        if capabilities.export_kinds & MLN_GPU_EXPORT_KIND_FLAG_DXGI_SHARED_HANDLE == 0 {
            mln_gpu_device_release(device);
            eprintln!("skipped: the Vulkan device shares no D3D11 textures");
            return;
        }

        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let styled = Waiter::new();
        let style = r#"{"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}}]}"#;
        // SAFETY: local arguments.
        unsafe { mln_map_set_style_json(map, view(style), &raw const styled.descriptor, NO_DIAGNOSTIC) };
        assert_eq!(styled.status(), MLN_STATUS_OK);
        let ring = mln_exported_ring_target {
            logical_size: mln_logical_size { width: 32, height: 16 },
            texture_count: 3,
            export_kinds: MLN_GPU_EXPORT_KIND_FLAG_DXGI_SHARED_HANDLE | MLN_GPU_EXPORT_KIND_FLAG_OPAQUE_FD,
            dma_buf_formats: core::ptr::null(),
            dma_buf_format_count: 0,
            android_hardware_buffer_usage: 0,
        };
        let target = mln_render_target {
            kind: MLN_RENDER_TARGET_KIND_EXPORTED_RING,
            data: mln_render_target_data { exported_ring: ring },
            ..sized()
        };
        let (mut session, attached, attach) = (0, Waiter::new(), attach_options());
        // SAFETY: local arguments.
        let status = unsafe {
            mln_map_attach(
                map,
                &raw const target,
                device,
                &raw const attach,
                &raw mut session,
                &raw const attached.descriptor,
                NO_DIAGNOSTIC,
            )
        };
        mln_gpu_device_release(device);
        assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
        let mut session_capabilities = sized::<mln_render_session_capabilities>();
        // SAFETY: local arguments.
        unsafe { mln_render_session_get_capabilities(session, &raw mut session_capabilities, NO_DIAGNOSTIC) };
        assert_eq!(MLN_GPU_EXPORT_KIND_DXGI_SHARED_HANDLE, session_capabilities.export_kind);

        for token in 1..=4 {
            assert_eq!(demand(session, MLN_FRAME_DEMAND_FORCE, token), MLN_STATUS_OK);
            assert_eq!(wait_for_result(session).disposition, MLN_RENDER_RESULT_RENDERED);
            let mut frame = 0;
            // SAFETY: local outputs.
            assert_eq!(
                unsafe { mln_render_session_acquire_frame(session, &raw mut frame, NO_DIAGNOSTIC) },
                MLN_STATUS_OK
            );
            let mut texture = sized::<mln_dxgi_shared_texture_frame>();
            // SAFETY: local outputs.
            let status = unsafe { mln_acquired_frame_get_dxgi_shared_texture(frame, &raw mut texture, NO_DIAGNOSTIC) };
            assert_eq!(status, MLN_STATUS_OK);
            // DXGI_FORMAT_B8G8R8A8_UNORM.
            assert_eq!(texture.format, 87);
            assert!(!texture.handle.is_null());
            let info = frame_info(frame);
            assert_eq!((info.width, info.height), (32, 16));
            assert!(info.slot < 3);
            let mut opaque = sized::<mln_opaque_fd_frame>();
            // SAFETY: local outputs.
            let status = unsafe { mln_acquired_frame_get_opaque_fd(frame, &raw mut opaque, NO_DIAGNOSTIC) };
            assert_eq!(status, MLN_STATUS_UNSUPPORTED);
            let done = mln_gpu_sync { kind: MLN_GPU_SYNC_CPU_COMPLETE, ..sized() };
            // SAFETY: the live frame, and a local sync.
            assert_eq!(unsafe { mln_acquired_frame_release(frame, &raw const done, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        }
        release_session(session);
        release_map(map);
        release(runtime);
    }
}
