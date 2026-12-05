//! The render targets that callers describe ([`crate::api::render_target`]):
//! their checks, and the runtime's targets of them.
//!
//! The checks here need no platform's objects: sizes, ring depths, distinct
//! textures, and the values that a backend takes. The private `realize`
//! module makes the platform's objects that a target names, such as a
//! window's surface or a ring of the host's textures, and `window` the
//! windows among them.

mod realize;
mod window;

use mln_runtime::{CanvasFormat, ExportKind, ExportKinds, ExportedRing, SyncKind, SyncKinds};
use mln_style::error::Error;
use mln_style::size::Size;
pub(crate) use realize::{Realized, realize, window_kind};

use crate::api::map::LogicalExtent;
use crate::api::render_target::{
    D3d12BorrowedTexturesTarget, ExportedRingTarget, GpuExportKind, GpuExportKinds, GpuSyncKinds,
    MetalBorrowedTexturesTarget, OpenGlBorrowedTexturesTarget, PhysicalSize, RenderTarget, TEXTURE_RING_MAX_DEPTH,
    VulkanBorrowedTexture, VulkanBorrowedTexturesTarget, WebCanvasTarget, WebGlBorrowedTexturesTarget,
    WebGpuBorrowedTexturesTarget,
};

/// `GL_TEXTURE_2D`, the only target of a ring's OpenGL textures.
const GL_TEXTURE_2D: u32 = 0x0DE1;

/// `VK_IMAGE_LAYOUT_PREINITIALIZED`, which, like `VK_IMAGE_LAYOUT_UNDEFINED`
/// (0), no render pass leaves an image in.
const VK_IMAGE_LAYOUT_PREINITIALIZED: u32 = 8;

/// The pixels that `extent` covers, by the rule that the runtime sizes its
/// targets by ([`mln_runtime::LogicalExtent::physical_size`]).
///
/// # Errors
///
/// Fails with `ErrorKind::InvalidArgument` when the extent's size or scale
/// factor isn't positive, or when the scaled size doesn't fit in a `u32`.
pub fn physical_size(extent: LogicalExtent) -> Result<PhysicalSize, Error> {
    let extent = mln_runtime::LogicalExtent::try_from(extent)?;
    let size = extent
        .physical_size()
        .ok_or_else(|| Error::invalid_argument("the extent's scaled size is too large for 32 bits"))?;
    Ok(PhysicalSize { width: size.width, height: size.height })
}

impl RenderTarget {
    /// The target's size in logical pixels, which sets the map's size.
    #[must_use]
    pub fn logical_size(&self) -> Size {
        match self {
            Self::Offscreen(target) => target.logical_size,
            Self::MetalLayer(target) => target.logical_size,
            Self::Win32Window(target) => target.logical_size,
            Self::XlibWindow(target) => target.logical_size,
            Self::WaylandSurface(target) => target.logical_size,
            Self::AndroidWindow(target) => target.logical_size,
            Self::OhosWindow(target) => target.logical_size,
            Self::VulkanSurface(target) => target.logical_size,
            Self::OpenGlSurface(target) => target.logical_size,
            Self::MetalBorrowedTextures(target) => target.logical_size,
            Self::VulkanBorrowedTextures(target) => target.logical_size,
            Self::OpenGlBorrowedTextures(target) => target.logical_size,
            Self::WebGpuBorrowedTextures(target) => target.logical_size,
            Self::ExportedRing(target) => target.logical_size,
            Self::WebCanvas(target) => target.logical_size,
            Self::D3d12BorrowedTextures(target) => target.logical_size,
            Self::D3d12Composition(target) => target.logical_size,
            Self::WebGlBorrowedTextures(target) => target.logical_size,
        }
    }

    /// The kind of target, as its errors name it.
    #[must_use]
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Offscreen(_) => "offscreen",
            Self::MetalLayer(_) => "metal_layer",
            Self::Win32Window(_) => "win32_window",
            Self::XlibWindow(_) => "xlib_window",
            Self::WaylandSurface(_) => "wayland_surface",
            Self::AndroidWindow(_) => "android_window",
            Self::OhosWindow(_) => "ohos_window",
            Self::VulkanSurface(_) => "vulkan_surface",
            Self::OpenGlSurface(_) => "open_gl_surface",
            Self::MetalBorrowedTextures(_) => "metal_borrowed_textures",
            Self::VulkanBorrowedTextures(_) => "vulkan_borrowed_textures",
            Self::OpenGlBorrowedTextures(_) => "open_gl_borrowed_textures",
            Self::WebGpuBorrowedTextures(_) => "web_gpu_borrowed_textures",
            Self::ExportedRing(_) => "exported_ring",
            Self::WebCanvas(_) => "web_canvas",
            Self::D3d12BorrowedTextures(_) => "d3d12_borrowed_textures",
            Self::D3d12Composition(_) => "d3d12_composition",
            Self::WebGlBorrowedTextures(_) => "web_gl_borrowed_textures",
        }
    }

    /// Checks what the target's descriptor says of itself, on every
    /// platform: a positive logical size, and each kind's own rules, such as
    /// a ring's depth and distinct textures.
    ///
    /// # Errors
    ///
    /// Fails with `ErrorKind::InvalidArgument`, whose message names the kind
    /// of target, when the descriptor breaks a rule.
    pub fn validate(&self) -> Result<(), Error> {
        let name = format!("the {} target", self.kind_name());
        let size = self.logical_size();
        if size.width == 0 || size.height == 0 {
            return Err(Error::invalid_argument(format!("{name}'s logical_size dimensions must be positive")));
        }
        match self {
            Self::VulkanSurface(target) if target.surface.0 == 0 => {
                Err(Error::invalid_argument(format!("{name}'s surface must not be null")))
            }
            Self::MetalBorrowedTextures(ring) => metal_ring(ring, &name),
            Self::VulkanBorrowedTextures(ring) => vulkan_ring(ring, &name),
            Self::OpenGlBorrowedTextures(ring) => open_gl_ring(ring, &name),
            Self::WebGlBorrowedTextures(ring) => web_gl_ring(ring, &name),
            Self::WebGpuBorrowedTextures(ring) => web_gpu_ring(ring, &name),
            Self::D3d12BorrowedTextures(ring) => d3d12_ring(ring, &name),
            Self::ExportedRing(ring) => checked_exported_ring(ring, &name).map(drop),
            Self::WebCanvas(target) => canvas_format(target, &name).map(drop),
            _ => Ok(()),
        }
    }
}

impl WebCanvasTarget {
    /// The format to configure the canvas with, or none for the one that
    /// the device's adapter prefers.
    ///
    /// # Errors
    ///
    /// Fails with `ErrorKind::InvalidArgument` for a format that a canvas
    /// doesn't take.
    pub fn canvas_format(&self) -> Result<Option<CanvasFormat>, Error> {
        canvas_format(self, "the web_canvas target")
    }
}

impl TryFrom<&ExportedRingTarget> for ExportedRing {
    type Error = Error;

    /// The ring that the target asks for, which keeps no depth for the host.
    fn try_from(ring: &ExportedRingTarget) -> Result<Self, Error> {
        checked_exported_ring(ring, "the exported_ring target")
    }
}

impl From<GpuSyncKinds> for SyncKinds {
    fn from(kinds: GpuSyncKinds) -> Self {
        kinds.iter().map(SyncKind::from).fold(SyncKinds::NONE, SyncKinds::with)
    }
}

impl From<GpuExportKinds> for ExportKinds {
    fn from(kinds: GpuExportKinds) -> Self {
        kinds
            .iter()
            .filter_map(|kind| match kind {
                GpuExportKind::None => None,
                GpuExportKind::IoSurface => Some(ExportKind::IoSurface),
                GpuExportKind::DmaBuf => Some(ExportKind::DmaBuf),
                GpuExportKind::AndroidHardwareBuffer => Some(ExportKind::AndroidHardwareBuffer),
                GpuExportKind::DxgiSharedHandle => Some(ExportKind::DxgiSharedHandle),
                GpuExportKind::OpaqueFd => Some(ExportKind::OpaqueFd),
            })
            .fold(ExportKinds::NONE, ExportKinds::with)
    }
}

/// Checks a borrowed ring's textures: from one to
/// [`TEXTURE_RING_MAX_DEPTH`], distinct by `key`, of a positive size, and
/// its depth textures: none, or one for each texture.
fn ring<T, K: PartialEq>(
    textures: &[T],
    depth_textures: &[T],
    (width, height): (u32, u32),
    name: &str,
    key: impl Fn(&T) -> K,
) -> Result<(), Error> {
    if textures.is_empty() {
        return Err(Error::invalid_argument(format!("{name} needs at least one texture")));
    }
    if textures.len() > TEXTURE_RING_MAX_DEPTH as usize {
        return Err(Error::invalid_argument(format!(
            "{name} has more textures than a ring holds ({TEXTURE_RING_MAX_DEPTH})"
        )));
    }
    if width == 0 || height == 0 {
        return Err(Error::invalid_argument(format!("{name}'s physical texture dimensions must be positive")));
    }
    if !distinct(textures, &key) {
        return Err(Error::invalid_argument(format!("{name} must name distinct textures")));
    }
    if !depth_textures.is_empty() && depth_textures.len() != textures.len() {
        return Err(Error::invalid_argument(format!("{name} needs one depth texture for each texture, or none")));
    }
    Ok(())
}

/// Whether no two of `items` have the same `key`.
fn distinct<T, K: PartialEq>(items: &[T], key: impl Fn(&T) -> K) -> bool {
    items.iter().enumerate().all(|(index, item)| !items[..index].iter().any(|earlier| key(earlier) == key(item)))
}

fn metal_ring(ring: &MetalBorrowedTexturesTarget, name: &str) -> Result<(), Error> {
    let size = (ring.physical_width, ring.physical_height);
    self::ring(&ring.textures, &ring.depth_textures, size, name, |texture| texture.texture)
}

fn vulkan_ring(ring: &VulkanBorrowedTexturesTarget, name: &str) -> Result<(), Error> {
    let size = (ring.physical_width, ring.physical_height);
    self::ring(&ring.textures, &ring.depth_textures, size, name, |texture| texture.image)?;
    let named = |texture: &VulkanBorrowedTexture| texture.image.0 != 0 && texture.image_view.0 != 0;
    if !ring.textures.iter().all(named) {
        return Err(Error::invalid_argument(format!("{name}'s textures need an image and an image view")));
    }
    let leaves = |layout: u32| layout != 0 && layout != VK_IMAGE_LAYOUT_PREINITIALIZED;
    if ring.format == 0 || !leaves(ring.final_layout) {
        return Err(Error::invalid_argument(format!("{name} needs a format and final_layout")));
    }
    if !ring.depth_textures.iter().all(named) {
        return Err(Error::invalid_argument(format!("{name}'s depth textures need an image and an image view")));
    }
    if !ring.depth_textures.is_empty() && (ring.depth_format == 0 || !leaves(ring.depth_final_layout)) {
        return Err(Error::invalid_argument(format!("{name} needs a depth_format and depth_final_layout")));
    }
    Ok(())
}

fn open_gl_ring(ring: &OpenGlBorrowedTexturesTarget, name: &str) -> Result<(), Error> {
    let size = (ring.physical_width, ring.physical_height);
    self::ring(&ring.textures, &ring.depth_textures, size, name, |texture| texture.texture)?;
    if ring.target != GL_TEXTURE_2D {
        return Err(Error::invalid_argument(format!("{name}'s target must be GL_TEXTURE_2D")));
    }
    Ok(())
}

fn web_gl_ring(ring: &WebGlBorrowedTexturesTarget, name: &str) -> Result<(), Error> {
    let size = (ring.physical_width, ring.physical_height);
    self::ring(&ring.textures, &ring.depth_textures, size, name, |texture| texture.texture)?;
    if !distinct(&ring.depth_textures, |texture| texture.texture) {
        return Err(Error::invalid_argument(format!("{name} must name distinct depth textures")));
    }
    Ok(())
}

fn web_gpu_ring(ring: &WebGpuBorrowedTexturesTarget, name: &str) -> Result<(), Error> {
    let size = (ring.physical_width, ring.physical_height);
    self::ring(&ring.textures, &ring.depth_textures, size, name, |texture| texture.texture)?;
    if ring.format.is_empty() {
        return Err(Error::invalid_argument(format!("{name}'s format must not be empty")));
    }
    Ok(())
}

fn d3d12_ring(ring: &D3d12BorrowedTexturesTarget, name: &str) -> Result<(), Error> {
    let size = (ring.physical_width, ring.physical_height);
    self::ring(&ring.textures, &ring.depth_textures, size, name, |texture| texture.resource)
}

fn checked_exported_ring(ring: &ExportedRingTarget, name: &str) -> Result<ExportedRing, Error> {
    if !(1..=TEXTURE_RING_MAX_DEPTH).contains(&ring.texture_count) {
        return Err(Error::invalid_argument(format!(
            "{name}'s texture_count must be from 1 to {TEXTURE_RING_MAX_DEPTH}"
        )));
    }
    if ring.export_kinds.is_empty() {
        return Err(Error::invalid_argument(format!("{name}'s export_kinds must name known kinds of image")));
    }
    if ring.export_kinds.contains(GpuExportKind::DmaBuf) && ring.dma_buf_formats.is_empty() {
        return Err(Error::invalid_argument(format!("{name} needs dma_buf_formats to export dmabufs")));
    }
    Ok(ExportedRing {
        depth: ring.texture_count as usize,
        kinds: ring.export_kinds.into(),
        dma_buf_formats: ring
            .dma_buf_formats
            .iter()
            .map(|format| mln_runtime::DmaBufFormat { fourcc: format.fourcc, modifier: format.modifier })
            .collect(),
        android_hardware_buffer_usage: ring.android_hardware_buffer_usage,
        keep_depth: false,
    })
}

fn canvas_format(target: &WebCanvasTarget, name: &str) -> Result<Option<CanvasFormat>, Error> {
    let Some(format) = target.format.as_deref() else { return Ok(None) };
    let format = CanvasFormat::from_name(format).ok_or_else(|| {
        Error::invalid_argument(format!("{name}'s format {format:?} isn't a format that a canvas takes"))
    })?;
    Ok(Some(format))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::render_target::{
        DmaBufFormat, OffscreenTarget, VulkanImageOwner, VulkanNonDispatchableHandle, VulkanSurfaceTarget,
    };

    const SIZE: Size = Size::new(8, 8);

    fn vulkan_texture(image: u64, image_view: u64) -> VulkanBorrowedTexture {
        VulkanBorrowedTexture {
            image: VulkanNonDispatchableHandle(image),
            image_view: VulkanNonDispatchableHandle(image_view),
        }
    }

    fn vulkan_ring(textures: Vec<VulkanBorrowedTexture>) -> VulkanBorrowedTexturesTarget {
        VulkanBorrowedTexturesTarget {
            logical_size: SIZE,
            physical_width: 16,
            physical_height: 16,
            textures,
            format: 37,
            final_layout: 2,
            owner: VulkanImageOwner::GraphicsQueue,
            depth_textures: Vec::new(),
            depth_format: 0,
            depth_final_layout: 0,
        }
    }

    fn exported(texture_count: u32, kinds: &[GpuExportKind]) -> ExportedRingTarget {
        ExportedRingTarget {
            logical_size: SIZE,
            texture_count,
            export_kinds: kinds.iter().copied().collect(),
            dma_buf_formats: Vec::new(),
            android_hardware_buffer_usage: 0,
        }
    }

    #[test]
    fn targets_check_their_own_rules() {
        let ring = |textures| RenderTarget::VulkanBorrowedTextures(vulkan_ring(textures));
        let deep = (1..=u64::from(TEXTURE_RING_MAX_DEPTH) + 1).map(|index| vulkan_texture(index, index)).collect();
        let cases = [
            (RenderTarget::Offscreen(OffscreenTarget { logical_size: SIZE }), None),
            (
                RenderTarget::Offscreen(OffscreenTarget { logical_size: Size::new(0, 8) }),
                Some("logical_size dimensions must be positive"),
            ),
            (
                RenderTarget::VulkanSurface(VulkanSurfaceTarget {
                    logical_size: SIZE,
                    surface: VulkanNonDispatchableHandle(0),
                }),
                Some("surface must not be null"),
            ),
            (ring(vec![vulkan_texture(1, 2)]), None),
            (ring(Vec::new()), Some("at least one texture")),
            (ring(deep), Some("more textures than a ring holds (8)")),
            (ring(vec![vulkan_texture(1, 2), vulkan_texture(1, 3)]), Some("distinct textures")),
            (ring(vec![vulkan_texture(1, 0)]), Some("an image and an image view")),
            (
                RenderTarget::VulkanBorrowedTextures(VulkanBorrowedTexturesTarget {
                    final_layout: VK_IMAGE_LAYOUT_PREINITIALIZED,
                    ..vulkan_ring(vec![vulkan_texture(1, 2)])
                }),
                Some("format and final_layout"),
            ),
            (
                RenderTarget::VulkanBorrowedTextures(VulkanBorrowedTexturesTarget {
                    depth_textures: vec![vulkan_texture(3, 4), vulkan_texture(5, 6)],
                    ..vulkan_ring(vec![vulkan_texture(1, 2)])
                }),
                Some("one depth texture for each texture"),
            ),
            (RenderTarget::ExportedRing(exported(3, &[GpuExportKind::IoSurface])), None),
            (RenderTarget::ExportedRing(exported(0, &[GpuExportKind::IoSurface])), Some("texture_count")),
            (RenderTarget::ExportedRing(exported(3, &[GpuExportKind::None])), Some("known kinds")),
            (RenderTarget::ExportedRing(exported(3, &[GpuExportKind::DmaBuf])), Some("dma_buf_formats")),
            (
                RenderTarget::WebCanvas(WebCanvasTarget {
                    logical_size: SIZE,
                    canvas: crate::vocab::WebObject::new(1).unwrap(),
                    format: Some("r8unorm".to_owned()),
                }),
                Some("isn't a format that a canvas takes"),
            ),
        ];
        for (target, error) in cases {
            let result = target.validate();
            match error {
                None => assert!(result.is_ok(), "{target:?}: {result:?}"),
                Some(error) => {
                    let message = result.unwrap_err().message;
                    assert!(message.contains(error), "{target:?}: {message}");
                    assert!(message.contains(target.kind_name()), "{message}");
                }
            }
        }
    }

    #[test]
    fn an_exported_ring_asks_for_its_kinds_and_formats() {
        let target = ExportedRingTarget {
            dma_buf_formats: vec![DmaBufFormat { fourcc: 1, modifier: 2 }],
            ..exported(2, &[GpuExportKind::DmaBuf, GpuExportKind::OpaqueFd])
        };
        let ring = ExportedRing::try_from(&target).unwrap();
        assert_eq!(ring.depth, 2);
        assert_eq!(ring.kinds, ExportKinds::of(&[ExportKind::DmaBuf, ExportKind::OpaqueFd]));
        assert_eq!(ring.dma_buf_formats, [mln_runtime::DmaBufFormat { fourcc: 1, modifier: 2 }]);
        assert!(!ring.keep_depth);
    }
}
