//! The runtime's targets of the targets that callers describe: the
//! platform's objects that a descriptor names, which this build renders
//! into.
//!
//! The adapter vouches for the objects that a descriptor's
//! [`NativePointer`]s name, as their fields' docs say: the host keeps them
//! alive through the call, and the runtime's surface or ring takes its own
//! reference where the platform counts them.

// A kind's function fails only in the builds without its backend.
#![cfg_attr(
    any(backend_metal, backend_vulkan, backend_gl, backend_d3d12),
    expect(clippy::unnecessary_wraps, reason = "a kind's function fails only in the builds without its backend")
)]

use mln_runtime::{BorrowedRing, ExportedRing, Surface, SurfaceType};
use mln_style::error::Error;

use super::window;
use crate::api::render_target::{
    D3d12BorrowedTexturesTarget, D3d12CompositionKind, D3d12CompositionTarget, MetalBorrowedTexturesTarget,
    OpenGlBorrowedTexturesTarget, RenderTarget, VulkanBorrowedTexturesTarget, WebCanvasTarget,
    WebGlBorrowedTexturesTarget,
};
use crate::vocab::NativePointer;

/// What a target is once its objects are the runtime's.
pub(crate) enum Realized {
    /// An image that the session allocates.
    Offscreen,
    /// A window or layer, of a type that this library presents to.
    Window(Surface),
    /// The host's surface, which only a device of the host's instance or
    /// share group presents to.
    HostSurface(Surface),
    /// A canvas of the browser build's.
    Canvas(Surface),
    /// What shows a D3D12 composition swap chain.
    Composition(Surface),
    /// A ring of the host's textures.
    Borrowed(BorrowedRing),
    /// A ring of the library's images, which it exports.
    Exported(ExportedRing),
}

/// The type of surface of a window or layer target, which says which
/// devices present to it.
pub(crate) fn window_kind(target: &RenderTarget) -> Option<SurfaceType> {
    match target {
        RenderTarget::MetalLayer(_) => Some(SurfaceType::MetalLayer),
        RenderTarget::Win32Window(_) => Some(SurfaceType::Win32),
        RenderTarget::XlibWindow(_) => Some(SurfaceType::Xlib),
        RenderTarget::WaylandSurface(_) => Some(SurfaceType::Wayland),
        RenderTarget::AndroidWindow(_) => Some(SurfaceType::AndroidNdk),
        RenderTarget::OhosWindow(_) => Some(SurfaceType::OhosNdk),
        _ => None,
    }
}

/// The runtime's objects of the platform's objects that `target` names,
/// which takes the references that a surface or ring holds.
///
/// # Errors
///
/// - `ErrorKind::Unsupported` for a kind of target that this build doesn't
///   render to.
/// - `ErrorKind::InvalidArgument` for an object that its platform finds isn't
///   of the type that its field names, such as a web object of another type.
pub(crate) fn realize(target: RenderTarget) -> Result<Realized, Error> {
    use RenderTarget as D;
    let window = |window: Result<window::HostWindow, Error>| Ok(Realized::Window(Surface::window(window?)));
    match target {
        D::Offscreen(_) => Ok(Realized::Offscreen),
        D::MetalLayer(target) => metal_layer(target.layer).map(Realized::Window),
        D::Win32Window(target) => window(window::win32(target.window)),
        D::XlibWindow(target) => window(window::xlib(target.display, target.window)),
        D::WaylandSurface(target) => window(Ok(window::wayland(target.display, target.surface))),
        D::AndroidWindow(target) => window(window::android(target.window)),
        D::OhosWindow(target) => window(window::ohos(target.window)),
        D::VulkanSurface(target) => vulkan_surface(target.surface.0.get()).map(Realized::HostSurface),
        D::OpenGlSurface(target) => open_gl_surface(target.surface).map(Realized::HostSurface),
        D::MetalBorrowedTextures(ring) => metal_ring(&ring).map(Realized::Borrowed),
        D::VulkanBorrowedTextures(ring) => vulkan_ring(&ring).map(Realized::Borrowed),
        D::OpenGlBorrowedTextures(ring) => open_gl_ring(&ring).map(Realized::Borrowed),
        D::WebGlBorrowedTextures(ring) => web_gl_ring(&ring).map(Realized::Borrowed),
        D::WebGpuBorrowedTextures(_) => Err(Error::unsupported(
            "WebGPU rings render on a wrapped GPUDevice, which this library's WebGPU can't wrap yet \
             (https://github.com/maplibre/mln-rs/issues/263)",
        )),
        D::D3d12BorrowedTextures(ring) => d3d12_ring(&ring).map(Realized::Borrowed),
        D::ExportedRing(ring) => ExportedRing::try_from(&ring).map(Realized::Exported),
        D::WebCanvas(target) => web_canvas(&target).map(Realized::Canvas),
        D::D3d12Composition(target) => composition(&target).map(Realized::Composition),
    }
}

/// A `CAMetalLayer`, which the surface retains.
fn metal_layer(layer: NativePointer) -> Result<Surface, Error> {
    #[cfg(backend_metal)]
    {
        // SAFETY: the host's live `CAMetalLayer*`, as the target's docs say;
        // the surface retains it.
        Ok(Surface::metal_layer(unsafe { mln_mtl::Layer::from_raw(layer.as_non_null()) }))
    }
    #[cfg(not(backend_metal))]
    {
        let _ = layer;
        Err(Error::unsupported("this build has no Metal layers"))
    }
}

/// The host's `VkSurfaceKHR`.
fn vulkan_surface(surface: u64) -> Result<Surface, Error> {
    #[cfg(backend_vulkan)]
    {
        // SAFETY: the host's surface, which the target's docs keep alive; an
        // attach checks that it is of the device's instance as far as it can:
        // the device must be a Vulkan device.
        Ok(Surface::vulkan(unsafe { mln_vulkan::HostSurface::from_raw(surface) }))
    }
    #[cfg(not(backend_vulkan))]
    {
        let _ = surface;
        Err(Error::unsupported("Vulkan targets are not supported by this build"))
    }
}

/// The host's `EGLSurface`, or `HDC` on Windows.
fn open_gl_surface(surface: NativePointer) -> Result<Surface, Error> {
    #[cfg(all(backend_gl, unix))]
    {
        // SAFETY: the host's surface, which the target's docs keep alive; an
        // attach checks that the device wraps a context of the host's.
        Ok(Surface::gl(unsafe { mln_gl::HostSurface::from_raw(surface.as_non_null()) }))
    }
    #[cfg(all(backend_gl, windows))]
    {
        // SAFETY: the host's `HDC`, which the target's docs keep alive; an
        // attach checks that the device wraps a WGL context of the host's.
        Ok(Surface::gl(unsafe { mln_gl::HostSurface::from_hdc(surface.as_non_null()) }))
    }
    #[cfg(not(backend_gl))]
    {
        let _ = surface;
        Err(Error::unsupported("OpenGL surfaces of the host's are not supported by this build"))
    }
}

/// A ring of the host's Metal textures, which it retains.
fn metal_ring(ring: &MetalBorrowedTexturesTarget) -> Result<BorrowedRing, Error> {
    #[cfg(backend_metal)]
    {
        let pointers = |textures: &[crate::api::render_target::MetalBorrowedTexture]| {
            textures.iter().map(|texture| texture.texture.as_non_null()).collect::<Vec<_>>()
        };
        let physical = mln_gfx::Size::new(ring.physical_width, ring.physical_height);
        // SAFETY: the host's live `id<MTLTexture>`s, as the target's docs
        // say; the ring retains them.
        let textures = unsafe {
            mln_mtl::BorrowedTextures::from_raw(&pointers(&ring.textures), &pointers(&ring.depth_textures), physical)
        };
        Ok(BorrowedRing::metal(textures))
    }
    #[cfg(not(backend_metal))]
    {
        let _ = ring;
        Err(Error::unsupported("Metal textures are not supported by this build"))
    }
}

/// A ring of the host's Vulkan images.
fn vulkan_ring(ring: &VulkanBorrowedTexturesTarget) -> Result<BorrowedRing, Error> {
    #[cfg(backend_vulkan)]
    {
        use mln_vulkan::ash::vk::{self, Handle as _};

        use crate::api::render_target::{VulkanBorrowedTexture, VulkanImageOwner};
        let borrowed = |textures: &[VulkanBorrowedTexture]| {
            textures
                .iter()
                .map(|texture| mln_vulkan::BorrowedImage {
                    image: vk::Image::from_raw(texture.image.0.get()),
                    view: vk::ImageView::from_raw(texture.image_view.0.get()),
                })
                .collect::<Vec<_>>()
        };
        Ok(BorrowedRing::vulkan(mln_vulkan::BorrowedImages {
            images: borrowed(&ring.textures),
            size: mln_gfx::Size::new(ring.physical_width, ring.physical_height),
            format: vk::Format::from_raw(ring.format as i32),
            final_layout: vk::ImageLayout::from_raw(ring.final_layout as i32),
            owner: match ring.owner {
                VulkanImageOwner::GraphicsQueue => mln_vulkan::ImageOwner::GraphicsQueue,
                VulkanImageOwner::External => mln_vulkan::ImageOwner::External,
                VulkanImageOwner::Foreign => mln_vulkan::ImageOwner::Foreign,
            },
            depth: (!ring.depth_textures.is_empty()).then(|| mln_vulkan::BorrowedDepth {
                images: borrowed(&ring.depth_textures),
                format: vk::Format::from_raw(ring.depth_format as i32),
                final_layout: vk::ImageLayout::from_raw(ring.depth_final_layout as i32),
            }),
        }))
    }
    #[cfg(not(backend_vulkan))]
    {
        let _ = ring;
        Err(Error::unsupported("Vulkan targets are not supported by this build"))
    }
}

/// A ring of the host's OpenGL textures, by name.
fn open_gl_ring(ring: &OpenGlBorrowedTexturesTarget) -> Result<BorrowedRing, Error> {
    #[cfg(backend_gl)]
    {
        let names = |textures: &[crate::api::render_target::OpenGlBorrowedTexture]| {
            textures.iter().map(|texture| texture.texture.get()).collect()
        };
        Ok(BorrowedRing::gl(mln_gl::BorrowedTextures {
            textures: names(&ring.textures),
            size: mln_gfx::Size::new(ring.physical_width, ring.physical_height),
            depth_textures: names(&ring.depth_textures),
        }))
    }
    #[cfg(not(backend_gl))]
    {
        let _ = ring;
        Err(Error::unsupported("OpenGL textures of the host's are not supported by this build"))
    }
}

/// A ring of the host's WebGL2 textures.
///
/// Distinct web objects may name one texture, which the ring checks once it
/// has the textures.
fn web_gl_ring(ring: &WebGlBorrowedTexturesTarget) -> Result<BorrowedRing, Error> {
    #[cfg(all(target_family = "wasm", feature = "gl"))]
    {
        use wasm_bindgen::JsCast as _;

        use crate::api::render_target::WebGlBorrowedTexture;
        let name = "the web_gl_borrowed_textures target";
        let resolve = |textures: &[WebGlBorrowedTexture], field: &str| {
            textures
                .iter()
                .map(|texture| {
                    let texture = crate::web::object(texture.texture)?
                        .dyn_into::<web_sys::WebGlTexture>()
                        .map_err(|_| Error::invalid_argument(format!("{name}'s {field} must name WebGLTextures")))?;
                    Ok(mln_gl::WebTexture::new(texture))
                })
                .collect::<Result<Vec<_>, Error>>()
        };
        let textures = resolve(&ring.textures, "textures")?;
        if !super::distinct(&textures, Clone::clone) {
            return Err(Error::invalid_argument(format!("{name} must name distinct textures")));
        }
        let depth_textures = resolve(&ring.depth_textures, "depth_textures")?;
        if !super::distinct(&depth_textures, Clone::clone) {
            return Err(Error::invalid_argument(format!("{name} must name distinct depth textures")));
        }
        Ok(BorrowedRing::gl(mln_gl::BorrowedTextures {
            textures,
            size: mln_gfx::Size::new(ring.physical_width, ring.physical_height),
            depth_textures,
        }))
    }
    #[cfg(not(all(target_family = "wasm", feature = "gl")))]
    {
        let _ = ring;
        Err(Error::unsupported("WebGL2 textures of the host's are not supported by this build"))
    }
}

/// A ring of the host's D3D12 resources, which it references.
fn d3d12_ring(ring: &D3d12BorrowedTexturesTarget) -> Result<BorrowedRing, Error> {
    #[cfg(backend_d3d12)]
    {
        use mln_d3d12::windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_STATES, ID3D12Resource};
        use mln_d3d12::windows::core::Interface as _;

        use crate::api::render_target::D3d12BorrowedTexture;
        let resources = |textures: &[D3d12BorrowedTexture]| {
            textures
                .iter()
                .filter_map(|texture| {
                    let raw = texture.resource.as_non_null().as_ptr();
                    // SAFETY: the host's live `ID3D12Resource`s, as the
                    // target's docs say; the clones are the ring's
                    // references.
                    unsafe { ID3D12Resource::from_raw_borrowed(&raw) }.cloned()
                })
                .collect()
        };
        Ok(BorrowedRing::d3d12(mln_d3d12::BorrowedTextures {
            textures: resources(&ring.textures),
            size: mln_gfx::Size::new(ring.physical_width, ring.physical_height),
            state: D3D12_RESOURCE_STATES(ring.state as i32),
            depth_textures: resources(&ring.depth_textures),
            depth_state: D3D12_RESOURCE_STATES(ring.depth_state as i32),
        }))
    }
    #[cfg(not(backend_d3d12))]
    {
        let _ = ring;
        Err(Error::unsupported("D3D12 textures are not supported by this build"))
    }
}

/// A canvas of the browser build's, which presents to it.
fn web_canvas(target: &WebCanvasTarget) -> Result<Surface, Error> {
    let format = target.canvas_format()?;
    #[cfg(target_family = "wasm")]
    {
        Surface::web_canvas(crate::web::object(target.canvas)?, format)
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let _ = format;
        Err(Error::unsupported("only the browser build presents to a canvas"))
    }
}

/// The surface of a composition swap chain that the target's visual or
/// panel shows, which references it.
fn composition(target: &D3d12CompositionTarget) -> Result<Surface, Error> {
    #[cfg(backend_d3d12)]
    {
        let object = target.object.as_non_null().as_ptr();
        let composition = if target.kind == D3d12CompositionKind::Visual {
            // SAFETY: the host's live COM object, as the target's docs say.
            unsafe { mln_d3d12::Composition::from_visual(object) }
        } else {
            // SAFETY: as above.
            unsafe { mln_d3d12::Composition::from_swap_chain_panel(object) }
        };
        Ok(Surface::d3d12_composition(composition.map_err(crate::gpu_device::gfx_error)?))
    }
    #[cfg(not(backend_d3d12))]
    {
        let _ = (target, D3d12CompositionKind::Visual);
        Err(Error::unsupported("D3D12 composition swap chains are not supported by this build"))
    }
}

#[cfg(test)]
mod tests {
    use mln_style::size::Size;

    use super::*;
    use crate::api::render_target::{self as api, MetalLayerTarget, OffscreenTarget, WaylandSurfaceTarget};

    const SIZE: Size = Size::new(8, 8);

    /// A pointer that no object is at, which only a target whose
    /// realization keeps handles without using them takes.
    fn fake() -> NativePointer {
        NativePointer::new(core::ptr::NonNull::<core::ffi::c_void>::dangling().as_ptr()).unwrap()
    }

    #[test]
    fn a_target_realizes_as_the_objects_of_its_kind_on_the_platforms_that_have_them() {
        let wayland =
            RenderTarget::WaylandSurface(WaylandSurfaceTarget { logical_size: SIZE, display: fake(), surface: fake() });
        assert!(matches!(realize(wayland), Ok(Realized::Window(_))));
        assert!(matches!(
            realize(RenderTarget::Offscreen(OffscreenTarget { logical_size: SIZE })),
            Ok(Realized::Offscreen)
        ));

        let unsupported = |target| realize(target).err().map(|error| error.kind);
        // Realizing a window of these kinds takes a reference to it: only a
        // platform without them takes a fake one.
        #[cfg(not(target_os = "android"))]
        assert_eq!(
            unsupported(RenderTarget::AndroidWindow(api::AndroidWindowTarget { logical_size: SIZE, window: fake() })),
            Some(mln_style::error::ErrorKind::Unsupported)
        );
        #[cfg(not(target_env = "ohos"))]
        assert_eq!(
            unsupported(RenderTarget::OhosWindow(api::OhosWindowTarget { logical_size: SIZE, window: fake() })),
            Some(mln_style::error::ErrorKind::Unsupported)
        );
        #[cfg(not(backend_metal))]
        assert_eq!(
            unsupported(RenderTarget::MetalLayer(MetalLayerTarget { logical_size: SIZE, layer: fake() })),
            Some(mln_style::error::ErrorKind::Unsupported)
        );
        assert_eq!(
            window_kind(&RenderTarget::MetalLayer(MetalLayerTarget { logical_size: SIZE, layer: fake() })),
            Some(SurfaceType::MetalLayer)
        );
    }
}
