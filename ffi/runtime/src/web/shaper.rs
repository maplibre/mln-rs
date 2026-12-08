//! A map's font faces (a style's "font-faces"), shaped and rasterized by
//! the shaper module (`ffi/web-shaper`): the map's `FontFaceEngine`.
//! A module built without `mln_engine`'s in-process shaper leaves HarfRust,
//! skrifa and the glyph rasterizer to that one, which the map's instance
//! loads the first time a style declares font faces, as a second wasm
//! instance beside it. Once it is loaded, calls go to it synchronously,
//! through JavaScript.

use mln_engine::text::font_face_engine::{FontFaceEngine, FontFaceShaper};
use mln_engine::text::glyph::{FontData, Glyph, GlyphFont, GlyphID, GlyphMetrics};
use mln_engine::text::{GlyphAdjust, ShapeDirection, ShapedText};
use mln_style::bitmap::AlphaImage;
use mln_style::size::Size;
use wasm_bindgen::prelude::*;

use super::{rt_err, rt_pump, rt_sh_op, rt_sh_take};
use crate::log_target;

type Ready = Box<dyn FnOnce(Result<(), String>) + Send>;

/// Where the shaper module is in this instance.
enum Module {
    /// Not loaded yet; calling `loader` returns a promise of the module.
    NotLoaded {
        loader: js_sys::Function,
    },
    /// Loading; these `prepare`s wait for it.
    Loading {
        loader: js_sys::Function,
        waiting: Vec<Ready>,
    },
    Loaded,
}

static MODULE: super::WasmRefCell<Option<Module>> = super::WasmRefCell::new(None);
static SHAPER_CB: super::WasmOnceCell<Closure<dyn FnMut(u8)>> = super::WasmOnceCell::new();

/// Sets how this instance loads the shaper module: `loader()` returns a
/// promise of the module, initialized. It has no effect once the module is
/// loading or loaded (for an earlier map).
pub fn set_loader(loader: js_sys::Function) {
    let mut module = MODULE.borrow_mut();
    if matches!(*module, None | Some(Module::NotLoaded { .. })) {
        *module = Some(Module::NotLoaded { loader });
    }
}

/// [`set_loader`], for the JavaScript that hosts the instance.
#[wasm_bindgen(js_name = mlnWebSetShaperLoader)]
pub fn set_loader_js(loader: js_sys::Function) {
    set_loader(loader);
}

#[cold]
#[inline(never)]
fn log_shaper_error() {
    let error = rt_err(&JsValue::UNDEFINED);
    mln_engine::log_error!(target: log_target::GLYPH, error = %error, "shaper failed");
}

#[inline(never)]
fn decode_shaped_bytes(font: GlyphFont, bytes: &[u8], shaped: &mut ShapedText) {
    let chunks = bytes.as_chunks::<16>().0;
    shaped.glyphs.reserve(chunks.len());
    shaped.adjusts.reserve(chunks.len());
    for g in chunks {
        let code = f32::from_le_bytes([g[0], g[1], g[2], g[3]]) as u16;
        let x = f32::from_le_bytes([g[4], g[5], g[6], g[7]]);
        let y = f32::from_le_bytes([g[8], g[9], g[10], g[11]]);
        let adv = f32::from_le_bytes([g[12], g[13], g[14], g[15]]);
        shaped.glyphs.push(GlyphID::with_type(code, font));
        shaped.adjusts.push(GlyphAdjust::new(x, y, adv));
    }
}

#[inline(never)]
fn decode_glyphs_from_bytes(glyphs: &[GlyphID], metrics_bytes: &[u8], bitmaps: &[u8]) -> Vec<Glyph> {
    let mut bitmap_offset = 0usize;
    let mut out = Vec::with_capacity(glyphs.len());
    for (&id, chunk) in glyphs.iter().zip(metrics_bytes.as_chunks::<64>().0) {
        let f = |i: usize| -> f64 {
            let o = i * 8;
            f64::from_le_bytes([
                chunk[o],
                chunk[o + 1],
                chunk[o + 2],
                chunk[o + 3],
                chunk[o + 4],
                chunk[o + 5],
                chunk[o + 6],
                chunk[o + 7],
            ])
        };
        let size = Size::new(f(6) as u32, f(7) as u32);
        let byte_len = (size.width as usize).saturating_mul(size.height as usize);
        let bitmap_end = bitmap_offset.saturating_add(byte_len);
        let bitmap = match bitmaps.get(bitmap_offset..bitmap_end) {
            Some(slice) => AlphaImage::from_vec(size, slice.to_vec()),
            None => AlphaImage::default(),
        };
        bitmap_offset = bitmap_end;
        out.push(Glyph {
            id,
            bitmap,
            metrics: GlyphMetrics {
                width: f(0) as u32,
                height: f(1) as u32,
                left: f(2) as f32,
                top: f(3) as f32,
                advance: f(4) as u32,
                is_double_resolution: f(5) != 0.0,
            },
        });
    }
    out
}

fn on_shaper_loaded(status: u8) {
    let (waiting, result) = {
        let mut module = MODULE.borrow_mut();
        let (loader, waiting) = match module.take() {
            Some(Module::Loading { loader, waiting }) => (Some(loader), waiting),
            _ => (None, Vec::new()),
        };
        if status == 0 {
            *module = Some(Module::Loaded);
            (waiting, Ok(()))
        } else {
            // A later prepare (another map) tries again.
            if let Some(loader) = loader {
                *module = Some(Module::NotLoaded { loader });
            }
            (waiting, Err(rt_err(&JsValue::UNDEFINED)))
        }
    };
    for ready in waiting {
        ready(result.clone());
    }
}

/// The `FontFaceEngine` on the shaper module. Its state is the instance's
/// (`MODULE`): an instance has one thread.
pub struct ShaperModuleEngine;

impl FontFaceEngine for ShaperModuleEngine {
    fn prepare(&self, ready: Ready) {
        enum Step {
            NoLoader(Ready),
            Ready(Ready),
            Load(js_sys::Function),
        }
        let step = {
            let mut module = MODULE.borrow_mut();
            match module.take() {
                None => Step::NoLoader(ready),
                Some(Module::Loaded) => {
                    *module = Some(Module::Loaded);
                    Step::Ready(ready)
                }
                Some(Module::Loading { loader, mut waiting }) => {
                    waiting.push(ready);
                    *module = Some(Module::Loading { loader, waiting });
                    return;
                }
                Some(Module::NotLoaded { loader }) => {
                    let call = loader.clone();
                    *module = Some(Module::Loading { loader, waiting: vec![ready] });
                    Step::Load(call)
                }
            }
        };
        match step {
            Step::NoLoader(ready) => ready(Err("no shaper loader".to_owned())),
            Step::Ready(ready) => ready(Ok(())),
            Step::Load(loader) => {
                let _ = SHAPER_CB.get_or_init(|| {
                    let cb = Closure::<dyn FnMut(u8)>::new(on_shaper_loaded);
                    let _ = rt_pump(5, 0, cb.as_ref());
                    cb
                });
                let _ = rt_pump(6, 0, loader.as_ref());
            }
        }
    }

    fn load(&self, font: GlyphFont, data: FontData, weight: u16) -> Option<Box<dyn FontFaceShaper>> {
        let handle = rt_sh_op(0, u32::from(font.id()), data.face_index(), u32::from(weight), "", data.as_bytes());
        if handle > 0 {
            Some(Box::new(ShaperFace { face: handle as u32, font }))
        } else {
            if handle < 0 {
                log_shaper_error();
            }
            None
        }
    }
}

/// The BCP 47 tag that the shaper module shapes in, or empty for the font's
/// default. It goes ahead of the text in the string that `rtShOp` takes,
/// which splits it off at its length: a tag is ASCII, so its length in bytes
/// is its length in JavaScript's UTF-16 units. One that isn't ASCII is no
/// tag, and shapes as none.
fn language_tag(language: Option<&str>) -> &str {
    language.filter(|tag| tag.is_ascii()).unwrap_or_default()
}

/// A font file open in the shaper module.
struct ShaperFace {
    face: u32,
    font: GlyphFont,
}

impl FontFaceShaper for ShaperFace {
    fn shape(&self, text: &[char], direction: ShapeDirection, language: Option<&str>, shaped: &mut ShapedText) {
        let language = language_tag(language);
        let mut s = String::with_capacity(language.len() + text.len());
        s.push_str(language);
        s.extend(text.iter().copied());
        if rt_sh_op(3, self.face, u32::from(direction.code()), language.len() as u32, &s, &[]) > 0 {
            decode_shaped_bytes(self.font, &rt_sh_take(0), shaped);
        } else {
            log_shaper_error();
        }
    }

    fn glyph_of(&self, c: char) -> Option<GlyphID> {
        let code = rt_sh_op(1, self.face, u32::from(c), 0, "", &[]);
        if code >= 0 {
            Some(GlyphID::with_type(code as u16, self.font))
        } else {
            if code < -1 {
                log_shaper_error();
            }
            None
        }
    }

    fn rasterize(&self, glyph: GlyphID) -> Glyph {
        if rt_sh_op(4, self.face, u32::from(glyph.code), 0, "", &[]) > 0 {
            let metrics = rt_sh_take(0);
            let bitmap = rt_sh_take(1);
            let mut out = decode_glyphs_from_bytes(&[glyph], &metrics, &bitmap);
            out.pop().unwrap_or_else(|| Glyph { id: glyph, ..Glyph::default() })
        } else {
            log_shaper_error();
            Glyph { id: glyph, ..Glyph::default() }
        }
    }

    fn shape_batch(&self, runs: &[(&[char], ShapeDirection)], language: Option<&str>) -> Vec<ShapedText> {
        if runs.is_empty() {
            return Vec::new();
        }
        let mut texts = String::new();
        let language = language_tag(language);
        texts.push_str(language);
        let mut packed = Vec::with_capacity(runs.len() * 5);
        for &(text, _) in runs {
            let start = texts.len();
            texts.extend(text.iter().copied());
            packed.extend_from_slice(&((texts.len() - start) as u32).to_le_bytes());
        }
        for &(_, direction) in runs {
            packed.push(direction.code());
        }
        if rt_sh_op(5, self.face, runs.len() as u32, language.len() as u32, &texts, &packed) <= 0 {
            log_shaper_error();
            return vec![ShapedText::default(); runs.len()];
        }
        let counts_bytes = rt_sh_take(0);
        let glyphs_bytes = rt_sh_take(1);
        let mut offset = 0usize;
        let mut out = Vec::with_capacity(runs.len());
        for c in counts_bytes.as_chunks::<4>().0 {
            let count = u32::from_le_bytes(*c) as usize;
            let byte_count = count.saturating_mul(16);
            let mut shaped = ShapedText::default();
            if let Some(slice) = glyphs_bytes.get(offset..offset.saturating_add(byte_count)) {
                decode_shaped_bytes(self.font, slice, &mut shaped);
            }
            offset = offset.saturating_add(byte_count);
            out.push(shaped);
        }
        out.resize_with(runs.len(), ShapedText::default);
        out
    }

    fn rasterize_sdf_batch(&self, glyphs: &[GlyphID]) -> Vec<Glyph> {
        if glyphs.is_empty() {
            return Vec::new();
        }
        let mut codes = Vec::with_capacity(glyphs.len() * 2);
        for g in glyphs {
            codes.extend_from_slice(&g.code.to_le_bytes());
        }
        if rt_sh_op(6, self.face, 0, 0, "", &codes) > 0 {
            let metrics = rt_sh_take(0);
            let bitmaps = rt_sh_take(1);
            decode_glyphs_from_bytes(glyphs, &metrics, &bitmaps)
        } else {
            log_shaper_error();
            let mut empty = Vec::with_capacity(glyphs.len());
            for &id in glyphs {
                empty.push(Glyph { id, ..Glyph::default() });
            }
            empty
        }
    }
}

impl Drop for ShaperFace {
    fn drop(&mut self) {
        let _ = rt_sh_op(2, self.face, 0, 0, "", &[]);
    }
}
