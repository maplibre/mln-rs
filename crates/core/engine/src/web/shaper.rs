//! Browser `FontFaceEngine` with tiered, granular lazy Wasm loading:
//!
//! 1. **Tier 0 (0 KiB Wasm):** simple monochrome LTR `font-faces` (`.woff2`,
//!    `.woff`, `.ttf`, `.otf`) open via the browser's `FontFace` API and draw
//!    SDFs on `OffscreenCanvas` ([`canvas_shaper`](super::canvas_shaper)).
//! 2. **`mln_web_woff2` (lazy):** decodes `.woff2` only when a Wasm shaper or
//!    color module needs raw SFNT bytes. `.woff` unpacks via the browser's
//!    `DecompressionStream("deflate")` (`text::woff::decode_woff1_browser`).
//! 3. **`mln_web_shaper_color` (lazy):** opens fonts whose header contains
//!    `COLR`, `sbix`, or `CBDT` without downloading HarfRust.
//! 4. **`mln_web_shaper` (lazy):** full HarfRust OpenType shaper, loaded only
//!    when a face needs complex scripts, RTL, vertical text, combining marks,
//!    OpenType `features`, language-specific `GSUB` forms, TTC `face_index > 0`,
//!    or custom variable axes on Safari.

use std::rc::Rc;

use js_sys::Reflect;
use mln_style::bitmap::{AlphaImage, PremultipliedImage};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use crate::log_target;
use crate::text::font_face_engine::{FontFaceEngine, FontFaceLoadOptions, FontFaceShaper, ShaperCallback};
use crate::text::font_face_wire::{WireGlyph, WireMetrics};
use crate::text::glyph::{FontData, Glyph, GlyphBitmap, GlyphFont, GlyphID, PaletteIndices};
use crate::text::sfnt_probe::inspect_font_tables;
use crate::text::web_font_utils::run_needs_harfrust;
use crate::text::{ShapeDirection, ShapedGlyph, ShapedText};
use crate::web::canvas_shaper::CanvasFace;

// A panic in a helper module traps its instance, and the trap is a JavaScript
// exception here. Each call catches it so it never unwinds across borrows.
#[wasm_bindgen]
extern "C" {
    /// Either `mln_web_shaper` (HarfRust) or `mln_web_shaper_color`.
    type ShaperModule;

    #[wasm_bindgen(method, catch, js_name = openFace)]
    fn open_face(
        this: &ShaperModule,
        font: u16,
        data: &[u8],
        face_index: u32,
        options: &[u8],
    ) -> Result<Option<Face>, JsValue>;

    /// A font file opened in a shaper Wasm module.
    type Face;

    #[wasm_bindgen(method, catch)]
    fn shape(this: &Face, text: &str, direction: u8, language: &str) -> Result<Vec<f32>, JsValue>;

    #[wasm_bindgen(method, catch, js_name = glyphOf)]
    fn glyph_of(this: &Face, c: char) -> Result<Option<u16>, JsValue>;

    #[wasm_bindgen(method, catch, js_name = colorGlyphs)]
    fn color_glyphs(this: &Face, codes: &[u16]) -> Result<Vec<u16>, JsValue>;

    #[wasm_bindgen(method, catch, js_name = isColorGlyph)]
    fn is_color_glyph(this: &Face, code: u16) -> Result<bool, JsValue>;

    #[wasm_bindgen(method, catch, js_name = shapeBatch)]
    fn shape_batch(
        this: &Face,
        texts: &str,
        byte_lengths: &[u32],
        directions: &[u8],
        language: &str,
    ) -> Result<js_sys::Array, JsValue>;

    #[wasm_bindgen(method, catch, js_name = rasterizeSdfBatch)]
    fn rasterize_sdf_batch(this: &Face, codes: &[u16]) -> Result<js_sys::Array, JsValue>;

    #[wasm_bindgen(method, catch, js_name = rasterizeColorBatch)]
    fn rasterize_color_batch(
        this: &Face,
        codes: &[u16],
        scales: &[u8],
        palette: &[u16],
    ) -> Result<js_sys::Array, JsValue>;

    #[wasm_bindgen(method, catch)]
    fn free(this: &Face) -> Result<(), JsValue>;

    /// Lazy JS WOFF 1.0 unpacker (`woff1.js`).
    type Woff1Module;

    #[wasm_bindgen(method, catch, js_name = decompressWoff1)]
    fn decompress_woff1(this: &Woff1Module, data: &js_sys::Uint8Array) -> Result<js_sys::Promise, JsValue>;

    /// `mln_web_woff2` decompressor module.
    type Woff2Module;

    #[wasm_bindgen(method, catch, js_name = decompressWoff2)]
    fn decompress_woff2(this: &Woff2Module, data: &[u8]) -> Result<Option<Vec<u8>>, JsValue>;
}

#[derive(Clone, Copy)]
enum ModuleKind {
    Complex,
    Color,
    Woff1,
    Woff2,
}

enum ModuleSlot {
    Unset,
    NotLoaded(js_sys::Function),
    Loading(js_sys::Promise),
    Loaded(JsValue),
}

struct Modules {
    complex: ModuleSlot,
    color: ModuleSlot,
    woff1: ModuleSlot,
    woff2: ModuleSlot,
}

impl Modules {
    const fn new() -> Self {
        Modules {
            complex: ModuleSlot::Unset,
            color: ModuleSlot::Unset,
            woff1: ModuleSlot::Unset,
            woff2: ModuleSlot::Unset,
        }
    }

    fn slot_mut(&mut self, kind: ModuleKind) -> &mut ModuleSlot {
        match kind {
            ModuleKind::Complex => &mut self.complex,
            ModuleKind::Color => &mut self.color,
            ModuleKind::Woff1 => &mut self.woff1,
            ModuleKind::Woff2 => &mut self.woff2,
        }
    }

    fn has_color_loader(&self) -> bool {
        !matches!(self.color, ModuleSlot::Unset)
    }
}

thread_local! {
    #[expect(clippy::disallowed_types, reason = "thread-local !Send wasm shaper modules on single-threaded wasm32")]
    static MODULES: std::cell::RefCell<Modules> = const { std::cell::RefCell::new(Modules::new()) };
}

fn set_slot_if_idle(slot: &mut ModuleSlot, loader: Option<js_sys::Function>) {
    if let Some(loader) = loader
        && matches!(*slot, ModuleSlot::Unset | ModuleSlot::NotLoaded(_))
    {
        *slot = ModuleSlot::NotLoaded(loader);
    }
}

fn get_fn_prop(obj: &JsValue, key: &str) -> Option<js_sys::Function> {
    Reflect::get(obj, &JsValue::from_str(key)).ok()?.dyn_into::<js_sys::Function>().ok()
}

/// Registers the lazy Wasm shaper loaders. Accepts either:
/// - a loader object `{ complex, color, woff2 }`, each an async function
///   returning the initialized Wasm module, or
/// - a single async function (legacy compatibility, used as `complex`).
pub fn set_loader(loader: &JsValue) {
    MODULES.with(|modules| {
        let mut modules = modules.borrow_mut();
        if let Ok(func) = loader.clone().dyn_into::<js_sys::Function>() {
            set_slot_if_idle(&mut modules.complex, Some(func));
        } else if loader.is_object() {
            set_slot_if_idle(&mut modules.complex, get_fn_prop(loader, "complex"));
            set_slot_if_idle(&mut modules.color, get_fn_prop(loader, "color"));
            set_slot_if_idle(&mut modules.woff1, get_fn_prop(loader, "woff1"));
            set_slot_if_idle(&mut modules.woff2, get_fn_prop(loader, "woff2"));
        }
    });
}

/// [`set_loader`], for the JavaScript that hosts the instance.
#[cfg_attr(feature = "web-exports", wasm_bindgen(js_name = mlnWebSetShaperLoader))]
pub fn set_loader_js(loader: &JsValue) {
    set_loader(loader);
}

fn message(error: &JsValue) -> String {
    match error.dyn_ref::<js_sys::Error>() {
        Some(error) => String::from(error.message()),
        None => error.as_string().unwrap_or_else(|| format!("{error:?}")),
    }
}

/// Starts loading `kind` immediately (if not already loaded or in flight) and
/// returns either the loaded module or the shared in-flight JS `Promise`.
enum LoadHandle {
    Ready(JsValue),
    Pending(js_sys::Promise, Option<js_sys::Function>),
    Unavailable,
}

fn begin_load(kind: ModuleKind) -> LoadHandle {
    MODULES.with(|modules| {
        let mut modules = modules.borrow_mut();
        let slot = modules.slot_mut(kind);
        match slot {
            ModuleSlot::Unset => LoadHandle::Unavailable,
            ModuleSlot::Loaded(module) => LoadHandle::Ready(module.clone()),
            ModuleSlot::Loading(promise) => LoadHandle::Pending(promise.clone(), None),
            ModuleSlot::NotLoaded(loader) => {
                let loader = loader.clone();
                let promise = match loader.call0(&JsValue::NULL).and_then(JsCast::dyn_into::<js_sys::Promise>) {
                    Ok(promise) => promise,
                    Err(error) => {
                        tracing::error!(target: log_target::GLYPH, error = %message(&error), "Shaper module loader threw");
                        return LoadHandle::Unavailable;
                    }
                };
                *slot = ModuleSlot::Loading(promise.clone());
                LoadHandle::Pending(promise, Some(loader))
            }
        }
    })
}

async fn finish_load(kind: ModuleKind, handle: LoadHandle) -> Option<JsValue> {
    match handle {
        LoadHandle::Unavailable => None,
        LoadHandle::Ready(module) => Some(module),
        LoadHandle::Pending(promise, restore_loader) => match JsFuture::from(promise).await {
            Ok(module) => {
                MODULES.with(|modules| {
                    *modules.borrow_mut().slot_mut(kind) = ModuleSlot::Loaded(module.clone());
                });
                Some(module)
            }
            Err(error) => {
                tracing::error!(target: log_target::GLYPH, error = %message(&error), "Shaper module failed to load");
                if let Some(loader) = restore_loader {
                    MODULES.with(|modules| {
                        let mut modules = modules.borrow_mut();
                        let slot = modules.slot_mut(kind);
                        if matches!(*slot, ModuleSlot::Loading(_)) {
                            *slot = ModuleSlot::NotLoaded(loader);
                        }
                    });
                }
                None
            }
        },
    }
}

/// Starts loading whichever lazy container unpacker (`woff1` or `woff2`) `bytes`
/// needs, so it downloads in parallel with any shaper Wasm module.
fn begin_unpack_loader(bytes: &[u8]) -> Option<LoadHandle> {
    if bytes.starts_with(b"wOFF") {
        Some(begin_load(ModuleKind::Woff1))
    } else if bytes.starts_with(b"wOF2") {
        Some(begin_load(ModuleKind::Woff2))
    } else {
        None
    }
}

/// Unpacks WOFF1 (via lazy JS `woff1.js` + `DecompressionStream("deflate")`) or
/// WOFF2 (via lazy `mln_web_woff2`) into raw SFNT bytes. Plain SFNT/TTC passes
/// through untouched.
async fn unpack_to_sfnt(data: FontData, unpack_handle: Option<LoadHandle>) -> Option<FontData> {
    let bytes = data.as_bytes();
    if bytes.starts_with(b"wOFF") {
        let handle = unpack_handle.unwrap_or_else(|| begin_load(ModuleKind::Woff1));
        let woff1_mod: Woff1Module = finish_load(ModuleKind::Woff1, handle).await?.unchecked_into();
        let js_bytes = js_sys::Uint8Array::from(bytes);
        let promise = match woff1_mod.decompress_woff1(&js_bytes) {
            Ok(promise) => promise,
            Err(error) => {
                tracing::error!(target: log_target::GLYPH, error = %message(&error), "WOFF1 decompression failed");
                return None;
            }
        };
        let value = JsFuture::from(promise).await.ok()?;
        let sfnt = value.dyn_into::<js_sys::Uint8Array>().ok()?.to_vec();
        return Some(FontData::from(sfnt).with_face_index(data.face_index()));
    }
    if bytes.starts_with(b"wOF2") {
        let handle = unpack_handle.unwrap_or_else(|| begin_load(ModuleKind::Woff2));
        let woff2_mod: Woff2Module = finish_load(ModuleKind::Woff2, handle).await?.unchecked_into();
        let sfnt = match woff2_mod.decompress_woff2(bytes) {
            Ok(Some(sfnt)) => sfnt,
            Ok(None) => return None,
            Err(error) => {
                tracing::error!(target: log_target::GLYPH, error = %message(&error), "WOFF2 decompression failed");
                return None;
            }
        };
        return Some(FontData::from(sfnt).with_face_index(data.face_index()));
    }
    Some(data)
}

fn open_in_module(
    module: &ShaperModule,
    font: GlyphFont,
    data: &FontData,
    options_wire: &[u8],
) -> Option<Rc<OwnedFace>> {
    match module.open_face(font.id(), data.as_bytes(), data.face_index(), options_wire) {
        Ok(Some(face)) => Some(Rc::new(OwnedFace(face))),
        Ok(None) => None,
        Err(error) => {
            tracing::error!(target: log_target::GLYPH, error = %message(&error), "Opening a font face failed");
            None
        }
    }
}

/// Upgrades a `CanvasFace` to full HarfRust shaping (`mln_web_shaper`).
pub(super) fn upgrade_to_complex(
    font: GlyphFont,
    raw_data: FontData,
    options: FontFaceLoadOptions,
    done: ShaperCallback,
) {
    wasm_bindgen_futures::spawn_local(async move {
        let unpack_handle = begin_unpack_loader(raw_data.as_bytes());
        let complex_handle = begin_load(ModuleKind::Complex);

        let Some(sfnt) = unpack_to_sfnt(raw_data, unpack_handle).await else {
            return done(None);
        };
        let Some(complex_mod) = finish_load(ModuleKind::Complex, complex_handle).await else {
            return done(None);
        };
        let Ok(options_wire) = mln_wire::to_vec(&options) else {
            return done(None);
        };
        let complex_mod: ShaperModule = complex_mod.unchecked_into();
        let shaper = open_in_module(&complex_mod, font, &sfnt, &options_wire)
            .map(|face| -> Box<dyn FontFaceShaper> { Box::new(WasmShaperFace { face, font }) });
        done(shaper);
    });
}

/// Upgrades a color-only face (`mln_web_shaper_color`) to a composite
/// HarfRust + color face sharing OpenType glyph IDs.
fn upgrade_color_to_composite(
    font: GlyphFont,
    sfnt_data: FontData,
    options: FontFaceLoadOptions,
    color_face: Rc<OwnedFace>,
    done: ShaperCallback,
) {
    wasm_bindgen_futures::spawn_local(async move {
        let complex_handle = begin_load(ModuleKind::Complex);
        let Some(complex_mod) = finish_load(ModuleKind::Complex, complex_handle).await else {
            return done(None);
        };
        let Ok(options_wire) = mln_wire::to_vec(&options) else {
            return done(None);
        };
        let complex_mod: ShaperModule = complex_mod.unchecked_into();
        let shaper = open_in_module(&complex_mod, font, &sfnt_data, &options_wire).map(
            |complex_face| -> Box<dyn FontFaceShaper> {
                Box::new(CompositeWasmFace { complex: complex_face, color: color_face, font })
            },
        );
        done(shaper);
    });
}

/// The browser `FontFaceEngine` using tiered Canvas + granular lazy Wasm.
pub struct ShaperModuleEngine;

impl FontFaceEngine for ShaperModuleEngine {
    fn prepare(&self, ready: Box<dyn FnOnce(Result<(), String>) + Send>) {
        ready(Ok(()));
    }

    fn load(&self, _font: GlyphFont, _data: FontData, _weight: u16, _italic: bool) -> Option<Box<dyn FontFaceShaper>> {
        None
    }

    fn supports_async_load(&self) -> bool {
        true
    }

    fn load_async(&self, font: GlyphFont, data: FontData, options: FontFaceLoadOptions, done: ShaperCallback) {
        wasm_bindgen_futures::spawn_local(async move {
            let tables = inspect_font_tables(data.as_bytes(), data.face_index());
            let has_color = tables.is_some_and(|t| t.has_color);
            let has_gsub = tables.is_none_or(|t| t.has_gsub);
            let has_fvar = tables.is_some_and(|t| t.has_fvar);

            // Tier 0: monochrome font without explicit OpenType features ->
            // browser FontFace + OffscreenCanvas (0 KiB Wasm).
            if !has_color
                && data.face_index() == 0
                && crate::web::canvas_shaper::supports_options(&options)
                && let Some(canvas_face) =
                    CanvasFace::open(font, data.clone(), options.clone(), has_gsub, has_fvar).await
            {
                return done(Some(Box::new(canvas_face)));
            }

            let has_color_loader = MODULES.with(|m| m.borrow().has_color_loader());
            let unpack_handle = begin_unpack_loader(data.as_bytes());

            // Color-only path: color font without explicit OpenType features
            // loads only `mln_web_shaper_color` (+ `woff1`/`woff2` if needed),
            // leaving HarfRust unloaded until complex text needs it.
            if has_color && has_color_loader && options.features.is_empty() {
                let color_handle = begin_load(ModuleKind::Color);
                let Some(sfnt) = unpack_to_sfnt(data, unpack_handle).await else {
                    return done(None);
                };
                let Some(color_mod) = finish_load(ModuleKind::Color, color_handle).await else {
                    return done(None);
                };
                let Ok(options_wire) = mln_wire::to_vec(&options) else {
                    return done(None);
                };
                let color_mod: ShaperModule = color_mod.unchecked_into();
                let shaper =
                    open_in_module(&color_mod, font, &sfnt, &options_wire).map(|face| -> Box<dyn FontFaceShaper> {
                        Box::new(ColorWasmFace { face, font, sfnt_data: sfnt, options, has_gsub })
                    });
                return done(shaper);
            }

            // Full HarfRust path (+ color module in parallel when `has_color`).
            let complex_handle = begin_load(ModuleKind::Complex);
            let color_handle = (has_color && has_color_loader).then(|| begin_load(ModuleKind::Color));

            let Some(sfnt) = unpack_to_sfnt(data, unpack_handle).await else {
                return done(None);
            };
            let Some(complex_mod) = finish_load(ModuleKind::Complex, complex_handle).await else {
                return done(None);
            };
            let Ok(options_wire) = mln_wire::to_vec(&options) else {
                return done(None);
            };
            let complex_mod: ShaperModule = complex_mod.unchecked_into();
            let Some(complex_face) = open_in_module(&complex_mod, font, &sfnt, &options_wire) else {
                return done(None);
            };

            if let Some(color_handle) = color_handle
                && let Some(color_mod) = finish_load(ModuleKind::Color, color_handle).await
            {
                let color_mod: ShaperModule = color_mod.unchecked_into();
                if let Some(color_face) = open_in_module(&color_mod, font, &sfnt, &options_wire) {
                    return done(Some(Box::new(CompositeWasmFace { complex: complex_face, color: color_face, font })));
                }
            }

            done(Some(Box::new(WasmShaperFace { face: complex_face, font })));
        });
    }
}

/// RAII wrapper that frees a Wasm `Face` handle on drop.
struct OwnedFace(Face);

impl Drop for OwnedFace {
    fn drop(&mut self) {
        let _ = self.0.free();
    }
}

/// Monochrome HarfRust face open in `mln_web_shaper`.
struct WasmShaperFace {
    face: Rc<OwnedFace>,
    font: GlyphFont,
}

impl FontFaceShaper for WasmShaperFace {
    fn shape(&self, text: &[char], direction: ShapeDirection, language: Option<&str>, shaped: &mut ShapedText) {
        shape_on_face(&self.face.0, self.font, text, direction, language, shaped);
    }

    fn glyph_of(&self, c: char) -> Option<GlyphID> {
        glyph_of_on_face(&self.face.0, self.font, c)
    }

    fn is_color_glyph(&self, glyph: GlyphID) -> bool {
        is_color_on_face(&self.face.0, glyph)
    }

    fn color_glyphs(&self, ids: &[GlyphID]) -> Vec<GlyphID> {
        color_glyphs_on_face(&self.face.0, self.font, ids)
    }

    fn shape_batch(&self, runs: &[(&[char], ShapeDirection)], language: Option<&str>) -> Vec<ShapedText> {
        shape_batch_on_face(&self.face.0, self.font, runs, language)
    }

    fn rasterize_sdf_batch(&self, glyphs: &[GlyphID]) -> Vec<Glyph> {
        rasterize_sdf_on_face(&self.face.0, glyphs)
    }

    fn rasterize_color_batch(&self, requests: &[(GlyphID, u8)]) -> Vec<Glyph> {
        let requests: Vec<_> = requests.iter().map(|&(id, scale)| (id, scale, PaletteIndices::default())).collect();
        self.rasterize_palette_batch(&requests)
    }

    fn rasterize_palette_batch(&self, requests: &[(GlyphID, u8, PaletteIndices)]) -> Vec<Glyph> {
        rasterize_palette_on_face(&self.face.0, requests)
    }
}

/// Color-font face open in `mln_web_shaper_color` without HarfRust. Uses real
/// OpenType glyph IDs and upgrades non-blockingly to [`CompositeWasmFace`] if
/// complex shaping is ever requested.
struct ColorWasmFace {
    face: Rc<OwnedFace>,
    font: GlyphFont,
    sfnt_data: FontData,
    options: FontFaceLoadOptions,
    has_gsub: bool,
}

impl FontFaceShaper for ColorWasmFace {
    fn shape(&self, text: &[char], direction: ShapeDirection, language: Option<&str>, shaped: &mut ShapedText) {
        shape_on_face(&self.face.0, self.font, text, direction, language, shaped);
    }

    fn glyph_of(&self, c: char) -> Option<GlyphID> {
        glyph_of_on_face(&self.face.0, self.font, c)
    }

    fn is_color_glyph(&self, glyph: GlyphID) -> bool {
        is_color_on_face(&self.face.0, glyph)
    }

    fn color_glyphs(&self, ids: &[GlyphID]) -> Vec<GlyphID> {
        color_glyphs_on_face(&self.face.0, self.font, ids)
    }

    fn shape_batch(&self, runs: &[(&[char], ShapeDirection)], language: Option<&str>) -> Vec<ShapedText> {
        shape_batch_on_face(&self.face.0, self.font, runs, language)
    }

    fn rasterize_sdf_batch(&self, glyphs: &[GlyphID]) -> Vec<Glyph> {
        rasterize_sdf_on_face(&self.face.0, glyphs)
    }

    fn rasterize_color_batch(&self, requests: &[(GlyphID, u8)]) -> Vec<Glyph> {
        let requests: Vec<_> = requests.iter().map(|&(id, scale)| (id, scale, PaletteIndices::default())).collect();
        self.rasterize_palette_batch(&requests)
    }

    fn rasterize_palette_batch(&self, requests: &[(GlyphID, u8, PaletteIndices)]) -> Vec<Glyph> {
        rasterize_palette_on_face(&self.face.0, requests)
    }

    fn needs_upgrade(&self, text: &[char], direction: ShapeDirection, language: Option<&str>) -> bool {
        run_needs_harfrust(text, direction, language, self.has_gsub)
    }

    fn upgrade_async(&self, done: ShaperCallback) {
        upgrade_color_to_composite(
            self.font,
            self.sfnt_data.clone(),
            self.options.clone(),
            Rc::clone(&self.face),
            done,
        );
    }
}

/// Composite face pairing `mln_web_shaper` (HarfRust shaping + SDF outlines)
/// with `mln_web_shaper_color` (COLR/sbix/CBDT classification + rasterization)
/// over identical OpenType glyph IDs.
struct CompositeWasmFace {
    complex: Rc<OwnedFace>,
    color: Rc<OwnedFace>,
    font: GlyphFont,
}

impl FontFaceShaper for CompositeWasmFace {
    fn shape(&self, text: &[char], direction: ShapeDirection, language: Option<&str>, shaped: &mut ShapedText) {
        shape_on_face(&self.complex.0, self.font, text, direction, language, shaped);
    }

    fn glyph_of(&self, c: char) -> Option<GlyphID> {
        glyph_of_on_face(&self.color.0, self.font, c).or_else(|| glyph_of_on_face(&self.complex.0, self.font, c))
    }

    fn is_color_glyph(&self, glyph: GlyphID) -> bool {
        is_color_on_face(&self.color.0, glyph)
    }

    fn color_glyphs(&self, ids: &[GlyphID]) -> Vec<GlyphID> {
        color_glyphs_on_face(&self.color.0, self.font, ids)
    }

    fn shape_batch(&self, runs: &[(&[char], ShapeDirection)], language: Option<&str>) -> Vec<ShapedText> {
        shape_batch_on_face(&self.complex.0, self.font, runs, language)
    }

    fn rasterize_sdf_batch(&self, glyphs: &[GlyphID]) -> Vec<Glyph> {
        rasterize_sdf_on_face(&self.complex.0, glyphs)
    }

    fn rasterize_color_batch(&self, requests: &[(GlyphID, u8)]) -> Vec<Glyph> {
        let requests: Vec<_> = requests.iter().map(|&(id, scale)| (id, scale, PaletteIndices::default())).collect();
        self.rasterize_palette_batch(&requests)
    }

    fn rasterize_palette_batch(&self, requests: &[(GlyphID, u8, PaletteIndices)]) -> Vec<Glyph> {
        rasterize_palette_on_face(&self.color.0, requests)
    }
}

fn shape_on_face(
    face: &Face,
    font: GlyphFont,
    text: &[char],
    direction: ShapeDirection,
    language: Option<&str>,
    shaped: &mut ShapedText,
) {
    match face.shape(&text.iter().collect::<String>(), direction.code(), language.unwrap_or_default()) {
        Ok(glyphs) => {
            for &record in WireGlyph::records(&glyphs) {
                let glyph = WireGlyph::decode(record);
                shaped.glyphs.push(ShapedGlyph {
                    id: GlyphID::with_type(glyph.code, font),
                    cluster: glyph.cluster,
                    flags: glyph.flags,
                    adjust: glyph.adjust,
                });
            }
        }
        Err(error) => {
            tracing::error!(target: log_target::GLYPH, error = %message(&error), "Shaping with a font face failed");
        }
    }
}

fn glyph_of_on_face(face: &Face, font: GlyphFont, c: char) -> Option<GlyphID> {
    match face.glyph_of(c) {
        Ok(code) => Some(GlyphID::with_type(code?, font)),
        Err(error) => {
            tracing::error!(target: log_target::GLYPH, error = %message(&error), "Finding a font face's glyph failed");
            None
        }
    }
}

fn is_color_on_face(face: &Face, glyph: GlyphID) -> bool {
    match face.is_color_glyph(glyph.code) {
        Ok(is_color) => is_color,
        Err(error) => {
            tracing::error!(target: log_target::GLYPH, error = %message(&error), "Querying color glyph info failed");
            false
        }
    }
}

fn color_glyphs_on_face(face: &Face, font: GlyphFont, ids: &[GlyphID]) -> Vec<GlyphID> {
    let codes: Vec<_> = ids.iter().map(|id| id.code).collect();
    match face.color_glyphs(&codes) {
        Ok(colors) => colors.into_iter().map(|code| GlyphID::with_type(code, font)).collect(),
        Err(error) => {
            tracing::error!(target: log_target::GLYPH, error = %message(&error), "Querying color glyphs failed");
            Vec::new()
        }
    }
}

fn shape_batch_on_face(
    face: &Face,
    font: GlyphFont,
    runs: &[(&[char], ShapeDirection)],
    language: Option<&str>,
) -> Vec<ShapedText> {
    if runs.is_empty() {
        return Vec::new();
    }
    let mut texts = String::new();
    let mut byte_lengths = Vec::with_capacity(runs.len());
    let mut directions = Vec::with_capacity(runs.len());
    for &(text, direction) in runs {
        let start = texts.len();
        texts.extend(text.iter().copied());
        byte_lengths.push((texts.len() - start) as u32);
        directions.push(direction.code());
    }
    let parts = match face.shape_batch(&texts, &byte_lengths, &directions, language.unwrap_or_default()) {
        Ok(parts) => parts,
        Err(error) => {
            tracing::error!(target: log_target::GLYPH, error = %message(&error), "Batch shaping with a font face failed");
            return vec![ShapedText::default(); runs.len()];
        }
    };
    let counts = parts.get(0).unchecked_into::<js_sys::Uint32Array>().to_vec();
    let glyphs = parts.get(1).unchecked_into::<js_sys::Float32Array>().to_vec();
    let records = WireGlyph::records(&glyphs);
    let mut offset = 0usize;
    let mut out = Vec::with_capacity(runs.len());
    for count in counts {
        let count = count as usize;
        let mut shaped = ShapedText::default();
        if let Some(slice) = records.get(offset..offset.saturating_add(count)) {
            shaped.glyphs.reserve(count);
            for &record in slice {
                let glyph = WireGlyph::decode(record);
                shaped.glyphs.push(ShapedGlyph {
                    id: GlyphID::with_type(glyph.code, font),
                    cluster: glyph.cluster,
                    flags: glyph.flags,
                    adjust: glyph.adjust,
                });
            }
        }
        offset = offset.saturating_add(count);
        out.push(shaped);
    }
    out.resize_with(runs.len(), ShapedText::default);
    out
}

fn rasterize_sdf_on_face(face: &Face, glyphs: &[GlyphID]) -> Vec<Glyph> {
    if glyphs.is_empty() {
        return Vec::new();
    }
    let codes: Vec<u16> = glyphs.iter().map(|g| g.code).collect();
    decode_batch(glyphs.iter().copied(), face.rasterize_sdf_batch(&codes))
}

fn rasterize_palette_on_face(face: &Face, requests: &[(GlyphID, u8, PaletteIndices)]) -> Vec<Glyph> {
    if requests.is_empty() {
        return Vec::new();
    }
    let codes: Vec<u16> = requests.iter().map(|(g, ..)| g.code).collect();
    let scales: Vec<u8> = requests.iter().map(|&(_, scale, _)| scale).collect();
    let palettes: Vec<u16> = if requests.iter().all(|r| r.2 == PaletteIndices::default()) {
        Vec::new()
    } else {
        requests.iter().flat_map(|&(_, _, indices)| indices.0).collect()
    };
    decode_batch(requests.iter().map(|&(id, ..)| id), face.rasterize_color_batch(&codes, &scales, &palettes))
}

fn decode_batch(ids: impl ExactSizeIterator<Item = GlyphID>, parts: Result<js_sys::Array, JsValue>) -> Vec<Glyph> {
    let parts = match parts {
        Ok(parts) => parts,
        Err(error) => {
            tracing::error!(target: log_target::GLYPH, error = %message(&error), "Batch rasterizing font face glyphs failed");
            return ids.map(|id| Glyph { id, ..Glyph::default() }).collect();
        }
    };
    let metrics = parts.get(0).unchecked_into::<js_sys::Float64Array>().to_vec();
    let bitmaps = parts.get(1).unchecked_into::<js_sys::Uint8Array>().to_vec();
    let mut bitmap_offset = 0usize;
    let mut out = Vec::with_capacity(ids.len());
    for (glyph_id, &record) in ids.zip(WireMetrics::records(&metrics)) {
        let WireMetrics { metrics, bitmap: size } = WireMetrics::decode(record);
        let channels = if metrics.paint.is_color() { 4usize } else { 1usize };
        let byte_len = (size.width as usize).saturating_mul(size.height as usize).saturating_mul(channels);
        let bitmap_end = bitmap_offset.saturating_add(byte_len);
        let bitmap = match bitmaps.get(bitmap_offset..bitmap_end) {
            Some(slice) if metrics.paint.is_color() => {
                GlyphBitmap::Color(PremultipliedImage::from_vec(size, slice.to_vec()))
            }
            Some(slice) => GlyphBitmap::Alpha(AlphaImage::from_vec(size, slice.to_vec())),
            None => GlyphBitmap::default(),
        };
        bitmap_offset = bitmap_end;
        out.push(Glyph { id: glyph_id, bitmap, metrics });
    }
    out
}
