//! WebGPU backend glue for targets, rings, surfaces, and devices.

#[cfg(has_native_webgpu)]
use mln_gfx::{SyncKind, SyncPlan};
use mln_style::error::Error;

#[cfg(has_native_webgpu)]
use super::adapter_index;
use crate::render::gfx_error;
#[cfg(has_native_webgpu)]
use crate::render::local::Borrowed;
use crate::render::local::{BackendGfx, BackendRef, FramesInit, LocalBackend, Target, gfx, overlay_of};
#[cfg(has_native_webgpu)]
use crate::render::target::{
    Adapter, BackendType, BorrowedRing, DepthStencilFormat, FrameDepth, FrameTexture, FrameTextureKind, NativeTexture,
};
#[cfg(has_wasm_webgpu)]
use crate::render::target::{CanvasFormat, DeviceOptions};
use crate::render::target::{Device, PowerPreference, RingKind, Surface, SurfaceKind, SurfaceOverlay};

#[cfg(has_native_webgpu)]
impl BorrowedRing {
    /// A ring of the host's WebGPU textures, of the WebGPU device that
    /// renders into them.
    #[must_use]
    pub fn webgpu(textures: mln_webgpu::BorrowedTextures) -> BorrowedRing {
        BorrowedRing { kind: RingKind::WebGpu(textures) }
    }
}

#[cfg(has_native_webgpu)]
impl Surface {
    /// A surface that the host made with the instance of the WebGPU
    /// [`Device`] that the session renders on.
    pub fn wgpu(surface: wgpu::Surface<'static>) -> Surface {
        Surface::of(SurfaceKind::Wgpu(surface))
    }
}

impl Device {
    /// The host's WebGPU device and queue, which `instance` made. The
    /// session configures its surfaces with `format`, which each surface
    /// must support.
    #[cfg(has_native_webgpu)]
    #[must_use]
    pub fn webgpu(
        instance: wgpu::Instance,
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Device {
        Device::WebGpu(mln_webgpu::Device::from_wgpu(Some(instance), device, queue, Some(format)))
    }

    /// In the browser, the library's device on the browser's WebGPU and the
    /// adapter it picks, which arrive asynchronously. A surface session on a
    /// canvas without a device asks for one itself, and attaches once it
    /// has it.
    ///
    /// Fails as [`mln_webgpu::Device::request`] does.
    #[cfg(has_wasm_webgpu)]
    pub async fn request_web_gpu() -> Result<Device, Error> {
        Self::request_web_gpu_with_options(DeviceOptions::default()).await
    }

    /// In the browser, the library's device on the browser's WebGPU and the
    /// adapter that `options.power_preference` prefers, which arrive
    /// asynchronously.
    ///
    /// Fails with [`ErrorKind::Unsupported`](mln_style::error::ErrorKind)
    /// for an `options.adapter`, as the browser picks the adapter, and as
    /// [`mln_webgpu::Device::request_with_options`] does.
    #[cfg(has_wasm_webgpu)]
    pub async fn request_web_gpu_with_options(options: DeviceOptions) -> Result<Device, Error> {
        if options.adapter.is_some() {
            return Err(crate::rt_err!(Unsupported, "the browser picks the WebGPU adapter"));
        }
        let options = mln_webgpu::DeviceOptions { power_preference: wasm_power_preference(options.power_preference) };
        mln_webgpu::Device::request_with_options(options).await.map(Device::WebGpu).map_err(gfx_error)
    }
}

#[cfg(has_native_webgpu)]
pub(in super::super) fn ring_depth_stencil_format(
    textures: &mln_webgpu::BorrowedTextures,
) -> Option<DepthStencilFormat> {
    let texture = textures.depth_textures.first()?;
    mln_webgpu::depth_stencil_format(texture.format())
}

#[cfg(has_native_webgpu)]
pub(in super::super) fn ring_same_texture(
    textures: &mln_webgpu::BorrowedTextures,
    slot: usize,
    others: &mln_webgpu::BorrowedTextures,
    other_slot: usize,
) -> bool {
    textures.textures.get(slot).is_some_and(|texture| others.textures.get(other_slot) == Some(texture))
}

#[cfg(has_native_webgpu)]
pub(in super::super) fn ring_texture(textures: &mln_webgpu::BorrowedTextures, slot: usize) -> Option<FrameTexture> {
    textures.textures.get(slot).map(|_| FrameTexture {
        size: textures.size,
        kind: FrameTextureKind::WebGpu,
        native: None,
        depth: (!textures.depth_textures.is_empty())
            .then_some(FrameDepth { texture: NativeTexture::WebGpu, export: None }),
    })
}

#[cfg(has_native_webgpu)]
pub(in super::super) fn create_device(
    adapter: Option<Adapter>,
    power_preference: PowerPreference,
) -> Result<Device, Error> {
    let options = mln_webgpu::DeviceOptions {
        adapter_index: adapter_index(BackendType::WebGPU, adapter)?,
        power_preference: wgpu_power_preference(power_preference),
    };
    mln_webgpu::Device::with_options(options).map(Device::WebGpu).map_err(gfx_error)
}

#[cfg(has_native_webgpu)]
fn wgpu_power_preference(preference: PowerPreference) -> wgpu::PowerPreference {
    match preference {
        PowerPreference::Default => wgpu::PowerPreference::None,
        PowerPreference::LowPower => wgpu::PowerPreference::LowPower,
        PowerPreference::HighPerformance => wgpu::PowerPreference::HighPerformance,
    }
}

#[cfg(has_wasm_webgpu)]
fn wasm_power_preference(preference: PowerPreference) -> mln_webgpu::PowerPreference {
    match preference {
        PowerPreference::Default => mln_webgpu::PowerPreference::None,
        PowerPreference::LowPower => mln_webgpu::PowerPreference::LowPower,
        PowerPreference::HighPerformance => mln_webgpu::PowerPreference::HighPerformance,
    }
}

#[cfg(has_native_webgpu)]
pub(in super::super) fn borrowed_sync_kinds(textures: &mln_webgpu::BorrowedTextures) -> Result<SyncPlan, Error> {
    textures.check().map_err(gfx_error)?;
    Ok(mln_webgpu::BorrowedTextures::sync_kinds())
}

/// A wgpu surface of `kind`, made with the instance of `backend`'s device
/// where the host didn't make it.
#[cfg(has_native_webgpu)]
fn surface(backend: &mln_webgpu::RendererBackend, kind: SurfaceKind) -> Result<wgpu::Surface<'static>, Error> {
    let instance = || {
        backend.device().instance().ok_or_else(|| {
            crate::rt_err!(InvalidArgument, "the session's device has no instance to make a surface with")
        })
    };
    let made = match kind {
        SurfaceKind::Wgpu(surface) => return Ok(surface),
        SurfaceKind::Window(window) => instance()?.create_surface(mln_gfx::window::with_win32_hinstance(window)),
        #[cfg(has_metal)]
        SurfaceKind::MetalLayer(_) => {
            return Err(crate::rt_err!(Unsupported, "a Metal layer presents on a Metal device"));
        }
        #[cfg(has_vulkan)]
        SurfaceKind::Vulkan(_) => {
            return Err(crate::rt_err!(Unsupported, "a Vulkan surface presents on a Vulkan device"));
        }
        #[cfg(has_native_gl)]
        SurfaceKind::Gl(_) => return Err(crate::rt_err!(Unsupported, "an EGL surface presents on an OpenGL device")),
        #[cfg(has_d3d12)]
        SurfaceKind::D3d12Composition { .. } => {
            return Err(crate::rt_err!(Unsupported, "a composition swap chain presents on a D3D12 device"));
        }
    };
    made.map_err(|error| crate::rt_err!(Failed, "can't make a surface on the window: {error}"))
}

impl LocalBackend for mln_webgpu::RendererBackend {
    #[cfg(has_native_webgpu)]
    type RingTextures = mln_webgpu::BorrowedTextures;
    #[cfg(not(has_native_webgpu))]
    type RingTextures = core::convert::Infallible;
    #[cfg(all(has_wasm_webgpu, not(has_webgl)))]
    type SurfaceTarget = mln_webgpu::SurfaceTarget;

    fn ring_textures(ring: RingKind) -> Option<Self::RingTextures> {
        #[cfg(has_native_webgpu)]
        match ring {
            RingKind::WebGpu(textures) => Some(textures),
            _ => None,
        }
        #[cfg(not(has_native_webgpu))]
        {
            let _ = ring;
            None
        }
    }

    fn by_type(&self) -> BackendRef<'_> {
        BackendRef::WebGpu(self)
    }

    #[cfg(has_native_webgpu)]
    fn borrowed(&mut self, textures: Self::RingTextures, producer: SyncKind) -> Result<Box<dyn Borrowed<Self>>, Error> {
        Ok(Box::new(mln_webgpu::BorrowedTarget::new(self, textures, producer).map_err(gfx_error)?))
    }

    fn surface(
        &mut self,
        target_surface: Surface,
        overlay: Option<SurfaceOverlay>,
        size: mln_gfx::Size,
    ) -> Result<Target<Self>, Error> {
        let overlay = overlay_of(overlay, |overlay| {
            if let SurfaceOverlay::WebGpu(overlay) = overlay { Ok(overlay) } else { Err(overlay) }
        })?;
        #[cfg(has_wasm_webgpu)]
        let mut target = {
            let SurfaceKind::WebCanvas { canvas, format } = target_surface.kind;
            let format = format.map(|format| match format {
                CanvasFormat::Bgra8Unorm => mln_webgpu::SurfaceFormat::Bgra8Unorm,
                CanvasFormat::Rgba8Unorm => mln_webgpu::SurfaceFormat::Rgba8Unorm,
                CanvasFormat::Rgba16Float => mln_webgpu::SurfaceFormat::Rgba16Float,
            });
            let options = mln_webgpu::SurfaceOptions { cap_frame_rate: target_surface.cap_frame_rate, format };
            mln_webgpu::SurfaceTarget::from_canvas(self, &canvas, size, options).map_err(gfx_error)?
        };
        #[cfg(has_native_webgpu)]
        let mut target = {
            let target = surface(self, target_surface.kind)?;
            let options = mln_webgpu::SurfaceOptions {
                cap_frame_rate: target_surface.cap_frame_rate,
                ..mln_webgpu::SurfaceOptions::default()
            };
            mln_webgpu::SurfaceTarget::new(self, target, size, options).map_err(gfx_error)?
        };
        target.set_overlay(overlay);
        #[cfg(all(has_wasm_webgpu, not(has_webgl)))]
        {
            Ok(target)
        }
        #[cfg(not(all(has_wasm_webgpu, not(has_webgl))))]
        {
            Ok(Box::new(target))
        }
    }
}

pub(in super::super) fn new_gfx(
    device: &mln_webgpu::Device,
    init: FramesInit<'_>,
) -> Result<Box<BackendGfx<mln_webgpu::RendererBackend>>, Error> {
    gfx(mln_webgpu::RendererBackend::new(device), init)
}
