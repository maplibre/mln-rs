//! A font face that the map shapes text with and draws glyphs from.

use std::sync::{Arc, OnceLock};

use skrifa::font::glyph::bitmap::BitmapSource;
use skrifa::font::glyph::color::PaletteType;
use skrifa::{Font, GlyphId, HintOptions, ScalerFont};

use crate::text::glyph::{ColorVariant, FontData, FontPalette, Glyph, GlyphID};

/// The size glyphs are drawn and shaped at, in pixels per em.
pub(crate) const SDF_FONT_SIZE: i32 = 24;

#[derive(Clone)]
pub(crate) struct Face {
    /// The font at its weight (`weight::REGULAR_WEIGHT`, unless
    /// made at another weight), or `None` when the data
    /// holds no font this can read or the font maps no characters.
    font: Option<Font>,
    /// The hinted glyph loader at `SDF_FONT_SIZE`, made on first use.
    scaler: Arc<OnceLock<ScalerFont>>,
    /// Resolved OpenType `CPAL` palette (unpremultiplied sRGBA) after applying
    /// `FontPalette` selection and any per-index overrides. Empty if the font
    /// has no `CPAL` table.
    resolved_palette: Arc<[[u8; 4]]>,
    /// The outlines from CoreText, at the face's weight, of a system font
    /// whose outlines are in a format the map doesn't read.
    #[cfg(all(target_vendor = "apple", feature = "system-fonts"))]
    core_text_outlines: Option<crate::text::system_fonts::apple::Outlines>,
}

/// Resolves `palette` and `overrides` against `font`'s `CPAL` table into a
/// contiguous slice of unpremultiplied sRGBA `[r, g, b, a]` colors.
fn resolve_cpal_palette(font: &Font, palette: FontPalette, overrides: &[(u16, [u8; 4])]) -> Arc<[[u8; 4]]> {
    let palettes = font.palettes();
    let selected = match palette {
        FontPalette::Index(idx) => palettes.get(u32::from(idx)).or_else(|| palettes.get(0)),
        FontPalette::Light => palettes
            .iter()
            .find(|p| p.palette_type().is_some_and(|t| t.contains(PaletteType::USABLE_WITH_LIGHT_BACKGROUND)))
            .or_else(|| palettes.get(0)),
        FontPalette::Dark => palettes
            .iter()
            .find(|p| p.palette_type().is_some_and(|t| t.contains(PaletteType::USABLE_WITH_DARK_BACKGROUND)))
            .or_else(|| palettes.get(0)),
    };
    let Some(selected) = selected else {
        return Arc::from([]);
    };
    let mut colors: Vec<[u8; 4]> = selected.colors().iter().map(|c| [c.red, c.green, c.blue, c.alpha]).collect();
    for &(index, rgba) in overrides {
        if let Some(slot) = colors.get_mut(usize::from(index)) {
            *slot = rgba;
        }
    }
    Arc::from(colors)
}

impl Face {
    #[cfg(test)]
    pub(crate) fn new(font_data: impl Into<FontData>, weight: f32, italic: bool) -> Self {
        Face::with_palette(font_data, weight, italic, FontPalette::default(), &[])
    }

    /// Opens a face on `font_data` with explicit `CPAL` palette selection and
    /// per-index sRGBA color overrides.
    pub(crate) fn with_palette(
        font_data: impl Into<FontData>,
        weight: f32,
        italic: bool,
        palette: FontPalette,
        palette_overrides: &[(u16, [u8; 4])],
    ) -> Self {
        let data = crate::text::woff::to_sfnt(font_data.into()).ok();
        let font = data
            .as_ref()
            .and_then(|data| Font::new(data.shared(), data.face_index()))
            .filter(|font| font.charmap().has_unicode());
        #[cfg(all(target_vendor = "apple", feature = "system-fonts"))]
        let core_text_outlines =
            font.as_ref().zip(data.as_ref().and_then(FontData::core_text_outlines)).map(|(font, outlines)| {
                crate::text::system_fonts::apple::Outlines::new(outlines, crate::text::weight::on_axis(font, weight))
            });
        let variations = data.as_ref().map_or(&[][..], FontData::variations);
        let font = font.map(|font| crate::text::weight::with_variations(font, weight, italic, variations));
        let resolved_palette =
            font.as_ref().map_or_else(|| Arc::from([]), |font| resolve_cpal_palette(font, palette, palette_overrides));
        Face {
            font,
            scaler: Arc::default(),
            resolved_palette,
            #[cfg(all(target_vendor = "apple", feature = "system-fonts"))]
            core_text_outlines,
        }
    }

    #[must_use]
    pub(crate) fn is_valid(&self) -> bool {
        self.font.is_some()
    }

    /// The font at the face's weight, `None` when not valid.
    #[must_use]
    pub(crate) fn font(&self) -> Option<&Font> {
        self.font.as_ref()
    }

    /// Resolved `CPAL` palette colors (unpremultiplied sRGBA) with any
    /// face-level overrides applied.
    #[must_use]
    pub(crate) fn resolved_palette(&self) -> &[[u8; 4]] {
        &self.resolved_palette
    }

    /// The hinted glyph loader of a valid face: the font's own hinting, or
    /// the autohinter for a font that has none.
    pub(crate) fn scaler(&self) -> Option<&ScalerFont> {
        let font = self.font.as_ref()?;
        Some(
            self.scaler
                .get_or_init(|| ScalerFont::hinted(font.clone(), SDF_FONT_SIZE as f32, HintOptions::auto_fallback())),
        )
    }

    /// Returns `Some(uses_foreground)` if `index` is a color glyph (`COLRv0`,
    /// `COLRv1`, `sbix`, or `CBDT`/`CBLC`), or `None` for a monochrome glyph.
    #[must_use]
    pub(crate) fn color_glyph_info(&self, index: u16) -> Option<bool> {
        let font = self.font()?;
        let id = GlyphId::new(u32::from(index));
        if !self.resolved_palette.is_empty()
            && let Some(color_glyph) = font.color_glyphs().get(id)
        {
            return Some(crate::text::colr::uses_foreground(&color_glyph));
        }
        let strikes = font.bitmap_strikes();
        if matches!(strikes.source(), Some(BitmapSource::Sbix | BitmapSource::Cbdt))
            && let Some(bitmap) = strikes.select_bitmap(id, None)
            && crate::text::colr::supports_bitmap_pixels(bitmap.pixels())
        {
            return Some(false);
        }
        None
    }

    /// The index of the glyph the font maps `c` to, if the map can draw it:
    /// a glyph other than `.notdef`, whose index fits a glyph ID and whose
    /// color paint graph, color bitmap strike, or outline the map reads, or
    /// CoreText draws.
    pub(crate) fn glyph_of(&self, c: char) -> Option<u16> {
        let glyph = self.font()?.charmap().map_unicode(c)?;
        let index = u16::try_from(glyph.to_u32()).ok().filter(|&index| index != 0)?;
        if self.color_glyph_info(index).is_some() {
            return Some(index);
        }
        #[cfg(all(target_vendor = "apple", feature = "system-fonts"))]
        if let Some(outlines) = &self.core_text_outlines {
            return outlines.has_glyph(index).then_some(index);
        }
        self.scaler()?.outline(GlyphId::new(u32::from(index)))?;
        Some(index)
    }

    /// The outlines from CoreText, if the face's outlines come from there.
    #[cfg(all(target_vendor = "apple", feature = "system-fonts"))]
    pub(crate) fn core_text_outlines(&self) -> Option<&crate::text::system_fonts::apple::Outlines> {
        self.core_text_outlines.as_ref()
    }

    #[must_use]
    pub(crate) fn rasterize_glyph(&self, glyph: GlyphID) -> Glyph {
        crate::text::rasterize::rasterize_glyph_with_variant(self, glyph, ColorVariant::default())
    }

    #[must_use]
    pub(crate) fn rasterize_color_glyph(&self, glyph: GlyphID, variant: ColorVariant) -> Glyph {
        crate::text::rasterize::rasterize_glyph_with_variant(self, glyph, variant)
    }
}

/// A font file, opened to find which characters the map can draw from it.
#[cfg(all(feature = "system-fonts", not(target_family = "wasm")))]
#[derive(Clone)]
pub(crate) struct FontFile {
    face: Face,
}

#[cfg(all(feature = "system-fonts", not(target_family = "wasm")))]
impl FontFile {
    /// The font in `data`, as a font face reads it: `None` when it isn't a
    /// font the map can draw.
    #[must_use]
    pub(crate) fn new(data: FontData) -> Option<Self> {
        // Which characters a font draws doesn't depend on its weight or style.
        let face = Face::with_palette(data, crate::text::weight::REGULAR_WEIGHT, false, FontPalette::default(), &[]);
        face.is_valid().then_some(FontFile { face })
    }

    /// Whether the map can draw `c` from the font: the font maps it to a
    /// glyph whose outline the map reads, or CoreText draws. A font whose
    /// outlines are in a format neither reads has none.
    #[must_use]
    pub(crate) fn has_char(&self, c: char) -> bool {
        self.face.glyph_of(c).is_some()
    }
}

#[cfg(all(feature = "system-fonts", not(target_family = "wasm")))]
impl std::fmt::Debug for FontFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontFile").finish_non_exhaustive()
    }
}
