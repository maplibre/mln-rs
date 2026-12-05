//! Read the pixels and textures of the frames that a render session renders.

use mln_runtime::{ExportedImage, FrameDepth, FrameTexture, FrameTextureKind, NativeTexture};
use mln_style::bitmap::PremultipliedImage;
use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;

#[cfg(doc)]
use crate::api::gpu_device::GpuDeviceCapabilities;
#[cfg(doc)]
use crate::api::render_session::RenderSessionAttachOptions;
use crate::api::render_session::{AcquiredFrame, RenderSession};
use crate::api::render_target::VulkanNonDispatchableHandle;
#[cfg(doc)]
use crate::api::render_target::{DepthStencilFormats, GpuExportKind};
#[cfg(doc)]
use crate::api::render_target::{MetalBorrowedTexturesTarget, WebGlBorrowedTexturesTarget};
use crate::api::style::PremultipliedRgba8Image;
use crate::ffi;
use crate::vocab::{Completion, NativeId, NativePointer, WebObject};

#[ffi::export]
impl RenderSession {
    /// Reads the pixels of the last frame that the session rendered, with
    /// their rows packed.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the session's capabilities lack
    ///   readback.
    /// - [`ErrorKind::InvalidState`] when the session was detached, abandoned,
    ///   released or disposed.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidState`] when the session hasn't rendered a frame
    ///   since it attached, resized, or changed its target.
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the readback runs.
    #[ffi(execution = query)]
    pub fn read_texture(&self) -> Result<Completion<PremultipliedRgba8Image>, Error> {
        Ok(self.inner().read_texture()?.map(packed_image))
    }
}

/// An image of `image`'s pixels, whose rows of 4 bytes a pixel it packs.
fn packed_image(image: PremultipliedImage) -> PremultipliedRgba8Image {
    let width = image.size.width;
    PremultipliedRgba8Image { width, height: image.size.height, stride: width.saturating_mul(4), pixels: image.data }
}

/// The Metal texture of an acquired frame.
///
/// The depth members are set when the frame has a depth texture: one of a
/// borrowed ring's
/// [`depth_textures`](MetalBorrowedTexturesTarget::depth_textures), or an
/// exported ring's with [`RenderSessionAttachOptions::keep_depth`]. Otherwise
/// they are zero.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MetalTextureFrame {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    /// The texture's index in the descriptor's `textures`.
    pub slot: u32,
    /// The `MTLTexture`.
    pub texture: NativePointer,
    /// The texture's `MTLDevice`.
    pub device: NativePointer,
    /// The texture's `MTLPixelFormat`.
    pub pixel_format: u64,
    /// The `MTLTexture` that holds the frame's depth and stencil.
    pub depth_texture: Option<NativePointer>,
    /// The depth texture's `MTLPixelFormat`.
    pub depth_pixel_format: u64,
}

/// The Vulkan image of an acquired frame.
///
/// The depth members are set when the frame has a depth image, as for
/// [`MetalTextureFrame`]. Otherwise they are zero.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VulkanTextureFrame {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    /// The image's index in the descriptor's `textures`.
    pub slot: u32,
    /// The `VkImage`.
    pub image: VulkanNonDispatchableHandle,
    /// The `VkImageView`.
    pub image_view: VulkanNonDispatchableHandle,
    /// The image's `VkDevice`.
    pub device: NativePointer,
    /// The image's `VkFormat`.
    pub format: u32,
    /// The `VkImageLayout` that the frame left the image in.
    pub layout: u32,
    /// The `VkImage` that holds the frame's depth and stencil.
    pub depth_image: Option<VulkanNonDispatchableHandle>,
    /// A `VkImageView` of the depth image's depth and stencil aspects.
    pub depth_image_view: Option<VulkanNonDispatchableHandle>,
    /// The depth image's `VkFormat`.
    pub depth_format: u32,
    /// The `VkImageLayout` that the frame left the depth image in.
    pub depth_layout: u32,
}

/// The WebGPU texture of an acquired frame.
///
/// The depth members are set when the frame has a depth texture, as for
/// [`MetalTextureFrame`]. Otherwise they are none.
#[ffi::record(sized)]
#[derive(Clone, Debug, PartialEq)]
pub struct WebGpuTextureFrame {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    /// The texture's index in the descriptor's `textures`.
    pub slot: u32,
    /// The `GPUTexture`.
    pub texture: WebObject,
    /// The texture's `GPUDevice`.
    pub device: WebObject,
    /// The texture's `GPUTextureFormat`.
    pub format: String,
    /// The `GPUTexture` that holds the frame's depth and stencil.
    pub depth_texture: Option<WebObject>,
    /// The depth texture's `GPUTextureFormat`.
    pub depth_format: Option<String>,
}

/// The OpenGL texture of an acquired frame.
///
/// The depth members are set when the frame has a depth texture, as for
/// [`MetalTextureFrame`]. Otherwise they are zero.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenGlTextureFrame {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    /// The texture's index in the descriptor's `textures`.
    pub slot: u32,
    pub texture: NativeId<u32>,
    pub target: u32,
    /// The `GL_TEXTURE_2D` texture that holds the frame's depth and stencil.
    pub depth_texture: Option<NativeId<u32>>,
    /// The depth texture's internal format, such as `GL_DEPTH24_STENCIL8`, or
    /// zero for a borrowed ring's.
    pub depth_internal_format: u32,
}

/// The WebGL2 texture of an acquired frame.
///
/// The depth member is set when the frame has a depth texture: one of a
/// borrowed ring's
/// [`depth_textures`](WebGlBorrowedTexturesTarget::depth_textures).
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WebGlTextureFrame {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    /// The texture's index in the descriptor's `textures`.
    pub slot: u32,
    /// The `WebGLTexture`.
    pub texture: WebObject,
    /// The texture's target (`GL_TEXTURE_2D`).
    pub target: u32,
    /// The `WebGLTexture` that holds the frame's depth and stencil.
    pub depth_texture: Option<WebObject>,
}

/// The IOSurface of an exported ring's acquired frame.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IoSurfaceFrame {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    /// The surface's index in the ring.
    pub slot: u32,
    /// The `IOSurfaceRef`.
    pub surface: NativePointer,
}

/// Where one plane of a dmabuf keeps its data.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DmaBufPlane {
    /// The file descriptor of the dmabuf that holds the plane. The planes of
    /// a buffer often share one.
    pub fd: i32,
    /// The bytes from the start of the dmabuf to the plane's first byte.
    pub offset: u32,
    /// The bytes from the start of one row to the start of the next.
    pub stride: u32,
}

/// The dmabuf of an exported ring's acquired frame.
#[ffi::record(sized)]
#[derive(Clone, Debug, PartialEq)]
pub struct DmaBufFrame {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    /// The buffer's index in the ring.
    pub slot: u32,
    pub fourcc: u32,
    pub modifier: u64,
    /// The buffer's planes, in the order that its fourcc and modifier
    /// define. Import all of them, as `EGL_EXT_image_dma_buf_import_modifiers`
    /// planes 0 and up, or with one `zwp_linux_buffer_params_v1.add` call
    /// each.
    pub planes: Vec<DmaBufPlane>,
}

/// The Android hardware buffer of an exported ring's acquired frame.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AndroidHardwareBufferFrame {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    /// The buffer's index in the ring.
    pub slot: u32,
    /// The `AHardwareBuffer*`.
    pub buffer: NativePointer,
}

/// The D3D12 texture of an acquired frame.
///
/// The depth members are set when the frame has a depth texture, as for
/// [`MetalTextureFrame`]. Otherwise they are zero.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct D3d12TextureFrame {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    /// The texture's index in the descriptor's `textures`, or in the ring.
    pub slot: u32,
    /// The `ID3D12Resource`.
    pub resource: NativePointer,
    /// The resource's `ID3D12Device`.
    pub device: NativePointer,
    /// The resource's `DXGI_FORMAT`.
    pub format: u32,
    /// The `D3D12_RESOURCE_STATES` that the frame left the resource in.
    pub state: u32,
    /// The `ID3D12Resource` that holds the frame's depth and stencil.
    pub depth_resource: Option<NativePointer>,
    /// The depth resource's `DXGI_FORMAT`.
    pub depth_format: u32,
    /// The `D3D12_RESOURCE_STATES` that the frame left the depth resource in.
    pub depth_state: u32,
}

/// The DXGI shared texture of an exported ring's acquired frame.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DxgiSharedTextureFrame {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    /// The texture's index in the ring.
    pub slot: u32,
    /// The texture's `DXGI_FORMAT`.
    pub format: u32,
    /// The texture's shared NT `HANDLE`.
    pub handle: NativePointer,
}

/// The memory of an exported ring's acquired frame, as an opaque file
/// descriptor.
///
/// The memory holds a 2D Vulkan image of `format`, with one mip level, one
/// layer, optimal tiling, and the usage `VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT`,
/// `VK_IMAGE_USAGE_SAMPLED_BIT`, and `VK_IMAGE_USAGE_TRANSFER_SRC_BIT`, which a
/// Vulkan image that imports it has too. In OpenGL, import it with
/// `glImportMemoryFdEXT()` and `GL_HANDLE_TYPE_OPAQUE_FD_EXT`, and make the
/// texture with `GL_TEXTURE_TILING_EXT` set to `GL_OPTIMAL_TILING_EXT` and
/// `glTexStorageMem2DEXT()` at offset 0. Each frame leaves the image in
/// `VK_IMAGE_LAYOUT_GENERAL`, released to `VK_QUEUE_FAMILY_EXTERNAL`.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpaqueFdFrame {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    /// The texture's index in the ring.
    pub slot: u32,
    /// The file descriptor of the image's memory.
    pub fd: i32,
    /// The size of the memory in bytes.
    pub allocation_size: u64,
    /// Whether the memory is the image's own, which an import says, such as
    /// with `GL_DEDICATED_MEMORY_OBJECT_EXT`.
    pub dedicated: bool,
    /// The image's `VkFormat`: `VK_FORMAT_R8G8B8A8_UNORM`, OpenGL's
    /// `GL_RGBA8`.
    pub format: u32,
    /// The memory of the frame's depth image, with
    /// [`RenderSessionAttachOptions::keep_depth`] on a device whose
    /// [`GpuDeviceCapabilities::depth_export_kinds`] has
    /// [`GpuExportKind::OpaqueFd`]. None otherwise.
    #[ffi(bit = 0)]
    pub depth: Option<OpaqueFdDepth>,
}

/// The memory of an exported ring's depth image, as an opaque file
/// descriptor.
///
/// The memory holds a 2D Vulkan image of `format`, with one mip level, one
/// layer, optimal tiling, and the usage
/// `VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT`, `VK_IMAGE_USAGE_SAMPLED_BIT`,
/// and `VK_IMAGE_USAGE_TRANSFER_SRC_BIT`. Each frame leaves it in
/// `VK_IMAGE_LAYOUT_GENERAL`, released to `VK_QUEUE_FAMILY_EXTERNAL`. In
/// OpenGL, import it as the frame's image, and make its texture with the
/// internal format that [`DepthStencilFormats`] names for `format`.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OpaqueFdDepth {
    /// The file descriptor of the depth image's memory.
    pub fd: i32,
    /// The size of the memory in bytes.
    pub allocation_size: u64,
    /// Whether the memory is the depth image's own.
    pub dedicated: bool,
    /// The depth image's `VkFormat`.
    pub format: u32,
}

#[ffi::export]
impl AcquiredFrame {
    /// Gets the Metal texture of the frame.
    ///
    /// It gets a borrowed ring's texture, or an exported ring's on a Metal
    /// device: the texture of the IOSurface that
    /// [`get_io_surface`](Self::get_io_surface) gets, and the frame's depth
    /// texture with [`RenderSessionAttachOptions::keep_depth`]. Wait for
    /// [`get_producer_sync`](Self::get_producer_sync) before you use them.
    ///
    /// The texture and device stay valid until you release or discard the
    /// frame, or the session is abandoned or disposed. A view from
    /// [`view_begin`](Self::view_begin) keeps them valid until it ends.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the frame's texture is of a
    ///   different render backend.
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    #[ffi(platforms(ios, macos, tvos, visionos), c_result = "frame")]
    pub fn get_metal_texture(&self) -> Result<MetalTextureFrame, Error> {
        self.texture(|texture, meta| {
            let Some(&FrameTextureKind::Metal { texture: object, device, pixel_format }) = texture.native_kind() else {
                return Err(different_backend());
            };
            let (depth_texture, depth_pixel_format) = match &texture.depth {
                Some(FrameDepth { texture: NativeTexture::Metal { texture, pixel_format }, .. }) => {
                    (NativePointer::new(pointer(*texture)), *pixel_format)
                }
                _ => (None, 0),
            };
            Ok(MetalTextureFrame {
                width: meta.width,
                height: meta.height,
                scale_factor: meta.scale_factor,
                slot: meta.slot,
                texture: native_pointer(object, "texture")?,
                device: native_pointer(device, "device")?,
                pixel_format,
                depth_texture,
                depth_pixel_format,
            })
        })
    }

    /// Gets the Vulkan image of the frame.
    ///
    /// It gets a borrowed ring's image, or an exported ring's on a Vulkan
    /// device: the image whose memory the ring shares, and the frame's depth
    /// image with [`RenderSessionAttachOptions::keep_depth`]. An exported
    /// ring's frame releases them to `VK_QUEUE_FAMILY_EXTERNAL`, so acquire
    /// them from there. Wait for
    /// [`get_producer_sync`](Self::get_producer_sync) before you use them.
    ///
    /// The image, view, and device stay valid until you release or discard
    /// the frame, or the session is abandoned or disposed. A view from
    /// [`view_begin`](Self::view_begin) keeps them valid until it ends.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the frame's texture is of a
    ///   different render backend.
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    #[ffi(platforms(android, freebsd, linux, macos, ohos, windows), c_result = "frame")]
    pub fn get_vulkan_texture(&self) -> Result<VulkanTextureFrame, Error> {
        self.texture(|texture, meta| {
            let Some(&FrameTextureKind::Vulkan { image, view, device, format, layout }) = texture.native_kind() else {
                return Err(different_backend());
            };
            let handle = |raw| NativeId::new(raw).map(VulkanNonDispatchableHandle);
            let (depth_image, depth_image_view, depth_format, depth_layout) = match &texture.depth {
                Some(FrameDepth { texture: NativeTexture::Vulkan { image, view, format, layout }, .. }) => {
                    (handle(*image), handle(*view), *format as u32, *layout as u32)
                }
                _ => (None, None, 0, 0),
            };
            let required = |raw, name| handle(raw).ok_or_else(|| null(name));
            Ok(VulkanTextureFrame {
                width: meta.width,
                height: meta.height,
                scale_factor: meta.scale_factor,
                slot: meta.slot,
                image: required(image, "image")?,
                image_view: required(view, "image view")?,
                device: native_pointer(device, "device")?,
                format: format as u32,
                layout: layout as u32,
                depth_image,
                depth_image_view,
                depth_format,
                depth_layout,
            })
        })
    }

    /// Gets the OpenGL texture of the frame.
    ///
    /// It gets a borrowed ring's texture, or an exported ring's on an OpenGL
    /// device: the texture of the dmabuf that [`get_dma_buf`](Self::get_dma_buf)
    /// gets, and the frame's depth texture with
    /// [`RenderSessionAttachOptions::keep_depth`], in the device's share
    /// group. An exported ring's textures hold the frame upside down from
    /// OpenGL's rows, top row first, as a dmabuf's readers take it, so negate
    /// clip y to draw into them. Wait for
    /// [`get_producer_sync`](Self::get_producer_sync) before you use them.
    ///
    /// The textures stay valid until you release or discard the frame, or the
    /// session is abandoned or disposed. A view from
    /// [`view_begin`](Self::view_begin) keeps them valid until it ends.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the frame's texture is of a
    ///   different render backend.
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    #[ffi(c_result = "frame")]
    pub fn get_open_gl_texture(&self) -> Result<OpenGlTextureFrame, Error> {
        self.texture(|texture, meta| {
            let Some(&FrameTextureKind::OpenGl { texture: name, target }) = texture.native_kind() else {
                return Err(different_backend());
            };
            let (depth_texture, depth_internal_format) = match &texture.depth {
                Some(FrameDepth { texture: NativeTexture::OpenGl { texture, internal_format, .. }, .. }) => {
                    (NativeId::new(*texture), *internal_format)
                }
                _ => (None, 0),
            };
            Ok(OpenGlTextureFrame {
                width: meta.width,
                height: meta.height,
                scale_factor: meta.scale_factor,
                slot: meta.slot,
                texture: NativeId::new(name).ok_or_else(|| null("texture"))?,
                target,
                depth_texture,
                depth_internal_format,
            })
        })
    }

    /// Gets the WebGL2 texture of the frame.
    ///
    /// The web objects stay valid until you release or discard the frame, or
    /// the session is abandoned or disposed. Don't release them. A view from
    /// [`view_begin`](Self::view_begin) keeps them valid until it ends.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the frame isn't of a WebGL2 device.
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    #[ffi(platforms(web), c_result = "frame")]
    pub fn get_web_gl_texture(&self) -> Result<WebGlTextureFrame, Error> {
        let [color, depth_texture] = self.web_gl_textures();
        self.texture(|texture, meta| {
            #[cfg(all(target_family = "wasm", feature = "gl"))]
            {
                let Some(&FrameTextureKind::WebGl { target, .. }) = texture.native_kind() else {
                    return Err(different_backend());
                };
                Ok(WebGlTextureFrame {
                    width: meta.width,
                    height: meta.height,
                    scale_factor: meta.scale_factor,
                    slot: meta.slot,
                    texture: color.ok_or_else(|| null("texture"))?,
                    target,
                    depth_texture,
                })
            }
            #[cfg(not(all(target_family = "wasm", feature = "gl")))]
            {
                let _ = (texture, meta, color, depth_texture);
                Err(different_backend())
            }
        })
    }

    /// Gets the WebGPU texture of the frame.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] in every build: the library can't lend a
    ///   WebGPU frame's texture yet.
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    #[ffi(platforms(web), c_result = "frame")]
    pub fn get_web_gpu_texture(&self) -> Result<WebGpuTextureFrame, Error> {
        self.texture(|_, _| Err(different_backend()))
    }

    /// Gets the IOSurface of an exported ring's frame.
    ///
    /// Wait for [`get_producer_sync`](Self::get_producer_sync) before you read
    /// the surface. Once you release or discard the frame, the session may
    /// render into the surface again. For an API that takes a
    /// `CVPixelBuffer`, wrap the surface with
    /// `CVPixelBufferCreateWithIOSurface`. A reference that you take with
    /// `CFRetain`, or a pixel buffer that wraps the surface, keeps the
    /// surface's memory, but not its contents.
    ///
    /// The surface stays valid until you release or discard the frame, or the
    /// session is abandoned or disposed. A view from
    /// [`view_begin`](Self::view_begin) keeps it valid until it ends.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the session's ring shares its
    ///   textures in another way.
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    #[ffi(platforms(ios, macos, tvos, visionos), c_result = "frame")]
    pub fn get_io_surface(&self) -> Result<IoSurfaceFrame, Error> {
        self.exported(|image, _, meta| {
            let &ExportedImage::IoSurface { surface } = image else {
                return Err(other_export());
            };
            Ok(IoSurfaceFrame {
                width: meta.width,
                height: meta.height,
                scale_factor: meta.scale_factor,
                slot: meta.slot,
                surface: native_pointer(surface, "surface")?,
            })
        })
    }

    /// Gets the dmabuf of an exported ring's frame.
    ///
    /// Wait for [`get_producer_sync`](Self::get_producer_sync) before you read
    /// the buffer. Once you release or discard the frame, the session may
    /// render into the buffer again. You can map a buffer with
    /// `DRM_FORMAT_MOD_LINEAR`, which has one plane, with `mmap`, and bracket
    /// your reads with `DMA_BUF_IOCTL_SYNC`.
    ///
    /// The session owns the planes' file descriptors, so don't close them.
    /// They stay valid until you release or discard the frame, or the session
    /// is abandoned or disposed, and a view from
    /// [`view_begin`](Self::view_begin) keeps them valid until it ends. To
    /// keep the buffer after you release the frame, duplicate each file
    /// descriptor with `dup`. A duplicate keeps the buffer's memory, but not
    /// its contents.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the session's ring shares its
    ///   textures in another way.
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    #[ffi(platforms(freebsd, linux), c_result = "frame")]
    pub fn get_dma_buf(&self) -> Result<DmaBufFrame, Error> {
        self.exported(|image, _, meta| {
            let ExportedImage::DmaBuf { fourcc, modifier, planes } = image else {
                return Err(other_export());
            };
            Ok(DmaBufFrame {
                width: meta.width,
                height: meta.height,
                scale_factor: meta.scale_factor,
                slot: meta.slot,
                fourcc: *fourcc,
                modifier: *modifier,
                planes: planes
                    .iter()
                    .map(|plane| DmaBufPlane { fd: plane.fd, offset: plane.offset, stride: plane.stride })
                    .collect(),
            })
        })
    }

    /// Gets the Android hardware buffer of an exported ring's frame.
    ///
    /// Wait for [`get_producer_sync`](Self::get_producer_sync) before you read
    /// the buffer. Once you release or discard the frame, the session may
    /// render into the buffer again. A reference that you take with
    /// `AHardwareBuffer_acquire` keeps the buffer's memory, but not its
    /// contents.
    ///
    /// The buffer stays valid until you release or discard the frame, or the
    /// session is abandoned or disposed. A view from
    /// [`view_begin`](Self::view_begin) keeps it valid until it ends.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the session's ring shares its
    ///   textures in another way.
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    #[ffi(platforms(android), c_result = "frame")]
    pub fn get_android_hardware_buffer(&self) -> Result<AndroidHardwareBufferFrame, Error> {
        self.exported(|image, _, meta| {
            let &ExportedImage::AndroidHardwareBuffer { buffer } = image else {
                return Err(other_export());
            };
            Ok(AndroidHardwareBufferFrame {
                width: meta.width,
                height: meta.height,
                scale_factor: meta.scale_factor,
                slot: meta.slot,
                buffer: native_pointer(buffer, "buffer")?,
            })
        })
    }

    /// Gets the D3D12 texture of the frame.
    ///
    /// It gets a borrowed ring's texture, or an exported ring's on a D3D12
    /// device: the resource whose memory the ring shares, and the frame's
    /// depth resource with [`RenderSessionAttachOptions::keep_depth`]. Wait
    /// for [`get_producer_sync`](Self::get_producer_sync) before you use them.
    ///
    /// The resources and device stay valid until you release or discard the
    /// frame, or the session is abandoned or disposed. A view from
    /// [`view_begin`](Self::view_begin) keeps them valid until it ends.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the frame isn't of a D3D12 device.
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    #[ffi(platforms(windows), c_result = "frame")]
    pub fn get_d3d12_texture(&self) -> Result<D3d12TextureFrame, Error> {
        self.texture(|texture, meta| {
            let Some(&FrameTextureKind::D3d12 { resource, device, format, state }) = texture.native_kind() else {
                return Err(different_backend());
            };
            let (depth_resource, depth_format, depth_state) = match &texture.depth {
                Some(FrameDepth { texture: NativeTexture::D3d12 { resource, format, state }, .. }) => {
                    (NativePointer::new(pointer(*resource)), *format, *state)
                }
                _ => (None, 0, 0),
            };
            Ok(D3d12TextureFrame {
                width: meta.width,
                height: meta.height,
                scale_factor: meta.scale_factor,
                slot: meta.slot,
                resource: native_pointer(resource, "resource")?,
                device: native_pointer(device, "device")?,
                format,
                state,
                depth_resource,
                depth_format,
                depth_state,
            })
        })
    }

    /// Gets the DXGI shared texture of an exported ring's frame.
    ///
    /// Wait for [`get_producer_sync`](Self::get_producer_sync) before you read
    /// the texture. Once you release or discard the frame, the session may
    /// render into the texture again. Open the handle with
    /// `ID3D11Device1::OpenSharedResource1` or
    /// `ID3D12Device::OpenSharedHandle`. A texture that you open keeps its
    /// memory, but not its contents.
    ///
    /// The session owns the handle, so don't close it. It stays valid until
    /// you release or discard the frame, or the session is abandoned or
    /// disposed, and a view from [`view_begin`](Self::view_begin) keeps it
    /// valid until it ends. To keep the handle after you release the frame,
    /// duplicate it with `DuplicateHandle`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the session's ring shares its
    ///   textures in another way.
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    #[ffi(platforms(windows), c_result = "frame")]
    pub fn get_dxgi_shared_texture(&self) -> Result<DxgiSharedTextureFrame, Error> {
        self.exported(|image, _, meta| {
            let &ExportedImage::DxgiSharedTexture { handle, format } = image else {
                return Err(other_export());
            };
            Ok(DxgiSharedTextureFrame {
                width: meta.width,
                height: meta.height,
                scale_factor: meta.scale_factor,
                slot: meta.slot,
                format,
                handle: native_pointer(handle, "handle")?,
            })
        })
    }

    /// Gets the memory of an exported ring's frame, as an opaque file
    /// descriptor.
    ///
    /// Wait for [`get_producer_sync`](Self::get_producer_sync) before you read
    /// the image. Once you release or discard the frame, the session may
    /// render into the image again.
    ///
    /// The session owns the file descriptors, so don't close them. They stay
    /// valid until you release or discard the frame, or the session is
    /// abandoned or disposed, and a view from
    /// [`view_begin`](Self::view_begin) keeps them valid until it ends. An
    /// import takes the descriptor, so import a duplicate from `dup`. Memory
    /// that you import keeps the image's memory, but not its contents.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the session's ring shares its
    ///   textures in another way.
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    #[ffi(platforms(android, freebsd, linux, ohos), c_result = "frame")]
    pub fn get_opaque_fd(&self) -> Result<OpaqueFdFrame, Error> {
        self.exported(|image, depth, meta| {
            let &ExportedImage::OpaqueFd { fd, allocation_size, dedicated, format } = image else {
                return Err(other_export());
            };
            let depth = match depth {
                Some(FrameDepth {
                    export: Some(ExportedImage::OpaqueFd { fd, allocation_size, dedicated, format }),
                    ..
                }) => Some(OpaqueFdDepth {
                    fd: *fd,
                    allocation_size: *allocation_size,
                    dedicated: *dedicated,
                    format: *format,
                }),
                _ => None,
            };
            Ok(OpaqueFdFrame {
                width: meta.width,
                height: meta.height,
                scale_factor: meta.scale_factor,
                slot: meta.slot,
                fd,
                allocation_size,
                dedicated,
                format,
                depth,
            })
        })
    }
}

/// What every frame's texture record starts with.
struct FrameMeta {
    width: u32,
    height: u32,
    scale_factor: f64,
    slot: u32,
}

impl AcquiredFrame {
    /// Runs `read` on the frame's texture and its [`FrameMeta`], while its
    /// session can still render.
    fn texture<T>(&self, read: impl FnOnce(&FrameTexture, FrameMeta) -> Result<T, Error>) -> Result<T, Error> {
        let initial_scale_factor = self.initial_scale_factor();
        self.with_live(|frame| {
            let texture = frame.texture().ok_or_else(|| Error::unsupported("the frame has no texture"))?;
            let scale_factor = frame.result().view.as_ref().map_or(initial_scale_factor, |view| {
                crate::map::exact_scale_factor(initial_scale_factor, view.extent.scale_factor)
            });
            let meta = FrameMeta {
                width: texture.size.width,
                height: texture.size.height,
                scale_factor,
                slot: u32::try_from(frame.slot()).unwrap_or(u32::MAX),
            };
            read(texture, meta)
        })
    }

    /// As [`texture`](Self::texture), for an exported ring's image and its
    /// depth.
    fn exported<T>(
        &self,
        read: impl FnOnce(&ExportedImage, Option<&FrameDepth>, FrameMeta) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.texture(|texture, meta| {
            let FrameTextureKind::Exported(image) = &texture.kind else {
                return Err(Error::unsupported("the frame's texture isn't of an exported ring"));
            };
            read(image, texture.depth.as_ref(), meta)
        })
    }
}

fn different_backend() -> Error {
    Error::unsupported("the frame's texture is of a different render backend")
}

fn other_export() -> Error {
    Error::unsupported("the frame's ring shares its textures in another way")
}

/// The pointer of a platform object that a frame's texture names by its
/// address.
fn pointer(address: u64) -> *mut core::ffi::c_void {
    address as usize as *mut core::ffi::c_void
}

/// The platform object at `address`, which a frame's texture always names.
fn native_pointer(address: u64, name: &str) -> Result<NativePointer, Error> {
    NativePointer::new(pointer(address)).ok_or_else(|| null(name))
}

/// The error of a frame whose texture lacks the object `name`.
fn null(name: &str) -> Error {
    Error::failed(format!("the frame's texture has no {name}"))
}
