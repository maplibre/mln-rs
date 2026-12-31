//! Tier-0 browser font-face shaper backed by the browser's `FontFace` API,
//! `OffscreenCanvas` 2D, and `tiny_sdf`.
//!
//! Handles simple left-to-right monochrome `font-faces` (`.woff2`, `.woff`,
//! `.ttf`, `.otf`) with zero secondary Wasm downloads. Complex scripts, RTL,
//! vertical text, combining marks, OpenType `features`, language-specific
//! `GSUB` forms, and Safari custom variation axes upgrade non-blockingly to
//! `mln_web_shaper` (HarfRust).

use std::cell::Cell;

use js_sys::Reflect;
use mln_style::bitmap::AlphaImage;
use mln_style::hash::HashMap;
use mln_style::size::Size;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{OffscreenCanvas, OffscreenCanvasRenderingContext2d, TextMetrics};

use crate::log_target;
use crate::text::constants::ONE_EM;
use crate::text::font_face_engine::{FontFaceLoadOptions, FontFaceShaper, ShaperCallback};
use crate::text::glyph::{FontData, Glyph, GlyphBitmap, GlyphFont, GlyphID, GlyphMetrics, GlyphPaint};
use crate::text::tiny_sdf::{SdfScratch, to_sdf_with};
use crate::text::web_font_utils::{SENTINEL_ADVANCE_EM, SENTINEL_TTF, run_needs_harfrust};
use crate::text::{GlyphAdjust, GlyphFlags, ShapeDirection, ShapedGlyph, ShapedText};

// Rasterize at 2x (48 px/em) so TinySDF produces crisp 24 px/em SDFs.
const TEXTURE_SCALE: u32 = 2;
const SCALE_F64: f64 = TEXTURE_SCALE as f64;
const FONT_SIZE_PX: f64 = ONE_EM as f64 * SCALE_F64;
const BORDER: u32 = Glyph::BORDER_SIZE as u32;
const BORDER_TEX: f64 = BORDER as f64 * SCALE_F64;
const CANVAS_WIDTH: u32 = 1024;
const CANVAS_HEIGHT: u32 = 512;

/// Unique CSS family name for the thread's missing-glyph sentinel font.
const SENTINEL_FAMILY: &str = "__mln_missing";
/// Width threshold (px at 48 px/em) identifying the 32-em sentinel glyph
/// (`32 * 48 = 1536 px`).
const SENTINEL_MIN_WIDTH_PX: f64 = SENTINEL_ADVANCE_EM * FONT_SIZE_PX * 0.5;
const MAX_KERNING_ENTRIES: usize = 4096;

#[wasm_bindgen]
extern "C" {
    type FontFace;

    #[wasm_bindgen(constructor, catch)]
    fn new_with_u8_array_and_descriptors(
        family: &str,
        source: &js_sys::Uint8Array,
        descriptors: &JsValue,
    ) -> Result<FontFace, JsValue>;

    #[wasm_bindgen(method)]
    fn load(this: &FontFace) -> js_sys::Promise;

    type FontFaceSet;

    #[wasm_bindgen(method, catch)]
    fn add(this: &FontFaceSet, face: &FontFace) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(method, catch)]
    fn delete(this: &FontFaceSet, face: &FontFace) -> Result<bool, JsValue>;
}

fn font_face_set() -> Option<FontFaceSet> {
    let global = js_sys::global();
    if let Ok(fonts) = Reflect::get(&global, &JsValue::from_str("fonts"))
        && !fonts.is_undefined()
        && !fonts.is_null()
    {
        return Some(fonts.unchecked_into());
    }
    if let Ok(document) = Reflect::get(&global, &JsValue::from_str("document"))
        && !document.is_undefined()
        && !document.is_null()
        && let Ok(fonts) = Reflect::get(&document, &JsValue::from_str("fonts"))
        && !fonts.is_undefined()
        && !fonts.is_null()
    {
        return Some(fonts.unchecked_into());
    }
    None
}

/// Whether the browser supports `FontFaceDescriptors.variationSettings`
/// (Chromium 140+, Firefox 62+; false on Safari).
fn browser_supports_variation_settings() -> bool {
    thread_local! {
        static SUPPORTED: Cell<Option<bool>> = const { Cell::new(None) };
    }
    SUPPORTED.with(|cell| {
        if let Some(supported) = cell.get() {
            return supported;
        }
        let supported = Reflect::get(&js_sys::global(), &JsValue::from_str("FontFace"))
            .ok()
            .and_then(|ctor| Reflect::get(&ctor, &JsValue::from_str("prototype")).ok())
            .and_then(|proto| Reflect::has(&proto, &JsValue::from_str("variationSettings")).ok())
            .unwrap_or(false);
        cell.set(Some(supported));
        supported
    })
}

/// Whether `CanvasFace` can faithfully render a font face with `options`.
pub(super) fn supports_options(options: &FontFaceLoadOptions) -> bool {
    if !options.features.is_empty() {
        return false;
    }
    if !options.variations.is_empty() && !browser_supports_variation_settings() {
        return false;
    }
    true
}

/// Thread-local sentinel font registration state so missing glyphs never leak
/// OS fallback fonts into `CanvasFace::glyph_of` or `shape`.
enum SentinelState {
    NotLoaded,
    Loading(js_sys::Promise),
    Ready,
    Failed,
}

struct SharedCanvas {
    _canvas: OffscreenCanvas,
    context: OffscreenCanvasRenderingContext2d,
    font: String,
    sdf_scratch: SdfScratch,
}

impl SharedCanvas {
    fn new() -> Result<Self, JsValue> {
        let canvas = OffscreenCanvas::new(CANVAS_WIDTH, CANVAS_HEIGHT)?;
        let options = js_sys::Object::new();
        Reflect::set(&options, &"willReadFrequently".into(), &true.into())?;
        let context: OffscreenCanvasRenderingContext2d = canvas
            .get_context_with_context_options("2d", &options)?
            .ok_or_else(|| JsValue::from_str("no 2d context"))?
            .dyn_into()?;
        context.set_text_baseline("alphabetic");
        context.set_text_align("left");
        context.set_fill_style_str("black");
        Ok(SharedCanvas { _canvas: canvas, context, font: String::new(), sdf_scratch: SdfScratch::default() })
    }

    fn set_font(&mut self, font: &str) {
        if self.font != font {
            self.context.set_font(font);
            font.clone_into(&mut self.font);
        }
    }
}

thread_local! {
    static NEXT_FAMILY_ID: Cell<u64> = const { Cell::new(1) };
    #[expect(clippy::disallowed_types, reason = "thread-local !Send wasm sentinel state on single-threaded wasm32")]
    static SENTINEL: std::cell::RefCell<SentinelState> = const { std::cell::RefCell::new(SentinelState::NotLoaded) };
    #[expect(clippy::disallowed_types, reason = "thread-local !Send OffscreenCanvas on single-threaded wasm32")]
    static CANVAS: std::cell::RefCell<Option<Result<SharedCanvas, ()>>> = const { std::cell::RefCell::new(None) };
}

fn with_canvas<R>(f: impl FnOnce(&mut SharedCanvas) -> R) -> Option<R> {
    CANVAS.with(|cell| {
        let mut guard = cell.borrow_mut();
        if guard.is_none() {
            *guard = Some(SharedCanvas::new().map_err(|error| {
                tracing::warn!(target: log_target::GLYPH, error = ?error, "Unable to create canvas for font-face fast path");
            }));
        }
        match guard.as_mut()? {
            Ok(canvas) => Some(f(canvas)),
            Err(()) => None,
        }
    })
}

/// Ensures the missing-glyph sentinel font (`__mln_missing`) is registered in
/// `self.fonts` / `document.fonts` once per thread.
async fn ensure_sentinel_loaded() -> bool {
    let promise = SENTINEL.with(|cell| {
        let mut state = cell.borrow_mut();
        match &*state {
            SentinelState::Ready => return Ok(true),
            SentinelState::Failed => return Ok(false),
            SentinelState::Loading(promise) => return Err(promise.clone()),
            SentinelState::NotLoaded => {}
        }
        let mut resolver: Option<js_sys::Function> = None;
        let promise = js_sys::Promise::new(&mut |resolve, _| {
            resolver = Some(resolve);
        });
        *state = SentinelState::Loading(promise.clone());
        wasm_bindgen_futures::spawn_local(async move {
            let ok = load_sentinel_font().await;
            SENTINEL.with(|cell| {
                *cell.borrow_mut() = if ok { SentinelState::Ready } else { SentinelState::Failed };
            });
            if let Some(resolve) = resolver {
                let _ = resolve.call1(&JsValue::NULL, &JsValue::from_bool(ok));
            }
        });
        Err(promise)
    });
    match promise {
        Ok(ok) => ok,
        Err(promise) => JsFuture::from(promise).await.ok().and_then(|v| v.as_bool()).unwrap_or(false),
    }
}

async fn load_sentinel_font() -> bool {
    let Some(fonts) = font_face_set() else {
        return false;
    };
    let js_bytes = js_sys::Uint8Array::from(SENTINEL_TTF);
    let descriptors = js_sys::Object::new();
    let Ok(face) = FontFace::new_with_u8_array_and_descriptors(SENTINEL_FAMILY, &js_bytes, &descriptors) else {
        return false;
    };
    if JsFuture::from(face.load()).await.is_err() {
        return false;
    }
    fonts.add(&face).is_ok()
}

fn is_sentinel_metric(measured: &TextMetrics) -> bool {
    measured.width() >= SENTINEL_MIN_WIDTH_PX && measured.actual_bounding_box_right() <= 0.0
}

fn format_variation_settings(variations: &[mln_style::font_face::FontVariation]) -> String {
    let mut out = String::new();
    for (i, variation) in variations.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        let tag = std::str::from_utf8(&variation.tag).unwrap_or("wght");
        out.push('"');
        out.push_str(tag);
        out.push_str("\" ");
        out.push_str(&variation.value().to_string());
    }
    out
}

struct CanvasFaceState {
    /// Cached glyph ID (`0` = missing, `1..=65535` = local ID) and 24px/em
    /// horizontal advance for each inspected character.
    chars: HashMap<char, (u16, f32)>,
    /// Reverse lookup from 1-based local glyph ID back to its `char`.
    id_to_char: Vec<char>,
    /// Cached pairwise kerning adjustments (24px/em logical units).
    kerning: HashMap<(char, char), f32>,
}

/// A `FontFace`-backed browser shaper for simple LTR monochrome text.
pub(super) struct CanvasFace {
    font: GlyphFont,
    css_font: String,
    face: FontFace,
    has_gsub: bool,
    raw_data: FontData,
    options: FontFaceLoadOptions,
    #[expect(clippy::disallowed_types, reason = "single-threaded !Send wasm face cache")]
    state: std::cell::RefCell<CanvasFaceState>,
}

impl CanvasFace {
    /// Asynchronously registers `data` as a browser `FontFace` and verifies
    /// the sentinel font and `OffscreenCanvas` are ready.
    pub(super) async fn open(
        font: GlyphFont,
        data: FontData,
        options: FontFaceLoadOptions,
        has_gsub: bool,
        has_fvar: bool,
    ) -> Option<Self> {
        if !supports_options(&options) || data.face_index() != 0 {
            return None;
        }
        let fonts = font_face_set()?;
        if !ensure_sentinel_loaded().await {
            return None;
        }
        // Verify OffscreenCanvas 2D is available before committing to Tier 0.
        with_canvas(|_| ())?;

        let family_id = NEXT_FAMILY_ID.with(|cell| {
            let id = cell.get();
            cell.set(id + 1);
            id
        });
        let family = format!("__mln_f{family_id}");
        let style_str = if options.italic { "italic" } else { "normal" };
        let weight_str = options.weight.to_string();

        let descriptors = js_sys::Object::new();
        let desc_weight = if has_fvar { "1 1000" } else { weight_str.as_str() };
        let _ = Reflect::set(&descriptors, &"weight".into(), &JsValue::from_str(desc_weight));
        let _ = Reflect::set(&descriptors, &"style".into(), &JsValue::from_str(style_str));
        if !options.variations.is_empty() {
            let settings = format_variation_settings(&options.variations);
            let _ = Reflect::set(&descriptors, &"variationSettings".into(), &JsValue::from_str(&settings));
        }

        let js_bytes = js_sys::Uint8Array::from(data.as_bytes());
        let face = FontFace::new_with_u8_array_and_descriptors(&family, &js_bytes, &descriptors).ok()?;
        JsFuture::from(face.load()).await.ok()?;
        fonts.add(&face).ok()?;

        let css_font = format!("{style_str} {weight_str} {FONT_SIZE_PX}px '{family}', '{SENTINEL_FAMILY}'");
        Some(CanvasFace {
            font,
            css_font,
            face,
            has_gsub,
            raw_data: data,
            options,
            #[expect(clippy::disallowed_types, reason = "single-threaded !Send wasm face cache")]
            state: std::cell::RefCell::new(CanvasFaceState {
                chars: HashMap::default(),
                id_to_char: Vec::new(),
                kerning: HashMap::default(),
            }),
        })
    }

    fn lookup_or_measure(&self, c: char, canvas: &mut SharedCanvas, state: &mut CanvasFaceState) -> (u16, f32) {
        if let Some(&entry) = state.chars.get(&c) {
            return entry;
        }
        canvas.set_font(&self.css_font);
        let mut buf = [0u8; 4];
        let text = c.encode_utf8(&mut buf);
        let entry = match canvas.context.measure_text(text) {
            Ok(measured) if !is_sentinel_metric(&measured) => {
                let advance = (measured.width() / SCALE_F64) as f32;
                let id = u16::try_from(state.id_to_char.len() + 1).unwrap_or(0);
                if id != 0 {
                    state.id_to_char.push(c);
                }
                (id, advance)
            }
            _ => (0, 0.0),
        };
        state.chars.insert(c, entry);
        entry
    }

    fn kerning_adjust(
        &self,
        prev: char,
        prev_adv: f32,
        curr: char,
        curr_adv: f32,
        canvas: &mut SharedCanvas,
        state: &mut CanvasFaceState,
    ) -> f32 {
        if let Some(&kern) = state.kerning.get(&(prev, curr)) {
            return kern;
        }
        if state.kerning.len() >= MAX_KERNING_ENTRIES {
            state.kerning.clear();
        }
        canvas.set_font(&self.css_font);
        let mut pair = [0u8; 8];
        let n1 = prev.encode_utf8(&mut pair).len();
        let n2 = curr.encode_utf8(&mut pair[n1..]).len();
        let pair_str = std::str::from_utf8(&pair[..n1 + n2]).unwrap_or_default();
        let kern = canvas.context.measure_text(pair_str).ok().map_or(0.0, |m| {
            let pair_adv = (m.width() / SCALE_F64) as f32;
            let diff = pair_adv - (prev_adv + curr_adv);
            // Ignore tiny subpixel noise and clamp extreme ligature collapses.
            if diff.abs() < 0.05 || diff.abs() > prev_adv.max(1.0) * 0.4 { 0.0 } else { diff }
        });
        state.kerning.insert((prev, curr), kern);
        kern
    }
}

impl Drop for CanvasFace {
    fn drop(&mut self) {
        if let Some(fonts) = font_face_set() {
            let _ = fonts.delete(&self.face);
        }
    }
}

impl FontFaceShaper for CanvasFace {
    fn shape(&self, text: &[char], _direction: ShapeDirection, _language: Option<&str>, shaped: &mut ShapedText) {
        if text.is_empty() {
            return;
        }
        with_canvas(|canvas| {
            let mut state = self.state.borrow_mut();
            shaped.glyphs.reserve(text.len());
            let mut prev: Option<(char, f32, usize)> = None;
            for (idx, &ch) in text.iter().enumerate() {
                let (code, adv) = self.lookup_or_measure(ch, canvas, &mut state);
                if let Some((prev_ch, prev_adv, prev_pos)) = prev
                    && code != 0
                {
                    let kern = self.kerning_adjust(prev_ch, prev_adv, ch, adv, canvas, &mut state);
                    if kern != 0.0 {
                        shaped.glyphs[prev_pos].adjust.advance += kern;
                    }
                }
                let out_pos = shaped.glyphs.len();
                shaped.glyphs.push(ShapedGlyph {
                    id: GlyphID::with_type(code, self.font),
                    cluster: idx.min(usize::from(u16::MAX)) as u16,
                    flags: GlyphFlags::NONE,
                    adjust: GlyphAdjust::new(0.0, 0.0, adv),
                });
                prev = if code != 0 { Some((ch, adv, out_pos)) } else { None };
            }
        });
    }

    fn glyph_of(&self, c: char) -> Option<GlyphID> {
        let code = with_canvas(|canvas| {
            let mut state = self.state.borrow_mut();
            self.lookup_or_measure(c, canvas, &mut state).0
        })?;
        (code != 0).then(|| GlyphID::with_type(code, self.font))
    }

    fn rasterize_sdf_batch(&self, glyphs: &[GlyphID]) -> Vec<Glyph> {
        if glyphs.is_empty() {
            return Vec::new();
        }
        let chars: Vec<Option<char>> = {
            let state = self.state.borrow();
            glyphs
                .iter()
                .map(|id| {
                    let idx = id.code.checked_sub(1)?;
                    state.id_to_char.get(idx as usize).copied()
                })
                .collect()
        };
        let mut out: Vec<Glyph> = glyphs.iter().map(|&id| Glyph { id, ..Glyph::default() }).collect();
        with_canvas(|canvas| {
            rasterize_canvas_batch(canvas, &self.css_font, glyphs, &chars, &mut out);
        });
        out
    }

    fn needs_upgrade(&self, text: &[char], direction: ShapeDirection, language: Option<&str>) -> bool {
        run_needs_harfrust(text, direction, language, self.has_gsub)
    }

    fn upgrade_async(&self, done: ShaperCallback) {
        crate::web::shaper::upgrade_to_complex(self.font, self.raw_data.clone(), self.options.clone(), done);
    }
}

struct PendingDraw {
    out_idx: usize,
    ch: char,
    left: i32,
    top: i32,
    tex_w: u32,
    tex_h: u32,
    metrics: GlyphMetrics,
}

struct PlacedDraw {
    out_idx: usize,
    x: u32,
    y: u32,
    tex_w: u32,
    tex_h: u32,
    metrics: GlyphMetrics,
}

fn rasterize_canvas_batch(
    canvas: &mut SharedCanvas,
    css_font: &str,
    glyphs: &[GlyphID],
    chars: &[Option<char>],
    out: &mut [Glyph],
) {
    canvas.set_font(css_font);
    let mut pending: Vec<PendingDraw> = Vec::with_capacity(glyphs.len());
    let mut utf8 = [0u8; 4];

    for (out_idx, (&id, &maybe_ch)) in glyphs.iter().zip(chars).enumerate() {
        let Some(ch) = maybe_ch else {
            continue;
        };
        let text = ch.encode_utf8(&mut utf8);
        let Ok(measured) = canvas.context.measure_text(text) else {
            continue;
        };
        let left = (-measured.actual_bounding_box_left() / SCALE_F64).floor() as i32;
        let right = (measured.actual_bounding_box_right() / SCALE_F64).ceil() as i32;
        let top = (measured.actual_bounding_box_ascent() / SCALE_F64).ceil() as i32;
        let bottom = (-measured.actual_bounding_box_descent() / SCALE_F64).floor() as i32;
        let width = (right - left).max(0) as u32;
        let rows = (top - bottom).max(0) as u32;
        let advance = (measured.width() / SCALE_F64).round().max(0.0) as u32;

        let metrics = GlyphMetrics {
            width: width + BORDER * 2,
            height: rows + BORDER * 2,
            left: left as f32,
            top: (top - ONE_EM as i32 - BORDER as i32) as f32,
            advance,
            texture_scale: [TEXTURE_SCALE as f32, TEXTURE_SCALE as f32],
            paint: GlyphPaint::SDF,
        };

        if width == 0 || rows == 0 || width > Glyph::MAX_DIMENSION || rows > Glyph::MAX_DIMENSION {
            out[out_idx] = Glyph { id, metrics, bitmap: GlyphBitmap::default() };
            continue;
        }
        let tex_w = metrics.width * TEXTURE_SCALE;
        let tex_h = metrics.height * TEXTURE_SCALE;
        if tex_w > CANVAS_WIDTH || tex_h > CANVAS_HEIGHT {
            out[out_idx] = Glyph { id, metrics, bitmap: GlyphBitmap::default() };
            continue;
        }
        pending.push(PendingDraw { out_idx, ch, left, top, tex_w, tex_h, metrics });
    }

    if pending.is_empty() {
        return;
    }

    // Shelf-pack glyphs onto the shared OffscreenCanvas in as few getImageData
    // readbacks as possible (typically 1 per batch).
    let mut placed: Vec<PlacedDraw> = Vec::with_capacity(pending.len());
    let mut cur_x = 0u32;
    let mut cur_y = 0u32;
    let mut row_h = 0u32;
    let mut used_w = 0u32;

    for item in pending {
        if cur_x + item.tex_w > CANVAS_WIDTH {
            cur_x = 0;
            cur_y += row_h;
            row_h = 0;
        }
        if cur_y + item.tex_h > CANVAS_HEIGHT {
            flush_placed(canvas, &placed, used_w, cur_y + row_h, glyphs, out);
            placed.clear();
            cur_x = 0;
            cur_y = 0;
            row_h = 0;
            used_w = 0;
        }
        if placed.is_empty() {
            canvas.context.clear_rect(0.0, 0.0, f64::from(CANVAS_WIDTH), f64::from(CANVAS_HEIGHT));
        }

        let draw_x = f64::from(cur_x) + BORDER_TEX - f64::from(item.left) * SCALE_F64;
        let draw_y = f64::from(cur_y) + BORDER_TEX + f64::from(item.top) * SCALE_F64;
        let text = item.ch.encode_utf8(&mut utf8);
        canvas.context.save();
        canvas.context.begin_path();
        canvas.context.rect(f64::from(cur_x), f64::from(cur_y), f64::from(item.tex_w), f64::from(item.tex_h));
        canvas.context.clip();
        let draw_ok = canvas.context.fill_text(text, draw_x, draw_y).is_ok();
        canvas.context.restore();

        if draw_ok {
            placed.push(PlacedDraw {
                out_idx: item.out_idx,
                x: cur_x,
                y: cur_y,
                tex_w: item.tex_w,
                tex_h: item.tex_h,
                metrics: item.metrics,
            });
            cur_x += item.tex_w;
            used_w = used_w.max(cur_x);
            row_h = row_h.max(item.tex_h);
        }
    }

    if !placed.is_empty() {
        flush_placed(canvas, &placed, used_w, cur_y + row_h, glyphs, out);
    }
}

fn flush_placed(
    canvas: &mut SharedCanvas,
    placed: &[PlacedDraw],
    read_w: u32,
    read_h: u32,
    glyphs: &[GlyphID],
    out: &mut [Glyph],
) {
    if read_w == 0 || read_h == 0 {
        return;
    }
    let Ok(image_data) = canvas.context.get_image_data(0.0, 0.0, f64::from(read_w), f64::from(read_h)) else {
        return;
    };
    let rgba = image_data.data().0;
    let stride = read_w as usize;
    for item in placed {
        let w = item.tex_w as usize;
        let h = item.tex_h as usize;
        let mut alpha = Vec::with_capacity(w * h);
        for row in 0..h {
            let start = ((item.y as usize + row) * stride + item.x as usize) * 4;
            let end = start + w * 4;
            if let Some(slice) = rgba.get(start..end) {
                alpha.extend(slice.as_chunks::<4>().0.iter().map(|texel| texel[3]));
            }
        }
        if alpha.len() == w * h {
            let glyph = Glyph {
                id: glyphs[item.out_idx],
                bitmap: GlyphBitmap::Alpha(AlphaImage::from_vec(Size::new(item.tex_w, item.tex_h), alpha)),
                metrics: item.metrics,
            };
            out[item.out_idx] = to_sdf_with(glyph, &mut canvas.sdf_scratch);
        }
    }
}
