//! The GPU devices that render sessions render on
//! ([`crate::api::gpu_device`]): the backends that this build draws with,
//! the devices that the library creates or wraps, and what a device can do.
//!
//! A host's device objects come as [`NativePointer`]s, which the adapter that
//! made them vouches for, as the surface's docs say how long they live.

use mln_runtime::{
    Adapter, BackendType, Device, DeviceOptions, ExportKind, ExportKinds, GlApi, SurfaceType, SyncKinds,
};
use mln_style::error::{Error, ErrorKind};

use crate::api::gpu_device::{
    D3d12DeviceContext, D3d12DeviceDescriptor, GpuDeviceCapabilities, GpuDeviceDescriptor, GpuDeviceOptions,
    GpuDeviceWrapOptions, MetalDeviceDescriptor, VulkanDeviceContext, VulkanDeviceDescriptor,
};
use crate::api::render_target::{
    DepthStencilFormats, EglContextDescriptor, GpuExportKind, GpuExportKinds, GpuSyncKind, GpuSyncKinds,
    OpenGlClientApi, OpenGlContextProviders, QueueLock, QueueLockCallback, RenderBackend, RenderBackends,
    RenderTargetKinds, WebGlContextDescriptor, WglContextDescriptor,
};
use crate::vocab::Enumeration as _;
#[cfg_attr(
    not(any(backend_vulkan, backend_d3d12, backend_gl, backend_metal)),
    expect(unused_imports, reason = "only a native backend wraps a host's device objects")
)]
use crate::vocab::NativePointer;

/// The backends that this build draws with on this platform, in the order in
/// which a device without a backend of its own tries them.
pub const BACKENDS: &[BackendType] = &[
    #[cfg(backend_metal)]
    BackendType::Metal,
    #[cfg(backend_vulkan)]
    BackendType::Vulkan,
    #[cfg(backend_d3d12)]
    BackendType::D3D12,
    // OpenGL comes through EGL, and on Windows through WGL.
    #[cfg(backend_gl)]
    BackendType::OpenGL,
    #[cfg(all(feature = "webgpu", not(target_family = "wasm")))]
    BackendType::WebGPU,
    // A browser build has one of the two.
    #[cfg(all(target_family = "wasm", feature = "webgpu"))]
    BackendType::WebGPU,
    #[cfg(all(target_family = "wasm", feature = "gl", not(feature = "webgpu")))]
    BackendType::OpenGL,
];

impl From<BackendType> for RenderBackend {
    fn from(backend: BackendType) -> Self {
        match backend {
            BackendType::Metal => Self::Metal,
            BackendType::Vulkan => Self::Vulkan,
            BackendType::OpenGL => Self::OpenGl,
            BackendType::WebGPU => Self::WebGpu,
            BackendType::D3D12 => Self::D3d12,
        }
    }
}

impl From<RenderBackend> for BackendType {
    fn from(backend: RenderBackend) -> Self {
        match backend {
            RenderBackend::Metal => Self::Metal,
            RenderBackend::Vulkan => Self::Vulkan,
            RenderBackend::OpenGl => Self::OpenGL,
            RenderBackend::WebGpu => Self::WebGPU,
            RenderBackend::D3d12 => Self::D3D12,
        }
    }
}

/// The backends that this build draws with.
#[must_use]
pub fn supported_backends() -> RenderBackends {
    BACKENDS.iter().map(|&backend| RenderBackend::from(backend)).collect()
}

/// The platform APIs whose OpenGL contexts an OpenGL device wraps: EGL on
/// Linux, FreeBSD, macOS (ANGLE), Android and `OpenHarmony`, WGL on
/// Windows, and WebGL in a browser build that draws with OpenGL.
#[must_use]
pub fn open_gl_context_providers() -> OpenGlContextProviders {
    if cfg!(all(target_family = "wasm", feature = "gl", not(feature = "webgpu"))) {
        OpenGlContextProviders::WEB_GL
    } else if cfg!(all(backend_gl, windows)) {
        OpenGlContextProviders::WGL
    } else if cfg!(all(backend_gl, unix)) {
        OpenGlContextProviders::EGL
    } else {
        OpenGlContextProviders::default()
    }
}

/// A host's lock on a Vulkan queue, which a Vulkan device holds around its
/// queue calls until the device and its sessions are gone.
#[cfg_attr(not(backend_vulkan), expect(dead_code, reason = "only a Vulkan device takes the host's queue lock"))]
struct HostQueueLock(Box<dyn QueueLockCallback>);

#[cfg(backend_vulkan)]
impl mln_vulkan::QueueLock for HostQueueLock {
    /// Refuses once the process is exiting, when the host's code may be
    /// gone: the queue call that wanted the lock then fails.
    fn lock(&self) -> bool {
        if crate::process_exit::exiting() {
            return false;
        }
        self.0.set_locked(true);
        true
    }

    fn unlock(&self) {
        self.0.set_locked(false);
    }
}

/// The GPU that `options` name, by at most one of their adapter fields.
fn adapter(options: &GpuDeviceOptions) -> Result<Option<Adapter>, Error> {
    fn id<const N: usize>(bytes: &[u8], name: &str) -> Result<[u8; N], Error> {
        bytes.try_into().map_err(|_| Error::invalid_argument(format!("the adapter {name} must be {N} bytes")))
    }
    let mut adapters = Vec::new();
    if let Some(index) = options.adapter_index {
        adapters.push(Adapter::Index(index as usize));
    }
    if !options.adapter_uuid.is_empty() {
        adapters.push(Adapter::Uuid(id(&options.adapter_uuid, "UUID")?));
    }
    if !options.adapter_luid.is_empty() {
        adapters.push(Adapter::Luid(id(&options.adapter_luid, "LUID")?));
    }
    if adapters.len() > 1 {
        return Err(Error::invalid_argument("the options name the GPU more than once"));
    }
    Ok(adapters.pop())
}

/// Fails as unsupported for OpenGL options that a device of `backend` can't
/// take: only an OpenGL device reads them. The OpenGL device itself fails to
/// create where it can't render with the client API.
fn check_open_gl_options(options: &GpuDeviceOptions, backend: BackendType) -> Result<(), Error> {
    if (options.open_gl_client_api.is_some() || options.open_gl_single_context.is_some())
        && backend != BackendType::OpenGL
    {
        return Err(Error::unsupported("only an OpenGL device takes OpenGL options"));
    }
    Ok(())
}

/// The device that `options` ask for.
pub(crate) fn create(options: GpuDeviceOptions) -> Result<Device, Error> {
    let adapter = adapter(&options)?;
    let gl_api = match options.open_gl_client_api {
        None => GlApi::default(),
        Some(OpenGlClientApi::Gles) => GlApi::Gles,
        Some(OpenGlClientApi::Gl) => GlApi::Gl,
        Some(OpenGlClientApi::Unspecified) => {
            return Err(Error::invalid_argument("the OpenGL client API must name an OpenGL API"));
        }
    };
    if cfg!(target_family = "wasm") {
        return Err(Error::unsupported(
            "the browser makes WebGPU devices asynchronously, and WebGL2 contexts on canvases: attach without a \
             device, or wrap your WebGL2 context",
        ));
    }
    let backend = options.backend.map(BackendType::from);
    if let Some(backend) = backend {
        if !BACKENDS.contains(&backend) {
            return Err(Error::unsupported(format!("this build draws with no {backend:?}")));
        }
        check_open_gl_options(&options, backend)?;
        if options.queue_lock.is_some() && backend != BackendType::Vulkan {
            return Err(Error::unsupported("only a Vulkan device takes a queue lock"));
        }
    }
    let device_options = DeviceOptions {
        adapter,
        gl_api,
        gl_single_context: options.open_gl_single_context.unwrap_or(false),
        ..DeviceOptions::default()
    };
    let device = match backend {
        Some(backend) => Device::with_backend(backend, device_options)?,
        None => Device::new(device_options)?,
    };
    check_open_gl_options(&options, device.backend())?;
    match (options.queue_lock, device) {
        (None, device) => Ok(device),
        #[cfg(backend_vulkan)]
        (Some(lock), Device::Vulkan(device)) => {
            let lock: std::sync::Arc<dyn mln_vulkan::QueueLock> = std::sync::Arc::new(HostQueueLock(lock.callback));
            Ok(Device::Vulkan(device.with_queue_lock(lock).map_err(gfx_error)?))
        }
        (Some(_), _) => Err(Error::unsupported("only a Vulkan device takes a queue lock")),
    }
}

/// A graphics backend's `error` as the library's.
#[cfg(any(backend_vulkan, backend_metal, backend_d3d12, backend_gl))]
pub(crate) fn gfx_error(error: mln_gfx::Error) -> Error {
    let kind = match error.kind {
        mln_gfx::ErrorKind::InvalidArgument => ErrorKind::InvalidArgument,
        mln_gfx::ErrorKind::InvalidState => ErrorKind::InvalidState,
        mln_gfx::ErrorKind::Unsupported => ErrorKind::Unsupported,
        mln_gfx::ErrorKind::Failed => ErrorKind::Failed,
        mln_gfx::ErrorKind::NotFound => ErrorKind::NotFound,
    };
    Error::new(kind, error.message)
}

/// The device that wraps the host's device or graphics context that
/// `descriptor` names.
pub(crate) fn wrap(descriptor: GpuDeviceDescriptor, options: GpuDeviceWrapOptions) -> Result<Device, Error> {
    let GpuDeviceWrapOptions { queue_lock } = options;
    if queue_lock.is_some() && !matches!(descriptor, GpuDeviceDescriptor::Vulkan(_)) {
        return Err(Error::unsupported("only a Vulkan device takes a queue lock"));
    }
    match descriptor {
        GpuDeviceDescriptor::Vulkan(vulkan) => wrap_vulkan(vulkan, queue_lock),
        GpuDeviceDescriptor::Metal(metal) => wrap_metal(metal),
        GpuDeviceDescriptor::D3d12(d3d12) => wrap_d3d12(d3d12),
        GpuDeviceDescriptor::Wgl(wgl) => wrap_wgl(wgl),
        GpuDeviceDescriptor::Egl(egl) => wrap_egl(egl),
        GpuDeviceDescriptor::WebGl(web_gl) => wrap_web_gl(web_gl),
        GpuDeviceDescriptor::WebGpu(_) => Err(Error::unsupported(
            "this library's WebGPU can't wrap a GPUDevice yet (https://github.com/maplibre/mln-rs/issues/263)",
        )),
    }
}

/// The device that wraps the host's Vulkan device and queue.
fn wrap_vulkan(descriptor: VulkanDeviceDescriptor, queue_lock: Option<QueueLock>) -> Result<Device, Error> {
    let VulkanDeviceDescriptor { context, enabled_extensions } = descriptor;
    let enabled_extensions = enabled_extensions
        .iter()
        .map(|name| {
            std::ffi::CString::new(name.as_str())
                .map_err(|_| Error::invalid_argument("an enabled extension's name must not hold a NUL character"))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    #[cfg(backend_vulkan)]
    {
        use mln_vulkan::ash::vk::{self, Handle as _};
        let pointer = |pointer: Option<NativePointer>| pointer.map_or(core::ptr::null_mut(), NativePointer::as_ptr);
        // SAFETY: the host's `vkGetInstanceProcAddr` and
        // `vkGetDeviceProcAddr`, or null, which the adapter vouches for.
        let (get_instance_proc_addr, get_device_proc_addr) = unsafe {
            (
                core::mem::transmute::<*mut core::ffi::c_void, Option<vk::PFN_vkGetInstanceProcAddr>>(pointer(
                    context.get_instance_proc_addr,
                )),
                core::mem::transmute::<*mut core::ffi::c_void, Option<vk::PFN_vkGetDeviceProcAddr>>(pointer(
                    context.get_device_proc_addr,
                )),
            )
        };
        let queue_lock = queue_lock.map(|lock| -> std::sync::Arc<dyn mln_vulkan::QueueLock> {
            std::sync::Arc::new(HostQueueLock(lock.callback))
        });
        let host = mln_vulkan::HostDevice {
            get_instance_proc_addr,
            get_device_proc_addr,
            instance: vk::Instance::from_raw(context.instance.as_ptr() as u64),
            physical_device: vk::PhysicalDevice::from_raw(context.physical_device.as_ptr() as u64),
            device: vk::Device::from_raw(context.device.as_ptr() as u64),
            queue_family_index: context.graphics_queue_family_index,
            queue: vk::Queue::from_raw(context.graphics_queue.as_ptr() as u64),
            queue_lock,
            enabled_extensions,
        };
        // SAFETY: the host's live objects, which outlive the device and its
        // sessions, as the surface's docs ask.
        let device = unsafe { mln_vulkan::Device::from_raw(host) }.map_err(gfx_error)?;
        Ok(Device::Vulkan(device))
    }
    #[cfg(not(backend_vulkan))]
    {
        let _ = (context, queue_lock, enabled_extensions);
        Err(Error::unsupported("this build draws with no Vulkan"))
    }
}

/// The device that wraps the host's Metal device and command queue.
fn wrap_metal(descriptor: MetalDeviceDescriptor) -> Result<Device, Error> {
    #[cfg(backend_metal)]
    {
        let queue = descriptor.command_queue.map_or(core::ptr::null_mut(), NativePointer::as_ptr);
        // SAFETY: the host's device and queue, which the device retains.
        let device = unsafe { mln_mtl::Device::from_raw(descriptor.device.as_ptr(), queue) }.map_err(gfx_error)?;
        Ok(Device::Metal(device))
    }
    #[cfg(not(backend_metal))]
    {
        let _ = descriptor;
        Err(Error::unsupported("this build draws with no Metal"))
    }
}

/// The device that wraps the host's D3D12 device and direct command queue.
fn wrap_d3d12(descriptor: D3d12DeviceDescriptor) -> Result<Device, Error> {
    #[cfg(backend_d3d12)]
    {
        use mln_d3d12::windows::Win32::Graphics::Direct3D12::{ID3D12CommandQueue, ID3D12Device};
        use mln_d3d12::windows::core::{IUnknown, Interface};
        let (device, queue) = (descriptor.device.as_ptr(), descriptor.command_queue.as_ptr());
        // SAFETY: the host's live COM objects, which the adapter vouches for;
        // the casts add the device's references.
        let (device, queue) = unsafe {
            (
                IUnknown::from_raw_borrowed(&device).map(Interface::cast::<ID3D12Device>),
                IUnknown::from_raw_borrowed(&queue).map(Interface::cast::<ID3D12CommandQueue>),
            )
        };
        let (Some(Ok(device)), Some(Ok(queue))) = (device, queue) else {
            return Err(Error::invalid_argument("the descriptor names no ID3D12Device and ID3D12CommandQueue"));
        };
        Ok(Device::D3d12(mln_d3d12::Device::wrap(device, queue).map_err(gfx_error)?))
    }
    #[cfg(not(backend_d3d12))]
    {
        let _ = descriptor;
        Err(Error::unsupported("this build draws with no D3D12"))
    }
}

/// The device whose share group is the host's EGL context's.
fn wrap_egl(egl: EglContextDescriptor) -> Result<Device, Error> {
    #[cfg(all(backend_gl, unix))]
    {
        let get_proc_address = egl.get_proc_address.map_or(core::ptr::null_mut(), NativePointer::as_ptr);
        // SAFETY: the host's live display, config and context, and its
        // `eglGetProcAddress` or null, which the adapter vouches for.
        let device = unsafe {
            mln_gl::Device::from_raw_with_proc_address(
                egl.display.as_non_null(),
                egl.config.as_non_null(),
                egl.share_context.as_non_null(),
                get_proc_address,
            )
        }
        .map_err(gfx_error)?;
        Ok(Device::Gl(device))
    }
    #[cfg(not(all(backend_gl, unix)))]
    {
        let _ = egl;
        Err(Error::unsupported("EGL contexts are not supported by this build"))
    }
}

/// The device whose share group is the host's WGL context's.
fn wrap_wgl(wgl: WglContextDescriptor) -> Result<Device, Error> {
    #[cfg(all(backend_gl, windows))]
    {
        let get_proc_address = wgl.get_proc_address.map_or(core::ptr::null_mut(), NativePointer::as_ptr);
        // SAFETY: the host's live device context and context, and its
        // `wglGetProcAddress` or null, which the adapter vouches for.
        let device = unsafe {
            mln_gl::Device::from_wgl(
                wgl.device_context.as_non_null(),
                wgl.share_context.as_non_null(),
                get_proc_address,
            )
        }
        .map_err(gfx_error)?;
        Ok(Device::Gl(device))
    }
    #[cfg(not(all(backend_gl, windows)))]
    {
        let _ = wgl;
        Err(Error::unsupported("WGL contexts are not supported by this build"))
    }
}

/// The device that is the host's WebGL2 context, in a browser.
fn wrap_web_gl(web_gl: WebGlContextDescriptor) -> Result<Device, Error> {
    #[cfg(all(target_family = "wasm", feature = "gl"))]
    {
        Device::web_gl(&crate::web::object(web_gl.context)?)
    }
    #[cfg(not(all(target_family = "wasm", feature = "gl")))]
    {
        let _ = web_gl;
        Err(Error::unsupported("WebGL contexts are not supported by this build"))
    }
}

/// The window and layer kinds that a device can present to, each with its
/// target kind.
const SURFACE_KINDS: &[(SurfaceType, RenderTargetKinds)] = &[
    (SurfaceType::MetalLayer, RenderTargetKinds::METAL_LAYER),
    (SurfaceType::Win32, RenderTargetKinds::WIN32_WINDOW),
    (SurfaceType::Xlib, RenderTargetKinds::XLIB_WINDOW),
    (SurfaceType::Wayland, RenderTargetKinds::WAYLAND_SURFACE),
    (SurfaceType::AndroidNdk, RenderTargetKinds::ANDROID_WINDOW),
    (SurfaceType::OhosNdk, RenderTargetKinds::OHOS_WINDOW),
];

impl From<ExportKind> for GpuExportKind {
    fn from(kind: ExportKind) -> Self {
        match kind {
            ExportKind::IoSurface => Self::IoSurface,
            ExportKind::DmaBuf => Self::DmaBuf,
            ExportKind::AndroidHardwareBuffer => Self::AndroidHardwareBuffer,
            ExportKind::DxgiSharedHandle => Self::DxgiSharedHandle,
            ExportKind::OpaqueFd => Self::OpaqueFd,
        }
    }
}

impl From<ExportKinds> for GpuExportKinds {
    fn from(kinds: ExportKinds) -> Self {
        kinds.iter().map(GpuExportKind::from).collect()
    }
}

impl From<SyncKinds> for GpuSyncKinds {
    fn from(kinds: SyncKinds) -> Self {
        GpuSyncKind::VALUES.iter().copied().filter(|&kind| kinds.contains(kind.into())).collect()
    }
}

impl From<mln_runtime::DepthStencilFormats> for DepthStencilFormats {
    fn from(formats: mln_runtime::DepthStencilFormats) -> Self {
        formats.iter().fold(Self::default(), |set, format| {
            set.union(match format {
                mln_runtime::DepthStencilFormat::Depth24Stencil8 => Self::DEPTH24_STENCIL8,
                mln_runtime::DepthStencilFormat::Depth32FloatStencil8 => Self::DEPTH32_FLOAT_STENCIL8,
            })
        })
    }
}

/// What `device` can do.
pub(crate) fn capabilities(device: &Device) -> GpuDeviceCapabilities {
    let backend = device.backend();
    let offscreen = if cfg!(target_family = "wasm") {
        if backend == BackendType::OpenGL {
            RenderTargetKinds::WEB_CANVAS.union(RenderTargetKinds::OFFSCREEN)
        } else {
            RenderTargetKinds::WEB_CANVAS
        }
    } else {
        RenderTargetKinds::OFFSCREEN
    };
    let mut target_kinds = SURFACE_KINDS
        .iter()
        .filter(|(surface, _)| device.presents_to(*surface))
        .fold(offscreen, |kinds, (_, kind)| kinds.union(*kind));
    let mut sync = SyncKinds::NONE;
    #[cfg(backend_vulkan)]
    if let Device::Vulkan(vulkan) = device {
        if vulkan.presents() {
            target_kinds.insert(RenderTargetKinds::VULKAN_SURFACE);
        }
        target_kinds.insert(RenderTargetKinds::VULKAN_BORROWED_TEXTURES);
        let plan = vulkan.sync_kinds();
        sync = plan.producer.union(plan.consumer);
    }
    #[cfg(backend_gl)]
    if let Device::Gl(gl) = device
        && gl.is_host()
    {
        target_kinds.insert(RenderTargetKinds::OPEN_GL_SURFACE.union(RenderTargetKinds::OPEN_GL_BORROWED_TEXTURES));
        let plan = mln_gl::BorrowedTextures::sync_kinds();
        sync = plan.producer.union(plan.consumer);
    }
    #[cfg(all(target_family = "wasm", feature = "gl"))]
    if device.is_wrapped_web_gl() {
        target_kinds.insert(RenderTargetKinds::WEB_GL_BORROWED_TEXTURES);
        let plan = mln_gl::BorrowedTextures::sync_kinds();
        sync = plan.producer.union(plan.consumer);
    }
    #[cfg(backend_d3d12)]
    if let Device::D3d12(_) = device {
        target_kinds.insert(RenderTargetKinds::D3D12_BORROWED_TEXTURES.union(RenderTargetKinds::D3D12_COMPOSITION));
        let plan = mln_d3d12::BorrowedTextures::sync_kinds();
        sync = plan.producer.union(plan.consumer);
    }
    #[cfg(backend_metal)]
    if let Device::Metal(metal) = device {
        target_kinds.insert(RenderTargetKinds::METAL_BORROWED_TEXTURES);
        let plan = mln_mtl::BorrowedTextures::sync_kinds(metal);
        sync = plan.producer.union(plan.consumer);
    }
    let exports = device.export_kinds();
    if !exports.is_empty() {
        target_kinds.insert(RenderTargetKinds::EXPORTED_RING);
        let plan = device.export_sync_kinds();
        sync = sync.union(plan.producer).union(plan.consumer);
    }
    GpuDeviceCapabilities {
        backend: backend.into(),
        target_kinds,
        export_kinds: exports.into(),
        sync_kinds: sync.into(),
        depth_stencil_formats: device.depth_stencil_formats().into(),
        depth_export_kinds: device.depth_export_kinds().into(),
    }
}

/// The Vulkan objects of `device`.
pub(crate) fn vulkan_context(device: &Device) -> Result<VulkanDeviceContext, Error> {
    match device {
        #[cfg(backend_vulkan)]
        Device::Vulkan(vulkan) => {
            use mln_vulkan::ash::vk::Handle as _;
            let raw = vulkan.raw();
            let pointer = |raw: u64, name: &str| {
                NativePointer::new(raw as *mut core::ffi::c_void)
                    .ok_or_else(|| Error::failed(format!("the device has no {name}")))
            };
            let context = crate::api::gpu_device::VulkanContextDescriptor {
                instance: pointer(raw.instance.as_raw(), "instance")?,
                physical_device: pointer(raw.physical_device.as_raw(), "physical device")?,
                device: pointer(raw.device.as_raw(), "device")?,
                graphics_queue: pointer(raw.queue.as_raw(), "graphics queue")?,
                graphics_queue_family_index: raw.queue_family_index,
                get_instance_proc_addr: NativePointer::new(raw.get_instance_proc_addr as *mut core::ffi::c_void),
                get_device_proc_addr: NativePointer::new(raw.get_device_proc_addr as *mut core::ffi::c_void),
            };
            Ok(VulkanDeviceContext { context })
        }
        _ => Err(Error::new(ErrorKind::Unsupported, "the device doesn't render with Vulkan")),
    }
}

/// The D3D12 device and direct command queue of `device`.
pub(crate) fn d3d12_context(device: &Device) -> Result<D3d12DeviceContext, Error> {
    match device {
        #[cfg(backend_d3d12)]
        Device::D3d12(d3d12) => {
            use mln_d3d12::windows::core::Interface as _;
            let pointer = |raw, name: &str| {
                NativePointer::new(raw).ok_or_else(|| Error::failed(format!("the device has no {name}")))
            };
            Ok(D3d12DeviceContext {
                device: pointer(d3d12.device().as_raw(), "device")?,
                command_queue: pointer(d3d12.queue().as_raw(), "command queue")?,
            })
        }
        _ => Err(Error::new(ErrorKind::Unsupported, "the device doesn't render with D3D12")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_supported_backends_name_each_backend_once() {
        let backends = supported_backends();
        assert_eq!(backends.iter().count(), BACKENDS.len());
        assert_eq!(backends.contains(RenderBackend::Metal), cfg!(backend_metal));
    }

    #[test]
    fn each_platform_has_one_open_gl_context_provider() {
        let expected = if cfg!(all(backend_gl, windows)) {
            OpenGlContextProviders::WGL
        } else if cfg!(all(backend_gl, unix)) {
            OpenGlContextProviders::EGL
        } else {
            OpenGlContextProviders::NONE
        };
        assert_eq!(open_gl_context_providers(), expected);
    }

    #[test]
    fn options_name_the_gpu_at_most_once_by_an_id_of_its_length() {
        let options = |index, uuid: &[u8], luid: &[u8]| GpuDeviceOptions {
            adapter_index: index,
            adapter_uuid: uuid.to_vec(),
            adapter_luid: luid.to_vec(),
            ..GpuDeviceOptions::default()
        };
        let uuid = [7u8; 16];
        assert_eq!(adapter(&options(None, &uuid, &[])).unwrap(), Some(Adapter::Uuid(uuid)));
        assert_eq!(adapter(&options(Some(2), &[], &[])).unwrap(), Some(Adapter::Index(2)));
        assert_eq!(adapter(&options(None, &[], &[])).unwrap(), None);
        for invalid in [options(None, &[], &uuid[..7]), options(Some(0), &uuid, &[]), options(None, &uuid[..8], &[])] {
            assert_eq!(adapter(&invalid).unwrap_err().kind, ErrorKind::InvalidArgument);
        }
    }

    #[test]
    fn open_gl_options_need_an_open_gl_device() {
        let options = |client_api, single_context| GpuDeviceOptions {
            open_gl_client_api: client_api,
            open_gl_single_context: single_context,
            ..GpuDeviceOptions::default()
        };
        let check = |options: &GpuDeviceOptions, backend| check_open_gl_options(options, backend).map_err(|e| e.kind);
        assert_eq!(check(&options(Some(OpenGlClientApi::Gles), Some(false)), BackendType::OpenGL), Ok(()));
        assert_eq!(check(&options(None, None), BackendType::Vulkan), Ok(()));
        assert_eq!(
            check(&options(Some(OpenGlClientApi::Gles), None), BackendType::Vulkan),
            Err(ErrorKind::Unsupported)
        );
        assert_eq!(check(&options(None, Some(false)), BackendType::Vulkan), Err(ErrorKind::Unsupported));
        let unspecified = options(Some(OpenGlClientApi::Unspecified), None);
        assert_eq!(create(unspecified).unwrap_err().kind, ErrorKind::InvalidArgument);
    }
}
