//! The browser build's font-face shaper: `mln_engine`'s `Shaper` in a wasm
//! module of its own. The map's Web Worker (examples/web) imports it the
//! first time a style declares font faces, a second instance beside its own,
//! and calls it through JavaScript as its map's `FontFaceEngine`
//! (examples/web/src/shaper.rs). Maps without font faces never download
//! it.

#![cfg(target_arch = "wasm32")]
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

use std::num::NonZeroU16;

use mln_engine::text::font_face_wire::{WireGlyph, WireMetrics};
use mln_engine::text::glyph::{ColorVariant, FontData, FontPalette, GlyphBitmap, GlyphFont, GlyphID};
use mln_engine::text::tiny_sdf::{SdfScratch, transform_raster_to_sdf_with};
use mln_engine::text::{ShapeDirection, ShapedText, Shaper};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn error(message: &str);
}

/// A panic traps the instance, and the caller's binding turns the trap into
/// an error; the message goes to the console first.
#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(|info| error(&info.to_string())));
}

/// Opens face `face_index` of the font in `data`, a variable font at the
/// OpenType `weight` and `italic` style with `CPAL` palette selection
/// (`palette_kind`: `0 = Index`, `1 = Light`, `2 = Dark`) and per-index sRGBA
/// `override_indices`/`override_colors`; `undefined` unless `data` is a font
/// with that face. The face keeps `data` instead of copying it.
#[wasm_bindgen(js_name = openFace)]
#[must_use]
#[expect(clippy::too_many_arguments, reason = "wasm-bindgen flat primitive boundary")]
pub fn open_face(
    font: u16,
    data: Vec<u8>,
    face_index: u32,
    weight: u16,
    italic: bool,
    palette_kind: u8,
    palette_index: u16,
    override_indices: &[u16],
    override_colors: &[u8],
) -> Option<Face> {
    let data = FontData::from(data).with_face_index(face_index);
    let font = GlyphFont::face(NonZeroU16::new(font)?);
    let palette = match palette_kind {
        1 => FontPalette::Light,
        2 => FontPalette::Dark,
        _ => FontPalette::Index(palette_index),
    };
    let overrides: Vec<(u16, [u8; 4])> =
        override_indices.iter().copied().zip(override_colors.as_chunks::<4>().0.iter().copied()).collect();
    let shaper = Shaper::with_palette(font, data, f32::from(weight), italic, palette, &overrides);
    shaper.valid().then_some(Face { shaper, font })
}

/// A font file `openFace` opened.
#[wasm_bindgen]
pub struct Face {
    shaper: Shaper,
    font: GlyphFont,
}

#[wasm_bindgen]
impl Face {
    /// Shapes `text` in the direction `ShapeDirection::code` numbered
    /// `direction`, in `language`, a BCP 47 tag, or empty for the font's
    /// default forms: a [`WireGlyph`] record per glyph. An unknown direction
    /// shapes nothing.
    pub fn shape(&self, text: &str, direction: u8, language: &str) -> Vec<f32> {
        let text: Vec<char> = text.chars().collect();
        let mut shaped = ShapedText::default();
        if let Some(direction) = ShapeDirection::from_code(direction) {
            self.shaper.shape(&text, direction, Some(language).filter(|tag| !tag.is_empty()), &mut shaped);
        }
        shaped
            .glyphs
            .iter()
            .zip(&shaped.adjusts)
            .flat_map(|(id, &adjust)| WireGlyph { code: id.code, adjust }.encode())
            .collect()
    }

    /// The glyph the font maps `c` to, unshaped; `undefined` unless the
    /// face draws one.
    #[wasm_bindgen(js_name = glyphOf)]
    #[must_use]
    pub fn glyph_of(&self, c: char) -> Option<u16> {
        self.shaper.glyph_of(c).map(|glyph| glyph.code)
    }

    /// Returns `-1` if `code` is a monochrome glyph, `0` if it is a color
    /// glyph without `0xFFFF` foreground references, or `1` if it uses `0xFFFF`.
    #[wasm_bindgen(js_name = colorGlyphInfo)]
    #[must_use]
    pub fn color_glyph_info(&self, code: u16) -> i8 {
        match self.shaper.color_glyph_info(GlyphID::with_type(code, self.font)) {
            None => -1,
            Some(false) => 0,
            Some(true) => 1,
        }
    }

    /// Rasterizes the glyph `code` as `[metrics, bitmap]`, the metrics a
    /// `Float64Array` of one [`WireMetrics`] record, the bitmap a
    /// `Uint8Array`.
    pub fn rasterize(&self, code: u16) -> js_sys::Array {
        let glyph = self.shaper.rasterize_glyph(GlyphID::with_type(code, self.font));
        let metrics = WireMetrics { metrics: glyph.metrics, bitmap: glyph.bitmap.size() }.encode();
        let metrics = js_sys::Float64Array::from(&metrics[..]);
        let bitmap = js_sys::Uint8Array::from(glyph.bitmap.data());
        js_sys::Array::of2(&metrics, &bitmap)
    }

    /// Shapes a batch of concatenated UTF-8 runs in `language`, as `shape`
    /// does, in one Wasm call, each in the direction `ShapeDirection::code`
    /// numbers, returning `[counts: Uint32Array, glyphs: Float32Array]` with
    /// a [`WireGlyph`] record per glyph. A run in an unknown direction shapes
    /// nothing.
    #[wasm_bindgen(js_name = shapeBatch)]
    pub fn shape_batch(&self, texts: &str, byte_lengths: &[u32], directions: &[u8], language: &str) -> js_sys::Array {
        let language = Some(language).filter(|tag| !tag.is_empty());
        let mut counts = Vec::with_capacity(byte_lengths.len());
        let mut glyphs = Vec::new();
        let mut chars = Vec::new();
        let mut shaped = ShapedText::default();
        let mut offset = 0usize;
        for (&len, &direction) in byte_lengths.iter().zip(directions) {
            let end = offset.saturating_add(len as usize);
            chars.clear();
            shaped.glyphs.clear();
            shaped.adjusts.clear();
            if let (Some(slice), Some(direction)) = (texts.get(offset..end), ShapeDirection::from_code(direction)) {
                chars.extend(slice.chars());
                self.shaper.shape(&chars, direction, language, &mut shaped);
            }
            offset = end;
            counts.push(shaped.glyphs.len() as u32);
            glyphs.reserve(shaped.glyphs.len() * WireGlyph::LEN);
            for (id, &adjust) in shaped.glyphs.iter().zip(&shaped.adjusts) {
                glyphs.extend(WireGlyph { code: id.code, adjust }.encode());
            }
        }
        let counts = js_sys::Uint32Array::from(&counts[..]);
        let glyphs = js_sys::Float32Array::from(&glyphs[..]);
        js_sys::Array::of2(&counts, &glyphs)
    }

    /// Rasterizes and SDF-transforms a batch of glyph codes in one Wasm call,
    /// returning `[metrics: Float64Array, bitmaps: Uint8Array]` with a
    /// [`WireMetrics`] record per glyph and all bitmaps concatenated.
    #[wasm_bindgen(js_name = rasterizeSdfBatch)]
    pub fn rasterize_sdf_batch(&self, codes: &[u16]) -> js_sys::Array {
        let mut metrics = Vec::with_capacity(codes.len() * WireMetrics::LEN);
        let mut bitmaps = Vec::new();
        let mut scratch = SdfScratch::default();
        for &code in codes {
            let glyph = self.shaper.rasterize_glyph(GlyphID::with_type(code, self.font));
            match &glyph.bitmap {
                GlyphBitmap::Alpha(alpha) => {
                    let radius = 8.0 * f64::from(glyph.metrics.texture_scale()[0]);
                    let sdf = transform_raster_to_sdf_with(alpha, radius, 0.25, &mut scratch);
                    metrics.extend(WireMetrics { metrics: glyph.metrics, bitmap: sdf.size }.encode());
                    bitmaps.extend_from_slice(&sdf.data);
                }
                GlyphBitmap::Color(rgba) => {
                    metrics.extend(WireMetrics { metrics: glyph.metrics, bitmap: rgba.size }.encode());
                    bitmaps.extend_from_slice(&rgba.data);
                }
            }
        }
        let metrics = js_sys::Float64Array::from(&metrics[..]);
        let bitmaps = js_sys::Uint8Array::from(&bitmaps[..]);
        js_sys::Array::of2(&metrics, &bitmaps)
    }

    /// Rasterizes a batch of color glyphs at per-request scales and `0xFFFF`
    /// sRGBA foreground colors (`4` bytes per glyph in `foregrounds`). Any
    /// glyph that falls back to a monochrome outline is SDF-transformed.
    #[wasm_bindgen(js_name = rasterizeColorBatch)]
    pub fn rasterize_color_batch(&self, codes: &[u16], scales: &[u8], foregrounds: &[u8]) -> js_sys::Array {
        let mut metrics = Vec::with_capacity(codes.len() * WireMetrics::LEN);
        let mut bitmaps = Vec::new();
        let mut scratch = SdfScratch::default();
        for ((&code, &scale), &fg) in codes.iter().zip(scales).zip(foregrounds.as_chunks::<4>().0) {
            let variant = ColorVariant::new(scale, fg);
            let glyph = self.shaper.rasterize_color_glyph(GlyphID::with_type(code, self.font), variant);
            match &glyph.bitmap {
                GlyphBitmap::Alpha(alpha) => {
                    let radius = 8.0 * f64::from(glyph.metrics.texture_scale()[0]);
                    let sdf = transform_raster_to_sdf_with(alpha, radius, 0.25, &mut scratch);
                    metrics.extend(WireMetrics { metrics: glyph.metrics, bitmap: sdf.size }.encode());
                    bitmaps.extend_from_slice(&sdf.data);
                }
                GlyphBitmap::Color(rgba) => {
                    metrics.extend(WireMetrics { metrics: glyph.metrics, bitmap: rgba.size }.encode());
                    bitmaps.extend_from_slice(&rgba.data);
                }
            }
        }
        let metrics = js_sys::Float64Array::from(&metrics[..]);
        let bitmaps = js_sys::Uint8Array::from(&bitmaps[..]);
        js_sys::Array::of2(&metrics, &bitmaps)
    }
}
