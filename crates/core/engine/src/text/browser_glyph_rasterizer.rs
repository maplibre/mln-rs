//! The browser's local glyph rasterizer: draws a glyph with an
//! `OffscreenCanvas` 2D context, which `GlyphStore` turns into an SDF.
//!
//! A glyph is a 24px em drawn at 2x into a 60 × 60 bitmap, with a 3px
//! border, and the glyph's top measured per character. The font is each family of the font stack's
//! names, then the rasterizer's own CSS font family, which the browser falls
//! back from for a character the others lack. The weight and style come from
//! the stack's first name ([`font_name`](crate::text::font_name)).

use mln_style::bitmap::AlphaImage;
use mln_style::size::Size;
use wasm_bindgen::prelude::wasm_bindgen;

use crate::text::constants::ONE_EM;
use crate::text::font_stack::FontStack;
use crate::text::glyph::{Glyph, GlyphID, GlyphMetrics};
use crate::text::local_fonts::LocalGlyphRasterizer;

// 2x bitmap with 1x logical metrics.
const TEXTURE_SCALE: u32 = 2;
const LOGICAL_SIZE: u32 = 30;
const BITMAP_SIZE: u32 = LOGICAL_SIZE * TEXTURE_SCALE;
const TOP_ADJUSTMENT: f64 = 26.5;

// Tiled batch grid: up to 128 glyphs (960 × 480) read back in one `getImageData`.
const TILE_COLS: usize = 16;
const TILE_ROWS: usize = 8;
const BATCH_CAPACITY: usize = TILE_COLS * TILE_ROWS;

#[wasm_bindgen(inline_js = r#"
const BITMAP = 60, RASTER_BUF = 6, COLS = 16, ROWS = 8;
let canvas, ctx, failed = false, lastFont = "";
export function rasterizeGlyphChunk(font, codes, metricsOut, alphaOut) {
  if (failed) return -1;
  if (!ctx) {
    try {
      canvas = new OffscreenCanvas(BITMAP * COLS, BITMAP * ROWS);
      ctx = canvas.getContext("2d", { willReadFrequently: true });
      if (!ctx) { failed = true; return -1; }
      ctx.textBaseline = "alphabetic";
      ctx.textAlign = "left";
      ctx.fillStyle = "black";
    } catch {
      failed = true;
      return -1;
    }
  }
  if (lastFont !== font) {
    ctx.font = font;
    lastFont = font;
  }
  const n = codes.length;
  const cols = Math.min(n, COLS);
  const rows = Math.ceil(n / COLS);
  const readW = cols * BITMAP;
  const readH = rows * BITMAP;
  ctx.clearRect(0, 0, readW, readH);
  const placed = [];
  for (let slot = 0; slot < n; slot++) {
    const ch = String.fromCodePoint(codes[slot]);
    const col = slot % COLS;
    const row = (slot / COLS) | 0;
    const x0 = col * BITMAP;
    const y0 = row * BITMAP;
    let m;
    try { m = ctx.measureText(ch); } catch { continue; }
    const rawTop = Math.ceil(m.actualBoundingBoxAscent);
    const top = rawTop > 0 ? rawTop : 0;
    const rawBot = Math.ceil(m.actualBoundingBoxDescent);
    const bot = rawBot > 0 ? rawBot : 0;
    const clip = m.actualBoundingBoxLeft > 0 || m.actualBoundingBoxRight > BITMAP || RASTER_BUF + top + bot > BITMAP;
    if (clip) { ctx.save(); ctx.beginPath(); ctx.rect(x0, y0, BITMAP, BITMAP); ctx.clip(); }
    let ok = true;
    try { ctx.fillText(ch, x0, y0 + RASTER_BUF + top); } catch { ok = false; }
    if (clip) ctx.restore();
    if (!ok) continue;
    const base = slot * 2;
    metricsOut[base] = top;
    metricsOut[base + 1] = m.width;
    placed.push(slot);
  }
  if (placed.length === 0) return 0;
  let rgba;
  try { rgba = ctx.getImageData(0, 0, readW, readH).data; } catch { return 0; }
  const cellLen = BITMAP * BITMAP;
  for (let p = 0; p < placed.length; p++) {
    const slot = placed[p];
    const col = slot % COLS;
    const row = (slot / COLS) | 0;
    const baseY = row * BITMAP;
    const baseX = col * BITMAP;
    let dst = slot * cellLen;
    for (let y = 0; y < BITMAP; y++) {
      let src = ((baseY + y) * readW + baseX) * 4 + 3;
      for (let x = 0; x < BITMAP; x++, src += 4) {
        alphaOut[dst++] = rgba[src];
      }
    }
  }
  return placed.length;
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = rasterizeGlyphChunk)]
    fn rasterize_glyph_chunk(font: &str, codes: &[u32], metrics_out: &mut [f64], alpha_out: &mut [u8]) -> i32;
}

/// Draws glyphs with the browser's fonts.
#[derive(Debug)]
pub struct BrowserGlyphRasterizer {
    /// The CSS font family after the stack's own, such as `sans-serif`.
    font_family: String,
}

impl BrowserGlyphRasterizer {
    /// A rasterizer that falls back to `font_family`, a CSS font family list.
    #[must_use]
    pub fn new(font_family: String) -> Self {
        BrowserGlyphRasterizer { font_family }
    }

    /// The CSS font of the glyphs of `font_stack`.
    fn font(&self, font_stack: &FontStack) -> String {
        const {
            assert!((ONE_EM as u32) * TEXTURE_SCALE == 48);
            assert!(BITMAP_SIZE == 60);
            assert!(Glyph::BORDER_SIZE as u32 * TEXTURE_SCALE == 6);
        }
        let first = crate::text::font_name::parse(font_stack.first().map_or("", String::as_str));
        let mut out = String::new();
        out.push_str(if first.italic { "italic " } else { "normal " });
        let mut digits = [0u8; 5];
        let mut n = first.weight;
        let mut pos = digits.len();
        loop {
            pos -= 1;
            digits[pos] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        if let Ok(weight_str) = std::str::from_utf8(&digits[pos..]) {
            out.push_str(weight_str);
        }
        out.push_str(" 48px ");
        let mut seen: Vec<String> = Vec::new();
        for name in font_stack {
            let clean = crate::text::font_name::parse(name).family.replace(['"', '\\'], "");
            if !seen.contains(&clean) {
                if !seen.is_empty() {
                    out.push_str(", ");
                }
                out.push('"');
                out.push_str(&clean);
                out.push('"');
                seen.push(clean);
            }
        }
        if !seen.is_empty() {
            out.push_str(", ");
        }
        out.push_str(&self.font_family);
        out
    }
}

impl LocalGlyphRasterizer for BrowserGlyphRasterizer {
    fn rasterize_glyph(&self, font_stack: &FontStack, glyph_id: GlyphID) -> Option<Glyph> {
        self.rasterize_glyphs(font_stack, &[glyph_id]).into_iter().next().flatten()
    }

    #[inline(never)]
    fn rasterize_glyphs(&self, font_stack: &FontStack, glyph_ids: &[GlyphID]) -> Vec<Option<Glyph>> {
        if glyph_ids.is_empty() {
            return Vec::new();
        }
        let font = self.font(font_stack);
        let mut results: Vec<Option<Glyph>> = (0..glyph_ids.len()).map(|_| None).collect();
        let cell_len = (BITMAP_SIZE * BITMAP_SIZE) as usize;
        let scale = f64::from(TEXTURE_SCALE);
        let mut codes: Vec<u32> = Vec::new();
        let mut mapping: Vec<(usize, GlyphID)> = Vec::new();
        let mut metrics_buf: Vec<f64> = Vec::new();
        let mut alpha_buf: Vec<u8> = Vec::new();

        let mut base = 0;
        while base < glyph_ids.len() {
            let chunk = &glyph_ids[base..(base + BATCH_CAPACITY).min(glyph_ids.len())];
            codes.clear();
            mapping.clear();
            for (offset, &glyph_id) in chunk.iter().enumerate() {
                if char::from_u32(u32::from(glyph_id.code)).is_some() {
                    codes.push(u32::from(glyph_id.code));
                    mapping.push((base + offset, glyph_id));
                }
            }
            if !codes.is_empty() {
                metrics_buf.clear();
                metrics_buf.resize(codes.len() * 2, -1.0);
                alpha_buf.resize(codes.len() * cell_len, 0);
                let placed = rasterize_glyph_chunk(&font, &codes, &mut metrics_buf, &mut alpha_buf);
                if placed < 0 {
                    break;
                }
                if placed > 0 {
                    for (slot, &(orig_idx, glyph_id)) in mapping.iter().enumerate() {
                        let top = metrics_buf[slot * 2];
                        if top < 0.0 {
                            continue;
                        }
                        let width = metrics_buf[slot * 2 + 1];
                        let start = slot * cell_len;
                        let alpha = alpha_buf[start..start + cell_len].to_vec();
                        results[orig_idx] = Some(Glyph {
                            id: glyph_id,
                            bitmap: AlphaImage::from_vec(Size::new(BITMAP_SIZE, BITMAP_SIZE), alpha),
                            metrics: GlyphMetrics {
                                width: LOGICAL_SIZE,
                                height: LOGICAL_SIZE,
                                left: f32::from(Glyph::BORDER_SIZE) + 0.5,
                                top: (top / scale - TOP_ADJUSTMENT) as f32,
                                advance: (width / scale).round() as u32,
                                is_double_resolution: true,
                            },
                        });
                    }
                }
            }
            base += chunk.len();
        }
        results
    }
}
