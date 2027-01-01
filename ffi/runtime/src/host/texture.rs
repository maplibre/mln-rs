//! `texture.h`: engine-allocated dynamic GPU textures.

use core::ffi::c_void;
use std::sync::Arc;

// MARK: - Dynamic GPU textures
#[cfg(has_metal)]
use mln_mtl::objc2_core_foundation::CFRetained;
use mln_rpc::api::render::{CreateGpuTexture, TextureExport};
use mln_style::error::ErrorKind;

use crate::Device;
#[cfg(has_d3d12)]
use crate::ExportKind;
#[cfg(any(has_vulkan, has_d3d12))]
use crate::ExportedImage;
use crate::host::error::Error;
use crate::host::handles::{HandleKind, HandleTable};
#[cfg(any(
    has_metal,
    has_vulkan,
    has_d3d12,
    has_native_gl,
    has_webgl,
    all(target_family = "wasm", feature = "webgpu")
))]
use crate::host::types;
use crate::host::types::{
    MLN_GPU_TEXTURE_KIND_DXGI_SHARED_TEXTURE, MLN_GPU_TEXTURE_KIND_METAL, mln_diagnostic, mln_dma_buf_plane,
    mln_gpu_device, mln_gpu_texture, mln_gpu_texture_data, mln_gpu_texture_info, mln_gpu_texture_kind, mln_status,
};
use crate::host::{abi, gpu_device};

#[cfg(has_metal)]
pub(crate) struct SendIoSurface(pub(crate) CFRetained<mln_mtl::objc2_io_surface::IOSurfaceRef>);

#[cfg(has_metal)]
// SAFETY: `IOSurfaceRef` is thread-safe to retain, share, and release across threads.
unsafe impl Send for SendIoSurface {}
#[cfg(has_metal)]
// SAFETY: read-only access to the `IOSurfaceRef` handle.
unsafe impl Sync for SendIoSurface {}

/// An engine-allocated writable RGBA8 2D GPU texture (`mln_gpu_texture`).
pub(crate) struct GpuTextureObject {
    pub(crate) inner: GpuTextureInner,
    #[cfg_attr(not(has_vulkan), expect(dead_code, reason = "only Vulkan dmabuf exports populate planes"))]
    dma_buf_planes: Vec<mln_dma_buf_plane>,
}

pub(crate) enum GpuTextureInner {
    #[cfg(has_metal)]
    Metal { image: mln_mtl::MetalImage, surface: Option<SendIoSurface> },
    #[cfg(has_vulkan)]
    Vulkan(mln_vulkan::AllocatedImage),
    #[cfg(has_d3d12)]
    D3d12(mln_d3d12::AllocatedImage),
    #[cfg(has_native_gl)]
    Gl(mln_gl::AllocatedTexture),
    #[cfg(has_webgl)]
    WebGl { texture: mln_gl::AllocatedWebTexture, web_object: crate::host::web::OwnedWebObject },
    #[cfg(all(target_family = "wasm", feature = "webgpu"))]
    WebGpu { device: mln_webgpu::Device, image: mln_webgpu::WebGpuImage, web_object: crate::host::web::OwnedWebObject },
}

static TEXTURES: HandleTable<GpuTextureObject> = HandleTable::new(HandleKind::GpuTexture);

pub(crate) fn resolve(texture: mln_gpu_texture) -> Result<Arc<GpuTextureObject>, Error> {
    TEXTURES.get(texture)
}

pub(crate) fn dispose(texture: mln_gpu_texture) -> Result<(), Error> {
    TEXTURES.retire(texture).map(drop)
}

fn allocate_on_device(device: &Device, size: mln_gfx::Size, export: TextureExport) -> Result<GpuTextureObject, Error> {
    match device {
        #[cfg(has_metal)]
        Device::Metal(metal) => {
            let (image, surface) = match export {
                TextureExport::None => (mln_mtl::MetalImage::allocate(metal.device(), size)?, None),
                TextureExport::IoSurface => {
                    let (image, surface) = mln_mtl::MetalImage::allocate_iosurface(metal.device(), size)?;
                    (image, Some(SendIoSurface(surface)))
                }
                _ => {
                    return Err(Error::new(
                        ErrorKind::Unsupported,
                        "Metal dynamic textures only support IOSurface export",
                    ));
                }
            };
            Ok(GpuTextureObject { inner: GpuTextureInner::Metal { image, surface }, dma_buf_planes: Vec::new() })
        }
        #[cfg(has_vulkan)]
        Device::Vulkan(vulkan) => {
            let dma_formats;
            let vk_export = match export {
                TextureExport::None => None,
                TextureExport::OpaqueFd => Some(mln_vulkan::VulkanExport::OpaqueFd),
                TextureExport::DmaBuf(formats) => {
                    dma_formats = formats
                        .into_iter()
                        .map(|format| crate::DmaBufFormat { fourcc: format.fourcc, modifier: format.modifier })
                        .collect::<Vec<_>>();
                    Some(mln_vulkan::VulkanExport::DmaBuf(&dma_formats))
                }
                TextureExport::AndroidHardwareBuffer(usage) => {
                    Some(mln_vulkan::VulkanExport::AndroidHardwareBuffer { usage })
                }
                _ => {
                    return Err(Error::new(
                        ErrorKind::Unsupported,
                        "Vulkan dynamic textures do not support this export kind",
                    ));
                }
            };
            let allocated = mln_vulkan::AllocatedImage::allocate(vulkan, size, vk_export)?;
            let dma_buf_planes = match allocated.export() {
                Some(ExportedImage::DmaBuf { planes, .. }) => planes
                    .iter()
                    .map(|p| mln_dma_buf_plane { fd: p.fd.as_raw(), offset: p.offset, stride: p.stride })
                    .collect(),
                _ => Vec::new(),
            };
            Ok(GpuTextureObject { inner: GpuTextureInner::Vulkan(allocated), dma_buf_planes })
        }
        #[cfg(has_d3d12)]
        Device::D3d12(d3d12) => {
            let d3d_export = match export {
                TextureExport::None => None,
                TextureExport::DxgiSharedHandle => Some(ExportKind::DxgiSharedHandle),
                _ => {
                    return Err(Error::new(
                        ErrorKind::Unsupported,
                        "D3D12 dynamic textures only support DXGI shared handles",
                    ));
                }
            };
            let allocated = mln_d3d12::AllocatedImage::allocate(d3d12, size, d3d_export)?;
            Ok(GpuTextureObject { inner: GpuTextureInner::D3d12(allocated), dma_buf_planes: Vec::new() })
        }
        #[cfg(has_native_gl)]
        Device::Gl(gl) => {
            if !matches!(export, TextureExport::None) {
                return Err(Error::new(ErrorKind::Unsupported, "OpenGL dynamic textures do not support export"));
            }
            let allocated = gl.allocate_texture(size)?;
            Ok(GpuTextureObject { inner: GpuTextureInner::Gl(allocated), dma_buf_planes: Vec::new() })
        }
        #[cfg(has_webgl)]
        Device::WebGl { wrapped, .. } => {
            if !matches!(export, TextureExport::None) {
                return Err(Error::new(ErrorKind::Unsupported, "WebGL dynamic textures do not support export"));
            }
            let Some(webgl) = wrapped else {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "WebGL dynamic texture allocation requires a wrapped WebGL2 context",
                ));
            };
            let texture = webgl.allocate_texture(size)?;
            let web_object = crate::host::web::OwnedWebObject::new(texture.texture().raw().clone().into());
            Ok(GpuTextureObject { inner: GpuTextureInner::WebGl { texture, web_object }, dma_buf_planes: Vec::new() })
        }
        #[cfg(all(target_family = "wasm", feature = "webgpu"))]
        Device::WebGpu(webgpu) => {
            if !matches!(export, TextureExport::None) {
                return Err(Error::new(ErrorKind::Unsupported, "WebGPU dynamic textures do not support export"));
            }
            let image = mln_webgpu::WebGpuImage::allocate(webgpu, size)?;
            let web_object = crate::host::web::OwnedWebObject::new(image.texture());
            Ok(GpuTextureObject {
                inner: GpuTextureInner::WebGpu { device: webgpu.clone(), image, web_object },
                dma_buf_planes: Vec::new(),
            })
        }
        _ => {
            let _ = (size, export);
            Err(Error::new(ErrorKind::Unsupported, "this GPU device does not support dynamic texture allocation"))
        }
    }
}

pub(crate) fn create(device: mln_gpu_device, options: CreateGpuTexture) -> Result<mln_gpu_texture, Error> {
    let device = gpu_device::get(device)?;
    let CreateGpuTexture { width, height, export_mode } = options;
    if width == 0 || height == 0 {
        return Err(Error::invalid_argument("texture dimensions must be positive"));
    }
    let object = allocate_on_device(&device, mln_gfx::Size::new(width, height), export_mode)?;
    TEXTURES.insert(Arc::new(object))
}

fn unsupported_kind() -> Error {
    Error::new(ErrorKind::Unsupported, "the texture has no backing of this kind")
}

#[cfg(not(any(
    has_metal,
    has_vulkan,
    has_d3d12,
    has_native_gl,
    has_webgl,
    all(target_family = "wasm", feature = "webgpu")
)))]
fn texture_info_data(_object: &GpuTextureObject, _kind: mln_gpu_texture_kind) -> Result<mln_gpu_texture_data, Error> {
    Err(unsupported_kind())
}

#[cfg(any(
    has_metal,
    has_vulkan,
    has_d3d12,
    has_native_gl,
    has_webgl,
    all(target_family = "wasm", feature = "webgpu")
))]
fn texture_info_data(object: &GpuTextureObject, kind: mln_gpu_texture_kind) -> Result<mln_gpu_texture_data, Error> {
    // SAFETY: zeros are a valid value of each union variant.
    let mut data: mln_gpu_texture_data = unsafe { core::mem::zeroed() };
    match (&object.inner, kind) {
        #[cfg(has_metal)]
        (GpuTextureInner::Metal { image, .. }, MLN_GPU_TEXTURE_KIND_METAL) => {
            data.metal =
                types::mln_metal_gpu_texture { texture: core::ptr::from_ref(image.texture()).cast_mut().cast() };
            Ok(data)
        }
        #[cfg(has_metal)]
        (GpuTextureInner::Metal { surface: Some(surface), .. }, types::MLN_GPU_TEXTURE_KIND_IO_SURFACE) => {
            data.io_surface = types::mln_io_surface_frame { surface: CFRetained::as_ptr(&surface.0).as_ptr().cast() };
            Ok(data)
        }
        #[cfg(has_vulkan)]
        (GpuTextureInner::Vulkan(allocated), types::MLN_GPU_TEXTURE_KIND_VULKAN) => {
            use mln_vulkan::ash::vk::{self, Handle as _};
            data.vulkan = types::mln_vulkan_gpu_texture {
                image: allocated.image().as_raw(),
                image_view: allocated.image_view().as_raw(),
                format: vk::Format::R8G8B8A8_UNORM.as_raw() as u32,
                initial_layout: mln_vulkan::AllocatedImage::INITIAL_LAYOUT.as_raw() as u32,
            };
            Ok(data)
        }
        #[cfg(has_vulkan)]
        (GpuTextureInner::Vulkan(allocated), types::MLN_GPU_TEXTURE_KIND_DMA_BUF) => {
            let Some(ExportedImage::DmaBuf { fourcc, modifier, planes }) = allocated.export() else {
                return Err(unsupported_kind());
            };
            data.dma_buf = types::mln_dma_buf_frame {
                fourcc: *fourcc,
                modifier: *modifier,
                planes: object.dma_buf_planes.as_ptr(),
                plane_count: planes.len(),
            };
            Ok(data)
        }
        #[cfg(has_vulkan)]
        (GpuTextureInner::Vulkan(allocated), types::MLN_GPU_TEXTURE_KIND_ANDROID_HARDWARE_BUFFER) => {
            let Some(&ExportedImage::AndroidHardwareBuffer { buffer }) = allocated.export() else {
                return Err(unsupported_kind());
            };
            data.android_hardware_buffer =
                types::mln_android_hardware_buffer_frame { buffer: buffer as usize as *mut c_void };
            Ok(data)
        }
        #[cfg(has_vulkan)]
        (GpuTextureInner::Vulkan(allocated), types::MLN_GPU_TEXTURE_KIND_OPAQUE_FD) => {
            let Some(ExportedImage::OpaqueFd { fd, allocation_size, dedicated, format }) = allocated.export() else {
                return Err(unsupported_kind());
            };
            data.opaque_fd = types::mln_opaque_fd_gpu_texture {
                fd: fd.as_raw(),
                allocation_size: *allocation_size,
                dedicated: *dedicated,
                format: *format,
            };
            Ok(data)
        }
        #[cfg(has_d3d12)]
        (GpuTextureInner::D3d12(allocated), types::MLN_GPU_TEXTURE_KIND_D3D12) => {
            use mln_d3d12::windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_STATE_COMMON;
            use mln_d3d12::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;
            use mln_d3d12::windows::core::Interface as _;
            data.d3d12 = types::mln_d3d12_gpu_texture {
                resource: allocated.resource().as_raw(),
                format: DXGI_FORMAT_R8G8B8A8_UNORM.0 as u32,
                initial_state: D3D12_RESOURCE_STATE_COMMON.0 as u32,
            };
            Ok(data)
        }
        #[cfg(has_d3d12)]
        (GpuTextureInner::D3d12(allocated), MLN_GPU_TEXTURE_KIND_DXGI_SHARED_TEXTURE) => {
            let Some(ExportedImage::DxgiSharedTexture { handle, format }) = allocated.export() else {
                return Err(unsupported_kind());
            };
            data.dxgi_shared_texture = types::mln_dxgi_shared_texture_frame {
                format: *format,
                handle: handle.as_raw() as usize as *mut c_void,
            };
            Ok(data)
        }
        #[cfg(has_native_gl)]
        (GpuTextureInner::Gl(allocated), types::MLN_GPU_TEXTURE_KIND_OPEN_GL) => {
            data.open_gl = types::mln_open_gl_gpu_texture { texture: allocated.texture().get() };
            Ok(data)
        }
        #[cfg(has_webgl)]
        (GpuTextureInner::WebGl { web_object, .. }, types::MLN_GPU_TEXTURE_KIND_WEB_GL) => {
            data.web_gl = types::mln_web_gl_gpu_texture { texture: web_object.handle() };
            Ok(data)
        }
        #[cfg(all(target_family = "wasm", feature = "webgpu"))]
        (GpuTextureInner::WebGpu { web_object, .. }, types::MLN_GPU_TEXTURE_KIND_WEB_GPU) => {
            data.web_gpu = types::mln_web_gpu_gpu_texture { texture: web_object.handle() };
            Ok(data)
        }
        _ => Err(unsupported_kind()),
    }
}

/// `mln_gpu_texture_get_info()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
pub unsafe fn mln_gpu_texture_get_info(
    texture: mln_gpu_texture,
    kind: mln_gpu_texture_kind,
    out_info: *mut mln_gpu_texture_info,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, non_null(out_info), {
        // SAFETY: the caller's contract.
        unsafe { abi::check_out_size(out_info) }?;
        if !(MLN_GPU_TEXTURE_KIND_METAL..=MLN_GPU_TEXTURE_KIND_DXGI_SHARED_TEXTURE).contains(&kind) {
            return Err(Error::invalid_argument("kind is invalid"));
        }
        let object = TEXTURES.get(texture)?;
        let data = texture_info_data(&object, kind)?;
        let result = mln_gpu_texture_info { size: size_of::<mln_gpu_texture_info>() as u32, kind, data };
        // SAFETY: the caller's contract.
        unsafe { abi::write_sized(out_info, &result) }
    })
}

/// `mln_gpu_texture_view_begin()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
pub unsafe fn mln_gpu_texture_view_begin(
    texture: mln_gpu_texture,
    out_scope: *mut *mut c_void,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        if out_scope.is_null() {
            return Err(Error::invalid_argument("out_scope must not be null"));
        }
        // The scope holds the texture, and with it its native objects, after
        // a dispose retires the handle.
        let scope = Arc::into_raw(TEXTURES.get(texture)?);
        // SAFETY: non-null, and the caller's contract.
        unsafe { out_scope.write(scope.cast_mut().cast()) };
        Ok(())
    })
}

/// `mln_gpu_texture_view_end()`.
///
/// # Safety
///
/// `scope` is null or a scope that `mln_gpu_texture_view_begin()` gave and
/// no call ended yet.
pub unsafe fn mln_gpu_texture_view_end(scope: *mut c_void) {
    if scope.is_null() {
        return;
    }
    crate::host::export::catch_and_log(|| {
        // SAFETY: the caller's contract: a scope of `view_begin`, ended once.
        drop(unsafe { Arc::from_raw(scope.cast_const().cast::<GpuTextureObject>()) });
    });
}
