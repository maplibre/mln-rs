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
use mln_style::hash::HashMap;
use mln_style::size::Size;

use crate::draw::context::Context;
use crate::draw::store::Texture;
use crate::draw::texture2d::texture_size;
use crate::image::ImageFrame;
use crate::text::atlas::RectU16;
use crate::text::glyph::{Glyph, GlyphBitmap};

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

/// Maximum wasted bytes allowed in a coalesced upload whose filled pixel
/// density is below 50%. Lets nearby small glyphs merge into one call while
/// keeping far-apart rectangles (e.g. opposite corners of a 1024×1024 atlas)
/// separate instead of uploading megabytes of unchanged pixels.
const MAX_SPARSE_WASTE_BYTES: u64 = 4 * 1024;

/// Maximum additional empty bytes a single merge step may bridge between two
/// regions when the gap exceeds twice the smaller region's area, preventing a
/// tiny distant bin from hitchhiking onto a large dense batch.
const MAX_MERGE_GAP_BYTES: u64 = 16 * 1024;

/// Maximum number of subsequent strips inspected when coalescing vertically,
/// keeping worst-case planning linear in the number of strips.
const VERTICAL_MERGE_LOOKAHEAD: usize = 16;

/// Half-open `[x0, x1) × [y0, y1)` rectangle in atlas pixel coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bounds {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

impl Bounds {
    fn from_rect(rect: RectU16) -> Self {
        let x0 = u32::from(rect.x);
        let y0 = u32::from(rect.y);
        Self { x0, y0, x1: x0 + u32::from(rect.w), y1: y0 + u32::from(rect.h) }
    }

    fn width(self) -> u32 {
        self.x1 - self.x0
    }

    fn height(self) -> u32 {
        self.y1 - self.y0
    }

    fn area(self) -> u64 {
        u64::from(self.width()) * u64::from(self.height())
    }

    fn union(self, other: Self) -> Self {
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    fn intersects(self, other: Self) -> bool {
        self.x0 < other.x1 && other.x0 < self.x1 && self.y0 < other.y1 && other.y0 < self.y1
    }
}

/// Live bins outside the current pixel-upload batch that a coalesced upload
/// must not overwrite.
struct ObstacleIndex {
    rects: Vec<Bounds>,
    /// Running prefix maximum of `y1` across `rects[0..=i]`.
    max_y1: Vec<u32>,
}

impl ObstacleIndex {
    fn new(mut rects: Vec<Bounds>) -> Self {
        rects.sort_unstable_by_key(|r| (r.y0, r.x0));
        let mut max_y1 = Vec::with_capacity(rects.len());
        let mut running = 0u32;
        for r in &rects {
            running = running.max(r.y1);
            max_y1.push(running);
        }
        Self { rects, max_y1 }
    }

    fn intersects(&self, query: Bounds) -> bool {
        let mut i = self.rects.partition_point(|r| r.y0 < query.y1);
        while i > 0 {
            i -= 1;
            if self.max_y1[i] <= query.y0 {
                break;
            }
            if self.rects[i].intersects(query) {
                return true;
            }
        }
        false
    }
}

struct PendingBin {
    id: DynamicTextureBinId,
    rect: RectU16,
    bounds: Bounds,
}

struct UploadBatch {
    bounds: Bounds,
    filled_area: u64,
    bins: Vec<(DynamicTextureBinId, RectU16)>,
}

fn can_merge(a_bounds: Bounds, a_filled: u64, b_bounds: Bounds, b_filled: u64, bpp: usize) -> Option<(Bounds, u64)> {
    let union = a_bounds.union(b_bounds);
    let filled = a_filled.saturating_add(b_filled);
    let union_area = union.area();
    let bpp = bpp as u64;
    let added_gap_pixels = union_area.saturating_sub(a_bounds.area().saturating_add(b_bounds.area()));
    let added_gap_bytes = added_gap_pixels.saturating_mul(bpp);
    let min_side_area = a_bounds.area().min(b_bounds.area());
    if added_gap_bytes > MAX_MERGE_GAP_BYTES && added_gap_pixels > min_side_area.saturating_mul(2) {
        return None;
    }
    let total_waste_bytes = union_area.saturating_sub(filled).saturating_mul(bpp);
    if filled.saturating_mul(2) >= union_area || total_waste_bytes <= MAX_SPARSE_WASTE_BYTES {
        Some((union, filled))
    } else {
        None
    }
}

/// Groups queued pixel bins into non-overlapping upload regions that avoid
/// overwriting any live `obstacles` and bound wasted upload bandwidth.
fn plan_upload_batches(mut pending: Vec<PendingBin>, obstacles: &ObstacleIndex, bpp: usize) -> Vec<UploadBatch> {
    pending.sort_unstable_by_key(|item| (item.bounds.y0, item.bounds.x0));

    // Phase 1: coalesce adjacent bins along each horizontal shelf strip.
    let mut strips: Vec<UploadBatch> = Vec::new();
    for (idx, item) in pending.iter().enumerate() {
        let item_area = item.bounds.area();
        let merged = if let Some((cur, earlier)) = strips.split_last_mut()
            && item.bounds.y0 < cur.bounds.y1
            && let Some((union, filled)) = can_merge(cur.bounds, cur.filled_area, item.bounds, item_area, bpp)
            && !obstacles.intersects(union)
        {
            let hits_earlier = earlier.iter().any(|s| s.bounds.intersects(union));
            let hits_later = pending[idx + 1..]
                .iter()
                .take_while(|other| other.bounds.y0 < union.y1)
                .any(|other| other.bounds.intersects(union));
            if !hits_earlier && !hits_later {
                cur.bounds = union;
                cur.filled_area = filled;
                cur.bins.push((item.id, item.rect));
                true
            } else {
                false
            }
        } else {
            false
        };
        if !merged {
            strips.push(UploadBatch { bounds: item.bounds, filled_area: item_area, bins: vec![(item.id, item.rect)] });
        }
    }

    // Phase 2: coalesce nearby strips vertically while keeping `strips` sorted
    // by `y0` and strictly disjoint from obstacles and all other batches.
    let mut i = 0;
    while i + 1 < strips.len() {
        let mut j = i + 1;
        let mut scanned = 0usize;
        while j < strips.len() && scanned < VERTICAL_MERGE_LOOKAHEAD {
            if let Some((union, filled)) =
                can_merge(strips[i].bounds, strips[i].filled_area, strips[j].bounds, strips[j].filled_area, bpp)
                && !obstacles.intersects(union)
            {
                let end = strips.partition_point(|s| s.bounds.y0 < union.y1);
                let hits_other =
                    strips[..end].iter().enumerate().any(|(k, s)| k != i && k != j && s.bounds.intersects(union));
                if !hits_other {
                    let next = strips.remove(j);
                    strips[i].bounds = union;
                    strips[i].filled_area = filled;
                    strips[i].bins.extend(next.bins);
                    j = i + 1;
                    scanned = 0;
                    continue;
                }
            }
            j += 1;
            scanned += 1;
        }
        i += 1;
    }

    strips
}

/// Copies `src_rows` rows of `src_row_bytes` bytes into `dst` at `(dst_x, dst_y)`.
#[expect(clippy::too_many_arguments, reason = "explicit 2D sub-rectangle blit parameters")]
fn blit_rows(
    dst: &mut [u8],
    dst_row_bytes: usize,
    dst_x: usize,
    dst_y: usize,
    src: &[u8],
    src_row_bytes: usize,
    src_rows: usize,
    bpp: usize,
) {
    if dst_row_bytes == 0 || src_row_bytes == 0 || src_rows == 0 {
        return;
    }
    let x_bytes = dst_x.saturating_mul(bpp);
    for (row, source) in
        dst.chunks_exact_mut(dst_row_bytes).skip(dst_y).zip(src.chunks_exact(src_row_bytes).take(src_rows))
    {
        if let Some(target) = row.get_mut(x_bytes..x_bytes + src_row_bytes) {
            target.copy_from_slice(source);
        }
    }
}

/// Writes into `padded` the pixels of a bin of `rect`'s size that holds
/// `bitmap` `padding` pixels in from its corner, the rest clear.
fn pad_glyph(bitmap: &GlyphBitmap, rect: RectU16, padding: u16, padded: &mut Vec<u8>) {
    let bpp = if bitmap.is_color() { 4usize } else { 1usize };
    let row_bytes = usize::from(rect.w) * bpp;
    padded.clear();
    padded.resize(row_bytes * usize::from(rect.h), 0);
    let pad = usize::from(padding);
    blit_rows(
        padded,
        row_bytes,
        pad,
        pad,
        bitmap.data(),
        bitmap.size().width as usize * bpp,
        bitmap.size().height as usize,
        bpp,
    );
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
        let rectangle = RectU16 { x: min.x as u16, y: min.y as u16, w: width, h: height };
        self.bins.insert(id, Bin { alloc_id: allocation.id, rectangle, refcount: 1 });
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
        let Some(texture) = self.texture.as_ref() else {
            return;
        };
        if self.images_to_upload.is_empty() && self.copies.is_empty() {
            return;
        }
        // 1. Clear dynamic/native-copy bins first so GPU copies see zeroed
        //    padding and large video frames are not staged on the CPU.
        let mut zeros = Vec::new();
        let mut transparent = Vec::new();
        let mut pending = Vec::new();
        for (&id, (rect, pixels)) in &self.images_to_upload {
            match pixels {
                QueuedPixels::Transparent { padding } => transparent.push((id, *rect, *padding)),
                QueuedPixels::Bytes(_) | QueuedPixels::Glyph { .. } => {
                    pending.push(PendingBin { id, rect: *rect, bounds: Bounds::from_rect(*rect) });
                }
            }
        }
        for (id, rect, padding) in transparent {
            let border_only = self.copies.contains_key(&id);
            if let Err(error) = clear_bin(context, gpu, texture, &mut zeros, rect, padding, border_only) {
                context.fail(format!("Clearing an atlas bin failed: {error}"));
            } else {
                self.images_to_upload.remove(&id);
            }
        }

        // 2. Coalesce newly queued pixel uploads into non-overlapping regions
        //    so bursts of packed glyphs/images upload in a few GPU calls.
        let bpp = pixel_stride(self.pixel_format);
        let mut staging = Vec::new();
        let batches = if pending.len() <= 1 {
            pending
                .into_iter()
                .map(|item| UploadBatch {
                    bounds: item.bounds,
                    filled_area: item.bounds.area(),
                    bins: vec![(item.id, item.rect)],
                })
                .collect()
        } else {
            let obstacles: Vec<Bounds> = self
                .bins
                .iter()
                .filter(|(id, _)| {
                    !matches!(
                        self.images_to_upload.get(id),
                        Some((_, QueuedPixels::Bytes(_) | QueuedPixels::Glyph { .. }))
                    )
                })
                .map(|(_, bin)| Bounds::from_rect(bin.rectangle))
                .collect();
            plan_upload_batches(pending, &ObstacleIndex::new(obstacles), bpp)
        };

        for batch in batches {
            let result = if let [(id, rect)] = batch.bins.as_slice() {
                if let Some((_, pixels)) = self.images_to_upload.get(id) {
                    let data: &[u8] = match pixels {
                        QueuedPixels::Bytes(data) => data,
                        QueuedPixels::Glyph { glyph, padding } => {
                            pad_glyph(&glyph.bitmap, *rect, *padding, &mut staging);
                            &staging
                        }
                        QueuedPixels::Transparent { .. } => continue,
                    };
                    let size = Size::new(u32::from(rect.w), u32::from(rect.h));
                    context.upload_texture_region(
                        gpu,
                        texture,
                        data,
                        texture_size(size),
                        u32::from(rect.x),
                        u32::from(rect.y),
                    )
                } else {
                    continue;
                }
            } else {
                let width = batch.bounds.width() as usize;
                let height = batch.bounds.height() as usize;
                let dst_row_bytes = width.saturating_mul(bpp);
                staging.clear();
                staging.resize(dst_row_bytes.saturating_mul(height), 0);
                for &(id, rect) in &batch.bins {
                    let Some((_, pixels)) = self.images_to_upload.get(&id) else { continue };
                    let rel_x = usize::from(rect.x).saturating_sub(batch.bounds.x0 as usize);
                    let rel_y = usize::from(rect.y).saturating_sub(batch.bounds.y0 as usize);
                    match pixels {
                        QueuedPixels::Bytes(data) => {
                            blit_rows(
                                &mut staging,
                                dst_row_bytes,
                                rel_x,
                                rel_y,
                                data,
                                usize::from(rect.w) * bpp,
                                usize::from(rect.h),
                                bpp,
                            );
                        }
                        QueuedPixels::Glyph { glyph, padding } => {
                            let bitmap = &glyph.bitmap;
                            let glyph_bpp = if bitmap.is_color() { 4usize } else { 1usize };
                            if glyph_bpp == bpp {
                                let pad = usize::from(*padding);
                                blit_rows(
                                    &mut staging,
                                    dst_row_bytes,
                                    rel_x.saturating_add(pad),
                                    rel_y.saturating_add(pad),
                                    bitmap.data(),
                                    bitmap.size().width as usize * bpp,
                                    (bitmap.size().height as usize).min(usize::from(rect.h).saturating_sub(pad)),
                                    bpp,
                                );
                            }
                        }
                        QueuedPixels::Transparent { .. } => {}
                    }
                }
                context.upload_texture_region(
                    gpu,
                    texture,
                    &staging,
                    mln_gfx::Size::new(batch.bounds.width(), batch.bounds.height()),
                    batch.bounds.x0,
                    batch.bounds.y0,
                )
            };

            if let Err(error) = result {
                context.fail(format!("Uploading to an atlas texture failed: {error}"));
            } else {
                for &(id, _) in &batch.bins {
                    self.images_to_upload.remove(&id);
                }
            }
        }
        if let Some(dest) = context.gpu_texture(texture).map(|t| t.id()) {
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
        // Both adjacent bins coalesce into one upload, so a write failure
        // retains both for retry on the next frame.
        assert_eq!(page.queued_uploads().len(), 2);

        page.upload(&mut gpu, &mut context);
        assert!(!context.device().failed());
        assert!(page.queued_uploads().is_empty());
        assert_eq!(context.stats().texture_update_bytes, 128);
    }

    /// Reconstructs an atlas page's pixel buffer from recorded GPU writes.
    fn apply_writes(
        size: Size,
        bpp: usize,
        canvas: &mut [u8],
        writes: &[(mln_gfx::gpu::TextureId, TextureRegion, Vec<u8>)],
    ) {
        let row_bytes = size.width as usize * bpp;
        for (_, region, data) in writes {
            blit_rows(
                canvas,
                row_bytes,
                region.x as usize,
                region.y as usize,
                data,
                region.size.width as usize * bpp,
                region.size.height as usize,
                bpp,
            );
        }
    }

    fn test_alpha_glyph(code: u16, w: u32, h: u32, fill: u8) -> Arc<Glyph> {
        Arc::new(Glyph {
            id: crate::text::glyph::GlyphID::new(code),
            bitmap: GlyphBitmap::Alpha(mln_style::bitmap::AlphaImage::from_vec(
                Size::new(w, h),
                vec![fill; (w * h) as usize],
            )),
            metrics: crate::text::glyph::GlyphMetrics { width: w, height: h, ..Default::default() },
        })
    }

    #[test]
    fn coalesces_shelf_packed_glyphs_into_one_upload_with_exact_padded_pixels() {
        let mut gpu = FakeGpu::default();
        gpu.record_texture_writes();
        let mut context = Context::new(*gpu.caps());
        let page_size = Size::new(128, 128);
        let mut page = DynamicTexture::new(page_size, TexturePixelType::Alpha);

        let mut handles = Vec::new();
        for i in 0..24u16 {
            let mut handle = page.reserve_size(Size::new(20, 20), None).expect("bin");
            let glyph = test_alpha_glyph(i, 16, 16, (i + 1) as u8);
            page.upload_glyph(glyph, 2, &mut handle);
            handles.push((handle, (i + 1) as u8));
        }

        page.upload(&mut gpu, &mut context);
        assert!(!context.device().failed());
        assert!(page.queued_uploads().is_empty());

        let writes = gpu.take_texture_writes();
        assert_eq!(writes.len(), 1, "24 shelf-packed glyphs should coalesce into 1 upload");

        let mut canvas = vec![0u8; (page_size.width * page_size.height) as usize];
        apply_writes(page_size, 1, &mut canvas, &writes);
        let stride = page_size.width as usize;
        for (handle, fill) in handles {
            let r = handle.rectangle();
            for y in 0..r.h {
                for x in 0..r.w {
                    let expected = if (2..r.w - 2).contains(&x) && (2..r.h - 2).contains(&y) { fill } else { 0 };
                    let got = canvas[(usize::from(r.y + y)) * stride + usize::from(r.x + x)];
                    assert_eq!(got, expected, "mismatch at bin ({},{}) offset ({x},{y})", r.x, r.y);
                }
            }
        }
    }

    #[test]
    fn incremental_shelf_uploads_never_overwrite_existing_live_bins() {
        let mut gpu = FakeGpu::default();
        gpu.record_texture_writes();
        let mut context = Context::new(*gpu.caps());
        let page_size = Size::new(128, 128);
        let mut page = DynamicTexture::new(page_size, TexturePixelType::Alpha);

        // Frame 1: pack 3 bins on shelf 0 with sentinel pixel values.
        let mut live = Vec::new();
        for i in 0..3u8 {
            let fill = 100 + i;
            let h = page.add_image(vec![fill; 24 * 24], Size::new(24, 24), None).expect("live bin");
            live.push((h, fill));
        }
        page.upload(&mut gpu, &mut context);
        let first_writes = gpu.take_texture_writes();
        assert_eq!(first_writes.len(), 1);
        let mut canvas = vec![0u8; (page_size.width * page_size.height) as usize];
        apply_writes(page_size, 1, &mut canvas, &first_writes);

        // Frame 2: fill the remainder of shelf 0 plus all of shelves 1 and 2.
        let mut added = Vec::new();
        for i in 0..12u8 {
            let fill = 200 + i;
            let h = page.add_image(vec![fill; 24 * 24], Size::new(24, 24), None).expect("new bin");
            added.push((h, fill));
        }
        page.upload(&mut gpu, &mut context);
        let second_writes = gpu.take_texture_writes();
        assert!(second_writes.len() <= 2, "expected at most 2 coalesced uploads, got {}", second_writes.len());

        // Verify no Frame 2 write region overlaps any Frame 1 live bin.
        for (_, region, _) in &second_writes {
            let write_bounds = Bounds {
                x0: region.x,
                y0: region.y,
                x1: region.x + region.size.width,
                y1: region.y + region.size.height,
            };
            for (h, _) in &live {
                assert!(
                    !write_bounds.intersects(Bounds::from_rect(*h.rectangle())),
                    "write {write_bounds:?} overlapped live bin {:?}",
                    h.rectangle()
                );
            }
        }

        apply_writes(page_size, 1, &mut canvas, &second_writes);
        let stride = page_size.width as usize;
        for (h, fill) in live.into_iter().chain(added) {
            let r = h.rectangle();
            for y in 0..r.h {
                for x in 0..r.w {
                    assert_eq!(canvas[usize::from(r.y + y) * stride + usize::from(r.x + x)], fill);
                }
            }
        }
    }

    #[test]
    fn sparse_opposite_corner_bins_stay_separate_instead_of_uploading_empty_atlas() {
        let a = PendingBin {
            id: DynamicTextureBinId::new(1).unwrap(),
            rect: RectU16 { x: 0, y: 0, w: 16, h: 16 },
            bounds: Bounds { x0: 0, y0: 0, x1: 16, y1: 16 },
        };
        let b = PendingBin {
            id: DynamicTextureBinId::new(2).unwrap(),
            rect: RectU16 { x: 1008, y: 1008, w: 16, h: 16 },
            bounds: Bounds { x0: 1008, y0: 1008, x1: 1024, y1: 1024 },
        };
        let batches = plan_upload_batches(vec![a, b], &ObstacleIndex::new(Vec::new()), 4);
        assert_eq!(batches.len(), 2, "opposite-corner 16×16 bins must not coalesce into a 1024×1024 upload");
        assert_eq!(batches[0].bounds, Bounds { x0: 0, y0: 0, x1: 16, y1: 16 });
        assert_eq!(batches[1].bounds, Bounds { x0: 1008, y0: 1008, x1: 1024, y1: 1024 });
    }

    #[test]
    fn distant_small_bin_does_not_hitchhike_onto_large_dense_batch() {
        let large = PendingBin {
            id: DynamicTextureBinId::new(1).unwrap(),
            rect: RectU16 { x: 0, y: 0, w: 512, h: 256 },
            bounds: Bounds { x0: 0, y0: 0, x1: 512, y1: 256 },
        };
        let tiny_far = PendingBin {
            id: DynamicTextureBinId::new(2).unwrap(),
            rect: RectU16 { x: 0, y: 500, w: 16, h: 16 },
            bounds: Bounds { x0: 0, y0: 500, x1: 16, y1: 516 },
        };
        let batches = plan_upload_batches(vec![large, tiny_far], &ObstacleIndex::new(Vec::new()), 4);
        assert_eq!(batches.len(), 2);
    }

    #[test]
    fn failed_batch_retries_while_succeeding_batch_completes() {
        let mut gpu = FakeGpu::default();
        gpu.record_texture_writes();
        let mut context = Context::new(*gpu.caps());
        let mut page = DynamicTexture::new(Size::new(1024, 1024), TexturePixelType::Rgba);

        // Place an obstacle between two small queued regions so they form two
        // separate batches.
        let left = page.add_image(vec![1; 16 * 16 * 4], Size::new(16, 16), None).unwrap();
        let blocker = page.add_image(vec![2; 16 * 16 * 4], Size::new(16, 16), None).unwrap();
        let right = page.add_image(vec![3; 16 * 16 * 4], Size::new(16, 16), None).unwrap();
        page.upload(&mut gpu, &mut context);
        let _ = gpu.take_texture_writes();

        // Queue updates on `left` and `right` only; `blocker` sits in between.
        page.queue_upload(left.id(), *left.rectangle(), vec![7; 16 * 16 * 4]);
        page.queue_upload(right.id(), *right.rectangle(), vec![9; 16 * 16 * 4]);
        let _ = blocker;

        gpu.next_texture_write_error = Some(GpuError::OutOfMemory("first batch".to_owned()));
        page.upload(&mut gpu, &mut context);
        assert!(context.device().take_failure().is_some());
        assert_eq!(page.queued_uploads().len(), 1, "only the failed batch stays queued");
        assert_eq!(gpu.take_texture_writes().len(), 1, "the second batch succeeded");

        page.upload(&mut gpu, &mut context);
        assert!(!context.device().failed());
        assert!(page.queued_uploads().is_empty());
        assert_eq!(gpu.take_texture_writes().len(), 1);
    }

    #[test]
    fn coalesces_rgba_images_and_color_glyphs_while_respecting_transparent_clear_bins() {
        let mut gpu = FakeGpu::default();
        gpu.record_texture_writes();
        let mut context = Context::new(*gpu.caps());
        let page_size = Size::new(128, 128);
        let mut page = DynamicTexture::new(page_size, TexturePixelType::Rgba);

        let img_pixel = [10u8, 20, 30, 255];
        let glyph_pixel = [200u8, 100, 50, 255];
        let h_img = page.add_image(img_pixel.repeat(16 * 16), Size::new(16, 16), None).expect("image");

        let mut h_clear = page.reserve_size(Size::new(16, 16), None).expect("clear bin");
        page.upload_clear(2, &mut h_clear);

        let mut h_glyph = page.reserve_size(Size::new(16, 16), None).expect("color glyph");
        let color_glyph = Arc::new(Glyph {
            id: crate::text::glyph::GlyphID::new(1),
            bitmap: GlyphBitmap::Color(mln_style::bitmap::PremultipliedImage::from_vec(
                Size::new(12, 12),
                glyph_pixel.repeat(12 * 12),
            )),
            metrics: crate::text::glyph::GlyphMetrics { width: 12, height: 12, ..Default::default() },
        });
        page.upload_glyph(color_glyph, 2, &mut h_glyph);

        let h_img2 = page.add_image([40u8, 50, 60, 255].repeat(16 * 16), Size::new(16, 16), None).expect("image2");

        page.upload(&mut gpu, &mut context);
        assert!(!context.device().failed());
        assert!(page.queued_uploads().is_empty());

        let writes = gpu.take_texture_writes();
        // 1 clear write for h_clear + 1 single-bin write for h_img (separated
        // by h_clear) + 1 coalesced write for (h_glyph + h_img2) = 3 total.
        assert_eq!(writes.len(), 3, "expected 1 clear + 2 pixel writes around clear obstacle, got {}", writes.len());

        let mut canvas = vec![0xEEu8; (page_size.width * page_size.height * 4) as usize];
        apply_writes(page_size, 4, &mut canvas, &writes);
        let pixel_at = |x: u16, y: u16| -> &[u8] {
            let i = (usize::from(y) * page_size.width as usize + usize::from(x)) * 4;
            &canvas[i..i + 4]
        };

        assert_eq!(pixel_at(h_img.rectangle().x + 5, h_img.rectangle().y + 5), img_pixel);
        assert_eq!(pixel_at(h_clear.rectangle().x + 5, h_clear.rectangle().y + 5), [0, 0, 0, 0]);
        assert_eq!(pixel_at(h_glyph.rectangle().x + 1, h_glyph.rectangle().y + 1), [0, 0, 0, 0]);
        assert_eq!(pixel_at(h_glyph.rectangle().x + 2, h_glyph.rectangle().y + 2), glyph_pixel);
        assert_eq!(pixel_at(h_glyph.rectangle().x + 13, h_glyph.rectangle().y + 13), glyph_pixel);
        assert_eq!(pixel_at(h_glyph.rectangle().x + 14, h_glyph.rectangle().y + 14), [0, 0, 0, 0]);
        assert_eq!(pixel_at(h_img2.rectangle().x + 5, h_img2.rectangle().y + 5), [40, 50, 60, 255]);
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
