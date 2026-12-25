// What GlyphStore shapes and rasterizes font files with: `Shaper`
// behind a trait, so that a host can load it elsewhere.
//
// Natively, and for any build with the `font-face-shaper` feature, the
// engine is `Shaper` in-process, ready at once. The browser build
// (examples/web) turns the feature off, which leaves HarfRust, skrifa and
// the glyph rasterizer out of its module, and sets an engine that loads them
// as a second wasm module the first time a style declares font faces
// (ffi/web-shaper).

use std::sync::Arc;

use crate::text::glyph::{ColorVariant, FontData, FontPalette, Glyph, GlyphBitmap, GlyphFont, GlyphID};
use crate::text::tiny_sdf::{SdfScratch, transform_raster_to_sdf_with};
use crate::text::{ShapeDirection, ShapedText};

/// Variable-font style and OpenType `CPAL` palette options passed when opening
/// a font face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFaceLoadOptions {
    pub weight: u16,
    pub italic: bool,
    pub palette: FontPalette,
    pub palette_overrides: Vec<(u16, [u8; 4])>,
}

impl Default for FontFaceLoadOptions {
    fn default() -> Self {
        FontFaceLoadOptions {
            weight: crate::text::weight::REGULAR_WEIGHT as u16,
            italic: false,
            palette: FontPalette::default(),
            palette_overrides: Vec::new(),
        }
    }
}

/// A font file loaded for shaping: what `Shaper` does for `GlyphStore`.
pub trait FontFaceShaper {
    /// Appends the glyphs of `text`, one run of one direction in logical
    /// order, in visual order, and their positions, with the forms the font
    /// draws for `language`, a BCP 47 tag (`Shaper::shape`).
    fn shape(&self, text: &[char], direction: ShapeDirection, language: Option<&str>, shaped: &mut ShapedText);

    /// The glyph the font maps `c` to, unshaped: `None` unless it has one
    /// that `rasterize` draws.
    fn glyph_of(&self, c: char) -> Option<GlyphID>;

    /// Rasterizes the glyph: its coverage at 24 px, before the SDF transform.
    fn rasterize(&self, glyph: GlyphID) -> Glyph;

    /// Returns `Some(uses_foreground)` if `glyph` is a color glyph (`COLR`,
    /// `sbix`, or `CBDT`), or `None` if it is a monochrome outline glyph.
    fn color_glyph_info(&self, _glyph: GlyphID) -> Option<bool> {
        None
    }

    /// Rasterizes a batch of color glyph requests `(glyph, variant)` into
    /// premultiplied RGBA bitmaps at each request's scale and foreground color.
    /// Any glyph that falls back to a monochrome outline is SDF-transformed so
    /// the caller can route it directly to the monochrome atlas.
    fn rasterize_color_batch(&self, requests: &[(GlyphID, ColorVariant)]) -> Vec<Glyph> {
        let mut scratch = SdfScratch::default();
        requests
            .iter()
            .map(|&(glyph_id, _)| {
                let mut glyph = self.rasterize(glyph_id);
                if let GlyphBitmap::Alpha(alpha) = &glyph.bitmap {
                    let radius = 8.0 * f64::from(glyph.metrics.texture_scale()[0]);
                    glyph.bitmap = GlyphBitmap::Alpha(transform_raster_to_sdf_with(alpha, radius, 0.25, &mut scratch));
                }
                glyph
            })
            .collect()
    }

    /// Shapes a batch of `(text, direction)` runs in `language` in one call,
    /// returning one [`ShapedText`] per run in the same order.
    fn shape_batch(&self, runs: &[(&[char], ShapeDirection)], language: Option<&str>) -> Vec<ShapedText> {
        runs.iter()
            .map(|&(text, direction)| {
                let mut shaped = ShapedText::default();
                self.shape(text, direction, language, &mut shaped);
                shaped
            })
            .collect()
    }

    /// Rasterizes a batch of glyphs and converts each monochrome coverage
    /// bitmap into a signed distance field, leaving color glyphs as RGBA,
    /// returning one [`Glyph`] per entry in the same order.
    fn rasterize_sdf_batch(&self, glyphs: &[GlyphID]) -> Vec<Glyph> {
        let mut scratch = SdfScratch::default();
        glyphs
            .iter()
            .map(|&glyph_id| {
                let mut glyph = self.rasterize(glyph_id);
                if let GlyphBitmap::Alpha(alpha) = &glyph.bitmap {
                    let radius = 8.0 * f64::from(glyph.metrics.texture_scale()[0]);
                    glyph.bitmap = GlyphBitmap::Alpha(transform_raster_to_sdf_with(alpha, radius, 0.25, &mut scratch));
                }
                glyph
            })
            .collect()
    }
}

/// Loads font files as `FontFaceShaper`s.
pub trait FontFaceEngine: Send + Sync {
    /// Gets the engine ready to `load`, if it isn't yet, and then calls
    /// `ready` with whether it is: before returning, or later from any
    /// thread. It may be called again, before or after `ready` was called.
    fn prepare(&self, ready: Box<dyn FnOnce(Result<(), String>) + Send>);

    /// Loads a font, a variable font at the OpenType `weight` and `italic`
    /// style, once `prepare` reported the engine ready: `None` when `data`
    /// isn't a font the engine can read. The shaper may keep `data` (the
    /// response's bytes) instead of copying it.
    fn load(&self, font: GlyphFont, data: FontData, weight: u16, italic: bool) -> Option<Box<dyn FontFaceShaper>>;

    /// Loads a font with style and `CPAL` palette options. Defaults to
    /// [`load`](Self::load).
    fn load_with_options(
        &self,
        font: GlyphFont,
        data: FontData,
        options: &FontFaceLoadOptions,
    ) -> Option<Box<dyn FontFaceShaper>> {
        self.load(font, data, options.weight, options.italic)
    }

    /// Whether [`load_background`](Self::load_background) can decode and open
    /// font files on a worker thread off the render thread.
    fn supports_background_load(&self) -> bool {
        false
    }

    /// Decodes and opens a font file on a worker thread. Only called when
    /// [`supports_background_load`](Self::supports_background_load) is `true`.
    fn load_background(
        &self,
        _font: GlyphFont,
        _data: FontData,
        _weight: u16,
        _italic: bool,
    ) -> Option<Arc<dyn FontFaceShaper + Send + Sync>> {
        None
    }

    /// Decodes and opens a font file on a worker thread with style and `CPAL`
    /// palette options. Defaults to [`load_background`](Self::load_background).
    fn load_background_with_options(
        &self,
        font: GlyphFont,
        data: FontData,
        options: &FontFaceLoadOptions,
    ) -> Option<Arc<dyn FontFaceShaper + Send + Sync>> {
        self.load_background(font, data, options.weight, options.italic)
    }
}

/// The engine of a renderer that wasn't given one
/// (`Renderer::set_font_face_engine`): `Shaper` with the
/// `font-face-shaper` feature, else one that loads nothing.
#[cfg(feature = "font-face-shaper")]
#[must_use]
pub fn default_engine() -> Arc<dyn FontFaceEngine> {
    Arc::new(in_process::ShaperEngine)
}

/// Without the shaper, a style's font faces load nothing until a host sets
/// an engine: their text is left out, as for a font file that fails to
/// parse.
#[cfg(not(feature = "font-face-shaper"))]
#[must_use]
pub(crate) fn default_engine() -> Arc<dyn FontFaceEngine> {
    struct NoEngine;
    impl FontFaceEngine for NoEngine {
        fn prepare(&self, ready: Box<dyn FnOnce(Result<(), String>) + Send>) {
            ready(Err("this build has no font-face shaper (mln_engine's font-face-shaper feature), \
                       and the renderer was given no engine"
                .to_owned()));
        }

        fn load(
            &self,
            _type: GlyphFont,
            _data: FontData,
            _weight: u16,
            _italic: bool,
        ) -> Option<Box<dyn FontFaceShaper>> {
            None
        }
    }
    Arc::new(NoEngine)
}

#[cfg(feature = "font-face-shaper")]
mod in_process {
    use super::{FontFaceEngine, FontFaceLoadOptions, FontFaceShaper};
    use crate::text::glyph::{ColorVariant, FontData, Glyph, GlyphBitmap, GlyphFont, GlyphID};
    use crate::text::tiny_sdf::{SdfScratch, transform_raster_to_sdf_with};
    use crate::text::{ShapeDirection, ShapedText, Shaper};

    /// `Shaper` in this thread.
    pub(super) struct ShaperEngine;

    impl FontFaceEngine for ShaperEngine {
        fn prepare(&self, ready: Box<dyn FnOnce(Result<(), String>) + Send>) {
            ready(Ok(()));
        }

        fn load(&self, font: GlyphFont, data: FontData, weight: u16, italic: bool) -> Option<Box<dyn FontFaceShaper>> {
            let shaper = Shaper::at_style(font, data, f32::from(weight), italic);
            shaper.valid().then(|| -> Box<dyn FontFaceShaper> { Box::new(shaper) })
        }

        fn load_with_options(
            &self,
            font: GlyphFont,
            data: FontData,
            options: &FontFaceLoadOptions,
        ) -> Option<Box<dyn FontFaceShaper>> {
            let shaper = Shaper::with_palette(
                font,
                data,
                f32::from(options.weight),
                options.italic,
                options.palette,
                &options.palette_overrides,
            );
            shaper.valid().then(|| -> Box<dyn FontFaceShaper> { Box::new(shaper) })
        }

        fn supports_background_load(&self) -> bool {
            true
        }

        fn load_background(
            &self,
            font: GlyphFont,
            data: FontData,
            weight: u16,
            italic: bool,
        ) -> Option<std::sync::Arc<dyn FontFaceShaper + Send + Sync>> {
            let shaper = Shaper::at_style(font, data, f32::from(weight), italic);
            shaper.valid().then(|| -> std::sync::Arc<dyn FontFaceShaper + Send + Sync> { std::sync::Arc::new(shaper) })
        }

        fn load_background_with_options(
            &self,
            font: GlyphFont,
            data: FontData,
            options: &FontFaceLoadOptions,
        ) -> Option<std::sync::Arc<dyn FontFaceShaper + Send + Sync>> {
            let shaper = Shaper::with_palette(
                font,
                data,
                f32::from(options.weight),
                options.italic,
                options.palette,
                &options.palette_overrides,
            );
            shaper.valid().then(|| -> std::sync::Arc<dyn FontFaceShaper + Send + Sync> { std::sync::Arc::new(shaper) })
        }
    }

    impl FontFaceShaper for Shaper {
        fn shape(&self, text: &[char], direction: ShapeDirection, language: Option<&str>, shaped: &mut ShapedText) {
            Shaper::shape(self, text, direction, language, shaped);
        }

        fn glyph_of(&self, c: char) -> Option<GlyphID> {
            Shaper::glyph_of(self, c)
        }

        fn rasterize(&self, glyph: GlyphID) -> Glyph {
            self.rasterize_glyph(glyph)
        }

        fn color_glyph_info(&self, glyph: GlyphID) -> Option<bool> {
            Shaper::color_glyph_info(self, glyph)
        }

        fn rasterize_color_batch(&self, requests: &[(GlyphID, ColorVariant)]) -> Vec<Glyph> {
            let mut scratch = SdfScratch::default();
            requests
                .iter()
                .map(|&(glyph_id, variant)| {
                    let mut glyph = self.rasterize_color_glyph(glyph_id, variant);
                    if let GlyphBitmap::Alpha(alpha) = &glyph.bitmap {
                        let radius = 8.0 * f64::from(glyph.metrics.texture_scale()[0]);
                        glyph.bitmap =
                            GlyphBitmap::Alpha(transform_raster_to_sdf_with(alpha, radius, 0.25, &mut scratch));
                    }
                    glyph
                })
                .collect()
        }
    }
}
