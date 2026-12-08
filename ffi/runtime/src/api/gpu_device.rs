//! The GPU devices that render sessions render on.

use std::sync::Arc;

use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;

use crate::api::render_target::{
    DepthStencilFormats, EglContextDescriptor, GpuExportKinds, GpuSyncKinds, OpenGlClientApi, QueueLock, RenderBackend,
    RenderTargetKinds, WebGlContextDescriptor, WglContextDescriptor,
};
#[cfg(doc)]
use crate::api::render_target::{
    GpuExportKind, GpuSyncKind, open_gl_supported_context_providers, supported_render_backends,
};
use crate::ffi;
use crate::vocab::{NativePointer, WebObject};

/// A GPU, and the backend that render sessions render on it with.
///
/// Render sessions on the device keep using it until they detach, or their
/// release finishes. The library destroys a device of its own once every
/// handle of it is released and no session uses it, so destroy the objects
/// that you created with its context, such as Vulkan images, before then. A
/// device that wraps yours lets go of its queue lock then.
#[ffi::object]
#[derive(Clone)]
pub struct GpuDevice(Arc<mln_runtime::Device>);

/// Options for [`GpuDevice::create`].
///
/// Name the GPU by at most one of [`adapter_index`](Self::adapter_index),
/// [`adapter_uuid`](Self::adapter_uuid), and
/// [`adapter_luid`](Self::adapter_luid). Without one, the device prefers a
/// discrete GPU. An OpenGL device takes none of them: it renders on the GPU
/// that the platform picks.
#[ffi::options]
#[derive(Default)]
pub struct GpuDeviceOptions {
    /// The backend that the device renders with. By default, the platform's
    /// own: Metal on Apple platforms, Vulkan elsewhere, then D3D12 on Windows,
    /// or OpenGL where the system has neither, and in a browser the build's
    /// one backend: WebGPU or OpenGL (WebGL2).
    #[ffi(bit = 0)]
    pub backend: Option<RenderBackend>,
    /// The GPU to use, as an index into the backend's list of GPUs. OpenGL's
    /// list holds one GPU: the one that its display renders on.
    #[ffi(bit = 1)]
    pub adapter_index: Option<u32>,
    /// The 16-byte UUID of the GPU to use, or empty for none: Vulkan's
    /// `VkPhysicalDeviceIDProperties.deviceUUID`. Only a Vulkan device takes
    /// one.
    pub adapter_uuid: Vec<u8>,
    /// The 8-byte LUID of the GPU to use, or empty for none: on Windows, its
    /// DXGI adapter LUID, which Vulkan reports as
    /// `VkPhysicalDeviceIDProperties.deviceLUID` and D3D12 as
    /// `ID3D12Device::GetAdapterLuid`. Only a Vulkan or D3D12 device takes
    /// one.
    pub adapter_luid: Vec<u8>,
    /// The OpenGL API that an OpenGL device renders with. An EGL device
    /// defaults to [`OpenGlClientApi::Gles`], and takes
    /// [`OpenGlClientApi::Gl`] too on Linux and FreeBSD. A WGL device takes
    /// only [`OpenGlClientApi::Gl`], its default, and a WebGL device only
    /// [`OpenGlClientApi::Gles`], its default.
    #[ffi(bit = 2)]
    pub open_gl_client_api: Option<OpenGlClientApi>,
    /// Whether the sessions of an EGL device take turns in one OpenGL
    /// context instead of having one each.
    #[ffi(bit = 3)]
    pub open_gl_single_context: Option<bool>,
    /// Your lock on a Vulkan device's queue, when you submit to the queue
    /// that [`GpuDevice::get_vulkan_context`] reports. Only a Vulkan device
    /// takes one.
    pub queue_lock: Option<QueueLock>,
}

/// Your Vulkan instance, device, and graphics queue, as a
/// [Vulkan device descriptor](VulkanDeviceDescriptor) takes them and
/// [`GpuDevice::get_vulkan_context`] reports them.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VulkanContextDescriptor {
    /// A `VkInstance`.
    pub instance: NativePointer,
    /// A `VkPhysicalDevice`.
    pub physical_device: NativePointer,
    /// A `VkDevice`.
    pub device: NativePointer,
    /// A `VkQueue` from
    /// [`graphics_queue_family_index`](Self::graphics_queue_family_index) that
    /// supports graphics. If you submit to it too, give the device your
    /// [`QueueLock`].
    pub graphics_queue: NativePointer,
    pub graphics_queue_family_index: u32,
    /// Your `vkGetInstanceProcAddr`, or none to use the Vulkan loader's.
    pub get_instance_proc_addr: Option<NativePointer>,
    /// Your `vkGetDeviceProcAddr`, or none to look it up from the instance.
    pub get_device_proc_addr: Option<NativePointer>,
}

/// Your Vulkan device and queue, for [`GpuDevice::wrap`].
///
/// The device must have the extensions that its sessions use enabled:
/// `VK_KHR_swapchain` for windows and Vulkan surfaces,
/// `VK_KHR_external_semaphore_fd` for [`GpuSyncKind::SyncFd`],
/// `VK_KHR_external_memory_fd` for [`GpuExportKind::OpaqueFd`], and that with
/// `VK_EXT_external_memory_dma_buf` and `VK_EXT_image_drm_format_modifier` for
/// [`GpuExportKind::DmaBuf`]. List the ones you enabled in
/// [`enabled_extensions`](Self::enabled_extensions). When the GPU supports
/// timeline semaphores, also enable the `timelineSemaphore` feature, of Vulkan
/// 1.2 or `VK_KHR_timeline_semaphore`: the device offers
/// [`GpuSyncKind::VulkanTimelineSemaphore`] wherever the GPU supports it.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VulkanDeviceDescriptor {
    pub context: VulkanContextDescriptor,
    /// The names of the device extensions that you enabled on the context's
    /// device, such as `VK_KHR_external_semaphore_fd`. Vulkan offers no way
    /// to ask a device which extensions it has, so the device offers the
    /// export kinds and [`GpuSyncKind::SyncFd`] only when the extensions that
    /// they need are listed here, and none of them when the list is empty.
    pub enabled_extensions: Vec<String>,
}

/// Your Metal device and command queue, for [`GpuDevice::wrap`].
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MetalDeviceDescriptor {
    /// Your `MTLDevice`.
    pub device: NativePointer,
    /// Your `MTLCommandQueue` on `device`, or none for a queue of the
    /// library's. With your queue, borrowed and exported rings can use
    /// [`GpuSyncKind::QueueOrder`].
    pub command_queue: Option<NativePointer>,
}

/// Your D3D12 device and direct command queue, for [`GpuDevice::wrap`].
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct D3d12DeviceDescriptor {
    /// Your `ID3D12Device`.
    pub device: NativePointer,
    /// Your `ID3D12CommandQueue` of `D3D12_COMMAND_LIST_TYPE_DIRECT` on
    /// `device`, which sessions on the device submit to. Submit your reads of
    /// a borrowed or exported ring's textures to it for
    /// [`GpuSyncKind::QueueOrder`].
    pub command_queue: NativePointer,
}

/// Your WebGPU device, for [`GpuDevice::wrap`].
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebGpuContextDescriptor {
    /// Your `GPUDevice`. Sessions submit to its `queue`.
    pub device: WebObject,
}

/// Your GPU device or graphics context, for [`GpuDevice::wrap`]: one kind of
/// device, and its descriptor.
#[ffi::union(sized, c_kind = "gpu_device_kind")]
#[derive(Clone, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum GpuDeviceDescriptor {
    /// Your Vulkan device and graphics queue.
    #[ffi(platforms(android, freebsd, linux, macos, ohos, windows))]
    Vulkan(VulkanDeviceDescriptor) = 1,
    /// Your Metal device and optional command queue.
    #[ffi(platforms(ios, macos, tvos, visionos))]
    Metal(MetalDeviceDescriptor) = 2,
    /// Your D3D12 device and direct command queue.
    #[ffi(platforms(windows))]
    D3d12(D3d12DeviceDescriptor) = 3,
    /// Your WGL context, which each session's context shares objects with.
    #[ffi(platforms(windows))]
    Wgl(WglContextDescriptor) = 4,
    /// Your EGL context, which each session's context shares objects with.
    #[ffi(platforms(android, freebsd, linux, macos, ohos))]
    Egl(EglContextDescriptor) = 5,
    /// Your WebGL2 context.
    #[ffi(platforms(web))]
    WebGl(WebGlContextDescriptor) = 6,
    /// Your WebGPU device.
    #[ffi(platforms(web))]
    WebGpu(WebGpuContextDescriptor) = 7,
}

/// Options for [`GpuDevice::wrap`].
#[ffi::options]
#[derive(Default)]
pub struct GpuDeviceWrapOptions {
    /// Your lock on a Vulkan context's graphics queue, when you submit to it
    /// yourself. Only a Vulkan device takes one.
    pub queue_lock: Option<QueueLock>,
}

/// The Vulkan objects of a device, as [`GpuDevice::get_vulkan_context`]
/// reports them.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VulkanDeviceContext {
    pub context: VulkanContextDescriptor,
}

/// The D3D12 objects of a device, as [`GpuDevice::get_d3d12_context`]
/// reports them.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct D3d12DeviceContext {
    /// The `ID3D12Device`.
    pub device: NativePointer,
    /// The `ID3D12CommandQueue` of `D3D12_COMMAND_LIST_TYPE_DIRECT`, which
    /// sessions on the device submit to.
    pub command_queue: NativePointer,
}

/// What a GPU device can do.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuDeviceCapabilities {
    pub backend: RenderBackend,
    /// The kinds of render target that sessions on the device render to.
    pub target_kinds: RenderTargetKinds,
    /// The ways that the device can share the textures of an exported ring.
    /// A kind is here only once the device has exported a texture of it, so
    /// a driver that offers an extension but can't allocate the memory
    /// reports no kind of it.
    pub export_kinds: GpuExportKinds,
    /// The kinds of GPU sync that the device can signal and wait on.
    pub sync_kinds: GpuSyncKinds,
    /// The formats of the depth textures that a borrowed ring takes.
    pub depth_stencil_formats: DepthStencilFormats,
    /// The kinds of [`export_kinds`](Self::export_kinds) whose rings also share
    /// each frame's depth texture, when the session keeps it. An IOSurface or a
    /// dmabuf holds no depth format, so only [`GpuExportKind::OpaqueFd`] can be
    /// here.
    pub depth_export_kinds: GpuExportKinds,
}

#[ffi::export]
impl GpuDevice {
    /// Creates a GPU device that the library owns, for render sessions to
    /// share.
    ///
    /// The sessions on a device share its GPU and queue: one `VkDevice` and
    /// queue, one `MTLDevice` and command queue, or one OpenGL share group. A
    /// map's attach creates a device of its own when it gets none. Create one
    /// to share it among the sessions of many maps, or to pick the backend
    /// or the GPU. A Vulkan device enables the presentation, timeline
    /// semaphore, external memory, and external semaphore extensions that
    /// its GPU offers.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the options name the GPU more
    ///   than once, or an adapter UUID or LUID of the wrong length, or
    ///   [`OpenGlClientApi::Unspecified`].
    /// - [`ErrorKind::Unsupported`] when this build or platform lacks the
    ///   backend, when the device can't render with the OpenGL client API,
    ///   when the options name a GPU that the backend can't select (an
    ///   OpenGL device takes no adapter index, UUID, or LUID, only a Vulkan
    ///   device takes an adapter UUID, and only a Vulkan or D3D12 device an
    ///   adapter LUID), when a device that doesn't render with OpenGL gets
    ///   OpenGL options, when a device that doesn't render with Vulkan gets
    ///   a queue lock, or in a browser for every backend: WebGPU makes
    ///   devices asynchronously, and a WebGL2 context needs a canvas. Attach
    ///   without a device, which the session makes itself, or wrap your
    ///   WebGL2 context.
    /// - [`ErrorKind::NotFound`] when no GPU matches the adapter index, UUID,
    ///   or LUID.
    /// - [`ErrorKind::Failed`] when the platform can't create the
    ///   device.
    pub fn create(options: GpuDeviceOptions) -> Result<Self, Error> {
        crate::gpu_device::create(options).map(Self::new)
    }

    /// Wraps your GPU device or graphics context, so that sessions render on
    /// it.
    ///
    /// For Vulkan, sessions render into your images, present to your
    /// surfaces, and submit to your queue, under your queue lock when you give
    /// one; sessions of several devices that wrap one queue never submit to it
    /// at once. For Metal and D3D12, sessions render into your textures and
    /// submit to your queue. For WGL and EGL, each session makes a context of
    /// its own that shares objects with yours, so that it can render into your
    /// textures and present to your surfaces. WebGL has no share groups: its
    /// sessions render in your context into a borrowed ring of your
    /// `WebGLTexture`s, or present to a web canvas target whose canvas is the
    /// context's own, and take turns in the context; the library resets the
    /// context's state that it tracks at the start of each frame, and leaves it
    /// undefined after.
    ///
    /// A Metal or D3D12 device retains or references the objects that the
    /// descriptor names until every session on it ends and the device is
    /// released. For Vulkan, WGL, EGL, and WebGL, keep the objects that the
    /// descriptor names alive until every session on the device detaches or
    /// is released, or is abandoned, and the device is released.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when an extension's name holds a NUL, a
    ///   D3D12 device or command queue isn't of its interface, or a WebGL
    ///   context names no `WebGL2RenderingContext`.
    /// - [`ErrorKind::Unsupported`] when this build or platform lacks the
    ///   descriptor's backend or OpenGL context provider
    ///   ([`supported_render_backends`],
    ///   [`open_gl_supported_context_providers`]), when a D3D12 device runs no
    ///   shader model 6.0, when its command queue isn't a direct queue of the
    ///   device, when the library can't load DXC (`dxcompiler.dll`) to compile
    ///   D3D12 shaders, or for [`GpuDeviceDescriptor::WebGpu`] in every build:
    ///   the library's WebGPU can't wrap a `GPUDevice` yet
    ///   (<https://github.com/maplibre/mln-rs/issues/263>). Attach a web
    ///   canvas target without a device, and the session asks the browser for
    ///   one; or when the options give a device other than a Vulkan device a
    ///   queue lock.
    /// - [`ErrorKind::Failed`] when the library can't load a Vulkan device's
    ///   functions, or the platform rejects an OpenGL context.
    pub fn wrap(descriptor: GpuDeviceDescriptor, options: GpuDeviceWrapOptions) -> Result<Self, Error> {
        crate::gpu_device::wrap(descriptor, options).map(Self::new)
    }

    /// Reads what the device can do.
    ///
    /// Check [`export_kinds`](GpuDeviceCapabilities::export_kinds) before you
    /// attach an exported ring, to choose between the ring and a way of your
    /// own to show the map.
    #[must_use]
    pub fn get_capabilities(&self) -> GpuDeviceCapabilities {
        crate::gpu_device::capabilities(&self.0)
    }

    /// Gets the Vulkan instance, device, and graphics queue of a Vulkan
    /// device.
    ///
    /// Use them to make the images of a borrowed ring, or a surface, that
    /// sessions on the device render to. The sessions on the device share its
    /// graphics queue. To submit to the queue yourself, create the device
    /// with a [queue lock](GpuDeviceOptions::queue_lock). The objects stay
    /// valid until the device is released.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the device doesn't render with
    ///   Vulkan.
    #[ffi(platforms(android, freebsd, linux, macos, ohos, windows), c_result = "result")]
    pub fn get_vulkan_context(&self) -> Result<VulkanDeviceContext, Error> {
        crate::gpu_device::vulkan_context(&self.0)
    }

    /// Gets the D3D12 device and direct command queue of a D3D12 device.
    ///
    /// Use them to make the textures of a borrowed ring that sessions on the
    /// device render into, and to submit your reads of them, which the queue
    /// orders after the frames submitted before them. The objects stay valid
    /// until the device is released: add a reference of your own to keep one
    /// longer.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the device doesn't render with D3D12.
    #[ffi(platforms(windows), c_result = "result")]
    pub fn get_d3d12_context(&self) -> Result<D3d12DeviceContext, Error> {
        crate::gpu_device::d3d12_context(&self.0)
    }
}

impl GpuDevice {
    /// The device of `device`, for adapter code that makes devices outside
    /// the binding surface.
    #[must_use]
    pub fn new(device: mln_runtime::Device) -> Self {
        Self(Arc::new(device))
    }

    /// The wrapped device of mln-rs's Rust API, for adapter code outside the
    /// binding surface.
    #[must_use]
    pub fn inner(&self) -> &mln_runtime::Device {
        &self.0
    }
}

impl std::fmt::Debug for GpuDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("GpuDevice").field(&self.0.backend()).finish()
    }
}
