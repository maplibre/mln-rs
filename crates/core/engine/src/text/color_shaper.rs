//! Lightweight font-face shaper and rasterizer for color fonts (`COLR`, `sbix`,
//! `CBDT`) without HarfRust.
//!
//! Used by the browser's lazy `mln_web_shaper_color` module so styles that
//! reference color icon/shield fonts do not have to download HarfRust unless
//! text actually requires complex OpenType shaping.

use skrifa::GlyphId;

use crate::text::face::Face;
use crate::text::font_face_engine::FontFaceLoadOptions;
use crate::text::glyph::{FontData, FontPalette, Glyph, GlyphFont, GlyphID, PaletteIndices};
use crate::text::{GlyphAdjust, GlyphFlags, ShapeDirection, ShapedGlyph, ShapedText};

/// A font face backed only by `skrifa` + `colr` + `rasterize` (no HarfRust).
pub struct ColorShaper {
    font: GlyphFont,
    face: Face,
}

impl ColorShaper {
    /// Opens a font face with the requested variations and `CPAL` palette.
    #[must_use]
    pub fn with_options(font: GlyphFont, mut data: FontData, options: &FontFaceLoadOptions) -> Self {
        if !options.variations.is_empty() {
            data = data.with_variations(options.variations.clone());
        }
        let face = Face::with_palette(
            data,
            f32::from(options.weight),
            options.italic,
            options.palette,
            &options.palette_overrides,
        );
        ColorShaper { font, face }
    }

    /// Opens a font face with explicit weight, italic, and `CPAL` palette.
    #[must_use]
    pub fn with_palette(
        font: GlyphFont,
        data: impl Into<FontData>,
        weight: f32,
        italic: bool,
        palette: FontPalette,
        palette_overrides: &[(u16, [u8; 4])],
    ) -> Self {
        ColorShaper { font, face: Face::with_palette(data, weight, italic, palette, palette_overrides) }
    }

    /// Whether the data parsed into a usable font with a Unicode `cmap`.
    #[must_use]
    pub fn valid(&self) -> bool {
        self.face.is_valid()
    }

    /// Whether `glyph` is a color glyph (`COLR`, `sbix`, or `CBDT`).
    #[must_use]
    pub fn is_color_glyph(&self, glyph: GlyphID) -> bool {
        self.face.is_color_glyph(glyph.code)
    }

    /// The nominal glyph ID mapped for `c`, if drawable.
    #[must_use]
    pub fn glyph_of(&self, c: char) -> Option<GlyphID> {
        Some(GlyphID::with_type(self.face.glyph_of(c)?, self.font))
    }

    /// Rasterizes `glyph` at `color_scale` (or as a 32 px/em SDF for monochrome
    /// outlines).
    #[must_use]
    pub fn atlas_glyph(&self, glyph: GlyphID, color_scale: u8) -> Glyph {
        self.palette_glyph(glyph, color_scale, PaletteIndices::default())
    }

    /// Rasterizes `glyph` with coverage planes for the requested `CPAL` palette
    /// indices.
    #[must_use]
    pub fn palette_glyph(&self, glyph: GlyphID, color_scale: u8, palette: PaletteIndices) -> Glyph {
        crate::text::rasterize::atlas_glyph(&self.face, glyph, color_scale, palette)
    }

    /// Simple left-to-right `cmap` + `hmtx` shaping without OpenType
    /// substitutions. Runs that need RTL, vertical layout, combining marks, or
    /// `GSUB`/`GPOS` shaping are upgraded to [`crate::text::Shaper`] on demand.
    pub fn shape(&self, text: &[char], _direction: ShapeDirection, _language: Option<&str>, shaped: &mut ShapedText) {
        let Some(font) = self.face.font() else {
            return;
        };
        let charmap = font.charmap();
        shaped.glyphs.reserve(text.len());
        for (idx, &ch) in text.iter().enumerate() {
            let gid = charmap.map_unicode(ch).unwrap_or(GlyphId::NOTDEF);
            let code = u16::try_from(gid.to_u32()).unwrap_or(0);
            let advance = self.face.h_advance(gid).unwrap_or(0.0);
            shaped.glyphs.push(ShapedGlyph {
                id: GlyphID::with_type(code, self.font),
                cluster: idx.min(usize::from(u16::MAX)) as u16,
                flags: GlyphFlags::NONE,
                adjust: GlyphAdjust::new(0.0, 0.0, advance),
            });
        }
    }
}
