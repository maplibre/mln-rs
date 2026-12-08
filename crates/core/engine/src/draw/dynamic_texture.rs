// A page of the dynamic texture atlas (dynamic_texture_atlas.rs), which owns
// it on the render thread. The page's texture in the context's store is made
// in its first `upload`; the tiles whose layouts are on the page find it by
// the page's id once it is (`TileAtlasTextures::resolve`).

use std::num::NonZeroU32;
use std::sync::Arc;

#[cfg(target_family = "wasm")]
use compact_atlas::{AllocId, AtlasAllocator};
#[cfg(not(target_family = "wasm"))]
use etagere::{AllocId, AtlasAllocator, size2};
use mln_gfx::gpu::Gpu;
use mln_gfx::texture2d::{SamplerState, texture_format};
use mln_gfx::types::{TextureChannelDataType, TextureFilterType, TexturePixelType, TextureWrapType};
use mln_style::bitmap::AlphaImage;
use mln_style::hash::HashMap;
use mln_style::size::Size;

use crate::draw::context::Context;
use crate::draw::store::Texture;
use crate::draw::texture2d::texture_size;
use crate::text::atlas::RectU16;
use crate::text::glyph::Glyph;

#[cfg(any(target_family = "wasm", test))]
#[cfg_attr(not(target_family = "wasm"), expect(unreachable_pub, reason = "re-exported on wasm32 for builtins"))]
pub mod compact_atlas {
    /// Handle to an allocation inside [`AtlasAllocator`].
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct AllocId(u32);

    struct Span {
        x: u16,
        w: u16,
        free: bool,
    }

    struct Shelf {
        y: u16,
        h: u16,
        spans: Vec<Span>,
    }

    /// Compact shelf-based 2D rectangle packer for `wasm32`, avoiding `etagere`.
    pub struct AtlasAllocator {
        width: u16,
        height: u16,
        next_y: u16,
        shelves: Vec<Shelf>,
    }

    impl AtlasAllocator {
        #[must_use]
        pub fn new(width: u16, height: u16) -> Self {
            Self { width, height, next_y: 0, shelves: Vec::new() }
        }

        #[must_use]
        #[cfg_attr(not(target_family = "wasm"), expect(dead_code, reason = "used by builtins on wasm32"))]
        pub fn size(&self) -> (u16, u16) {
            (self.width, self.height)
        }

        fn alloc_in_shelf(shelf: &mut Shelf, shelf_idx: usize, w: u16) -> Option<(AllocId, u16, u16)> {
            let pos = shelf.spans.iter().position(|s| s.free && s.w >= w)?;
            let x = shelf.spans[pos].x;
            let rem = shelf.spans[pos].w - w;
            shelf.spans[pos].w = w;
            shelf.spans[pos].free = false;
            if rem > 0 {
                shelf.spans.insert(pos + 1, Span { x: x + w, w: rem, free: true });
            }
            Some((AllocId(((shelf_idx as u32) << 16) | u32::from(x)), x, shelf.y))
        }

        pub fn allocate(&mut self, w: u16, h: u16) -> Option<(AllocId, u16, u16)> {
            if w == 0 || h == 0 || w > self.width || h > self.height {
                return None;
            }
            let max_h = h.saturating_mul(2);
            for (idx, shelf) in self.shelves.iter_mut().enumerate() {
                if shelf.h >= h
                    && shelf.h <= max_h
                    && let Some(hit) = Self::alloc_in_shelf(shelf, idx, w)
                {
                    return Some(hit);
                }
            }
            if let Some(new_y) = self.next_y.checked_add(h)
                && new_y <= self.height
                && self.shelves.len() < usize::from(u16::MAX)
            {
                let y = self.next_y;
                self.next_y = new_y;
                let idx = self.shelves.len();
                let mut spans = vec![Span { x: 0, w, free: false }];
                if w < self.width {
                    spans.push(Span { x: w, w: self.width - w, free: true });
                }
                self.shelves.push(Shelf { y, h, spans });
                return Some((AllocId((idx as u32) << 16), 0, y));
            }
            for (idx, shelf) in self.shelves.iter_mut().enumerate() {
                if shelf.h >= h
                    && let Some(hit) = Self::alloc_in_shelf(shelf, idx, w)
                {
                    return Some(hit);
                }
            }
            None
        }

        pub fn deallocate(&mut self, id: AllocId) {
            let shelf_idx = (id.0 >> 16) as usize;
            let x = (id.0 & 0xffff) as u16;
            if let Some(shelf) = self.shelves.get_mut(shelf_idx)
                && let Some(pos) = shelf.spans.iter().position(|s| s.x == x && !s.free)
            {
                shelf.spans[pos].free = true;
                if pos + 1 < shelf.spans.len() && shelf.spans[pos + 1].free {
                    let right_w = shelf.spans.remove(pos + 1).w;
                    shelf.spans[pos].w += right_w;
                }
                if pos > 0 && shelf.spans[pos - 1].free {
                    let cur_w = shelf.spans.remove(pos).w;
                    shelf.spans[pos - 1].w += cur_w;
                }
            }
            while self.shelves.last().is_some_and(|s| s.spans.len() == 1 && s.spans[0].free) {
                if let Some(shelf) = self.shelves.pop() {
                    self.next_y = self.next_y.saturating_sub(shelf.h);
                }
            }
        }
    }
}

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

impl DynamicTexture {
    pub(crate) fn new(size: Size, pixel_type: TexturePixelType) -> Self {
        #[cfg(not(target_family = "wasm"))]
        let allocator = AtlasAllocator::new(size2(size.width as i32, size.height as i32));
        #[cfg(target_family = "wasm")]
        let allocator = AtlasAllocator::new(size.width as u16, size.height as u16);
        DynamicTexture {
            size,
            pixel_format: pixel_type,
            allocator,
            bins: HashMap::default(),
            max_id: None,
            images_to_upload: HashMap::default(),
            texture: None,
        }
    }

    /// The page's texture in the context's store, from the first upload.
    pub(crate) fn texture(&self) -> Option<&Texture> {
        self.texture.as_ref()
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
        #[cfg(not(target_family = "wasm"))]
        let (alloc_id, x, y) = {
            let allocation = self.allocator.allocate(size2(i32::from(width), i32::from(height)))?;
            (allocation.id, allocation.rectangle.min.x as u16, allocation.rectangle.min.y as u16)
        };
        #[cfg(target_family = "wasm")]
        let (alloc_id, x, y) = self.allocator.allocate(width, height)?;
        self.max_id = Some(self.max_id.map_or(id, |max_id| max_id.max(id)));
        // The allocation can be taller than asked for; the bin is the size
        // asked for, at its corner.
        let rectangle = RectU16 { x, y, w: width, h: height };
        self.bins.insert(id, Bin { alloc_id, rectangle, refcount: 1 });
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

    fn queue(&mut self, tex_handle: &mut TextureHandle, pixels: QueuedPixels) {
        self.images_to_upload.entry(tex_handle.id).or_insert((tex_handle.rectangle, pixels));
        tex_handle.needs_upload = false;
    }

    /// Queues new pixels for the bin with id `id`, replacing any still
    /// queued for it: a same-size image update.
    pub(crate) fn queue_upload(&mut self, id: DynamicTextureBinId, rect: RectU16, data: Vec<u8>) {
        self.images_to_upload.insert(id, (rect, QueuedPixels::Bytes(data)));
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
                context.fail(crate::eng_msg!("Making an atlas texture failed: {error}"));
            }
            self.texture = Some(texture);
        }
        let Some(texture) = self.texture.as_ref() else {
            return;
        };
        if self.images_to_upload.is_empty() {
            return;
        }
        // The padded pixels of the glyph being uploaded, reused across bins.
        let mut padded = Vec::new();
        for (rect, pixels) in self.images_to_upload.values() {
            let data = match pixels {
                QueuedPixels::Bytes(data) => data,
                QueuedPixels::Glyph { glyph, padding } => {
                    pad_glyph(&glyph.bitmap, *rect, *padding, &mut padded);
                    &padded
                }
            };
            let size = Size::new(u32::from(rect.w), u32::from(rect.h));
            if let Err(error) = context.upload_texture_region(
                gpu,
                texture,
                data,
                texture_size(size),
                u32::from(rect.x),
                u32::from(rect.y),
            ) {
                context.fail(crate::eng_msg!("Uploading to an atlas texture failed: {error}"));
            }
        }
        self.images_to_upload.clear();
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
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn compact_atlas_packs_deallocates_and_coalesces() {
        let mut atlas = compact_atlas::AtlasAllocator::new(64, 64);
        assert!(atlas.allocate(0, 8).is_none());
        assert!(atlas.allocate(65, 8).is_none());
        let (a, ax, ay) = atlas.allocate(32, 16).unwrap();
        let (b, bx, by) = atlas.allocate(32, 16).unwrap();
        assert_eq!((ax, ay), (0, 0));
        assert_eq!((bx, by), (32, 0));
        let (c, cx, cy) = atlas.allocate(64, 48).unwrap();
        assert_eq!((cx, cy), (0, 16));
        assert!(atlas.allocate(1, 1).is_none());
        atlas.deallocate(a);
        atlas.deallocate(b);
        // First shelf coalesced back into a 64-wide span.
        let (d, dx, dy) = atlas.allocate(64, 16).unwrap();
        assert_eq!((dx, dy), (0, 0));
        atlas.deallocate(c);
        atlas.deallocate(d);
        // Both shelves reclaimed so full 64x64 fits again.
        let (_, fx, fy) = atlas.allocate(64, 64).unwrap();
        assert_eq!((fx, fy), (0, 0));
    }
}
