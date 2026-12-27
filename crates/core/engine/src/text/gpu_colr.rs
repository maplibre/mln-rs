//! GPU vector encoder for OpenType `COLRv0`/`COLRv1` color glyphs.
//!
//! Walks `skrifa`'s paint graph and packs the paint ops, gradient parameters,
//! and Slug quadratic-Bézier clip outlines into a scale-independent
//! `RGBA32F` texel blob (`GpuColrBlob`). Each solid fill and gradient stop
//! retains its `CPAL` palette index alongside its default linear-light RGBA
//! color so the fragment shader can substitute `text-color` (`0xFFFF`) and
//! dynamic per-feature or animated palette overrides at draw time without
//! re-encoding or duplicating atlas entries.

/// OpenType `CPAL` sentinel index meaning the application foreground color.
pub const FOREGROUND_PALETTE_INDEX: u16 = 0xFFFF;

/// Padding added around a vector glyph's quad in 1× logical (`24 px/em`) units
/// so edge antialiasing never clips at the quad boundary.
pub const VECTOR_QUAD_PADDING_1X: f32 = 1.0;

/// Scale-independent encoded `COLRv0`/`COLRv1` vector blob for GPU evaluation.
///
/// Layout (all internal offsets are relative to the blob's start in texels):
/// - `texels[0]`: `[quad_left_em, quad_bottom_em, quad_right_em, quad_top_em]`
/// - `texels[1]`: `[num_ops, ops_offset, 0.0, 0.0]`
/// - Op stream at `ops_offset`, followed by Slug clip sub-blobs and gradient
///   sub-blobs.
#[derive(Clone, PartialEq, Debug, Default, mln_wire::Wire)]
pub struct GpuColrBlob {
    pub texels: Vec<[f32; 4]>,
}

impl GpuColrBlob {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.texels.is_empty()
    }

    #[must_use]
    pub fn texel_len(&self) -> usize {
        self.texels.len()
    }

    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.texels.len() * size_of::<[f32; 4]>()
    }
}

#[cfg(feature = "font-face-shaper")]
pub(crate) use encode::encode_color_glyph;

#[cfg(feature = "font-face-shaper")]
mod encode {
    use skrifa::font::glyph::color::{Brush, ColorStop, CompositeMode, Extend, PaintSink};
    use skrifa::font::glyph::outline::{DrawOptions, OutlineGlyphs, TransformSink};
    use skrifa::raw::types::{BoundingBox, Matrix};
    use skrifa::{DrawMemory, GlyphId, PathSink};

    use super::{FOREGROUND_PALETTE_INDEX, GpuColrBlob, VECTOR_QUAD_PADDING_1X};
    use crate::text::face::{Face, SDF_FONT_SIZE};
    use crate::text::glyph::{Glyph, GlyphBitmap, GlyphID, GlyphMetrics, GlyphPaint};

    /// Maximum number of intersecting clip outlines stored on a single op.
    const MAX_CLIPS_PER_OP: usize = 4;

    /// Maximum nested compositing group depth supported by the fragment shader.
    const MAX_GROUP_DEPTH: usize = 4;

    /// Maximum Slug spatial acceleration bands per axis per clip outline.
    const MAX_BANDS: usize = 16;

    /// Hard cap on paint ops in one glyph blob.
    const MAX_OPS: usize = 4096;

    /// Hard cap on total texels in one glyph blob (~1 MiB at 16 bytes/texel).
    const MAX_BLOB_TEXELS: usize = 65_536;

    /// Maximum recursive depth when splitting cubic Béziers into quadratics.
    const MAX_CU2QU_DEPTH: u32 = 8;

    /// Maximum deviation (in em units) allowed when converting cubics to quadratics.
    const CU2QU_TOLERANCE_EM: f32 = 0.0005;

    // Paint op tags encoded in texel0.x of each op record.
    const OP_LAYER_SOLID: f32 = 0.0;
    const OP_LAYER_GRADIENT: f32 = 1.0;
    const OP_PUSH_GROUP: f32 = 2.0;
    const OP_POP_GROUP: f32 = 3.0;

    // Gradient subtypes encoded in texel0.z of OP_LAYER_GRADIENT.
    const GRAD_LINEAR: f32 = 0.0;
    const GRAD_RADIAL: f32 = 1.0;
    const GRAD_SWEEP: f32 = 2.0;

    /// Encodes `glyph` as a scale-independent GPU `COLRv0`/`COLRv1` vector glyph.
    ///
    /// Returns `None` if the font has no `COLR`/`CPAL` definition for `glyph`, if
    /// painting fails (for example, on a malformed paint cycle), or if the glyph
    /// exceeds the shader's clip/group limits—allowing the caller to fall back to
    /// the CPU rasterizer or bitmap strikes.
    pub(crate) fn encode_color_glyph(face: &Face, glyph: GlyphID) -> Option<Glyph> {
        let font = face.font()?;
        let palette = face.resolved_palette();
        if palette.is_empty() {
            return None;
        }
        let id = GlyphId::new(u32::from(glyph.code));
        let color_glyph = font.color_glyphs().get(id)?;
        let upem = font.units_per_em();
        if upem == 0 {
            return None;
        }

        let advance_1x = face.scaler().map_or(0.0, |scaler| scaler.linear_glyph_metrics().h_advance(id));
        let advance = advance_1x.round().max(0.0) as u32;

        let extents = color_glyph.extents().ok()?;
        let s = f64::from(SDF_FONT_SIZE) / f64::from(upem);
        let left_px = (f64::from(extents.x_bearing) * s).floor();
        let right_px = (f64::from(extents.x_bearing + extents.width) * s).ceil();
        let top_px = (f64::from(extents.y_bearing) * s).ceil();
        let bottom_px = (f64::from(extents.y_bearing - extents.height) * s).floor();
        if ![left_px, bottom_px, right_px, top_px].iter().all(|v| v.is_finite()) {
            return None;
        }

        let inner_w = right_px - left_px;
        let inner_h = top_px - bottom_px;
        if !(1.0..=f64::from(Glyph::MAX_COLOR_DIMENSION)).contains(&inner_w)
            || !(1.0..=f64::from(Glyph::MAX_COLOR_DIMENSION)).contains(&inner_h)
            || ![left_px, bottom_px, right_px, top_px].iter().all(|v| (-32768.0..=32767.0).contains(v))
        {
            return Some(Glyph {
                id: glyph,
                metrics: GlyphMetrics { advance, ..Default::default() },
                ..Default::default()
            });
        }

        let pad = f64::from(VECTOR_QUAD_PADDING_1X);
        let inv_one_em = 1.0 / f64::from(SDF_FONT_SIZE);
        let quad_extents_em = [
            ((left_px - pad) * inv_one_em) as f32,
            ((bottom_px - pad) * inv_one_em) as f32,
            ((right_px + pad) * inv_one_em) as f32,
            ((top_px + pad) * inv_one_em) as f32,
        ];

        let mut encoder = BlobEncoder::new(font.outline_glyphs(), palette, f32::from(upem));
        color_glyph.paint(&mut encoder).ok()?;
        let (blob, has_fixed_color) = encoder.finish(quad_extents_em)?;

        let paint = if has_fixed_color { GlyphPaint::VECTOR_FIXED } else { GlyphPaint::VECTOR_FOREGROUND };
        let metrics = GlyphMetrics {
            width: inner_w as u32,
            height: inner_h as u32,
            left: left_px as f32,
            top: top_px as f32 - (SDF_FONT_SIZE as f32 + f32::from(Glyph::BORDER_SIZE)),
            advance,
            texture_scale: [1.0, 1.0],
            paint,
        };

        Some(Glyph { id: glyph, bitmap: GlyphBitmap::Vector(blob), metrics })
    }

    /// Quadratic Bézier curve in normalized em units (y-up).
    #[derive(Clone, Copy, Debug)]
    struct QuadCurve {
        p0: [f32; 2],
        p1: [f32; 2],
        p2: [f32; 2],
    }

    impl QuadCurve {
        fn bounds(self) -> [f32; 4] {
            let min_x = self.p0[0].min(self.p1[0]).min(self.p2[0]);
            let min_y = self.p0[1].min(self.p1[1]).min(self.p2[1]);
            let max_x = self.p0[0].max(self.p1[0]).max(self.p2[0]);
            let max_y = self.p0[1].max(self.p1[1]).max(self.p2[1]);
            [min_x, min_y, max_x, max_y]
        }
    }

    /// Collects an outline as quadratic Bézier curves in normalized em space.
    #[derive(Default)]
    struct QuadCollector {
        curves: Vec<QuadCurve>,
        start: Option<[f32; 2]>,
        current: [f32; 2],
        non_finite: bool,
    }

    impl QuadCollector {
        fn clear(&mut self) {
            self.curves.clear();
            self.start = None;
            self.current = [0.0, 0.0];
            self.non_finite = false;
        }

        fn push_line(&mut self, a: [f32; 2], b: [f32; 2]) {
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            if dx * dx + dy * dy <= 1e-12 {
                return;
            }
            let mid = [f32::midpoint(a[0], b[0]), f32::midpoint(a[1], b[1])];
            self.curves.push(QuadCurve { p0: a, p1: mid, p2: b });
        }

        fn push_cubic(&mut self, p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], depth: u32) {
            let err_x = (p3[0] - 3.0 * p2[0] + 3.0 * p1[0] - p0[0]).abs();
            let err_y = (p3[1] - 3.0 * p2[1] + 3.0 * p1[1] - p0[1]).abs();
            // Error of midpoint quadratic approximation is |p3 - 3p2 + 3p1 - p0| / (12 * sqrt(3)) ~= / 20.78.
            if depth < MAX_CU2QU_DEPTH && err_x.max(err_y) > CU2QU_TOLERANCE_EM * 18.0 {
                let mid = |a: [f32; 2], b: [f32; 2]| [f32::midpoint(a[0], b[0]), f32::midpoint(a[1], b[1])];
                let p01 = mid(p0, p1);
                let p12 = mid(p1, p2);
                let p23 = mid(p2, p3);
                let p012 = mid(p01, p12);
                let p123 = mid(p12, p23);
                let p0123 = mid(p012, p123);
                self.push_cubic(p0, p01, p012, p0123, depth + 1);
                self.push_cubic(p0123, p123, p23, p3, depth + 1);
            } else {
                let q = [
                    0.25 * (3.0 * (p1[0] + p2[0]) - (p0[0] + p3[0])),
                    0.25 * (3.0 * (p1[1] + p2[1]) - (p0[1] + p3[1])),
                ];
                let dx = p3[0] - p0[0];
                let dy = p3[1] - p0[1];
                let qx = q[0] - p0[0];
                let qy = q[1] - p0[1];
                if dx * dx + dy * dy + qx * qx + qy * qy > 1e-12 {
                    self.curves.push(QuadCurve { p0, p1: q, p2: p3 });
                }
            }
        }

        fn close_contour(&mut self) {
            if let Some(start) = self.start.take() {
                self.push_line(self.current, start);
            }
        }
    }

    impl PathSink for QuadCollector {
        fn move_to(&mut self, x: f32, y: f32) {
            if !x.is_finite() || !y.is_finite() {
                self.non_finite = true;
                return;
            }
            self.close_contour();
            self.current = [x, y];
            self.start = Some([x, y]);
        }

        fn line_to(&mut self, x: f32, y: f32) {
            if !x.is_finite() || !y.is_finite() {
                self.non_finite = true;
                return;
            }
            let to = [x, y];
            self.push_line(self.current, to);
            self.current = to;
        }

        fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
            if !cx.is_finite() || !cy.is_finite() || !x.is_finite() || !y.is_finite() {
                self.non_finite = true;
                return;
            }
            let p0 = self.current;
            let p1 = [cx, cy];
            let p2 = [x, y];
            let d01 = (p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2);
            let d12 = (p2[0] - p1[0]).powi(2) + (p2[1] - p1[1]).powi(2);
            if d01 + d12 > 1e-12 {
                self.curves.push(QuadCurve { p0, p1, p2 });
            }
            self.current = p2;
        }

        fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
            if ![cx0, cy0, cx1, cy1, x, y].iter().all(|v| v.is_finite()) {
                self.non_finite = true;
                return;
            }
            let to = [x, y];
            self.push_cubic(self.current, [cx0, cy0], [cx1, cy1], to, 0);
            self.current = to;
        }

        fn close(&mut self) {
            self.close_contour();
        }
    }

    /// Encodes `curves` into a Slug sub-blob of `RGBA32F` texels.
    ///
    /// Returns `None` if the outline has no curves or zero area.
    fn encode_slug_clip(curves: &[QuadCurve]) -> Option<Vec<[f32; 4]>> {
        if curves.is_empty() {
            return None;
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &c in curves {
            let [cx0, cy0, cx1, cy1] = c.bounds();
            min_x = min_x.min(cx0);
            min_y = min_y.min(cy0);
            max_x = max_x.max(cx1);
            max_y = max_y.max(cy1);
        }
        if !(min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()) {
            return None;
        }
        let width = max_x - min_x;
        let height = max_y - min_y;
        if width <= 1e-6 || height <= 1e-6 {
            return None;
        }

        let n = curves.len();
        let num_h_bands = ((n as f32).sqrt().ceil() as usize).clamp(1, MAX_BANDS);
        let num_v_bands = num_h_bands;

        let mut h_bands: Vec<Vec<usize>> = vec![Vec::new(); num_h_bands];
        let mut v_bands: Vec<Vec<usize>> = vec![Vec::new(); num_v_bands];

        let h_scale = num_h_bands as f32 / height;
        let v_scale = num_v_bands as f32 / width;

        for (i, &c) in curves.iter().enumerate() {
            let [cx0, cy0, cx1, cy1] = c.bounds();
            // Purely horizontal curves never cross horizontal rays.
            if (cy1 - cy0) > 1e-7 {
                let b0 = (((cy0 - min_y) * h_scale).floor() as isize).clamp(0, (num_h_bands - 1) as isize) as usize;
                let b1 = (((cy1 - min_y) * h_scale).floor() as isize).clamp(0, (num_h_bands - 1) as isize) as usize;
                for band in &mut h_bands[b0..=b1] {
                    band.push(i);
                }
            }
            // Purely vertical curves never cross vertical rays.
            if (cx1 - cx0) > 1e-7 {
                let b0 = (((cx0 - min_x) * v_scale).floor() as isize).clamp(0, (num_v_bands - 1) as isize) as usize;
                let b1 = (((cx1 - min_x) * v_scale).floor() as isize).clamp(0, (num_v_bands - 1) as isize) as usize;
                for band in &mut v_bands[b0..=b1] {
                    band.push(i);
                }
            }
        }

        let bands_off = 2usize;
        let mut out: Vec<[f32; 4]> = Vec::new();
        // Placeholder for header + band descriptors.
        out.resize(bands_off + num_h_bands + num_v_bands, [0.0; 4]);

        let pack_indices = |out: &mut Vec<[f32; 4]>, indices: &[usize]| -> usize {
            let start = out.len();
            for chunk in indices.chunks(4) {
                let mut texel = [0.0f32; 4];
                for (slot, &idx) in texel.iter_mut().zip(chunk) {
                    *slot = idx as f32;
                }
                out.push(texel);
            }
            start
        };

        let split_x = f32::midpoint(min_x, max_x);
        let split_y = f32::midpoint(min_y, max_y);

        for (bi, band) in h_bands.iter().enumerate() {
            let count = band.len();
            let (right_off, left_off) = if count == 0 {
                (0, 0)
            } else {
                let mut right = band.clone();
                right.sort_by(|&a, &b| curves[b].bounds()[2].total_cmp(&curves[a].bounds()[2]));
                let mut left = band.clone();
                left.sort_by(|&a, &b| curves[a].bounds()[0].total_cmp(&curves[b].bounds()[0]));
                (pack_indices(&mut out, &right), pack_indices(&mut out, &left))
            };
            out[bands_off + bi] = [count as f32, right_off as f32, left_off as f32, split_x];
        }

        for (bi, band) in v_bands.iter().enumerate() {
            let count = band.len();
            let (up_off, down_off) = if count == 0 {
                (0, 0)
            } else {
                let mut up = band.clone();
                up.sort_by(|&a, &b| curves[b].bounds()[3].total_cmp(&curves[a].bounds()[3]));
                let mut down = band.clone();
                down.sort_by(|&a, &b| curves[a].bounds()[1].total_cmp(&curves[b].bounds()[1]));
                (pack_indices(&mut out, &up), pack_indices(&mut out, &down))
            };
            out[bands_off + num_h_bands + bi] = [count as f32, up_off as f32, down_off as f32, split_y];
        }

        let curves_off = out.len();
        out.reserve(curves.len() * 2);
        for &c in curves {
            out.push([c.p0[0], c.p0[1], c.p1[0], c.p1[1]]);
            out.push([c.p2[0], c.p2[1], 0.0, 0.0]);
        }

        out[0] = [min_x, min_y, max_x, max_y];
        out[1] = [num_h_bands as f32, num_v_bands as f32, bands_off as f32, curves_off as f32];
        Some(out)
    }

    #[derive(Clone, Copy)]
    enum EncodedClip {
        Pending,
        Empty,
        Ready(usize),
    }

    #[derive(Clone)]
    enum PendingClip {
        Glyph { glyph: GlyphId, transform: Matrix<f32>, encoded: EncodedClip },
        Box { rect: BoundingBox<f32>, transform: Matrix<f32>, encoded: EncodedClip },
    }

    enum OpRecord {
        Solid {
            clips: [usize; MAX_CLIPS_PER_OP],
            clip_count: usize,
            palette_index: u16,
            alpha: f32,
            default_rgba: [f32; 4],
        },
        Gradient {
            clips: [usize; MAX_CLIPS_PER_OP],
            clip_count: usize,
            subtype: f32,
            extend: f32,
            grad_payload_index: usize,
            stop_count: usize,
        },
        PushGroup,
        PopGroup {
            mode: u32,
            clips: [usize; MAX_CLIPS_PER_OP],
            clip_count: usize,
        },
    }

    struct BlobEncoder<'a> {
        outlines: OutlineGlyphs<'a>,
        palette: &'a [[u8; 4]],
        upem: f32,
        inv_upem: f32,
        transforms: Vec<Matrix<f32>>,
        /// Per-group clip stacks, matching `SoftwarePainter`: a pushed compositing
        /// layer starts unclipped and applies its parent's clips once on pop.
        clip_stacks: Vec<Vec<PendingClip>>,
        ops: Vec<OpRecord>,
        /// Encoded sub-blobs (Slug clip outlines and gradient parameter blocks)
        /// placed after the op stream on `finish`.
        sub_blobs: Vec<Vec<[f32; 4]>>,
        collector: QuadCollector,
        has_fixed_color: bool,
        unsupported: bool,
    }

    impl<'a> BlobEncoder<'a> {
        fn new(outlines: OutlineGlyphs<'a>, palette: &'a [[u8; 4]], upem: f32) -> Self {
            Self {
                outlines,
                palette,
                upem,
                inv_upem: 1.0 / upem,
                transforms: vec![Matrix::IDENTITY],
                clip_stacks: vec![Vec::new()],
                ops: Vec::new(),
                sub_blobs: Vec::new(),
                collector: QuadCollector::default(),
                has_fixed_color: false,
                unsupported: false,
            }
        }

        fn current_transform(&self) -> Matrix<f32> {
            self.transforms.last().copied().unwrap_or(Matrix::IDENTITY)
        }

        fn em_transform(&self, t: Matrix<f32>) -> Matrix<f32> {
            Matrix::from_elements([self.inv_upem, 0.0, 0.0, self.inv_upem, 0.0, 0.0]) * t
        }

        /// Resolves a CPAL color into unpremultiplied linear-light RGB + CPAL alpha.
        fn resolve_cpal_linear(&mut self, palette_index: u16) -> [f32; 4] {
            if palette_index == FOREGROUND_PALETTE_INDEX {
                return [0.0; 4];
            }
            self.has_fixed_color = true;
            let Some(&[r, g, b, a]) = self.palette.get(usize::from(palette_index)) else {
                return [0.0; 4];
            };
            [
                srgb_to_linear(f32::from(r) / 255.0),
                srgb_to_linear(f32::from(g) / 255.0),
                srgb_to_linear(f32::from(b) / 255.0),
                f32::from(a) / 255.0,
            ]
        }

        /// Materializes the active clip stack of the current group into up to
        /// `MAX_CLIPS_PER_OP` sub-blob indices. Returns `None` if any active clip
        /// is empty (meaning nothing is visible under it).
        fn materialize_current_clips(&mut self) -> Option<([usize; MAX_CLIPS_PER_OP], usize)> {
            let Some(stack) = self.clip_stacks.last_mut() else {
                return Some(([0; MAX_CLIPS_PER_OP], 0));
            };
            if stack.len() > MAX_CLIPS_PER_OP {
                self.unsupported = true;
                return None;
            }
            let mut out = [0usize; MAX_CLIPS_PER_OP];
            let count = stack.len();
            for (slot, clip) in out.iter_mut().zip(stack.iter_mut()) {
                let encoded = match clip {
                    PendingClip::Glyph { glyph, transform, encoded } => match *encoded {
                        EncodedClip::Ready(idx) => Some(idx),
                        EncodedClip::Empty => None,
                        EncodedClip::Pending => {
                            self.collector.clear();
                            let em_t =
                                Matrix::from_elements([self.inv_upem, 0.0, 0.0, self.inv_upem, 0.0, 0.0]) * *transform;
                            let mut sink = TransformSink::new(&mut self.collector, em_t);
                            let ok = self
                                .outlines
                                .get(*glyph)
                                .is_some_and(|o| o.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut sink).is_ok());
                            self.collector.close_contour();
                            let res = if ok && !self.collector.non_finite {
                                encode_slug_clip(&self.collector.curves).map(|blob| {
                                    let idx = self.sub_blobs.len();
                                    self.sub_blobs.push(blob);
                                    idx
                                })
                            } else {
                                None
                            };
                            *encoded = res.map_or(EncodedClip::Empty, EncodedClip::Ready);
                            res
                        }
                    },
                    PendingClip::Box { rect, transform, encoded } => match *encoded {
                        EncodedClip::Ready(idx) => Some(idx),
                        EncodedClip::Empty => None,
                        EncodedClip::Pending => {
                            self.collector.clear();
                            let em_t =
                                Matrix::from_elements([self.inv_upem, 0.0, 0.0, self.inv_upem, 0.0, 0.0]) * *transform;
                            let (x0, y0) = em_t.transform(rect.x_min, rect.y_min);
                            let (x1, y1) = em_t.transform(rect.x_max, rect.y_min);
                            let (x2, y2) = em_t.transform(rect.x_max, rect.y_max);
                            let (x3, y3) = em_t.transform(rect.x_min, rect.y_max);
                            self.collector.move_to(x0, y0);
                            self.collector.line_to(x1, y1);
                            self.collector.line_to(x2, y2);
                            self.collector.line_to(x3, y3);
                            self.collector.close();
                            let res = if self.collector.non_finite {
                                None
                            } else {
                                encode_slug_clip(&self.collector.curves).map(|blob| {
                                    let idx = self.sub_blobs.len();
                                    self.sub_blobs.push(blob);
                                    idx
                                })
                            };
                            *encoded = res.map_or(EncodedClip::Empty, EncodedClip::Ready);
                            res
                        }
                    },
                };
                let idx = encoded?;
                *slot = idx;
            }
            Some((out, count))
        }

        fn emit_gradient_payload(
            &mut self,
            inv: Matrix<f32>,
            g2: [f32; 4],
            g3: [f32; 4],
            stops: &[ColorStop],
        ) -> usize {
            let mut blob = Vec::with_capacity(4 + stops.len() * 2);
            // `inv` maps root font units -> brush units; multiply linear part by
            // `upem` so it maps normalized em coords -> brush units directly.
            blob.push([inv.xx * self.upem, inv.xy * self.upem, inv.yx * self.upem, inv.yy * self.upem]);
            blob.push([inv.dx, inv.dy, 0.0, 0.0]);
            blob.push(g2);
            blob.push(g3);
            for stop in stops {
                let rgba = self.resolve_cpal_linear(stop.palette_index);
                blob.push([stop.offset, f32::from(stop.palette_index), stop.alpha.clamp(0.0, 1.0), 0.0]);
                blob.push(rgba);
            }
            let idx = self.sub_blobs.len();
            self.sub_blobs.push(blob);
            idx
        }

        fn finish(self, quad_extents_em: [f32; 4]) -> Option<(GpuColrBlob, bool)> {
            if self.unsupported || self.ops.len() > MAX_OPS {
                return None;
            }
            let ops_offset = 2usize;
            let ops_texels: usize = self
                .ops
                .iter()
                .map(|op| match op {
                    OpRecord::Solid { .. } | OpRecord::Gradient { .. } => 3,
                    OpRecord::PushGroup => 1,
                    OpRecord::PopGroup { .. } => 2,
                })
                .sum();

            let sub_blobs_start = ops_offset + ops_texels;
            let mut sub_offsets = Vec::with_capacity(self.sub_blobs.len());
            let mut cursor = sub_blobs_start;
            for blob in &self.sub_blobs {
                sub_offsets.push(cursor);
                cursor = cursor.checked_add(blob.len())?;
                if cursor > MAX_BLOB_TEXELS {
                    return None;
                }
            }

            let mut texels = Vec::with_capacity(cursor);
            texels.push(quad_extents_em);
            texels.push([self.ops.len() as f32, ops_offset as f32, 0.0, 0.0]);

            let resolve_clips = |clips: [usize; MAX_CLIPS_PER_OP], count: usize| -> [f32; 4] {
                let mut out = [0.0f32; 4];
                for i in 0..count {
                    out[i] = sub_offsets[clips[i]] as f32;
                }
                out
            };

            for op in &self.ops {
                match *op {
                    OpRecord::Solid { clips, clip_count, palette_index, alpha, default_rgba } => {
                        texels.push([OP_LAYER_SOLID, clip_count as f32, f32::from(palette_index), alpha]);
                        texels.push(resolve_clips(clips, clip_count));
                        texels.push(default_rgba);
                    }
                    OpRecord::Gradient { clips, clip_count, subtype, extend, grad_payload_index, stop_count } => {
                        texels.push([OP_LAYER_GRADIENT, clip_count as f32, subtype, extend]);
                        texels.push(resolve_clips(clips, clip_count));
                        texels.push([sub_offsets[grad_payload_index] as f32, stop_count as f32, 0.0, 0.0]);
                    }
                    OpRecord::PushGroup => {
                        texels.push([OP_PUSH_GROUP, 0.0, 0.0, 0.0]);
                    }
                    OpRecord::PopGroup { mode, clips, clip_count } => {
                        texels.push([OP_POP_GROUP, mode as f32, clip_count as f32, 0.0]);
                        texels.push(resolve_clips(clips, clip_count));
                    }
                }
            }

            for blob in self.sub_blobs {
                texels.extend(blob);
            }

            Some((GpuColrBlob { texels }, self.has_fixed_color))
        }
    }

    impl PaintSink for BlobEncoder<'_> {
        fn push_transform(&mut self, transform: Matrix<f32>) {
            let combined = self.current_transform() * transform;
            self.transforms.push(combined);
        }

        fn pop_transform(&mut self) {
            if self.transforms.len() > 1 {
                self.transforms.pop();
            }
        }

        fn push_clip_glyph(&mut self, glyph: GlyphId) {
            let transform = self.current_transform();
            if let Some(stack) = self.clip_stacks.last_mut() {
                stack.push(PendingClip::Glyph { glyph, transform, encoded: EncodedClip::Pending });
            }
        }

        fn push_clip_box(&mut self, clip_box: BoundingBox<f32>) {
            let transform = self.current_transform();
            if let Some(stack) = self.clip_stacks.last_mut() {
                stack.push(PendingClip::Box { rect: clip_box, transform, encoded: EncodedClip::Pending });
            }
        }

        fn pop_clip(&mut self) {
            if let Some(stack) = self.clip_stacks.last_mut() {
                stack.pop();
            }
        }

        fn fill(&mut self, brush: Brush<'_>) {
            if self.unsupported {
                return;
            }
            let Some((clips, clip_count)) = self.materialize_current_clips() else {
                return;
            };
            let _ = self.em_transform(Matrix::IDENTITY);
            match brush {
                Brush::Solid { palette_index, alpha } => {
                    let default_rgba = self.resolve_cpal_linear(palette_index);
                    let alpha = alpha.clamp(0.0, 1.0);
                    if palette_index == FOREGROUND_PALETTE_INDEX || alpha > 0.0 {
                        self.ops.push(OpRecord::Solid { clips, clip_count, palette_index, alpha, default_rgba });
                    }
                }
                Brush::LinearGradient { p0, p1, color_stops, extend } => {
                    let Some(inv) = invert_matrix(self.current_transform()) else {
                        return;
                    };
                    if color_stops.is_empty() {
                        return;
                    }
                    let dx = p1.x - p0.x;
                    let dy = p1.y - p0.y;
                    let len_sq = dx * dx + dy * dy;
                    let grad_payload_index =
                        self.emit_gradient_payload(inv, [p0.x, p0.y, dx, dy], [len_sq, 0.0, 0.0, 0.0], color_stops);
                    self.ops.push(OpRecord::Gradient {
                        clips,
                        clip_count,
                        subtype: GRAD_LINEAR,
                        extend: extend_code(extend),
                        grad_payload_index,
                        stop_count: color_stops.len(),
                    });
                }
                Brush::RadialGradient { c0, r0, c1, r1, color_stops, extend } => {
                    let Some(inv) = invert_matrix(self.current_transform()) else {
                        return;
                    };
                    if color_stops.is_empty() {
                        return;
                    }
                    let cdx = c1.x - c0.x;
                    let cdy = c1.y - c0.y;
                    let rd = r1 - r0;
                    let a = cdx * cdx + cdy * cdy - rd * rd;
                    let grad_payload_index =
                        self.emit_gradient_payload(inv, [c0.x, c0.y, r0, rd], [cdx, cdy, a, 0.0], color_stops);
                    self.ops.push(OpRecord::Gradient {
                        clips,
                        clip_count,
                        subtype: GRAD_RADIAL,
                        extend: extend_code(extend),
                        grad_payload_index,
                        stop_count: color_stops.len(),
                    });
                }
                Brush::SweepGradient { c0, start_angle, end_angle, color_stops, extend } => {
                    let Some(inv) = invert_matrix(self.current_transform()) else {
                        return;
                    };
                    if color_stops.is_empty() {
                        return;
                    }
                    let span = end_angle - start_angle;
                    let grad_payload_index = self.emit_gradient_payload(
                        inv,
                        [c0.x, c0.y, start_angle, span],
                        [0.0, 0.0, 0.0, 0.0],
                        color_stops,
                    );
                    self.ops.push(OpRecord::Gradient {
                        clips,
                        clip_count,
                        subtype: GRAD_SWEEP,
                        extend: extend_code(extend),
                        grad_payload_index,
                        stop_count: color_stops.len(),
                    });
                }
            }
        }

        fn push_layer(&mut self, _composite_mode: CompositeMode) {
            if self.unsupported {
                return;
            }
            // `clip_stacks` always starts with depth 1 (root). Pushing a group
            // adds a nested layer; enforce MAX_GROUP_DEPTH.
            if self.clip_stacks.len() > MAX_GROUP_DEPTH {
                self.unsupported = true;
                return;
            }
            self.clip_stacks.push(Vec::new());
            self.ops.push(OpRecord::PushGroup);
        }

        fn pop_layer_with_mode(&mut self, composite_mode: CompositeMode) {
            if self.unsupported || self.clip_stacks.len() <= 1 {
                return;
            }
            self.clip_stacks.pop();
            let (clips, clip_count) = self.materialize_current_clips().unwrap_or(([0; MAX_CLIPS_PER_OP], 0));
            self.ops.push(OpRecord::PopGroup { mode: composite_mode_code(composite_mode), clips, clip_count });
        }
    }

    fn srgb_to_linear(c: f32) -> f32 {
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }

    fn invert_matrix(m: Matrix<f32>) -> Option<Matrix<f32>> {
        let det = m.xx * m.yy - m.xy * m.yx;
        if det.abs() < 1e-12 || !det.is_finite() {
            return None;
        }
        let inv = 1.0 / det;
        let xx = m.yy * inv;
        let xy = -m.xy * inv;
        let yx = -m.yx * inv;
        let yy = m.xx * inv;
        let dx = -(xx * m.dx + xy * m.dy);
        let dy = -(yx * m.dx + yy * m.dy);
        Some(Matrix { xx, yx, xy, yy, dx, dy })
    }

    fn extend_code(extend: Extend) -> f32 {
        match extend {
            Extend::Repeat => 1.0,
            Extend::Reflect => 2.0,
            _ => 0.0,
        }
    }

    fn composite_mode_code(mode: CompositeMode) -> u32 {
        match mode {
            CompositeMode::Clear => 0,
            CompositeMode::Src => 1,
            CompositeMode::Dest => 2,
            CompositeMode::SrcOver | CompositeMode::Unknown => 3,
            CompositeMode::DestOver => 4,
            CompositeMode::SrcIn => 5,
            CompositeMode::DestIn => 6,
            CompositeMode::SrcOut => 7,
            CompositeMode::DestOut => 8,
            CompositeMode::SrcAtop => 9,
            CompositeMode::DestAtop => 10,
            CompositeMode::Xor => 11,
            CompositeMode::Plus => 12,
            CompositeMode::Screen => 13,
            CompositeMode::Overlay => 14,
            CompositeMode::Darken => 15,
            CompositeMode::Lighten => 16,
            CompositeMode::ColorDodge => 17,
            CompositeMode::ColorBurn => 18,
            CompositeMode::HardLight => 19,
            CompositeMode::SoftLight => 20,
            CompositeMode::Difference => 21,
            CompositeMode::Exclusion => 22,
            CompositeMode::Multiply => 23,
            CompositeMode::HslHue => 24,
            CompositeMode::HslSaturation => 25,
            CompositeMode::HslColor => 26,
            CompositeMode::HslLuminosity => 27,
        }
    }
}

#[cfg(all(test, feature = "font-face-shaper"))]
mod tests {
    use super::*;
    use crate::text::face::Face;
    use crate::text::glyph::{GlyphFont, GlyphID};
    const MAX_GROUP_DEPTH: usize = 4;

    /// Reference CPU evaluator mirroring the GPU fragment shader line-for-line.
    fn eval_blob_pixel(
        blob: &GpuColrBlob,
        render_coord: [f32; 2],
        pixels_per_em: [f32; 2],
        fg_linear: [f32; 4],
        overrides: &[(u16, [f32; 4])],
    ) -> [f32; 4] {
        let fetch = |idx: usize| blob.texels[idx];

        let calc_root_code = |y1: f32, y2: f32, y3: f32| -> u32 {
            let i1 = y1.to_bits() >> 31;
            let i2 = y2.to_bits() >> 30;
            let i3 = y3.to_bits() >> 29;
            let shift = (i3 & 4) | (i2 & 2) | (i1 & 1);
            (0x2E74u32 >> shift) & 0x0101u32
        };

        let solve_horiz = |a: [f32; 2], b: [f32; 2], p1: [f32; 2]| -> [f32; 2] {
            let (t1, t2) = if a[1].abs() <= b[1].abs() * 1e-5 {
                let t = if b[1].abs() > 1e-12 { p1[1] / (2.0 * b[1]) } else { 0.0 };
                (t, t)
            } else {
                let d = (b[1] * b[1] - a[1] * p1[1]).max(0.0).sqrt();
                ((b[1] - d) / a[1], (b[1] + d) / a[1])
            };
            [(a[0] * t1 - 2.0 * b[0]) * t1 + p1[0], (a[0] * t2 - 2.0 * b[0]) * t2 + p1[0]]
        };

        let solve_vert = |a: [f32; 2], b: [f32; 2], p1: [f32; 2]| -> [f32; 2] {
            let (t1, t2) = if a[0].abs() <= b[0].abs() * 1e-5 {
                let t = if b[0].abs() > 1e-12 { p1[0] / (2.0 * b[0]) } else { 0.0 };
                (t, t)
            } else {
                let d = (b[0] * b[0] - a[0] * p1[0]).max(0.0).sqrt();
                ((b[0] - d) / a[0], (b[0] + d) / a[0])
            };
            [(a[1] * t1 - 2.0 * b[1]) * t1 + p1[1], (a[1] * t2 - 2.0 * b[1]) * t2 + p1[1]]
        };

        let slug_sample = |rc: [f32; 2], ppem: [f32; 2], clip_base: usize| -> (f32, f32) {
            let ext = fetch(clip_base);
            let half_px = [0.5 / ppem[0], 0.5 / ppem[1]];
            if rc[0] < ext[0] - half_px[0]
                || rc[0] > ext[2] + half_px[0]
                || rc[1] < ext[1] - half_px[1]
                || rc[1] > ext[3] + half_px[1]
            {
                return (0.0, 0.0);
            }
            let h1 = fetch(clip_base + 1);
            let num_h = h1[0] as usize;
            let num_v = h1[1] as usize;
            let bands_off = clip_base + h1[2] as usize;
            let curves_off = clip_base + h1[3] as usize;

            let ext_w = (ext[2] - ext[0]).max(1e-6);
            let ext_h = (ext[3] - ext[1]).max(1e-6);
            let bx = (((rc[0] - ext[0]) / ext_w) * num_v as f32).floor().clamp(0.0, (num_v - 1) as f32) as usize;
            let by = (((rc[1] - ext[1]) / ext_h) * num_h as f32).floor().clamp(0.0, (num_h - 1) as f32) as usize;

            let hband = fetch(bands_off + by);
            let h_count = hband[0] as usize;
            let h_left = rc[0] < hband[3];
            let h_list = clip_base + (if h_left { hband[2] } else { hband[1] }) as usize;

            let mut xcov = 0.0f32;
            let mut xwgt = 0.0f32;
            let mut xpos = 0.0f32;
            let mut xneg = 0.0f32;
            for ci in 0..h_count {
                let idx_tex = fetch(h_list + (ci >> 2));
                let curve_idx = idx_tex[ci & 3] as usize;
                let q01 = fetch(curves_off + curve_idx * 2);
                let q2 = fetch(curves_off + curve_idx * 2 + 1);
                let p1 = [q01[0] - rc[0], q01[1] - rc[1]];
                let p2 = [q01[2] - rc[0], q01[3] - rc[1]];
                let p3 = [q2[0] - rc[0], q2[1] - rc[1]];
                if h_left {
                    if p1[0].min(p2[0]).min(p3[0]) * ppem[0] > 0.5 {
                        break;
                    }
                } else if p1[0].max(p2[0]).max(p3[0]) * ppem[0] < -0.5 {
                    break;
                }
                let code = calc_root_code(p1[1], p2[1], p3[1]);
                if code != 0 {
                    let a = [q01[0] - 2.0 * q01[2] + q2[0], q01[1] - 2.0 * q01[3] + q2[1]];
                    let b = [q01[0] - q01[2], q01[1] - q01[3]];
                    let r = solve_horiz(a, b, p1);
                    let rx = r[0] * ppem[0];
                    let ry = r[1] * ppem[0];
                    let (cx, cy) = if h_left {
                        ((0.5 - rx).clamp(0.0, 1.0), (0.5 - ry).clamp(0.0, 1.0))
                    } else {
                        ((rx + 0.5).clamp(0.0, 1.0), (ry + 0.5).clamp(0.0, 1.0))
                    };
                    if (code & 1) != 0 {
                        xcov += cx;
                        xwgt = xwgt.max((1.0 - rx.abs() * 2.0).clamp(0.0, 1.0));
                        xpos += (1.0 - rx.abs()).clamp(0.0, 1.0);
                    }
                    if code > 1 {
                        xcov -= cy;
                        xwgt = xwgt.max((1.0 - ry.abs() * 2.0).clamp(0.0, 1.0));
                        xneg += (1.0 - ry.abs()).clamp(0.0, 1.0);
                    }
                }
            }
            if h_left {
                xcov = -xcov;
            }

            let vband = fetch(bands_off + num_h + bx);
            let v_count = vband[0] as usize;
            let v_down = rc[1] < vband[3];
            let v_list = clip_base + (if v_down { vband[2] } else { vband[1] }) as usize;

            let mut ycov = 0.0f32;
            let mut ywgt = 0.0f32;
            let mut ypos = 0.0f32;
            let mut yneg = 0.0f32;
            for ci in 0..v_count {
                let idx_tex = fetch(v_list + (ci >> 2));
                let curve_idx = idx_tex[ci & 3] as usize;
                let q01 = fetch(curves_off + curve_idx * 2);
                let q2 = fetch(curves_off + curve_idx * 2 + 1);
                let p1 = [q01[0] - rc[0], q01[1] - rc[1]];
                let p2 = [q01[2] - rc[0], q01[3] - rc[1]];
                let p3 = [q2[0] - rc[0], q2[1] - rc[1]];
                if v_down {
                    if p1[1].min(p2[1]).min(p3[1]) * ppem[1] > 0.5 {
                        break;
                    }
                } else if p1[1].max(p2[1]).max(p3[1]) * ppem[1] < -0.5 {
                    break;
                }
                let code = calc_root_code(p1[0], p2[0], p3[0]);
                if code != 0 {
                    let a = [q01[0] - 2.0 * q01[2] + q2[0], q01[1] - 2.0 * q01[3] + q2[1]];
                    let b = [q01[0] - q01[2], q01[1] - q01[3]];
                    let r = solve_vert(a, b, p1);
                    let rx = r[0] * ppem[1];
                    let ry = r[1] * ppem[1];
                    let (cx, cy) = if v_down {
                        ((0.5 - rx).clamp(0.0, 1.0), (0.5 - ry).clamp(0.0, 1.0))
                    } else {
                        ((rx + 0.5).clamp(0.0, 1.0), (ry + 0.5).clamp(0.0, 1.0))
                    };
                    if (code & 1) != 0 {
                        ycov -= cx;
                        ywgt = ywgt.max((1.0 - rx.abs() * 2.0).clamp(0.0, 1.0));
                        yneg += (1.0 - rx.abs()).clamp(0.0, 1.0);
                    }
                    if code > 1 {
                        ycov += cy;
                        ywgt = ywgt.max((1.0 - ry.abs() * 2.0).clamp(0.0, 1.0));
                        ypos += (1.0 - ry.abs()).clamp(0.0, 1.0);
                    }
                }
            }
            if v_down {
                ycov = -ycov;
            }

            let cov = ((xcov * xwgt + ycov * ywgt).abs() / (xwgt + ywgt).max(1.0 / 65536.0))
                .max(xcov.abs().min(ycov.abs()))
                .clamp(0.0, 1.0);
            (cov, xpos.max(xneg).max(ypos.max(yneg)))
        };

        let slug_single = |rc: [f32; 2], clip_base: usize| -> f32 {
            let (cov, same_sign) = slug_sample(rc, pixels_per_em, clip_base);
            if same_sign > 1.05 {
                let d = [0.25 / pixels_per_em[0], 0.25 / pixels_per_em[1]];
                let sub = [pixels_per_em[0] * 2.0, pixels_per_em[1] * 2.0];
                return 0.25
                    * (slug_sample([rc[0] - d[0], rc[1] - d[1]], sub, clip_base).0
                        + slug_sample([rc[0] + d[0], rc[1] - d[1]], sub, clip_base).0
                        + slug_sample([rc[0] - d[0], rc[1] + d[1]], sub, clip_base).0
                        + slug_sample([rc[0] + d[0], rc[1] + d[1]], sub, clip_base).0);
            }
            cov
        };

        let resolve_color = |palette_idx: u16, alpha_mul: f32, default_rgba: [f32; 4]| -> [f32; 4] {
            let rgba = if palette_idx == FOREGROUND_PALETTE_INDEX {
                fg_linear
            } else if let Some(&(_, over)) = overrides.iter().find(|&&(i, _)| i == palette_idx) {
                over
            } else {
                default_rgba
            };
            let a = (rgba[3] * alpha_mul).clamp(0.0, 1.0);
            [rgba[0] * a, rgba[1] * a, rgba[2] * a, a]
        };

        let eval_clips = |clip_count: usize, clips: [f32; 4]| -> f32 {
            let mut cov = 1.0f32;
            for &clip in clips.iter().take(clip_count) {
                cov *= slug_single(render_coord, clip as usize);
                if cov <= 0.0 {
                    return 0.0;
                }
            }
            cov
        };

        let h1 = fetch(1);
        let num_ops = h1[0] as usize;
        let mut cursor = h1[1] as usize;
        let mut acc = [0.0f32; 4];
        let mut stack = [[0.0f32; 4]; MAX_GROUP_DEPTH];
        let mut sp = 0usize;

        for _ in 0..num_ops {
            let t0 = fetch(cursor);
            let op = t0[0] as u32;
            if op == 0 {
                let clips = fetch(cursor + 1);
                let default_rgba = fetch(cursor + 2);
                let cov = eval_clips(t0[1] as usize, clips);
                if cov > 0.0 {
                    let c = resolve_color(t0[2] as u16, t0[3], default_rgba);
                    let src = [c[0] * cov, c[1] * cov, c[2] * cov, c[3] * cov];
                    let inv = 1.0 - src[3];
                    acc = [src[0] + acc[0] * inv, src[1] + acc[1] * inv, src[2] + acc[2] * inv, src[3] + acc[3] * inv];
                }
                cursor += 3;
            } else if op == 1 {
                let clips = fetch(cursor + 1);
                let t2 = fetch(cursor + 2);
                let cov = eval_clips(t0[1] as usize, clips);
                if cov > 0.0 {
                    let gbase = t2[0] as usize;
                    let stop_count = t2[1] as usize;
                    let subtype = t0[2] as u32;
                    let extend = t0[3] as u32;
                    let m = fetch(gbase);
                    let tr = fetch(gbase + 1);
                    let g2 = fetch(gbase + 2);
                    let g3 = fetch(gbase + 3);
                    let bx = m[0] * render_coord[0] + m[1] * render_coord[1] + tr[0];
                    let by = m[2] * render_coord[0] + m[3] * render_coord[1] + tr[1];
                    let t_opt = match subtype {
                        0 => {
                            if stop_count == 1 {
                                Some(0.0)
                            } else if g3[0] <= 1e-12 {
                                None
                            } else {
                                Some(((bx - g2[0]) * g2[2] + (by - g2[1]) * g2[3]) / g3[0])
                            }
                        }
                        1 => {
                            let (pdx, pdy) = (bx - g2[0], by - g2[1]);
                            let (r0, rd) = (g2[2], g2[3]);
                            let (cdx, cdy, a) = (g3[0], g3[1], g3[2]);
                            let hb = -(pdx * cdx + pdy * cdy + r0 * rd);
                            let c = pdx * pdx + pdy * pdy - r0 * r0;
                            if a.abs() < 1e-6 {
                                if hb.abs() < 1e-6 {
                                    None
                                } else {
                                    let t = -c / (2.0 * hb);
                                    (r0 + t * rd >= 0.0).then_some(t)
                                }
                            } else {
                                let disc = hb * hb - a * c;
                                if disc < 0.0 {
                                    None
                                } else {
                                    let sd = disc.sqrt();
                                    let (t1, t2) = ((-hb + sd) / a, (-hb - sd) / a);
                                    let (hi, lo) = if t1 >= t2 { (t1, t2) } else { (t2, t1) };
                                    if r0 + hi * rd >= 0.0 {
                                        Some(hi)
                                    } else if r0 + lo * rd >= 0.0 {
                                        Some(lo)
                                    } else {
                                        None
                                    }
                                }
                            }
                        }
                        _ => {
                            let angle = (-(by - g2[1])).atan2(bx - g2[0]).to_degrees().rem_euclid(360.0);
                            let span = g2[3];
                            if span.abs() <= 1e-6 {
                                if extend == 0 { Some(if angle < g2[2] { 0.0 } else { 1.0 }) } else { None }
                            } else {
                                Some((angle - g2[2]) / span)
                            }
                        }
                    };
                    if let Some(t) = t_opt {
                        let u = match extend {
                            1 => t.rem_euclid(1.0),
                            2 => {
                                let mm = t.rem_euclid(2.0);
                                if mm > 1.0 { 2.0 - mm } else { mm }
                            }
                            _ => t.clamp(0.0, 1.0),
                        };
                        let stop_at = |i: usize| {
                            let s0 = fetch(gbase + 4 + i * 2);
                            let s1 = fetch(gbase + 5 + i * 2);
                            (s0[0], resolve_color(s0[1] as u16, s0[2], s1))
                        };
                        let (mut prev_off, mut prev_col) = stop_at(0);
                        let mut col = prev_col;
                        if u > prev_off {
                            for i in 1..stop_count {
                                let (off, c) = stop_at(i);
                                if u <= off {
                                    let span = off - prev_off;
                                    let f = if span <= 1e-6 { 0.0 } else { ((u - prev_off) / span).clamp(0.0, 1.0) };
                                    col = [
                                        prev_col[0] * (1.0 - f) + c[0] * f,
                                        prev_col[1] * (1.0 - f) + c[1] * f,
                                        prev_col[2] * (1.0 - f) + c[2] * f,
                                        prev_col[3] * (1.0 - f) + c[3] * f,
                                    ];
                                    break;
                                }
                                prev_off = off;
                                prev_col = c;
                                col = c;
                            }
                        }
                        let src = [col[0] * cov, col[1] * cov, col[2] * cov, col[3] * cov];
                        let inv = 1.0 - src[3];
                        acc = [
                            src[0] + acc[0] * inv,
                            src[1] + acc[1] * inv,
                            src[2] + acc[2] * inv,
                            src[3] + acc[3] * inv,
                        ];
                    }
                }
                cursor += 3;
            } else if op == 2 {
                stack[sp] = acc;
                sp += 1;
                acc = [0.0; 4];
                cursor += 1;
            } else if op == 3 {
                let clips = fetch(cursor + 1);
                sp -= 1;
                let src = acc;
                let dst = stack[sp];
                let m = eval_clips(t0[2] as usize, clips);
                // SrcOver (mode 3) for unit test check; shader implements all 28.
                let inv = 1.0 - src[3];
                let blended =
                    [src[0] + dst[0] * inv, src[1] + dst[1] * inv, src[2] + dst[2] * inv, src[3] + dst[3] * inv];
                acc = [
                    dst[0] * (1.0 - m) + blended[0] * m,
                    dst[1] * (1.0 - m) + blended[1] * m,
                    dst[2] * (1.0 - m) + blended[2] * m,
                    dst[3] * (1.0 - m) + blended[3] * m,
                ];
                cursor += 2;
            }
        }
        acc
    }

    #[test]
    fn a_cycle_in_the_paint_graph_returns_none() {
        let face = Face::new(include_bytes!("../../tests/fixtures/colr-cycle.ttf").to_vec(), 400.0, false);
        let id = GlyphID::with_type(face.glyph_of('X').unwrap(), GlyphFont::FontPBF);
        assert!(encode_color_glyph(&face, id).is_none());
    }

    #[test]
    fn clipped_group_applies_outer_clip_once() {
        let face = Face::new(include_bytes!("../../tests/fixtures/colr-clip.ttf").to_vec(), 400.0, false);
        let id = GlyphID::with_type(face.glyph_of('K').unwrap(), GlyphFont::FontPBF);
        let glyph = encode_color_glyph(&face, id).expect("encodes colr-clip");
        let blob = glyph.bitmap.as_vector().expect("vector blob");
        // Pixel 24 at 48 px/em sits at x = (24.5) / 48.0 = 0.5104167 em; edge is at 0.510 em.
        let px = eval_blob_pixel(blob, [24.5 / 48.0, 0.5], [48.0, 48.0], [0.0, 0.0, 0.0, 1.0], &[]);
        let alpha_u8 = (px[3] * 255.0 + 0.5) as u8;
        assert!((110..=140).contains(&alpha_u8), "expected ~122 alpha, got {alpha_u8} ({px:?})");
    }

    #[test]
    fn dynamic_palette_override_recolors_without_reencoding() {
        let face = Face::new(include_bytes!("../../tests/fixtures/colr-palettes.ttf").to_vec(), 400.0, false);
        let ch = (' '..='~').find(|&c| face.glyph_of(c).is_some()).expect("mapped glyph in colr-palettes");
        let id = GlyphID::with_type(face.glyph_of(ch).unwrap(), GlyphFont::FontPBF);
        let glyph = encode_color_glyph(&face, id).expect("encodes colr-palettes");
        let blob = glyph.bitmap.as_vector().expect("vector blob");

        // Default palette entry 0 is red [1, 0, 0, 1].
        let default_px = eval_blob_pixel(blob, [0.5, 0.5], [48.0, 48.0], [0.0, 0.0, 0.0, 1.0], &[]);
        assert!(default_px[0] > 0.99 && default_px[1] < 0.01 && default_px[2] < 0.01 && default_px[3] > 0.99);

        // Runtime override of index 0 to pure green [0, 1, 0, 1] reuses the exact same blob.
        let over_px =
            eval_blob_pixel(blob, [0.5, 0.5], [48.0, 48.0], [0.0, 0.0, 0.0, 1.0], &[(0, [0.0, 1.0, 0.0, 1.0])]);
        assert!(over_px[0] < 0.01 && over_px[1] > 0.99 && over_px[2] < 0.01 && over_px[3] > 0.99);
    }

    #[test]
    fn foreground_gradient_recolors_dynamically() {
        let face = Face::new(include_bytes!("../../tests/fixtures/colr-weights.ttf").to_vec(), 400.0, false);
        let id = GlyphID::with_type(face.glyph_of('B').unwrap(), GlyphFont::FontPBF);
        let glyph = encode_color_glyph(&face, id).expect("encodes colr-weights");
        let blob = glyph.bitmap.as_vector().expect("vector blob");

        // B fades from foreground to blue; test midpoint with red foreground vs green foreground.
        let red_mid = eval_blob_pixel(blob, [0.4375, 0.5], [48.0, 48.0], [1.0, 0.0, 0.0, 1.0], &[]);
        let green_mid = eval_blob_pixel(blob, [0.4375, 0.5], [48.0, 48.0], [0.0, 1.0, 0.0, 1.0], &[]);
        assert!((red_mid[0] - 0.5).abs() < 0.05 && (red_mid[2] - 0.5).abs() < 0.05, "{red_mid:?}");
        assert!((green_mid[1] - 0.5).abs() < 0.05 && (green_mid[2] - 0.5).abs() < 0.05, "{green_mid:?}");
    }
}
