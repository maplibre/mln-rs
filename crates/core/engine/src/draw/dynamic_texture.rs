// A page of the dynamic texture atlas (dynamic_texture_atlas.rs), which owns
// it on the render thread. The page's texture in the context's store is made
// in its first `upload`; the tiles whose layouts are on the page find it by
// the page's id once it is (`TileAtlasTextures::resolve`).

use std::num::NonZeroU32;
use std::sync::Arc;

use etagere::{AllocId, AtlasAllocator, size2};
use mln_gfx::gpu::{Gpu, GpuImage, TextureCopy, TextureRegion};
use mln_gfx::texture2d::{SamplerState, texture_format};
use mln_gfx::types::{TextureChannelDataType, TextureFilterType, TexturePixelType, TextureWrapType};
use mln_style::bitmap::AlphaImage;
use mln_style::hash::HashMap;
use mln_style::size::Size;

use crate::draw::context::Context;
use crate::draw::store::Texture;
use crate::draw::texture2d::texture_size;
use crate::image::ImageFrame;
use crate::text::atlas::RectU16;
use crate::text::glyph::Glyph;

/// Identifies a bin within a dynamic texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct DynamicTextureBinId(NonZeroU32);

impl DynamicTextureBinId {
    fn new(id: u32) -> Option<Self> {
        NonZeroU32::new(id).map(Self)
    }

    /// The id of a page's first bin.
    pub(crate) const fn first() -> Self {
        Self(NonZeroU32::MIN)
    }

    fn next(self) -> Option<Self> {
        self.0.get().checked_add(1).and_then(Self::new)
    }
}

/// A bin of a dynamic texture.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TextureHandle {
    id: DynamicTextureBinId,
    rectangle: RectU16,
    needs_upload: bool,
}

impl TextureHandle {
    #[must_use]
    pub(crate) fn id(&self) -> DynamicTextureBinId {
        self.id
    }

    #[must_use]
    pub(crate) fn rectangle(&self) -> &RectU16 {
        &self.rectangle
    }

    #[must_use]
    pub(crate) fn is_upload_needed(&self) -> bool {
        self.needs_upload
    }
}

/// Handles compare by id.
impl PartialEq for TextureHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for TextureHandle {}

/// An allocated bin and the handles that share it.
struct Bin {
    alloc_id: AllocId,
    rectangle: RectU16,
    /// Height of the underlying shelf allocation (`>= rectangle.h`). Pixels
    /// below `rectangle.h` up to `alloc_height` belong exclusively to this
    /// bin and are never assigned to another bin while it is live.
    alloc_height: u16,
    refcount: u32,
}

/// The pixels queued for a bin.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum QueuedPixels {
    /// Clear a new or recycled bin. A pending native copy fills the center.
    Transparent { padding: u16 },
    /// The bin's pixels, row by row.
    Bytes(Vec<u8>),
    /// A glyph's bitmap, `padding` pixels in from the bin's corner, with the
    /// rest of the bin clear. The upload pads it, so that the queue holds no
    /// copy of a glyph the atlas keeps alive anyway.
    Glyph { glyph: Arc<Glyph>, padding: u16 },
}

/// A texture atlas page of images or glyphs: its bins, and the pixels queued
/// for the frame's next upload.
pub(crate) struct DynamicTexture {
    size: Size,
    pixel_format: TexturePixelType,
    allocator: AtlasAllocator,
    /// The allocated bins, by handle id.
    bins: HashMap<DynamicTextureBinId, Bin>,
    /// The highest handle id given out or asked for; a new bin without an id
    /// takes the next one.
    max_id: Option<DynamicTextureBinId>,
    /// The images queued for the frame's next upload, keyed by handle id.
    images_to_upload: HashMap<DynamicTextureBinId, (RectU16, QueuedPixels)>,
    /// GPU copies follow initial clears, so a newly leased bin never
    /// samples an old occupant's padding.
    copies: HashMap<DynamicTextureBinId, (Arc<ImageFrame>, Vec<TextureCopy>)>,
    /// The GPU texture, from the first upload.
    texture: Option<Texture>,
}

impl std::fmt::Debug for DynamicTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicTexture").field("size", &self.size).finish_non_exhaustive()
    }
}

fn pixel_stride(pixel_type: TexturePixelType) -> usize {
    match pixel_type {
        TexturePixelType::Alpha | TexturePixelType::Luminance => 1,
        TexturePixelType::Rgba | TexturePixelType::Stencil | TexturePixelType::Depth => 4,
    }
}

/// Blits `pixels` for `rect` at horizontal offset `x_offset` inside a zeroed
/// strip buffer of width `strip_width` pixels and `stride` bytes per pixel.
fn blit_into_strip(
    strip: &mut [u8],
    strip_width: usize,
    stride: usize,
    x_offset: usize,
    rect: RectU16,
    pixels: &QueuedPixels,
) {
    let w = usize::from(rect.w);
    let h = usize::from(rect.h);
    let strip_row_bytes = strip_width * stride;
    match pixels {
        QueuedPixels::Bytes(data) => {
            let row_bytes = w * stride;
            let dst_x = x_offset * stride;
            for (row, source) in (0..h).zip(data.chunks_exact(row_bytes)) {
                let start = row * strip_row_bytes + dst_x;
                if let Some(target) = strip.get_mut(start..start + row_bytes) {
                    target.copy_from_slice(source);
                }
            }
        }
        QueuedPixels::Glyph { glyph, padding } => {
            let pad = usize::from(*padding);
            let bitmap_width = glyph.bitmap.size.width as usize;
            if bitmap_width == 0 || pad.saturating_add(bitmap_width) > w {
                return;
            }
            for (row, source) in (pad..h).zip(glyph.bitmap.data.chunks_exact(bitmap_width)) {
                let start = row * strip_row_bytes + x_offset + pad;
                if let Some(target) = strip.get_mut(start..start + bitmap_width) {
                    target.copy_from_slice(source);
                }
            }
        }
        QueuedPixels::Transparent { .. } => {}
    }
}

/// Writes into `padded` the pixels of a bin of `rect`'s size that holds
/// `bitmap` `padding` pixels in from its corner, the rest clear.
fn pad_glyph(bitmap: &AlphaImage, rect: RectU16, padding: u16, padded: &mut Vec<u8>) {
    let width = usize::from(rect.w);
    let padding = usize::from(padding);
    let bitmap_width = bitmap.size.width as usize;
    padded.clear();
    padded.resize(width * usize::from(rect.h), 0);
    if width == 0 || bitmap_width == 0 {
        return;
    }
    for (row, source) in padded.chunks_exact_mut(width).skip(padding).zip(bitmap.data.chunks_exact(bitmap_width)) {
        if let Some(target) = row.get_mut(padding..padding + bitmap_width) {
            target.copy_from_slice(source);
        }
    }
}

fn clear_rect(
    context: &mut Context,
    gpu: &mut dyn Gpu,
    texture: &Texture,
    zeros: &mut Vec<u8>,
    rect: RectU16,
) -> Result<(), mln_gfx::gpu::GpuError> {
    zeros.resize(usize::from(rect.w) * usize::from(rect.h) * 4, 0);
    context.upload_texture_region(
        gpu,
        texture,
        zeros,
        mln_gfx::Size::new(u32::from(rect.w), u32::from(rect.h)),
        u32::from(rect.x),
        u32::from(rect.y),
    )
}

fn clear_bin(
    context: &mut Context,
    gpu: &mut dyn Gpu,
    texture: &Texture,
    zeros: &mut Vec<u8>,
    rect: RectU16,
    padding: u16,
    border_only: bool,
) -> Result<(), mln_gfx::gpu::GpuError> {
    let (x, y, w, h) = (rect.x, rect.y, rect.w, rect.h);
    if border_only {
        clear_rect(context, gpu, texture, zeros, RectU16 { x, y, w, h: padding })?;
        clear_rect(context, gpu, texture, zeros, RectU16 { x, y: y + h - padding, w, h: padding })?;
        clear_rect(context, gpu, texture, zeros, RectU16 { x, y: y + padding, w: padding, h: h - 2 * padding })?;
        clear_rect(
            context,
            gpu,
            texture,
            zeros,
            RectU16 { x: x + w - padding, y: y + padding, w: padding, h: h - 2 * padding },
        )
    } else {
        (0..h).step_by(64).try_for_each(|row| {
            clear_rect(context, gpu, texture, zeros, RectU16 { x, y: y + row, w, h: (h - row).min(64) })
        })
    }
}

impl DynamicTexture {
    pub(crate) fn new(size: Size, pixel_type: TexturePixelType) -> Self {
        DynamicTexture {
            size,
            pixel_format: pixel_type,
            allocator: AtlasAllocator::new(size2(size.width as i32, size.height as i32)),
            bins: HashMap::default(),
            max_id: None,
            images_to_upload: HashMap::default(),
            copies: HashMap::default(),
            texture: None,
        }
    }

    /// The page's texture in the context's store, from the first upload.
    pub(crate) fn texture(&self) -> Option<&Texture> {
        self.texture.as_ref()
    }

    pub(crate) fn size(&self) -> Size {
        self.size
    }

    pub(crate) fn pixel_format(&self) -> TexturePixelType {
        self.pixel_format
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.bins.is_empty()
    }

    /// The rectangle of the bin with id `id`, if it has one.
    pub(crate) fn bin(&self, id: DynamicTextureBinId) -> Option<RectU16> {
        self.bins.get(&id).map(|bin| bin.rectangle)
    }

    /// Reserves a bin of `size`, or another reference to the bin with `id` if
    /// it has one. `None` asks for a new bin with a fresh id. The handle needs
    /// an upload when its bin is new.
    pub(crate) fn reserve_size(&mut self, size: Size, id: Option<DynamicTextureBinId>) -> Option<TextureHandle> {
        if let Some(id) = id
            && let Some(bin) = self.bins.get_mut(&id)
        {
            bin.refcount += 1;
            return Some(TextureHandle { id, rectangle: bin.rectangle, needs_upload: false });
        }
        let id = match id {
            Some(id) => id,
            None => match self.max_id {
                Some(max_id) => max_id.next()?,
                None => DynamicTextureBinId::first(),
            },
        };
        let width = u16::try_from(size.width).ok()?;
        let height = u16::try_from(size.height).ok()?;
        let allocation = self.allocator.allocate(size2(i32::from(width), i32::from(height)))?;
        self.max_id = Some(self.max_id.map_or(id, |max_id| max_id.max(id)));
        // The allocation can be taller than asked for; the bin is the size
        // asked for, at its corner.
        let min = allocation.rectangle.min;
        let max = allocation.rectangle.max;
        let rectangle = RectU16 { x: min.x as u16, y: min.y as u16, w: width, h: height };
        let alloc_height = (max.y - min.y).max(i32::from(height)).min(self.size.height as i32 - min.y) as u16;
        self.bins.insert(id, Bin { alloc_id: allocation.id, rectangle, alloc_height, refcount: 1 });
        Some(TextureHandle { id, rectangle, needs_upload: true })
    }

    pub(crate) fn add_image(
        &mut self,
        pixel_data: Vec<u8>,
        image_size: Size,
        id: Option<DynamicTextureBinId>,
    ) -> Option<TextureHandle> {
        let mut tex_handle = self.reserve_size(image_size, id)?;
        if tex_handle.is_upload_needed() {
            self.upload_image(pixel_data, &mut tex_handle);
        }
        Some(tex_handle)
    }

    /// Queues `pixel_data`, the pixels of the handle's rectangle, for the
    /// frame's next upload.
    pub(crate) fn upload_image(&mut self, pixel_data: Vec<u8>, tex_handle: &mut TextureHandle) {
        let rect = tex_handle.rectangle;
        debug_assert_eq!(pixel_data.len(), usize::from(rect.w) * usize::from(rect.h) * pixel_stride(self.pixel_format));
        self.queue(tex_handle, QueuedPixels::Bytes(pixel_data));
    }

    /// Queues `glyph`'s bitmap, `padding` pixels in from the corner of the
    /// handle's rectangle, for the frame's next upload.
    pub(crate) fn upload_glyph(&mut self, glyph: Arc<Glyph>, padding: u16, tex_handle: &mut TextureHandle) {
        self.queue(tex_handle, QueuedPixels::Glyph { glyph, padding });
    }

    /// Queues a transparent clear for a newly allocated bin.
    pub(crate) fn upload_clear(&mut self, padding: u16, tex_handle: &mut TextureHandle) {
        self.queue(tex_handle, QueuedPixels::Transparent { padding });
    }

    fn queue(&mut self, tex_handle: &mut TextureHandle, pixels: QueuedPixels) {
        self.images_to_upload.entry(tex_handle.id).or_insert((tex_handle.rectangle, pixels));
        tex_handle.needs_upload = false;
    }

    /// Queues new pixels for the bin with id `id`, replacing any still
    /// queued for it: a same-size image update.
    pub(crate) fn queue_upload(&mut self, id: DynamicTextureBinId, rect: RectU16, data: Vec<u8>) {
        self.copies.remove(&id);
        self.images_to_upload.insert(id, (rect, QueuedPixels::Bytes(data)));
    }

    /// Queues a transparent clear for an existing bin, replacing any pending
    /// upload or GPU copy.
    pub(crate) fn clear_image(&mut self, id: DynamicTextureBinId, rect: RectU16, padding: u16) {
        self.copies.remove(&id);
        self.images_to_upload.insert(id, (rect, QueuedPixels::Transparent { padding }));
    }

    /// Queues a GPU copy for `id`, discarding any superseded CPU pixel upload
    /// while preserving a pending padding clear.
    pub(crate) fn queue_frame(
        &mut self,
        id: DynamicTextureBinId,
        rect: RectU16,
        frame: &Arc<ImageFrame>,
        padding: u16,
        pattern: bool,
    ) {
        let ImageFrame::Texture { region, .. } = frame.as_ref() else { return };
        if matches!(self.images_to_upload.get(&id), Some((_, QueuedPixels::Bytes(_)))) {
            self.images_to_upload.remove(&id);
        }
        let (x, y) = (u32::from(rect.x + padding), u32::from(rect.y + padding));
        let mut copies = Vec::with_capacity(if pattern { 5 } else { 1 });
        copies.push(TextureCopy { source: *region, x, y });
        if pattern {
            let (w, h) = (region.size.width, region.size.height);
            let mut edge = |sx: u32, sy: u32, width, height, x, y| {
                copies.push(TextureCopy {
                    source: TextureRegion {
                        x: region.x + sx,
                        y: region.y + sy,
                        size: mln_gfx::Size::new(width, height),
                    },
                    x,
                    y,
                });
            };
            edge(0, h - 1, w, 1, x, y - 1);
            edge(0, 0, w, 1, x, y + h);
            edge(w - 1, 0, 1, h, x - 1, y);
            edge(0, 0, 1, h, x + w, y);
        }
        self.copies.insert(id, (Arc::clone(frame), copies));
    }

    #[cfg(test)]
    pub(crate) fn queued_copies(&self, id: DynamicTextureBinId) -> Option<&[TextureCopy]> {
        self.copies.get(&id).map(|(_, copies)| copies.as_slice())
    }

    /// The pixels queued for the frame's next upload, by handle id.
    #[cfg(test)]
    pub(crate) fn queued_uploads(&self) -> &HashMap<DynamicTextureBinId, (RectU16, QueuedPixels)> {
        &self.images_to_upload
    }

    /// Makes the GPU texture on first use and uploads the queued images.
    pub(crate) fn upload(&mut self, gpu: &mut dyn Gpu, context: &mut Context) {
        if self.texture.is_none() {
            let texture = context.add_texture_with(|texture| {
                texture.set_size(texture_size(self.size));
                texture.set_format(texture_format(self.pixel_format, TextureChannelDataType::UnsignedByte));
                texture.set_sampler(SamplerState {
                    filter: TextureFilterType::Linear,
                    wrap_u: TextureWrapType::Clamp,
                    wrap_v: TextureWrapType::Clamp,
                    ..SamplerState::default()
                });
            });
            if let Err(error) = context.create_texture(gpu, &texture) {
                context.fail(format!("Making an atlas texture failed: {error}"));
                return;
            }
            self.texture = Some(texture);
        }
        let Some(texture) = self.texture.clone() else {
            return;
        };
        if self.images_to_upload.is_empty() && self.copies.is_empty() {
            return;
        }
        if !self.images_to_upload.is_empty() {
            self.upload_queued_pixels(gpu, context, &texture);
        }
        if let Some(dest) = context.gpu_texture(&texture).map(|t| t.id()) {
            // Group ready copies by source texture so each producer texture
            // takes one GPU copy call (one wait, barrier/encoder, and lease).
            type CopyEntry = (DynamicTextureBinId, Arc<ImageFrame>, Vec<TextureCopy>);
            let mut deferred = HashMap::default();
            let mut batches: Vec<(GpuImage, Vec<TextureCopy>, Vec<CopyEntry>)> = Vec::new();
            for (id, (frame, regions)) in self.copies.drain() {
                if self.images_to_upload.contains_key(&id) {
                    deferred.insert(id, (frame, regions));
                    continue;
                }
                let ImageFrame::Texture { source, .. } = frame.as_ref() else { continue };
                if let Some((_, batched, entries)) = batches.iter_mut().find(|(s, _, _)| s.ptr_eq(source)) {
                    batched.extend_from_slice(&regions);
                    entries.push((id, frame, regions));
                } else {
                    batches.push((source.clone(), regions.clone(), vec![(id, frame, regions)]));
                }
            }
            self.copies = deferred;
            for (source, regions, entries) in batches {
                if let Err(error) = gpu.write_texture_from_gpu(dest, &source, &regions) {
                    context.fail(format!("Copying a dynamic image failed: {error}"));
                    // Retain transient failures for retry on the next frame;
                    // permanent invalid/unsupported frames would fail every frame.
                    if !matches!(error, mln_gfx::gpu::GpuError::Invalid(_) | mln_gfx::gpu::GpuError::Unsupported(_)) {
                        for (id, frame, bin_regions) in entries {
                            self.copies.insert(id, (frame, bin_regions));
                        }
                    }
                }
            }
        }
    }

    /// Uploads queued CPU pixels, coalescing strictly contiguous same-shelf
    /// bins (both glyphs and byte images) into transient horizontal strip
    /// uploads without retaining a CPU shadow buffer.
    fn upload_queued_pixels(&mut self, gpu: &mut dyn Gpu, context: &mut Context, texture: &Texture) {
        let stride = pixel_stride(self.pixel_format);
        let mut zeros = Vec::new();
        let mut pending: Vec<(DynamicTextureBinId, RectU16, u16)> = Vec::new();
        let bins = &self.bins;
        self.images_to_upload.retain(|id, (rect, pixels)| match pixels {
            QueuedPixels::Transparent { padding } => {
                let border_only = self.copies.contains_key(id);
                if let Err(error) = clear_bin(context, gpu, texture, &mut zeros, *rect, *padding, border_only) {
                    context.fail(format!("Clearing an atlas bin failed: {error}"));
                    return true;
                }
                false
            }
            QueuedPixels::Bytes(_) | QueuedPixels::Glyph { .. } => {
                if rect.w == 0 || rect.h == 0 {
                    return false;
                }
                let alloc_h = bins.get(id).filter(|bin| bin.rectangle == *rect).map_or(rect.h, |bin| bin.alloc_height);
                pending.push((*id, *rect, alloc_h));
                true
            }
        });
        if pending.is_empty() {
            return;
        }
        pending.sort_unstable_by_key(|&(_, r, _)| (r.y, r.x));
        let mut scratch = Vec::new();
        let mut i = 0;
        while i < pending.len() {
            let (first_id, first_rect, first_alloc_h) = pending[i];
            let mut end = i + 1;
            let mut total_w = first_rect.w;
            let mut max_h = first_rect.h;
            let mut min_alloc_h = first_alloc_h;
            // Coalesce bins that tile horizontally on the same shelf with zero
            // gaps and whose combined height stays within every bin's owned
            // shelf allocation so no neighboring bin is ever touched.
            while end < pending.len() {
                let (_, next_rect, next_alloc_h) = pending[end];
                let new_max_h = max_h.max(next_rect.h);
                let new_min_alloc_h = min_alloc_h.min(next_alloc_h);
                if next_rect.y == first_rect.y
                    && first_rect.x.checked_add(total_w) == Some(next_rect.x)
                    && new_max_h <= new_min_alloc_h
                    && let Some(new_w) = total_w.checked_add(next_rect.w)
                {
                    total_w = new_w;
                    max_h = new_max_h;
                    min_alloc_h = new_min_alloc_h;
                    end += 1;
                } else {
                    break;
                }
            }
            let result = if end == i + 1 {
                match self.images_to_upload.get(&first_id) {
                    Some((_, QueuedPixels::Bytes(data))) => context.upload_texture_region(
                        gpu,
                        texture,
                        data,
                        texture_size(Size::new(u32::from(first_rect.w), u32::from(first_rect.h))),
                        u32::from(first_rect.x),
                        u32::from(first_rect.y),
                    ),
                    Some((_, QueuedPixels::Glyph { glyph, padding })) => {
                        pad_glyph(&glyph.bitmap, first_rect, *padding, &mut scratch);
                        context.upload_texture_region(
                            gpu,
                            texture,
                            &scratch,
                            texture_size(Size::new(u32::from(first_rect.w), u32::from(first_rect.h))),
                            u32::from(first_rect.x),
                            u32::from(first_rect.y),
                        )
                    }
                    _ => Ok(()),
                }
            } else {
                let strip_w = usize::from(total_w);
                let strip_h = usize::from(max_h);
                scratch.clear();
                scratch.resize(strip_w * strip_h * stride, 0);
                for &(id, rect, _) in &pending[i..end] {
                    if let Some((_, pixels)) = self.images_to_upload.get(&id) {
                        let x_offset = usize::from(rect.x - first_rect.x);
                        blit_into_strip(&mut scratch, strip_w, stride, x_offset, rect, pixels);
                    }
                }
                context.upload_texture_region(
                    gpu,
                    texture,
                    &scratch,
                    texture_size(Size::new(u32::from(total_w), u32::from(max_h))),
                    u32::from(first_rect.x),
                    u32::from(first_rect.y),
                )
            };
            match result {
                Ok(()) => {
                    for &(id, _, _) in &pending[i..end] {
                        self.images_to_upload.remove(&id);
                    }
                }
                Err(error) => {
                    context.fail(format!("Uploading to an atlas texture failed: {error}"));
                }
            }
            i = end;
        }
    }

    /// Releases `tex_handle`'s bin; true when that was its last reference.
    pub(crate) fn remove_texture(&mut self, tex_handle: &TextureHandle) -> bool {
        let Some(bin) = self.bins.get_mut(&tex_handle.id) else {
            return false;
        };
        bin.refcount -= 1;
        if bin.refcount > 0 {
            return false;
        }
        let alloc_id = bin.alloc_id;
        self.bins.remove(&tex_handle.id);
        self.allocator.deallocate(alloc_id);
        self.images_to_upload.remove(&tex_handle.id);
        self.copies.remove(&tex_handle.id);
        true
    }

    /// Drops any queued GPU-to-GPU copies so their source textures release
    /// immediately on context loss.
    pub(crate) fn clear_copies(&mut self) {
        self.copies.clear();
    }
}

#[cfg(test)]
mod tests {
    use mln_gfx::gpu::GpuError;

    use super::*;
    use crate::draw::fake_gpu::FakeGpu;
    use crate::text::glyph::{GlyphID, GlyphMetrics};

    fn test_glyph(code: char, width: u32, height: u32, fill: u8) -> Arc<Glyph> {
        let mut bitmap = AlphaImage::new(Size::new(width, height));
        bitmap.data.fill(fill);
        Arc::new(Glyph {
            id: GlyphID::from_char(code).unwrap(),
            bitmap,
            metrics: GlyphMetrics { width, height, ..Default::default() },
        })
    }

    #[rstest::rstest]
    #[case::creation(true)]
    #[case::upload(false)]
    fn an_atlas_page_retries_its_pixels_after_a_gpu_failure(#[case] creation: bool) {
        let mut gpu = FakeGpu::default();
        let mut context = Context::new(*gpu.caps());
        let mut page = DynamicTexture::new(Size::new(64, 64), TexturePixelType::Alpha);
        page.add_image(vec![42; 64], Size::new(8, 8), None).unwrap();
        page.add_image(vec![24; 64], Size::new(8, 8), None).unwrap();

        let error = Some(GpuError::OutOfMemory("atlas".to_owned()));
        if creation {
            gpu.next_texture_creation_error = error;
        } else {
            gpu.next_texture_write_error = error;
        }
        page.upload(&mut gpu, &mut context);
        assert!(context.device().take_failure().is_some());
        // Adjacent bins coalesce into one batched upload, so a failure on that
        // upload retains both bins for retry.
        assert_eq!(page.queued_uploads().len(), 2);

        page.upload(&mut gpu, &mut context);
        assert!(!context.device().failed());
        assert!(page.queued_uploads().is_empty());
        assert_eq!(context.stats().num_texture_updates, 1);
        assert_eq!(context.stats().texture_update_bytes, 128);
    }

    #[test]
    fn a_partial_strip_failure_retries_only_the_failed_strip() {
        let mut gpu = FakeGpu::default();
        let mut context = Context::new(*gpu.caps());
        let mut page = DynamicTexture::new(Size::new(128, 128), TexturePixelType::Alpha);
        let top = page.add_image(vec![11; 128 * 8], Size::new(128, 8), None).unwrap();
        let bottom = page.add_image(vec![22; 128 * 8], Size::new(128, 8), None).unwrap();
        assert!(bottom.rectangle().y > top.rectangle().y);

        gpu.next_texture_write_error = Some(GpuError::OutOfMemory("strip 0".to_owned()));
        page.upload(&mut gpu, &mut context);
        assert!(context.device().take_failure().is_some());
        assert_eq!(page.queued_uploads().len(), 1);
        assert!(page.queued_uploads().contains_key(&top.id()));
        assert_eq!(context.stats().num_texture_updates, 1);
        assert_eq!(context.stats().texture_update_bytes, 128 * 8);

        page.upload(&mut gpu, &mut context);
        assert!(!context.device().failed());
        assert!(page.queued_uploads().is_empty());
        assert_eq!(context.stats().num_texture_updates, 2);
        assert_eq!(context.stats().texture_update_bytes, 2 * 128 * 8);
    }

    #[test]
    fn multiple_glyphs_coalesce_into_shelf_strips_preserving_existing_bins() {
        let mut gpu = FakeGpu::default();
        gpu.record_texture_writes();
        let mut context = Context::new(*gpu.caps());
        let mut page = DynamicTexture::new(Size::new(128, 128), TexturePixelType::Alpha);
        let padding = 2u16;

        // Pack 12 glyphs of slightly varying heights across shelves in one frame.
        let mut handles = Vec::new();
        for i in 0..12u8 {
            let w = 10 + u32::from(i % 3) * 2;
            let h = 10 + u32::from(i % 4);
            let glyph = test_glyph(char::from(b'A' + i), w, h, 100 + i);
            let mut handle =
                page.reserve_size(Size::new(w + 2 * u32::from(padding), h + 2 * u32::from(padding)), None).unwrap();
            page.upload_glyph(glyph, padding, &mut handle);
            handles.push((handle, w, h, 100 + i));
        }

        page.upload(&mut gpu, &mut context);
        assert!(!context.device().failed());
        assert!(page.queued_uploads().is_empty());
        // Coalesced per shelf rather than one upload per glyph.
        let frame1_updates = context.stats().num_texture_updates;
        assert!(frame1_updates <= 3, "expected shelf-strip coalescing, got {frame1_updates} updates");

        // Free the second glyph, pack a replacement into its slot and a new
        // glyph on a later frame; neither upload may disturb existing bins.
        let freed = handles.remove(1).0;
        assert!(page.remove_texture(&freed));
        let replacement = test_glyph('Z', 10, 10, 222);
        let mut rep_handle =
            page.reserve_size(Size::new(10 + 2 * u32::from(padding), 10 + 2 * u32::from(padding)), None).unwrap();
        page.upload_glyph(replacement, padding, &mut rep_handle);
        handles.push((rep_handle, 10, 10, 222));

        let extra = test_glyph('Y', 12, 12, 233);
        let mut extra_handle =
            page.reserve_size(Size::new(12 + 2 * u32::from(padding), 12 + 2 * u32::from(padding)), None).unwrap();
        page.upload_glyph(extra, padding, &mut extra_handle);
        handles.push((extra_handle, 12, 12, 233));

        page.upload(&mut gpu, &mut context);
        assert!(!context.device().failed());
        assert!(page.queued_uploads().is_empty());

        // Replay every GPU texture write onto a 128×128 canvas and verify all
        // live glyphs (including those from frame 1) have exact pixels + clear padding.
        let mut gpu_pixels = vec![0u8; 128 * 128];
        for (_, region, data) in gpu.texture_writes() {
            let rw = region.size.width as usize;
            let rh = region.size.height as usize;
            for row in 0..rh {
                let dst = (region.y as usize + row) * 128 + region.x as usize;
                gpu_pixels[dst..dst + rw].copy_from_slice(&data[row * rw..(row + 1) * rw]);
            }
        }
        for (handle, w, h, fill) in handles {
            let r = handle.rectangle();
            for dy in 0..usize::from(r.h) {
                for dx in 0..usize::from(r.w) {
                    let px = gpu_pixels[(usize::from(r.y) + dy) * 128 + usize::from(r.x) + dx];
                    let inside = dx >= usize::from(padding)
                        && dx < usize::from(padding) + w as usize
                        && dy >= usize::from(padding)
                        && dy < usize::from(padding) + h as usize;
                    assert_eq!(px, if inside { fill } else { 0 });
                }
            }
        }
    }

    #[test]
    fn contiguous_same_height_rgba_bins_coalesce_into_one_upload() {
        let mut gpu = FakeGpu::default();
        gpu.record_texture_writes();
        let mut context = Context::new(*gpu.caps());
        let mut page = DynamicTexture::new(Size::new(64, 64), TexturePixelType::Rgba);

        let a = page.add_image(vec![10; 8 * 8 * 4], Size::new(8, 8), None).unwrap();
        let b = page.add_image(vec![20; 8 * 8 * 4], Size::new(8, 8), None).unwrap();
        let c = page.add_image(vec![30; 8 * 8 * 4], Size::new(8, 8), None).unwrap();
        assert_eq!(a.rectangle().y, b.rectangle().y);
        assert_eq!(b.rectangle().y, c.rectangle().y);

        page.upload(&mut gpu, &mut context);
        assert!(!context.device().failed());
        assert!(page.queued_uploads().is_empty());
        assert_eq!(context.stats().num_texture_updates, 1);
        assert_eq!(context.stats().texture_update_bytes, 3 * 8 * 8 * 4);
        assert_eq!(gpu.texture_writes().len(), 1);
        let (_, region, data) = &gpu.texture_writes()[0];
        assert_eq!((region.x, region.y, region.size.width, region.size.height), (0, 0, 24, 8));
        assert_eq!(&data[0..4], &[10, 10, 10, 10]);
        assert_eq!(&data[8 * 4..8 * 4 + 4], &[20, 20, 20, 20]);
        assert_eq!(&data[16 * 4..16 * 4 + 4], &[30, 30, 30, 30]);
    }

    #[test]
    fn bin_ids_are_nonzero_and_do_not_wrap() {
        assert!(DynamicTextureBinId::new(0).is_none());
        assert_eq!(DynamicTextureBinId::new(u32::MAX).unwrap().next(), None);
    }

    #[test]
    fn reserve_size_allocates_fresh_ids_and_reuses_explicit_ids() {
        let mut texture = DynamicTexture::new(Size::new(64, 64), TexturePixelType::Alpha);
        let size = Size::new(8, 8);
        let first = texture.reserve_size(size, None).expect("first bin");
        let second = texture.reserve_size(size, None).expect("second bin");
        let reused = texture.reserve_size(size, Some(first.id())).expect("existing bin");

        assert_eq!(first.id(), DynamicTextureBinId::new(1).unwrap());
        assert_eq!(second.id(), DynamicTextureBinId::new(2).unwrap());
        assert_eq!(reused.id(), first.id());
        assert!(!reused.is_upload_needed());
        assert_eq!(reused.rectangle(), first.rectangle());
    }

    #[test]
    fn an_atlas_page_retries_gpu_copies_after_a_transient_failure() {
        struct StubImage;
        impl mln_gfx::gpu::GpuImageSource for StubImage {}

        let mut gpu = FakeGpu::default();
        let mut context = Context::new(*gpu.caps());
        let mut page = DynamicTexture::new(Size::new(64, 64), TexturePixelType::Rgba);
        let bin = page.reserve_size(Size::new(12, 12), None).unwrap();
        let frame = Arc::new(ImageFrame::texture(
            GpuImage::new(StubImage),
            TextureRegion { x: 0, y: 0, size: mln_gfx::Size::new(8, 8) },
        ));
        page.queue_frame(bin.id(), *bin.rectangle(), &frame, 2, false);

        gpu.next_texture_write_error = Some(GpuError::OutOfMemory("copy".to_owned()));
        page.upload(&mut gpu, &mut context);
        assert!(context.device().take_failure().is_some());
        assert!(page.queued_copies(bin.id()).is_some());

        page.upload(&mut gpu, &mut context);
        assert!(!context.device().failed());
        assert!(page.queued_copies(bin.id()).is_none());
    }
}
