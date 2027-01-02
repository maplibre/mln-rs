//! A map's font faces (a style's "font-faces") in the browser: the map's
//! `FontFaceEngine`.
//!
//! Simple left-to-right monochrome font faces load directly via the browser's
//! `FontFace` API and `OffscreenCanvas` ([`crate::web::canvas_shaper`]), without
//! downloading any secondary WebAssembly chunk. Color fonts, complex scripts,
//! RTL/vertical text, combining marks, explicit OpenType features, and
//! unsupported variation axes lazily load or non-blockingly upgrade to the
//! in-process HarfRust/skrifa shaper (`split_shaper.wasm` in split builds).
//!
//! WOFF2 files decoded on the HarfRust path use the browser's native
//! `DecompressionStream("brotli")` when available (Safari 18.4+, Firefox 147+),
//! and otherwise lazily load `split_brotli.wasm` in parallel with
//! `split_shaper.wasm`.

use crate::text::font_face_engine::{FontFaceEngine, FontFaceLoadOptions, ShaperCallback};
use crate::text::glyph::{FontData, GlyphFont};
use crate::text::sfnt_probe;
use crate::web::canvas_shaper::{self, CanvasFace};

#[cfg(not(feature = "font-face-shaper"))]
fn open_in_shaper_module(_font: GlyphFont, _data: FontData, _options: FontFaceLoadOptions, done: ShaperCallback) {
    done(None);
}

#[cfg(all(feature = "font-face-shaper", not(mln_wasm_split)))]
fn open_in_shaper_module(font: GlyphFont, data: FontData, options: FontFaceLoadOptions, done: ShaperCallback) {
    use wasm_bindgen::JsCast;

    use crate::text::font_face_engine::FontFaceShaper;
    use crate::text::{Shaper, woff};
    use crate::web::{decompress_bytes_capped_js, settle_promise, supports_brotli_decompression_js};

    fn open_face(font: GlyphFont, data: FontData, options: &FontFaceLoadOptions) -> Option<Box<dyn FontFaceShaper>> {
        let shaper = Shaper::with_options(font, data, options);
        shaper.valid().then(|| -> Box<dyn FontFaceShaper> { Box::new(shaper) })
    }

    if woff::is_woff2(data.as_bytes()) && supports_brotli_decompression_js() {
        let Some(stream) = woff::inspect_woff2_brotli_stream(data.as_bytes()).ok() else {
            return done(None);
        };
        let Some(compressed) = data.as_bytes().get(stream.offset..stream.offset.saturating_add(stream.len)) else {
            return done(None);
        };
        let Ok(expected_len) = u32::try_from(stream.uncompressed_size) else {
            return done(None);
        };
        let promise = decompress_bytes_capped_js(&js_sys::Uint8Array::from(compressed), "brotli", expected_len);
        settle_promise(&promise, move |outcome| {
            let shaper = outcome
                .ok()
                .and_then(|value| value.dyn_into::<js_sys::Uint8Array>().ok())
                .and_then(|bytes| woff::reconstruct_woff2(data.as_bytes(), bytes.to_vec()).ok())
                .and_then(|sfnt| {
                    let sfnt = FontData::from(sfnt)
                        .with_face_index(data.face_index())
                        .with_variations(data.variations().to_vec());
                    open_face(font, sfnt, &options)
                });
            done(shaper);
            crate::web::pump::wake();
        });
        return;
    }

    done(open_face(font, data, &options));
}

#[cfg(all(feature = "font-face-shaper", mln_wasm_split))]
#[expect(unsafe_code, reason = "wasm-split export and import dispatch into split_shaper and split_brotli chunks")]
mod split_impl {
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::rc::Rc;

    use wasm_bindgen::JsCast;

    use crate::text::font_face_engine::{FontFaceLoadOptions, FontFaceShaper, ShaperCallback};
    use crate::text::glyph::{FontData, GlyphFont};
    use crate::text::woff::{self, Woff2BrotliStream};
    use crate::text::{Shaper, weight};
    use crate::web::{decompress_bytes_capped_js, settle_promise, split, supports_brotli_decompression_js};

    enum ShaperCall<'a> {
        OpenFace {
            font: GlyphFont,
            data: Option<FontData>,
            options: &'a FontFaceLoadOptions,
            out: Option<Box<dyn FontFaceShaper>>,
        },
        InspectWoff2 {
            data: &'a [u8],
            out: Option<Woff2BrotliStream>,
        },
        OpenWoff2Reconstructed {
            font: GlyphFont,
            raw: &'a [u8],
            face_index: u32,
            variations: Option<Vec<weight::Variation>>,
            decompressed: Option<Vec<u8>>,
            options: &'a FontFaceLoadOptions,
            out: Option<Box<dyn FontFaceShaper>>,
        },
    }

    struct BrotliCall<'a> {
        raw: &'a [u8],
        out: Option<Vec<u8>>,
    }

    #[unsafe(export_name = "__wasm_split_00shaper00_export_00000000000000000000000000000001")]
    unsafe extern "C" fn split_shaper_dispatch(call: *mut c_void) {
        // SAFETY: `call` points to a valid `ShaperCall` owned by the caller on the stack.
        let call = unsafe { &mut *call.cast::<ShaperCall<'_>>() };
        match call {
            ShaperCall::OpenFace { font, data, options, out } => {
                if let Some(data) = data.take() {
                    let shaper = Shaper::with_options(*font, data, options);
                    *out = shaper.valid().then(|| -> Box<dyn FontFaceShaper> { Box::new(shaper) });
                }
            }
            ShaperCall::InspectWoff2 { data, out } => {
                *out = woff::inspect_woff2_brotli_stream(data).ok();
            }
            ShaperCall::OpenWoff2Reconstructed { font, raw, face_index, variations, decompressed, options, out } => {
                if let (Some(decompressed), Some(variations)) = (decompressed.take(), variations.take())
                    && let Ok(sfnt) = woff::reconstruct_woff2(raw, decompressed)
                {
                    let data = FontData::from(sfnt).with_face_index(*face_index).with_variations(variations);
                    let shaper = Shaper::with_options(*font, data, options);
                    *out = shaper.valid().then(|| -> Box<dyn FontFaceShaper> { Box::new(shaper) });
                }
            }
        }
    }

    #[unsafe(export_name = "__wasm_split_00brotli00_export_00000000000000000000000000000001")]
    unsafe extern "C" fn split_brotli_decode_woff2(call: *mut c_void) {
        // SAFETY: `call` points to a valid `BrotliCall` owned by the caller on the stack.
        let call = unsafe { &mut *call.cast::<BrotliCall<'_>>() };
        call.out = woff::decode_woff2(call.raw).ok();
    }

    fn call_open_face(
        font: GlyphFont,
        data: FontData,
        options: &FontFaceLoadOptions,
    ) -> Option<Box<dyn FontFaceShaper>> {
        let mut call = ShaperCall::OpenFace { font, data: Some(data), options, out: None };
        // SAFETY: `split_shaper` is loaded by the caller and `call` matches `split_shaper_dispatch`.
        unsafe { split::shaper::call_dispatch((&raw mut call).cast::<c_void>()) };
        match call {
            ShaperCall::OpenFace { out, .. } => out,
            _ => None,
        }
    }

    fn call_inspect_woff2(data: &[u8]) -> Option<Woff2BrotliStream> {
        let mut call = ShaperCall::InspectWoff2 { data, out: None };
        // SAFETY: `split_shaper` is loaded by the caller and `call` matches `split_shaper_dispatch`.
        unsafe { split::shaper::call_dispatch((&raw mut call).cast::<c_void>()) };
        match call {
            ShaperCall::InspectWoff2 { out, .. } => out,
            _ => None,
        }
    }

    fn call_open_woff2_reconstructed(
        font: GlyphFont,
        data: &FontData,
        decompressed: Vec<u8>,
        options: &FontFaceLoadOptions,
    ) -> Option<Box<dyn FontFaceShaper>> {
        let mut call = ShaperCall::OpenWoff2Reconstructed {
            font,
            raw: data.as_bytes(),
            face_index: data.face_index(),
            variations: Some(data.variations().to_vec()),
            decompressed: Some(decompressed),
            options,
            out: None,
        };
        // SAFETY: `split_shaper` is loaded by the caller and `call` matches `split_shaper_dispatch`.
        unsafe { split::shaper::call_dispatch((&raw mut call).cast::<c_void>()) };
        match call {
            ShaperCall::OpenWoff2Reconstructed { out, .. } => out,
            _ => None,
        }
    }

    fn call_decode_woff2(raw: &[u8]) -> Option<Vec<u8>> {
        let mut call = BrotliCall { raw, out: None };
        // SAFETY: `split_brotli` is loaded by the caller and `call` matches `split_brotli_decode_woff2`.
        unsafe { split::brotli::call_decode_woff2((&raw mut call).cast::<c_void>()) };
        call.out
    }

    /// Loads `split_shaper` and `split_brotli` concurrently, invoking `done`
    /// once both have settled.
    fn ensure_shaper_and_brotli_loaded<F: FnOnce(bool) + 'static>(done: F) {
        let pending = Rc::new(Cell::new(2u8));
        let all_ok = Rc::new(Cell::new(true));
        let done = Rc::new(Cell::new(Some(done)));
        let settle = move |ok: bool, pending: &Cell<u8>, all_ok: &Cell<bool>, done: &Cell<Option<F>>| {
            if !ok {
                all_ok.set(false);
            }
            let remaining = pending.get().saturating_sub(1);
            pending.set(remaining);
            if remaining == 0
                && let Some(callback) = done.take()
            {
                callback(all_ok.get());
            }
        };
        let p1 = Rc::clone(&pending);
        let ok1 = Rc::clone(&all_ok);
        let d1 = Rc::clone(&done);
        split::shaper::ensure_loaded(Box::new(move |ok| settle(ok, &p1, &ok1, &d1)));
        split::brotli::ensure_loaded(Box::new(move |ok| settle(ok, &pending, &all_ok, &done)));
    }

    pub(super) fn open_in_shaper_module(
        font: GlyphFont,
        data: FontData,
        options: FontFaceLoadOptions,
        done: ShaperCallback,
    ) {
        if !woff::is_woff2(data.as_bytes()) {
            split::shaper::ensure_loaded(Box::new(move |ok| {
                done(ok.then(|| call_open_face(font, data, &options)).flatten());
            }));
            return;
        }

        if supports_brotli_decompression_js() {
            split::shaper::ensure_loaded(Box::new(move |ok| {
                if !ok {
                    return done(None);
                }
                let Some(stream) = call_inspect_woff2(data.as_bytes()) else {
                    return done(None);
                };
                let Some(compressed) = data.as_bytes().get(stream.offset..stream.offset.saturating_add(stream.len))
                else {
                    return done(None);
                };
                let Ok(expected_len) = u32::try_from(stream.uncompressed_size) else {
                    return done(None);
                };
                let promise = decompress_bytes_capped_js(&js_sys::Uint8Array::from(compressed), "brotli", expected_len);
                settle_promise(&promise, move |outcome| {
                    let shaper = outcome
                        .ok()
                        .and_then(|value| value.dyn_into::<js_sys::Uint8Array>().ok())
                        .and_then(|bytes| call_open_woff2_reconstructed(font, &data, bytes.to_vec(), &options));
                    done(shaper);
                    crate::web::pump::wake();
                });
            }));
            return;
        }

        ensure_shaper_and_brotli_loaded(move |ok| {
            let shaper = ok.then(|| call_decode_woff2(data.as_bytes())).flatten().and_then(|sfnt| {
                let sfnt =
                    FontData::from(sfnt).with_face_index(data.face_index()).with_variations(data.variations().to_vec());
                call_open_face(font, sfnt, &options)
            });
            done(shaper);
        });
    }
}

#[cfg(all(feature = "font-face-shaper", mln_wasm_split))]
use split_impl::open_in_shaper_module;

/// Upgrades a browser `CanvasFace` to the full HarfRust shaper, lazily loading
/// `split_shaper.wasm` (and `split_brotli.wasm` for WOFF2 when the browser
/// lacks `DecompressionStream("brotli")`).
pub(super) fn upgrade_to_shaper_module(
    font: GlyphFont,
    data: FontData,
    options: FontFaceLoadOptions,
    done: ShaperCallback,
) {
    open_in_shaper_module(font, data, options, done);
}

/// The browser `FontFaceEngine`: routes simple monochrome faces through
/// [`CanvasFace`] and falls back to the lazy HarfRust shaper (`split_shaper`)
/// for everything else.
pub struct ShaperModuleEngine;

impl FontFaceEngine for ShaperModuleEngine {
    fn supports_async_load(&self) -> bool {
        true
    }

    fn load_async(&self, font: GlyphFont, data: FontData, options: FontFaceLoadOptions, done: ShaperCallback) {
        let tables = (data.face_index() == 0 && canvas_shaper::supports_options(&options))
            .then(|| sfnt_probe::inspect_font_tables(data.as_bytes(), 0))
            .flatten()
            .filter(|tables| !tables.has_color);
        if let Some(tables) = tables {
            CanvasFace::open_async(
                font,
                data.clone(),
                options.clone(),
                tables.has_gsub,
                tables.has_fvar,
                move |face| {
                    if let Some(face) = face {
                        done(Some(Box::new(face)));
                        return;
                    }
                    open_in_shaper_module(font, data, options, done);
                },
            );
        } else {
            open_in_shaper_module(font, data, options, done);
        }
    }
}
