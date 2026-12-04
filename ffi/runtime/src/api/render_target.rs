//! The targets that render sessions render into, and the options,
//! capabilities, graphics contexts, and GPU synchronization that they share.

use crate::api::map::LogicalSize;
use crate::ffi;
use crate::vocab::{NativeId, NativePointer, WebObject};

/// A Vulkan non-dispatchable handle, such as a `VkImage`, as an integer.
#[ffi::newtype]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct VulkanNonDispatchableHandle(pub u64);

/// A way to share a texture's memory with another API or process.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum GpuExportKind {
    /// The texture isn't shared.
    None = 0,
    /// An `IOSurfaceRef`.
    IoSurface = 1,
    /// A Linux dmabuf, as file descriptors with a DRM format and modifier.
    DmaBuf = 2,
    /// An `AHardwareBuffer*`.
    AndroidHardwareBuffer = 3,
    /// A DXGI shared texture's NT handle.
    DxgiSharedHandle = 4,
    /// A Vulkan or OpenGL opaque memory file descriptor.
    OpaqueFd = 5,
}

/// A set of ways to share a texture's memory.
#[ffi::flags(of = GpuExportKind, offset = 1)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GpuExportKinds(u32);

/// What a render session renders into: one kind of target, and its
/// descriptor.
///
/// Every target has a size in logical pixels, which sets the map's size. The
/// session renders it at the map's scale factor. A borrowed or exported ring
/// hands each frame to you: acquire it with `mln_render_session_acquire_frame()`,
/// and release it with your GPU's synchronization once you have read it.
///
/// The session uses the objects that the descriptor names until a replacement
/// or release of the target completes, a detach or release of the session
/// completes, or an abandon of it returns, except as a kind's descriptor says.
/// A window target presents without waiting for the display, so demand at most
/// one frame per display refresh.
#[ffi::union]
#[derive(Clone, Debug, PartialEq)]
#[repr(u32)]
pub enum RenderTarget {
    /// An image that the session allocates, and that you read back.
    Offscreen(OffscreenTarget) = 1,
    /// A `CAMetalLayer`.
    #[ffi(platforms(ios, macos, tvos, visionos))]
    MetalLayer(MetalLayerTarget) = 2,
    /// A Win32 window.
    #[ffi(platforms(windows))]
    Win32Window(Win32WindowTarget) = 3,
    /// An X11 window, through Xlib.
    #[ffi(platforms(freebsd, linux))]
    XlibWindow(XlibWindowTarget) = 4,
    /// A Wayland surface.
    #[ffi(platforms(freebsd, linux))]
    WaylandSurface(WaylandSurfaceTarget) = 5,
    /// An Android `ANativeWindow`.
    #[ffi(platforms(android))]
    AndroidWindow(AndroidWindowTarget) = 6,
    /// An OpenHarmony `OHNativeWindow`.
    #[ffi(platforms(ohos))]
    OhosWindow(OhosWindowTarget) = 7,
    /// A `VkSurfaceKHR` on the instance of a Vulkan device.
    #[ffi(platforms(android, freebsd, linux, macos, ohos, windows))]
    VulkanSurface(VulkanSurfaceTarget) = 10,
    /// An `EGLSurface` or `HDC` for the context that an OpenGL device wraps.
    OpenGlSurface(OpenGlSurfaceTarget) = 11,
    /// A ring of your Metal textures.
    #[ffi(platforms(ios, macos, tvos, visionos))]
    MetalBorrowedTextures(MetalBorrowedTexturesTarget) = 12,
    /// A ring of your Vulkan images.
    #[ffi(platforms(android, freebsd, linux, macos, ohos, windows))]
    VulkanBorrowedTextures(VulkanBorrowedTexturesTarget) = 13,
    /// A ring of your OpenGL textures.
    OpenGlBorrowedTextures(OpenGlBorrowedTexturesTarget) = 14,
    /// A ring of your WebGPU textures.
    #[ffi(platforms(web))]
    WebGpuBorrowedTextures(WebGpuBorrowedTexturesTarget) = 15,
    /// A ring of textures that the session allocates and shares with you.
    ExportedRing(ExportedRingTarget) = 16,
    /// A canvas to present to, with the device's backend.
    #[ffi(platforms(web))]
    WebCanvas(WebCanvasTarget) = 17,
    /// A ring of your D3D12 textures.
    #[ffi(platforms(windows))]
    D3d12BorrowedTextures(D3d12BorrowedTexturesTarget) = 18,
    /// A DirectComposition visual or XAML `SwapChainPanel` that shows a D3D12
    /// swap chain.
    #[ffi(platforms(windows))]
    D3d12Composition(D3d12CompositionTarget) = 19,
    /// A ring of your WebGL2 textures.
    #[ffi(platforms(web))]
    WebGlBorrowedTextures(WebGlBorrowedTexturesTarget) = 20,
}

/// An image that the session allocates, renders at the map's scale factor, and
/// reads back with `mln_render_session_read_texture()`.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OffscreenTarget {
    pub logical_size: LogicalSize,
}

/// A `CAMetalLayer` to present to.
///
/// The session sets the layer's device, pixel format, and drawable size.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MetalLayerTarget {
    pub logical_size: LogicalSize,
    /// Your `CAMetalLayer*`.
    pub layer: NativePointer,
}

/// A Win32 window to present to.
///
/// On an OpenGL device, the session sets the window's pixel format, so don't
/// set one yourself. While the window is minimized, frame demands finish with
/// `MLN_RENDER_RESULT_TARGET_NOT_READY`.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Win32WindowTarget {
    pub logical_size: LogicalSize,
    /// Your `HWND`.
    pub window: NativePointer,
}

/// An X11 window to present to, through Xlib.
///
/// Keep the display connected until the session's detach completes.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XlibWindowTarget {
    pub logical_size: LogicalSize,
    /// Your `Display*`.
    pub display: NativePointer,
    /// Your `Window`, on `display`.
    pub window: NativeId<u64>,
}

/// A Wayland surface to present to.
///
/// Keep the display connected until the session's detach completes. On an
/// OpenGL device, if you also use EGL on the display, initialize it before you
/// attach.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaylandSurfaceTarget {
    pub logical_size: LogicalSize,
    /// Your `wl_display*`.
    pub display: NativePointer,
    /// Your `wl_surface*`, on `display`.
    pub surface: NativePointer,
}

/// An Android window to present to.
///
/// The session takes its own reference to the window, so you can release yours
/// once the call returns. When the platform destroys the window, such as in
/// `SurfaceHolder.Callback.surfaceDestroyed`, release the target with
/// `mln_render_session_release_target()`, or give the session another window
/// with `mln_render_session_set_target()`, without waiting for that to complete.
/// A frame to the destroyed window finishes with
/// `MLN_RENDER_RESULT_TARGET_NOT_READY`, or with `MLN_RENDER_RESULT_RENDERED` if
/// the window went away while the frame was presenting.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AndroidWindowTarget {
    pub logical_size: LogicalSize,
    /// Your `ANativeWindow*`.
    pub window: NativePointer,
}

/// An OpenHarmony window to present to.
///
/// The session takes its own reference to the window, so you can release yours
/// once the call returns. When the platform destroys the window, such as in an
/// `XComponent`'s `onSurfaceDestroyed` callback, release the target or give
/// the session another window without waiting, as for an Android window.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OhosWindowTarget {
    pub logical_size: LogicalSize,
    /// Your `OHNativeWindow*`.
    pub window: NativePointer,
}

/// A canvas to present to.
///
/// The session makes the canvas's "webgpu" or "webgl2" context with the
/// device's backend, and sets the canvas's size to `logical_size` at the map's
/// scale factor. Attached without a device, it renders with the build's
/// backend: a WebGPU build asks the browser for a device, and attaches once it
/// has one. For an OpenGL device that wraps your WebGL2 context, the canvas must
/// be the context's own.
///
/// When the browser loses a WebGPU session's device, the session fails with
/// `MLN_STATUS_TARGET_LOST`, and once you release it, you can attach a new session
/// to the canvas. After Chromium's GPU process restarts, though, an
/// `OffscreenCanvas` in a Web Worker shows no new frames, and the worker gets no
/// more animation frames: the page has to load again.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebCanvasTarget {
    pub logical_size: LogicalSize,
    /// An `OffscreenCanvas`, such as one from
    /// `HTMLCanvasElement.transferControlToOffscreen()` that you posted to the
    /// library's Web Worker, or an `HTMLCanvasElement` when the library runs on
    /// the page's thread.
    pub canvas: WebObject,
    /// For a WebGPU device, the `GPUTextureFormat` to configure the canvas with,
    /// such as `bgra8unorm`. None for a format that the device's adapter
    /// prefers.
    pub format: Option<String>,
}

/// Your Vulkan surface to present to.
///
/// Make it with the instance of the Vulkan device that you attach on. The
/// device's queue family must support presenting to the surface. The session
/// creates the swapchain, and destroys it but not the surface.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VulkanSurfaceTarget {
    pub logical_size: LogicalSize,
    /// Your `VkSurfaceKHR`.
    pub surface: VulkanNonDispatchableHandle,
}

/// Your OpenGL surface to present to, with the context that
/// `mln_gpu_device_wrap_open_gl()` wrapped.
///
/// The session makes its context current on the surface for each frame, and
/// swaps the surface's buffers to present.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenGlSurfaceTarget {
    pub logical_size: LogicalSize,
    /// Your `EGLSurface` on the context's display, with its config, or your `HDC`
    /// with the context's pixel format.
    pub surface: NativePointer,
}

/// A Metal texture of a borrowed ring.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MetalBorrowedTexture {
    /// Your `MTLTexture`.
    pub texture: NativePointer,
}

/// A ring of your Metal textures to render into, on the Metal device that you
/// attach on.
///
/// `physical_width` and `physical_height` give the textures' size in pixels,
/// which is usually `logical_size` times the map's scale factor. The textures
/// must all have that size, the device's `MTLDevice`, one pixel format, one
/// sample, and `MTLTextureUsageRenderTarget`. The ring holds up to
/// `MLN_TEXTURE_RING_MAX_DEPTH` distinct textures.
///
/// Give the ring `depth_textures` to draw into each frame depth-tested against
/// the map, as `mln_frame_projection` says: one for each of `textures`, at the
/// same index, or none. Each frame clears the one at its slot, renders the
/// map's depth and stencil into it, and stores them. They must have the size of
/// `textures`, one pixel format of
/// `mln_gpu_device_capabilities.depth_stencil_formats`, one sample,
/// `MTLTextureUsageRenderTarget`, and a storage mode other than
/// `MTLStorageModeMemoryless`.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetalBorrowedTexturesTarget {
    pub logical_size: LogicalSize,
    pub physical_width: u32,
    pub physical_height: u32,
    pub textures: Vec<MetalBorrowedTexture>,
    pub depth_textures: Vec<MetalBorrowedTexture>,
}

/// A Vulkan image of a borrowed ring.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VulkanBorrowedTexture {
    /// Your `VkImage`.
    pub image: VulkanNonDispatchableHandle,
    /// A 2D `VkImageView` of `image` with one mip level and one layer.
    pub image_view: VulkanNonDispatchableHandle,
}

/// The queue family that a borrowed image goes to after each frame.
///
/// With [`VulkanImageOwner::External`] or [`VulkanImageOwner::Foreign`],
/// acquire the image on your side before you read it. You don't need to release
/// it back.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum VulkanImageOwner {
    /// The image stays with the queue family of the device's queue.
    GraphicsQueue = 0,
    /// Each frame releases the image to `VK_QUEUE_FAMILY_EXTERNAL`.
    External = 1,
    /// Each frame releases the image to `VK_QUEUE_FAMILY_FOREIGN_EXT`.
    Foreign = 2,
}

/// A ring of your Vulkan images to render into, on the Vulkan device that you
/// attach on.
///
/// `physical_width` and `physical_height` give the images' size in pixels,
/// which is usually `logical_size` times the map's scale factor. Each image must
/// have that size, `format`, and `VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT`, and
/// belong to the device's `VkDevice`. The ring holds up to
/// `MLN_TEXTURE_RING_MAX_DEPTH` distinct images.
///
/// Give the ring `depth_textures` to draw into each frame depth-tested against
/// the map, as `mln_frame_projection` says: one for each of `textures`, at the
/// same index, or none. Each frame clears the one at its slot, renders the
/// map's depth and stencil into it, stores them, and leaves it in
/// `depth_final_layout`, with `owner` as for the color image. They must have the
/// size of `textures`, `depth_format`, one sample, and
/// `VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT`, and their views both the
/// depth and the stencil aspect.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VulkanBorrowedTexturesTarget {
    pub logical_size: LogicalSize,
    pub physical_width: u32,
    pub physical_height: u32,
    pub textures: Vec<VulkanBorrowedTexture>,
    /// The images' `VkFormat`.
    pub format: u32,
    /// The `VkImageLayout` that each frame leaves its image in.
    pub final_layout: u32,
    pub owner: VulkanImageOwner,
    pub depth_textures: Vec<VulkanBorrowedTexture>,
    /// The depth images' `VkFormat`, of
    /// `mln_gpu_device_capabilities.depth_stencil_formats`.
    pub depth_format: u32,
    /// The `VkImageLayout` that each frame leaves its depth image in.
    pub depth_final_layout: u32,
}

/// An OpenGL texture of a borrowed ring.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenGlBorrowedTexture {
    /// Your texture name.
    pub texture: NativeId<u32>,
}

/// A ring of your OpenGL textures to render into, on an OpenGL device that
/// `mln_gpu_device_wrap_open_gl()` made from your context.
///
/// `physical_width` and `physical_height` give the textures' size in pixels,
/// which is usually `logical_size` times the map's scale factor. Each texture
/// must be in your context's share group, with RGBA8 storage of that size. The
/// ring holds up to `MLN_TEXTURE_RING_MAX_DEPTH` distinct textures.
///
/// Give the ring `depth_textures` to draw into each frame depth-tested against
/// the map, as `mln_frame_projection` says: one for each of `textures`, at the
/// same index, or none. Each frame clears the one at its slot, and renders the
/// map's depth and stencil into it. They must be `GL_TEXTURE_2D` textures in the
/// share group, with storage of the size of `textures` in a format of
/// `mln_gpu_device_capabilities.depth_stencil_formats`.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenGlBorrowedTexturesTarget {
    pub logical_size: LogicalSize,
    pub physical_width: u32,
    pub physical_height: u32,
    pub textures: Vec<OpenGlBorrowedTexture>,
    /// The textures' target. It must be `GL_TEXTURE_2D`.
    pub target: u32,
    pub depth_textures: Vec<OpenGlBorrowedTexture>,
}

/// A WebGL2 texture of a borrowed ring.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebGlBorrowedTexture {
    /// Your `WebGLTexture`.
    pub texture: WebObject,
}

/// A ring of your WebGL2 textures to render into, on an OpenGL device that
/// `mln_gpu_device_wrap_open_gl()` made from your `WebGL2RenderingContext`.
///
/// `physical_width` and `physical_height` give the textures' size in pixels,
/// which is usually `logical_size` times the map's scale factor. Each texture
/// must be a `GL_TEXTURE_2D` texture of your context with `RGBA8` storage of
/// that size. The ring holds up to `MLN_TEXTURE_RING_MAX_DEPTH` distinct
/// textures.
///
/// Give the ring `depth_textures` to draw into each frame depth-tested against
/// the map, as `mln_frame_projection` says: one for each of `textures`, at the
/// same index, or none. Each frame clears the one at its slot, and renders the
/// map's depth and stencil into it. They must be distinct `GL_TEXTURE_2D`
/// textures of your context, with storage of the size of `textures` in a format
/// of `mln_gpu_device_capabilities.depth_stencil_formats`.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebGlBorrowedTexturesTarget {
    pub logical_size: LogicalSize,
    pub physical_width: u32,
    pub physical_height: u32,
    pub textures: Vec<WebGlBorrowedTexture>,
    pub depth_textures: Vec<WebGlBorrowedTexture>,
}

/// A WebGPU texture of a borrowed ring.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebGpuBorrowedTexture {
    /// Your `GPUTexture`.
    pub texture: WebObject,
}

/// A ring of your WebGPU textures to render into, on a WebGPU device that wraps
/// yours.
///
/// `physical_width` and `physical_height` give the textures' size in pixels,
/// which is usually `logical_size` times the map's scale factor. Each texture
/// must be 2D with that size, `format`, one layer, one mip level, one sample,
/// and `GPUTextureUsage.RENDER_ATTACHMENT`. The ring holds up to
/// `MLN_TEXTURE_RING_MAX_DEPTH` distinct textures.
///
/// Give the ring `depth_textures` to draw into each frame depth-tested against
/// the map, as `mln_frame_projection` says: one for each of `textures`, at the
/// same index, or none. Each frame clears the one at its slot, renders the
/// map's depth and stencil into it, and stores them. They must be 2D with the
/// size of `textures`, `depth_format`, one layer, one mip level, one sample, and
/// `GPUTextureUsage.RENDER_ATTACHMENT`.
///
/// The ring renders on a device from `mln_gpu_device_wrap_web_gpu()`, which no
/// build has yet: an attach with it fails with `MLN_STATUS_UNSUPPORTED`.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebGpuBorrowedTexturesTarget {
    pub logical_size: LogicalSize,
    pub physical_width: u32,
    pub physical_height: u32,
    pub textures: Vec<WebGpuBorrowedTexture>,
    /// The textures' `GPUTextureFormat`, such as `rgba8unorm`.
    pub format: String,
    pub depth_textures: Vec<WebGpuBorrowedTexture>,
    /// The depth textures' `GPUTextureFormat`, of
    /// `mln_gpu_device_capabilities.depth_stencil_formats`.
    pub depth_format: Option<String>,
}

/// A D3D12 texture of a borrowed ring.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct D3d12BorrowedTexture {
    /// Your `ID3D12Resource`.
    pub resource: NativePointer,
}

/// A ring of your D3D12 textures to render into, on the D3D12 device that you
/// attach on.
///
/// `physical_width` and `physical_height` give the textures' size in pixels,
/// which is usually `logical_size` times the map's scale factor. Each texture
/// must be a 2D resource of the device with that size, one mip level, one array
/// slice, one sample, `D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET`, and one typed
/// color format that the device renders into, such as
/// `DXGI_FORMAT_R8G8B8A8_UNORM` or `DXGI_FORMAT_B8G8R8A8_UNORM`. The ring holds up
/// to `MLN_TEXTURE_RING_MAX_DEPTH` distinct textures, and references each.
///
/// Each texture is in `state` when the session has it, and each frame leaves it
/// there.
///
/// Give the ring `depth_textures` to draw into each frame depth-tested against
/// the map, as `mln_frame_projection` says: one for each of `textures`, at the
/// same index, or none. Each frame clears the one at its slot, renders the
/// map's depth and stencil into it, stores them, and leaves it in
/// `depth_state`. They must have the size of `textures`, one format of
/// `mln_gpu_device_capabilities.depth_stencil_formats`
/// (`DXGI_FORMAT_D24_UNORM_S8_UINT` or `DXGI_FORMAT_D32_FLOAT_S8X24_UINT`), one
/// sample, and `D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL`.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct D3d12BorrowedTexturesTarget {
    pub logical_size: LogicalSize,
    pub physical_width: u32,
    pub physical_height: u32,
    pub textures: Vec<D3d12BorrowedTexture>,
    /// The textures' `D3D12_RESOURCE_STATES`.
    pub state: u32,
    pub depth_textures: Vec<D3d12BorrowedTexture>,
    /// The depth textures' `D3D12_RESOURCE_STATES`.
    pub depth_state: u32,
}

/// What shows a D3D12 composition swap chain.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum D3d12CompositionKind {
    /// An `IDCompositionVisual`, whose content the session sets to its swap
    /// chain.
    Visual = 1,
    /// A XAML `SwapChainPanel`'s `ISwapChainPanelNative`, of WinUI or UWP, whose
    /// swap chain the session sets.
    SwapChainPanel = 2,
}

/// A composition swap chain to present to, which your DirectComposition visual
/// or XAML `SwapChainPanel` shows.
///
/// The session renders on D3D12: on the D3D12 device that you attach on, or on
/// one that it makes without a device. It makes a flip-model swap chain for
/// composition of `logical_size` at the map's scale factor, with premultiplied
/// alpha, and sets it as the visual's content or the panel's swap chain. Commit
/// your DirectComposition device once the attach completes. A panel takes its
/// swap chain only on its UI thread: attach it there with
/// `MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD`, and service the session there.
/// Scale the visual or the panel to show the swap chain at the display's scale.
/// The session references `object` until a replacement or release of the target
/// completes, or the session ends.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct D3d12CompositionTarget {
    pub logical_size: LogicalSize,
    pub kind: D3d12CompositionKind,
    /// Your `IDCompositionVisual*` or `ISwapChainPanelNative*`.
    pub object: NativePointer,
}

/// A DRM format and modifier that you can import.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DmaBufFormat {
    /// A DRM fourcc code, such as `DRM_FORMAT_ABGR8888`.
    pub fourcc: u32,
    /// A DRM format modifier, such as `DRM_FORMAT_MOD_LINEAR`.
    pub modifier: u64,
}

/// A ring of textures that the session allocates on its device and shares with
/// you, in one of the ways that you can import.
///
/// Each texture has the size in pixels of `logical_size` at the map's scale
/// factor. `mln_render_session_resize()` gives the ring textures of the new size,
/// and a frame that you hold keeps its texture of the old size until you
/// release or discard it.
///
/// The ring shares its textures in the first kind of `export_kinds` that the
/// device exports, in this order, and
/// `mln_render_session_capabilities.export_kind` reports it:
///
/// - [`GpuExportKind::IoSurface`]: IOSurfaces of the pixel format
///   `kCVPixelFormatType_32BGRA`, which Metal names `MTLPixelFormatBGRA8Unorm`.
///   Get each frame's surface with `mln_acquired_frame_get_io_surface()`.
/// - [`GpuExportKind::AndroidHardwareBuffer`]: hardware buffers of the
///   format `AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM`, with the usage
///   `AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT`,
///   `AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE`, and the bits of
///   `android_hardware_buffer_usage`. Get each frame's buffer with
///   `mln_acquired_frame_get_android_hardware_buffer()`.
/// - [`GpuExportKind::DxgiSharedHandle`]: textures of the format
///   `DXGI_FORMAT_B8G8R8A8_UNORM` on the device's GPU, which bind as shader
///   resources and render targets: D3D11 textures on a Vulkan device, and
///   committed D3D12 resources in a shared heap on a D3D12 device, which each
///   frame leaves in `D3D12_RESOURCE_STATE_COMMON`. Open them on a D3D11 or D3D12
///   device of the same adapter, which you pick with
///   `mln_gpu_device_options.adapter_luid`. Get each frame's texture with
///   `mln_acquired_frame_get_dxgi_shared_texture()`, and on a D3D12 device its
///   resource with `mln_acquired_frame_get_d3d12_texture()`.
/// - [`GpuExportKind::DmaBuf`]: dmabufs of a format and modifier from
///   `dma_buf_formats`. Get each frame's buffer with
///   `mln_acquired_frame_get_dma_buf()`.
/// - [`GpuExportKind::OpaqueFd`]: the memory of Vulkan images, which only a
///   Vulkan device or an OpenGL context with `GL_EXT_memory_object_fd` on the
///   same GPU and driver imports. To pick the GPU, create the device with
///   `mln_gpu_device_options.adapter_uuid` set to your context's
///   `GL_DEVICE_UUID_EXT`. Get each frame's memory with
///   `mln_acquired_frame_get_opaque_fd()`.
///
/// `mln_gpu_device_capabilities.export_kinds` reports the kinds that a device
/// exports. Attach with `MLN_RENDER_DRIVER_CORE_WORKER`. Without a device, the
/// session renders on the first of the platform's backends whose device exports
/// one of `export_kinds`.
///
/// Each frame hands over with `MLN_GPU_SYNC_CPU_COMPLETE` or with the sync kind
/// that crosses APIs on its platform: `MLN_GPU_SYNC_METAL_SHARED_EVENT` for an
/// IOSurface, `MLN_GPU_SYNC_D3D12_FENCE` for a DXGI shared texture, and
/// `MLN_GPU_SYNC_SYNC_FD` for the others, where the device has them. For a reader
/// that waits on neither, such as a Wayland compositor without explicit
/// synchronization or Flutter's `copyPixelBuffer`, leave them out of
/// `mln_render_session_attach_options.producer_sync_kinds`, so that each frame
/// finishes before you acquire it, and release each frame only once the
/// reader is done with its texture. Give the ring 3 textures, so the session
/// can render while you hold two frames.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportedRingTarget {
    pub logical_size: LogicalSize,
    /// How many textures the ring has, from 1 to `MLN_TEXTURE_RING_MAX_DEPTH`.
    pub texture_count: u32,
    /// The ways of sharing a texture that you can import.
    pub export_kinds: GpuExportKinds,
    /// The dmabuf formats and modifiers that you import, most preferred first,
    /// such as those that `eglQueryDmaBufModifiersEXT()` reports. A ring exports
    /// dmabufs only of one of them. The library renders only `DRM_FORMAT_ABGR8888`
    /// and `DRM_FORMAT_ARGB8888`. A modifier can give a buffer more planes than its
    /// format has, such as a plane of compression metadata, and the library takes
    /// any such modifier that its GPU can render into and share. The library
    /// takes no implicit modifier: it skips `DRM_FORMAT_MOD_INVALID`, so a list of
    /// only that one gets no dmabuf.
    pub dma_buf_formats: Vec<DmaBufFormat>,
    /// More `AHARDWAREBUFFER_USAGE_*` bits that your reads of a hardware buffer
    /// need, such as `AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN`, or zero.
    pub android_hardware_buffer_usage: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_kinds_are_bits_from_their_first_kind_and_none_has_none() {
        let kinds = GpuExportKinds::from_bits(0b1_0001, "kinds").unwrap();
        assert_eq!(kinds.iter().collect::<Vec<_>>(), [GpuExportKind::IoSurface, GpuExportKind::OpaqueFd]);
        assert_eq!(GpuExportKinds::of(GpuExportKind::DmaBuf).bits(), 0b10);
        assert!(GpuExportKinds::of(GpuExportKind::None).is_empty());
        assert!(
            !GpuExportKinds::from_iter([GpuExportKind::None, GpuExportKind::IoSurface]).contains(GpuExportKind::None)
        );
        assert!(
            GpuExportKinds::from_bits(0b10_0000, "kinds").unwrap_err().message.contains("kinds has unknown bits 0x20")
        );
    }
}
