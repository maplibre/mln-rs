//! Dynamic `RGBA32F` texel atlas for GPU-evaluated `COLRv0`/`COLRv1` vector
//! glyphs (`GpuColrBlob`).
//!
//! Blobs are packed contiguously into a 1024-texel-wide `Rgba32Float` texture
//! (addressing matches [`FeatureRows`](crate::draw::rows::FeatureRows):
//! `(index & 1023, index >> 10)`), refcounted by glyph pointer identity, and
//! released when tile leases drop.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use mln_gfx::gpu::{Gpu, TextureFormat};
use mln_style::hash::HashMap;
use mln_style::size::Size;

use crate::draw::context::Context;
use crate::draw::rows::ROW_SAMPLER;
use crate::draw::store::Texture;
use crate::draw::texture2d::texture_size;
use crate::text::glyph::Glyph;

/// Fixed texel width of the 2D `Rgba32Float` vector glyph atlas (`1 << 10`).
pub(crate) const VECTOR_ATLAS_WIDTH: u32 = 1024;

/// A refcounted allocation in [`VectorGlyphAtlas`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct VectorHandle {
    pub(crate) offset: u32,
    pub(crate) len: u32,
}

/// Keeps leased vector glyph blobs alive on the GPU until dropped.
pub(crate) struct VectorLease {
    handles: Vec<VectorHandle>,
    releases: Sender<Vec<VectorHandle>>,
}

impl VectorLease {
    pub(crate) fn is_empty(&self) -> bool {
        self.handles.is_empty()
    }
}

impl Drop for VectorLease {
    fn drop(&mut self) {
        if !self.handles.is_empty() {
            let _ = self.releases.send(std::mem::take(&mut self.handles));
        }
    }
}

struct VectorAllocation {
    _glyph: Arc<Glyph>,
    handle: VectorHandle,
    refcount: u32,
}

pub(crate) struct VectorGlyphAtlas {
    allocations: HashMap<usize, VectorAllocation>,
    by_offset: HashMap<u32, usize>,
    /// Disjoint free texel ranges `(offset, len)`, sorted by `offset`.
    free_spans: Vec<(u32, u32)>,
    used_texels: u32,
    cpu_texels: Vec<[f32; 4]>,
    /// Dirty row range `[y0, y1)` awaiting upload into `texture`.
    dirty_rows: Option<(u32, u32)>,
    texture: Option<Texture>,
    gpu_height: u32,
    releases: Sender<Vec<VectorHandle>>,
    released: Receiver<Vec<VectorHandle>>,
}

impl Default for VectorGlyphAtlas {
    fn default() -> Self {
        let (releases, released) = channel();
        Self {
            allocations: HashMap::default(),
            by_offset: HashMap::default(),
            free_spans: Vec::new(),
            used_texels: 0,
            cpu_texels: Vec::new(),
            dirty_rows: None,
            texture: None,
            gpu_height: 0,
            releases,
            released,
        }
    }
}

impl VectorGlyphAtlas {
    pub(crate) fn empty_lease(&self) -> VectorLease {
        VectorLease { handles: Vec::new(), releases: self.releases.clone() }
    }

    pub(crate) fn lease(&self, handles: Vec<VectorHandle>) -> VectorLease {
        VectorLease { handles, releases: self.releases.clone() }
    }

    /// Retains a subset of handles from `lease`, incrementing their refcounts.
    pub(crate) fn retain(&mut self, lease: &VectorLease) -> VectorLease {
        let mut kept = Vec::with_capacity(lease.handles.len());
        for &handle in &lease.handles {
            if let Some(&key) = self.by_offset.get(&handle.offset)
                && let Some(alloc) = self.allocations.get_mut(&key)
            {
                alloc.refcount += 1;
                kept.push(handle);
            }
        }
        self.lease(kept)
    }

    /// Reserves a contiguous texel span for `glyph`'s vector blob, reusing an
    /// existing allocation when the exact `Arc<Glyph>` is already resident.
    pub(crate) fn reserve(&mut self, glyph: &Arc<Glyph>) -> Option<VectorHandle> {
        let blob = glyph.bitmap.as_vector()?;
        let len = u32::try_from(blob.texels.len()).ok().filter(|&l| l > 0)?;
        let key = Arc::as_ptr(glyph) as usize;
        if let Some(alloc) = self.allocations.get_mut(&key) {
            alloc.refcount += 1;
            return Some(alloc.handle);
        }

        let offset = self.alloc_span(len)?;
        let end = offset.checked_add(len)?;
        let end_usize = end as usize;
        if self.cpu_texels.len() < end_usize {
            self.cpu_texels.resize(end_usize, [0.0; 4]);
        }
        self.cpu_texels[offset as usize..end_usize].copy_from_slice(&blob.texels);
        let y0 = offset / VECTOR_ATLAS_WIDTH;
        let y1 = end.div_ceil(VECTOR_ATLAS_WIDTH);
        self.dirty_rows = Some(match self.dirty_rows {
            Some((a, b)) => (a.min(y0), b.max(y1)),
            None => (y0, y1),
        });

        let handle = VectorHandle { offset, len };
        self.allocations.insert(key, VectorAllocation { _glyph: Arc::clone(glyph), handle, refcount: 1 });
        self.by_offset.insert(offset, key);
        Some(handle)
    }

    fn alloc_span(&mut self, len: u32) -> Option<u32> {
        if let Some(pos) = self.free_spans.iter().position(|&(_, span_len)| span_len >= len) {
            let (offset, span_len) = self.free_spans[pos];
            if span_len == len {
                self.free_spans.remove(pos);
            } else {
                self.free_spans[pos] = (offset + len, span_len - len);
            }
            return Some(offset);
        }
        let offset = self.used_texels;
        self.used_texels = offset.checked_add(len)?;
        Some(offset)
    }

    fn free_span(&mut self, offset: u32, len: u32) {
        let pos = self.free_spans.partition_point(|&(off, _)| off < offset);
        self.free_spans.insert(pos, (offset, len));
        // Coalesce with next span.
        if pos + 1 < self.free_spans.len() {
            let (o0, l0) = self.free_spans[pos];
            let (o1, l1) = self.free_spans[pos + 1];
            if o0 + l0 == o1 {
                self.free_spans[pos] = (o0, l0 + l1);
                self.free_spans.remove(pos + 1);
            }
        }
        // Coalesce with previous span.
        if pos > 0 {
            let (o0, l0) = self.free_spans[pos - 1];
            let (o1, l1) = self.free_spans[pos];
            if o0 + l0 == o1 {
                self.free_spans[pos - 1] = (o0, l0 + l1);
                self.free_spans.remove(pos);
            }
        }
        // Trim trailing free span.
        while let Some(&(o, l)) = self.free_spans.last() {
            if o + l == self.used_texels {
                self.used_texels = o;
                self.free_spans.pop();
            } else {
                break;
            }
        }
    }

    pub(crate) fn free_released(&mut self) {
        while let Ok(handles) = self.released.try_recv() {
            for handle in handles {
                let Some(&key) = self.by_offset.get(&handle.offset) else { continue };
                let remove = if let Some(alloc) = self.allocations.get_mut(&key) {
                    alloc.refcount = alloc.refcount.saturating_sub(1);
                    alloc.refcount == 0
                } else {
                    false
                };
                if remove {
                    self.allocations.remove(&key);
                    self.by_offset.remove(&handle.offset);
                    self.free_span(handle.offset, handle.len);
                }
            }
        }
    }

    pub(crate) fn upload(&mut self, gpu: &mut dyn Gpu, context: &mut Context) {
        self.free_released();
        if self.used_texels == 0 && self.texture.is_none() {
            return;
        }
        let needed_height = self.used_texels.div_ceil(VECTOR_ATLAS_WIDTH).max(1).next_power_of_two();
        if self.texture.is_none() {
            let texture = context.add_texture_with(|tex| {
                tex.set_size(texture_size(Size::new(VECTOR_ATLAS_WIDTH, needed_height)));
                tex.set_format(TextureFormat::Rgba32Float);
                tex.set_sampler(ROW_SAMPLER);
            });
            if let Err(error) = context.create_texture(gpu, &texture) {
                context.fail(format!("Making vector glyph atlas texture failed: {error}"));
                return;
            }
            self.texture = Some(texture);
            self.gpu_height = needed_height;
            self.dirty_rows = Some((0, self.used_texels.div_ceil(VECTOR_ATLAS_WIDTH).max(1)));
        }

        let Some(texture) = self.texture.as_ref() else {
            return;
        };

        if needed_height > self.gpu_height {
            let total_texels = (VECTOR_ATLAS_WIDTH * needed_height) as usize;
            if self.cpu_texels.len() < total_texels {
                self.cpu_texels.resize(total_texels, [0.0; 4]);
            }
            let bytes: &[u8] = bytemuck::cast_slice(&self.cpu_texels[..total_texels]);
            let size = texture_size(Size::new(VECTOR_ATLAS_WIDTH, needed_height));
            if let Err(error) = context.upload_texture_data(gpu, texture, bytes, size) {
                context.fail(format!("Growing vector glyph atlas texture failed: {error}"));
                return;
            }
            self.gpu_height = needed_height;
            self.dirty_rows = None;
            return;
        }

        if let Some((y0, y1)) = self.dirty_rows.take() {
            let y1 = y1.min(self.gpu_height);
            if y1 > y0 {
                let start = (y0 * VECTOR_ATLAS_WIDTH) as usize;
                let end = (y1 * VECTOR_ATLAS_WIDTH) as usize;
                if self.cpu_texels.len() < end {
                    self.cpu_texels.resize(end, [0.0; 4]);
                }
                let bytes: &[u8] = bytemuck::cast_slice(&self.cpu_texels[start..end]);
                let size = texture_size(Size::new(VECTOR_ATLAS_WIDTH, y1 - y0));
                if let Err(error) = context.upload_texture_region(gpu, texture, bytes, size, 0, y0) {
                    context.fail(format!("Uploading vector glyph atlas rows failed: {error}"));
                    self.dirty_rows = Some((y0, y1));
                }
            }
        }
    }

    pub(crate) fn texture(&self) -> Option<&Texture> {
        self.texture.as_ref()
    }
}
