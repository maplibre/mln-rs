use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;
use std::sync::Arc;

use mln_style::bitmap::{AlphaImage, PremultipliedImage};
use mln_style::collections::VecMap;
use mln_style::size::Size;
use parking_lot::Mutex;

use crate::text::atlas::RectU16;
use crate::text::font_stack::FontStack;
use crate::text::tagged_string::FontStackHash;

/// Where a glyph comes from: glyph PBFs, or a font file that shapes text,
/// numbered at runtime (`face_type`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default, mln_wire::Wire)]
pub enum GlyphFont {
    #[default]
    FontPBF,
    Face(NonZeroU16),
}

impl GlyphFont {
    /// Text whose fonts the device chooses per character
    /// ([`FontFace::system`]): the glyph store has the renderer's
    /// [`FontChooser`](crate::text::local_fonts::FontChooser) choose a face for
    /// each piece, and its glyphs take those faces' fonts. No glyph has this
    /// font, and no face its number. A constant rather than a variant, so
    /// that a font stays a `u16`.
    pub const SYSTEM: GlyphFont = GlyphFont::Face(NonZeroU16::MAX);

    /// The font file numbered `id`.
    #[must_use]
    pub const fn face(id: NonZeroU16) -> Self {
        GlyphFont::Face(id)
    }

    /// The font's number as stored in a glyph ID's upper half: 0 for
    /// `FontPBF`.
    #[must_use]
    pub const fn id(self) -> u16 {
        match self {
            GlyphFont::FontPBF => 0,
            GlyphFont::Face(id) => id.get(),
        }
    }
}

/// The glyphs in a glyph PBF range, and the ranges of a font stack: all of
/// them, and those that aren't entirely ideographs, which are drawn locally.
#[cfg(any(test, has_cache_database))]
pub(crate) const GLYPHS_PER_GLYPH_RANGE: u32 = 256;
#[cfg(any(test, has_cache_database))]
pub(crate) const GLYPH_RANGES_PER_FONT_STACK: u32 = 256;
#[cfg(any(test, has_cache_database))]
pub(crate) const NON_IDEOGRAPH_GLYPH_RANGES_PER_FONT_STACK: u32 = 97;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct GlyphRange {
    pub first: u16,
    pub second: u16,
    pub font: GlyphFont,
}

impl GlyphRange {
    /// The range `first..=second` of `font`.
    #[must_use]
    pub fn new(first: u16, second: u16, font: GlyphFont) -> Self {
        GlyphRange { first, second, font }
    }
}

impl PartialOrd for GlyphRange {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for GlyphRange {
    /// Orders by first, then second, then type.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.first, self.second, self.font).cmp(&(other.first, other.second, other.font))
    }
}

/// A glyph: `code` (a BMP character in glyph PBFs, or a font's glyph index)
/// and `type`. Glyphs order by `hash`, the two as one `u32`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, mln_wire::Wire)]
pub struct GlyphID {
    pub code: u16,
    pub(crate) font: GlyphFont,
}

impl GlyphID {
    /// The glyph PBF glyph with `code`, a BMP code point.
    #[must_use]
    pub const fn new(code: u16) -> Self {
        GlyphID { code, font: GlyphFont::FontPBF }
    }

    /// The glyph PBF glyph of `c`. Glyph PBFs only cover the BMP, so a
    /// character beyond it has none.
    #[must_use]
    pub fn from_char(c: char) -> Option<Self> {
        pbf_code(c).map(GlyphID::from)
    }

    /// The character that a glyph PBF glyph stands for; `None` for a
    /// surrogate code.
    #[must_use]
    pub(crate) fn char(self) -> Option<char> {
        char::from_u32(u32::from(self.code))
    }

    #[must_use]
    pub fn with_type(index: u16, font: GlyphFont) -> Self {
        GlyphID { code: index, font }
    }

    /// The type in the high 16 bits and the code in the low ones.
    #[must_use]
    pub(crate) fn hash(self) -> u32 {
        (u32::from(self.font.id()) << 16) | u32::from(self.code)
    }
}

impl PartialOrd for GlyphID {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for GlyphID {
    /// Compares `hash`.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.hash().cmp(&other.hash())
    }
}

impl From<u16> for GlyphID {
    fn from(code: u16) -> Self {
        GlyphID::new(code)
    }
}

/// The code of `c`'s glyph in glyph PBFs, which only cover the BMP.
#[must_use]
pub(crate) fn pbf_code(c: char) -> Option<u16> {
    u16::try_from(u32::from(c)).ok()
}

pub(crate) type GlyphIDs = BTreeSet<GlyphID>;

/// The 256-glyph range that contains `glyph`. Only works for the BMP.
#[must_use]
pub fn glyph_range(glyph: GlyphID) -> GlyphRange {
    let start = glyph.code & 0xff00;
    GlyphRange::new(start, start | 0xff, glyph.font)
}

/// Per-request rasterization parameters for a color glyph (`COLRv0`, `COLRv1`,
/// or bitmap color tables), keyed alongside [`GlyphID`] so one tile can draw
/// the same color glyph at different display sizes or `0xFFFF` foreground
/// colors without duplicating monochrome glyphs.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, mln_wire::Wire)]
pub struct ColorVariant {
    /// Target rasterization scale relative to `SDF_FONT_SIZE` (24 px/em),
    /// bucketed to power-of-2 multipliers (`1, 2, 4, 8` -> `24, 48, 96, 192`
    /// px/em).
    pub scale: u8,
    /// Unpremultiplied sRGBA `[r, g, b, a]` for OpenType `CPAL` sentinel
    /// `0xFFFF`, or `None` for foreground-independent color glyphs (so an
    /// explicit opaque-black `Some([0, 0, 0, 255])` never collides with a
    /// foreground-independent key).
    pub foreground: Option<[u8; 4]>,
}

impl ColorVariant {
    /// Default `0xFFFF` foreground color (opaque black) when a variant has no
    /// explicit foreground color.
    pub const DEFAULT_FOREGROUND: [u8; 4] = [0, 0, 0, 255];

    /// Creates a foreground-tinted variant with an explicit `0xFFFF` sRGBA
    /// color.
    #[must_use]
    pub const fn new(scale: u8, foreground: [u8; 4]) -> Self {
        ColorVariant { scale: if scale == 0 { 1 } else { scale }, foreground: Some(foreground) }
    }

    /// Creates a foreground-independent variant for glyphs that do not
    /// reference `0xFFFF`.
    #[must_use]
    pub const fn scaled(scale: u8) -> Self {
        ColorVariant { scale: if scale == 0 { 1 } else { scale }, foreground: None }
    }

    /// Quantizes a target physical em size (in screen pixels:
    /// `text_size * section_scale * pixel_ratio`) into a power-of-2 scale
    /// multiplier (`1, 2, 4, 8`) relative to `ONE_EM` (`24 px`).
    #[must_use]
    pub fn scale_bucket(physical_em_px: f32) -> u8 {
        let ratio = physical_em_px / 24.0;
        if ratio <= 1.0 {
            1
        } else if ratio <= 2.0 {
            2
        } else if ratio <= 4.0 {
            4
        } else {
            8
        }
    }

    /// Creates a variant from a target physical scale bucket and straight
    /// [`mln_style::color::Color`].
    #[must_use]
    pub fn from_color(scale: u8, color: mln_style::color::Color) -> Self {
        ColorVariant::new(scale, mln_style::font_face::color_to_srgba8(color))
    }

    /// Returns this variant with no foreground color (`foreground: None`), used
    /// for glyphs that do not reference `0xFFFF`.
    #[must_use]
    pub const fn without_foreground(self) -> Self {
        ColorVariant { scale: self.scale, foreground: None }
    }

    /// Unpremultiplied sRGBA bytes to use for `0xFFFF` painting.
    #[must_use]
    pub const fn foreground_rgba(self) -> [u8; 4] {
        match self.foreground {
            Some(rgba) => rgba,
            None => Self::DEFAULT_FOREGROUND,
        }
    }
}

impl Default for ColorVariant {
    fn default() -> Self {
        ColorVariant { scale: 2, foreground: None }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, mln_wire::Wire)]
pub struct GlyphMetrics {
    pub width: u32,
    pub height: u32,
    pub left: f32,
    pub top: f32,
    pub advance: u32,
    /// Horizontal and vertical ratios of bitmap texels to logical 24 px/em
    /// glyph units (`[1.0, 1.0]` for standard 24 px SDF glyphs, `[2.0, 2.0]`
    /// for 48 px local glyphs, `[s, s]` for demand-scaled `COLR` glyphs, or
    /// `[ppem_x / 24.0, ppem_y / 24.0]` for bitmap color strikes).
    pub texture_scale: [f32; 2],
    /// True when the glyph is a premultiplied RGBA color glyph packed into
    /// the tile's RGBA image atlas rather than an SDF glyph in the alpha atlas.
    pub is_color: bool,
}

impl Default for GlyphMetrics {
    fn default() -> Self {
        GlyphMetrics {
            width: 0,
            height: 0,
            left: 0.0,
            top: 0.0,
            advance: 0,
            texture_scale: [1.0, 1.0],
            is_color: false,
        }
    }
}

impl GlyphMetrics {
    /// Positive `[x, y]` texture scale factors, defaulting each axis to `1.0`
    /// if unset or invalid.
    #[must_use]
    pub fn texture_scale(&self) -> [f32; 2] {
        let [sx, sy] = self.texture_scale;
        [if sx.is_finite() && sx > 0.0 { sx } else { 1.0 }, if sy.is_finite() && sy > 0.0 { sy } else { 1.0 }]
    }
}

/// A glyph's pixel data: a single-channel coverage or SDF bitmap, or a
/// premultiplied RGBA color bitmap.
#[derive(Clone, PartialEq, Debug, mln_wire::Wire)]
pub enum GlyphBitmap {
    /// Coverage before SDF conversion, or a signed distance field with border
    /// (`Glyph::BORDER_SIZE`).
    Alpha(AlphaImage),
    /// Premultiplied RGBA pixels of a color glyph (`COLRv0`/`COLRv1`).
    Color(PremultipliedImage),
}

impl Default for GlyphBitmap {
    fn default() -> Self {
        GlyphBitmap::Alpha(AlphaImage::default())
    }
}

impl GlyphBitmap {
    #[must_use]
    pub fn valid(&self) -> bool {
        match self {
            GlyphBitmap::Alpha(image) => image.valid(),
            GlyphBitmap::Color(image) => image.valid(),
        }
    }

    #[must_use]
    pub fn size(&self) -> Size {
        match self {
            GlyphBitmap::Alpha(image) => image.size,
            GlyphBitmap::Color(image) => image.size,
        }
    }

    #[must_use]
    pub fn data(&self) -> &[u8] {
        match self {
            GlyphBitmap::Alpha(image) => &image.data,
            GlyphBitmap::Color(image) => &image.data,
        }
    }

    #[must_use]
    pub fn is_color(&self) -> bool {
        matches!(self, GlyphBitmap::Color(_))
    }

    #[must_use]
    pub fn as_alpha(&self) -> Option<&AlphaImage> {
        match self {
            GlyphBitmap::Alpha(image) => Some(image),
            GlyphBitmap::Color(_) => None,
        }
    }

    #[must_use]
    pub fn as_color(&self) -> Option<&PremultipliedImage> {
        match self {
            GlyphBitmap::Alpha(_) => None,
            GlyphBitmap::Color(image) => Some(image),
        }
    }
}

/// A glyph's bitmap and metrics.
#[derive(Clone, PartialEq, Debug, Default, mln_wire::Wire)]
pub struct Glyph {
    pub id: GlyphID,
    /// A signed distance field of the glyph with a border (`BORDER_SIZE`), or
    /// premultiplied RGBA pixels for a color glyph.
    pub bitmap: GlyphBitmap,
    pub metrics: GlyphMetrics,
}

impl Glyph {
    /// Largest width or height of a monochrome glyph in pixels, excluding the
    /// SDF border.
    pub(crate) const MAX_DIMENSION: u32 = 255;

    /// Largest width or height of a color glyph bitmap in pixels.
    #[cfg(feature = "font-face-shaper")]
    pub(crate) const MAX_COLOR_DIMENSION: u32 = 512;

    /// The SDF border around each glyph bitmap. We're using this value
    /// throughout the Mapbox GL ecosystem. If this is different, the glyphs
    /// also need to be reencoded.
    pub(crate) const BORDER_SIZE: u8 = 3;
}

pub(crate) type Glyphs = BTreeMap<GlyphID, Option<Arc<Glyph>>>;
pub type GlyphMap = VecMap<FontStackHash, Glyphs>;

pub(crate) type ColorGlyphs = BTreeMap<(GlyphID, ColorVariant), Arc<Glyph>>;
pub type ColorGlyphMap = VecMap<FontStackHash, ColorGlyphs>;

/// What a [`PositionedGlyph`] draws.
#[derive(Clone, Debug, PartialEq)]
pub enum PositionedContent {
    Glyph(GlyphID),
    /// An inline image, by its ID.
    Image(String),
}

/// A glyph or an inline image of a shaped label, placed relative to the
/// label's anchor, in pixels at a font size of `ONE_EM`.
#[derive(Clone, Debug, PartialEq)]
pub struct PositionedGlyph {
    pub content: PositionedContent,
    pub x: f32,
    pub y: f32,
    /// Whether the glyph stands upright in a vertical line rather than
    /// turning with it.
    pub vertical: bool,
    pub scale: f32,
    /// Where the glyph or image is in its atlas.
    pub rect: RectU16,
    pub metrics: GlyphMetrics,
    /// The index of the glyph's section in its `TaggedString`.
    pub section_index: usize,
    /// Whether this glyph resolved to a `0xFFFF` foreground-dependent color
    /// glyph whose atlas rectangle depends on the drawing layer's `text-color`.
    pub uses_foreground: bool,
}

/// A line of a shaped label.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PositionedLine {
    pub glyphs: Vec<PositionedGlyph>,
    /// How far the line's content reaches below a line of `ONE_EM` glyphs:
    /// its largest section's growth beyond one em, or an inline image's.
    pub line_offset: f32,
}

/// A box around a label's anchor: its edges' offsets from the anchor, with y
/// down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Bounds {
    #[must_use]
    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    #[must_use]
    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }
}

/// A label's text, broken into lines and placed glyph by glyph.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shaping {
    pub lines: Vec<PositionedLine>,
    /// The box the text takes, moved by the layout's offset.
    pub bounds: Bounds,
    /// Whether a glyph stands upright, as in vertical text.
    pub verticalizable: bool,
    /// Whether the text holds an inline image or color glyph.
    pub icons_in_text: bool,
    /// Whether the text holds an RGBA color glyph (requiring linear texture
    /// filtering).
    pub color_glyphs_in_text: bool,
    /// Whether the text holds a `COLR` `0xFFFF` foreground-tinted color glyph
    /// whose bitmap depends on the layer's `text-color`.
    pub uses_foreground_color_glyphs: bool,
}

impl Shaping {
    /// The y of a label's first line before alignment moves it, which suits
    /// glyph PBFs' metrics. It belongs in the font's metadata.
    pub const Y_OFFSET: f32 = -17.0;

    /// Whether no line has a glyph.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|line| line.glyphs.is_empty())
    }
}

pub(crate) use mln_style::font_face::FontFaceRange;
pub use mln_style::font_face::FontPalette;

/// The bytes of a font file that an app already holds, such as a
/// memory-mapped file, shared without a copy, and which of its faces to use.
/// A font face's file can be TrueType or OpenType, a collection of them, WOFF
/// or WOFF2.
#[derive(Clone)]
pub struct FontData {
    bytes: Arc<dyn AsRef<[u8]> + Send + Sync>,
    face_index: u32,
    /// Variation coordinates supplied by the platform's font configuration,
    /// applied instead of clamping a CSS weight onto `wght` when they set
    /// `wght`.
    #[cfg(feature = "font-face-shaper")]
    variations: Vec<crate::text::weight::Variation>,
    /// The CoreText font that draws the glyph outlines, for a system font
    /// whose outlines are in a format the map doesn't read.
    #[cfg(all(target_vendor = "apple", feature = "system-fonts"))]
    core_text_outlines: Option<crate::text::system_fonts::apple::Font>,
}

impl FontData {
    /// The file's first face.
    pub(crate) fn new(bytes: Arc<dyn AsRef<[u8]> + Send + Sync>) -> Self {
        FontData {
            bytes,
            face_index: 0,
            #[cfg(feature = "font-face-shaper")]
            variations: Vec::new(),
            #[cfg(all(target_vendor = "apple", feature = "system-fonts"))]
            core_text_outlines: None,
        }
    }

    /// The font, with explicit variation coordinates from the platform.
    #[cfg(feature = "font-face-shaper")]
    #[must_use]
    pub(crate) fn with_variations(self, variations: Vec<crate::text::weight::Variation>) -> Self {
        FontData { variations, ..self }
    }

    /// Explicit variation coordinates from the platform, if any.
    #[cfg(feature = "font-face-shaper")]
    pub(crate) fn variations(&self) -> &[crate::text::weight::Variation] {
        &self.variations
    }

    /// The font, with its glyph outlines drawn by CoreText's `font` rather
    /// than read from its bytes.
    #[cfg(all(target_vendor = "apple", feature = "system-fonts"))]
    #[must_use]
    pub(crate) fn with_core_text_outlines(self, font: crate::text::system_fonts::apple::Font) -> Self {
        FontData { core_text_outlines: Some(font), ..self }
    }

    /// The CoreText font that draws the glyph outlines, if not the bytes.
    #[cfg(all(target_vendor = "apple", feature = "system-fonts"))]
    pub(crate) fn core_text_outlines(&self) -> Option<&crate::text::system_fonts::apple::Font> {
        self.core_text_outlines.as_ref()
    }

    /// Face `index` of a collection, rather than its first.
    #[must_use]
    pub fn with_face_index(self, index: u32) -> Self {
        FontData { face_index: index, ..self }
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        (*self.bytes).as_ref()
    }

    /// Which face of a collection to use: 0 for a file of one face.
    #[must_use]
    pub fn face_index(&self) -> u32 {
        self.face_index
    }

    /// The same bytes, for readers that take any shared bytes.
    #[must_use]
    #[cfg(feature = "font-face-shaper")]
    pub(crate) fn shared(&self) -> Arc<dyn AsRef<[u8]> + Send + Sync> {
        Arc::clone(&self.bytes)
    }
}

impl Default for FontData {
    fn default() -> Self {
        FontData::from(Vec::new())
    }
}

impl From<Vec<u8>> for FontData {
    fn from(bytes: Vec<u8>) -> Self {
        FontData::new(Arc::new(bytes))
    }
}

impl From<Arc<Vec<u8>>> for FontData {
    fn from(bytes: Arc<Vec<u8>>) -> Self {
        FontData::new(bytes)
    }
}

impl std::fmt::Debug for FontData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Not the bytes: they may load on first access.
        f.debug_struct("FontData").field("face_index", &self.face_index).finish_non_exhaustive()
    }
}

/// Equal when both share the same bytes and use the same face and variations.
impl PartialEq for FontData {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(feature = "font-face-shaper")]
        let variations_eq = self.variations == other.variations;
        #[cfg(not(feature = "font-face-shaper"))]
        let variations_eq = true;
        Arc::ptr_eq(&self.bytes, &other.bytes) && self.face_index == other.face_index && variations_eq
    }
}

/// A font file that draws a font's characters in `ranges`, from a style's
/// `font-faces` or an app's fallback faces. A face without a name is a
/// fallback, which every font stack uses after the faces that name one of
/// its fonts: in a style with glyph PBFs, for the text they can't shape; or
/// one of the device's fonts ([`FontFace::device`]), which has no ranges.
#[derive(Clone, Debug, PartialEq, mln_wire::Wire)]
pub struct FontFace {
    /// The type of the face's glyphs.
    pub font: GlyphFont,
    /// The `text-font` name it draws, or "" for a fallback.
    pub name: String,
    pub(crate) url: String,
    /// The code points it draws, first and last.
    pub ranges: Vec<FontFaceRange>,
    /// The font file itself, which the map then uses instead of fetching
    /// `url`. Left out of the faces that workers get, which don't read
    /// font files.
    #[wire(skip)]
    pub(crate) data: Option<FontData>,
    /// The OpenType weight a variable font loads at: regular (400) unless
    /// made at another. Left out of the faces that workers get, like `data`.
    #[wire(skip, default = "regular_weight")]
    pub(crate) weight: u16,
    /// Whether a variable font loads at its italic instance. Left out of the
    /// faces that workers get, like `data`.
    #[wire(skip)]
    pub(crate) italic: bool,
    /// Which `CPAL` palette to use for color glyphs. Left out of the faces
    /// that workers get, like `data`.
    #[wire(skip)]
    pub(crate) palette: FontPalette,
    /// Per-index `CPAL` overrides in unpremultiplied sRGBA `[r, g, b, a]`,
    /// sorted by palette entry index. Left out of the faces that workers get.
    #[wire(skip)]
    pub(crate) palette_overrides: Vec<(u16, [u8; 4])>,
}

/// [`REGULAR_WEIGHT`](crate::text::weight::REGULAR_WEIGHT) as an OpenType weight.
fn regular_weight() -> u16 {
    crate::text::weight::REGULAR_WEIGHT as u16
}

impl FontFace {
    /// Uses the font file at `url` for the characters in `ranges`.
    /// Only applies to labels whose `text-font` includes `name`.
    #[must_use]
    pub fn new(name: &str, url: &str, ranges: Vec<FontFaceRange>) -> Self {
        FontFace::with_type(face_type(url, name, &ranges), name, url, ranges)
    }

    /// Like [`new`](Self::new), but works as a fallback for any `text-font`.
    #[must_use]
    pub fn fallback(url: &str, ranges: Vec<FontFaceRange>) -> Self {
        FontFace::new("", url, ranges)
    }

    fn with_type(font: GlyphFont, name: &str, url: &str, ranges: Vec<FontFaceRange>) -> Self {
        FontFace {
            font,
            name: name.to_owned(),
            url: url.to_owned(),
            ranges,
            data: None,
            weight: regular_weight(),
            italic: false,
            palette: FontPalette::default(),
            palette_overrides: Vec::new(),
        }
    }

    /// Selects the OpenType `CPAL` palette used to render color glyphs.
    #[must_use]
    pub fn with_palette(mut self, palette: FontPalette) -> Self {
        self.palette = palette;
        self.refresh_font_type();
        self
    }

    /// Applies per-index `CPAL` color overrides on top of the selected palette.
    #[must_use]
    pub fn with_palette_overrides(mut self, overrides: Vec<(u16, mln_style::color::Color)>) -> Self {
        let mut srgba: Vec<(u16, [u8; 4])> =
            overrides.into_iter().map(|(idx, color)| (idx, mln_style::font_face::color_to_srgba8(color))).collect();
        srgba.sort_by_key(|&(idx, _)| idx);
        let mut deduped: Vec<(u16, [u8; 4])> = Vec::with_capacity(srgba.len());
        for entry in srgba {
            if let Some(last) = deduped.last_mut()
                && last.0 == entry.0
            {
                last.1 = entry.1;
            } else {
                deduped.push(entry);
            }
        }
        self.palette_overrides = deduped;
        self.refresh_font_type();
        self
    }

    fn with_palette_overrides_srgba(mut self, overrides: Vec<(u16, [u8; 4])>) -> Self {
        self.palette_overrides = overrides;
        self.refresh_font_type();
        self
    }

    fn refresh_font_type(&mut self) {
        if self.font != GlyphFont::FontPBF && self.font != GlyphFont::SYSTEM {
            self.font =
                face_type_with_palette(&self.url, &self.name, &self.ranges, self.palette, &self.palette_overrides);
        }
    }

    /// The device's fonts, as a fallback face: in a style with glyph PBFs,
    /// for the text in `ranges` that PBFs can't shape; in a style without, for
    /// all the text the style's own faces don't draw. For each character, the
    /// glyph store has the renderer's
    /// [`FontChooser`](crate::text::local_fonts::FontChooser) choose the face
    /// that draws it.
    #[must_use]
    pub fn system(ranges: Vec<FontFaceRange>) -> Self {
        FontFace::with_type(GlyphFont::SYSTEM, "", "", ranges)
    }

    /// One of the device's fonts, which a
    /// [`FontChooser`](crate::text::local_fonts::FontChooser) chose, at the
    /// OpenType `weight` and `italic` style its label's font name asks for. It
    /// has no name and no ranges, holds its font file, and `url` only names it
    /// (`file:///path#index`, or `font://PostScriptName` for a CoreText
    /// font). The same url, weight and style get the same type for the life of
    /// the process.
    #[must_use]
    pub fn device(url: &str, weight: u16, italic: bool, data: FontData) -> Self {
        let style = if italic { "i" } else { "" };
        let font = face_type(&format!("{url}@{weight}{style}"), "", &[]);
        FontFace { weight, italic, ..FontFace::with_type(font, "", url, Vec::new()).with_data(data) }
    }

    /// Uses `data` as the font file instead of downloading it.
    ///
    /// The URL is still used to tell fonts apart, so give each font its own.
    #[must_use]
    pub fn with_data(mut self, data: FontData) -> Self {
        self.data = Some(data);
        self
    }
}

/// A style's face, or an app's fallback face without a name, with its glyph
/// type.
impl From<&mln_style::font_face::FontFace> for FontFace {
    fn from(face: &mln_style::font_face::FontFace) -> Self {
        let mut out = FontFace::new(&face.name, &face.url, face.ranges.clone());
        if face.palette != FontPalette::default() {
            out = out.with_palette(face.palette);
        }
        if !face.palette_overrides.is_empty() {
            out = out.with_palette_overrides_srgba(face.palette_overrides.clone());
        }
        out
    }
}

impl mln_style::font_face::FontCoverage for FontFace {
    fn covers(&self, c: char) -> bool {
        mln_style::font_face::ranges_cover(&self.ranges, c)
    }
}

pub type FontFaces = Vec<FontFace>;

/// Whether `a` and `b` are equal faces: the same list, or one that has the
/// same faces, as a style that loads again makes.
#[must_use]
pub(crate) fn same_font_faces(a: Option<&Arc<FontFaces>>, b: Option<&Arc<FontFaces>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
        (None, None) => true,
        _ => false,
    }
}

/// The faces that a map draws a style's text with: the style's own
/// `font-faces`, then `fallback`, the app's. `None` when the style has no
/// `font-faces` and the app no fallback faces.
#[must_use]
pub(crate) fn style_font_faces(
    style: Option<&mln_style::font_face::FontFaces>,
    fallback: Option<&FontFaces>,
) -> Option<Arc<FontFaces>> {
    let fallback = fallback.filter(|faces| !faces.is_empty());
    if style.is_none() && fallback.is_none() {
        return None;
    }
    let style = style.into_iter().flatten().map(FontFace::from);
    Some(Arc::new(style.chain(fallback.into_iter().flatten().cloned()).collect()))
}

/// How a font face shapes a text: along a horizontal line, in the
/// direction its characters run, or upright down a vertical line, with the
/// font's vertical forms.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default, mln_wire::Wire)]
pub enum TextOrientation {
    #[default]
    Horizontal,
    Upright,
}

/// The texts that each font face of each font stack shapes, in each
/// orientation, along with the requested [`ColorVariant`]s for any color
/// glyphs those strings produce.
pub(crate) type ShapeRequests =
    VecMap<FontStack, VecMap<(GlyphFont, TextOrientation), BTreeMap<Vec<char>, BTreeSet<ColorVariant>>>>;

/// Each font-face text of each font stack, shaped by its face in its
/// orientation: what `ShapeRequests` resolve to.
pub type ShapeResults =
    VecMap<FontStack, VecMap<(GlyphFont, TextOrientation), BTreeMap<Vec<char>, Arc<crate::text::ShapedText>>>>;

/// Color variants requested for PBF/fallback glyphs of one font stack.
///
/// Most tiles use a single variant per font stack (`Uniform`), avoiding
/// duplicate glyph ID sets and per-glyph allocations. When multiple variants
/// appear on one stack (e.g. data-driven `text-color` or `text-size`), it
/// upgrades to `PerVariant` so unrelated labels do not cross-contaminate.
#[derive(Clone, Debug, PartialEq, mln_wire::Wire)]
pub enum StackColorVariants {
    Uniform(ColorVariant),
    PerVariant(BTreeMap<ColorVariant, GlyphIDs>),
}

impl StackColorVariants {
    /// Calls `f` for each requested [`ColorVariant`] of `id`, or for
    /// [`ColorVariant::default()`] if `id` has no recorded variant.
    pub fn for_each_variant(&self, id: GlyphID, mut f: impl FnMut(ColorVariant)) {
        match self {
            StackColorVariants::Uniform(v) => f(*v),
            StackColorVariants::PerVariant(map) => {
                let mut any = false;
                for (&v, ids) in map {
                    if ids.contains(&id) {
                        f(v);
                        any = true;
                    }
                }
                if !any {
                    f(ColorVariant::default());
                }
            }
        }
    }

    /// Whether `pred` holds for every requested [`ColorVariant`] of `id`.
    #[must_use]
    pub fn all_variants(&self, id: GlyphID, mut pred: impl FnMut(ColorVariant) -> bool) -> bool {
        match self {
            StackColorVariants::Uniform(v) => pred(*v),
            StackColorVariants::PerVariant(map) => {
                let mut any = false;
                for (&v, ids) in map {
                    if ids.contains(&id) {
                        any = true;
                        if !pred(v) {
                            return false;
                        }
                    }
                }
                any || pred(ColorVariant::default())
            }
        }
    }
}

/// The glyphs and the shapings of text that a layout asks for: the
/// glyphs of each font stack, by id, the texts each font face of each
/// font stack shapes, and the per-glyph color variants used by PBF/local
/// fallback text.
#[derive(Clone, Debug, Default, PartialEq, mln_wire::Wire)]
pub struct GlyphDependencies {
    pub glyphs: VecMap<FontStack, GlyphIDs>,
    pub shapes: ShapeRequests,
    pub glyph_variants: VecMap<FontStack, StackColorVariants>,
    /// Whether any layer contributing text dependencies evaluates `text-color`
    /// with a `feature-state` expression for text without a section override.
    pub has_feature_state_foreground: bool,
}

impl GlyphDependencies {
    /// Records PBF glyph IDs for `font_stack` along with their primary
    /// `variant` and any `extra_variants` (from non-leader layers in a shared
    /// bucket). Keeps the representation [`StackColorVariants::Uniform`] with
    /// zero duplicate glyph IDs while every glyph on the stack shares one
    /// variant.
    pub fn record_pbf_glyphs(
        &mut self,
        font_stack: &[String],
        variant: ColorVariant,
        extra_variants: &[ColorVariant],
        gids: impl IntoIterator<Item = GlyphID>,
    ) {
        let glyphs = self.glyphs.get_or_insert_with(font_stack, Default::default);
        let uniform_only = extra_variants.is_empty();
        let stay_uniform = uniform_only
            && match self.glyph_variants.get(font_stack) {
                None => true,
                Some(StackColorVariants::Uniform(v)) => *v == variant,
                Some(StackColorVariants::PerVariant(_)) => false,
            };
        if stay_uniform {
            glyphs.extend(gids);
            if self.glyph_variants.get(font_stack).is_none() {
                self.glyph_variants.insert(font_stack.to_vec(), StackColorVariants::Uniform(variant));
            }
            return;
        }
        let per_variant = match self.glyph_variants.get_mut(font_stack) {
            Some(StackColorVariants::PerVariant(map)) => map,
            slot => {
                let mut map = BTreeMap::new();
                if let Some(StackColorVariants::Uniform(prev)) = slot {
                    map.insert(*prev, glyphs.clone());
                }
                self.glyph_variants.insert(font_stack.to_vec(), StackColorVariants::PerVariant(map));
                let Some(StackColorVariants::PerVariant(map)) = self.glyph_variants.get_mut(font_stack) else {
                    return;
                };
                map
            }
        };
        for gid in gids {
            glyphs.insert(gid);
            per_variant.entry(variant).or_default().insert(gid);
            for &extra in extra_variants {
                per_variant.entry(extra).or_default().insert(gid);
            }
        }
    }
}

/// Where a glyph is in an atlas, and its metrics. A glyph without a bitmap
/// (a space, say) has an empty `rect`.
#[derive(Clone, Copy, Debug, Default, PartialEq, mln_wire::Wire)]
pub struct GlyphPosition {
    pub rect: RectU16,
    pub metrics: GlyphMetrics,
}

/// The monochrome glyphs of a layout's font stacks: `None` for one that no
/// font has, or whose range failed to load.
pub type MonochromeGlyphPositions = VecMap<FontStackHash, BTreeMap<GlyphID, Option<GlyphPosition>>>;

/// The RGBA color glyphs of a layout's font stacks, keyed by
/// `(GlyphID, ColorVariant)` so the same glyph can appear at different display
/// sizes or `0xFFFF` foreground colors within a single tile. `None` records a
/// variant that could not be packed into the atlas.
pub type ColorGlyphPositions = VecMap<FontStackHash, BTreeMap<(GlyphID, ColorVariant), Option<GlyphPosition>>>;

/// All atlas glyph positions for a layout: monochrome SDF glyphs on the alpha
/// atlas page and RGBA color glyphs on the RGBA image page.
#[derive(Clone, Debug, Default, PartialEq, mln_wire::Wire)]
pub struct GlyphPositions {
    pub glyphs: MonochromeGlyphPositions,
    pub color: ColorGlyphPositions,
}

impl GlyphPositions {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty() && self.color.is_empty()
    }

    pub fn clear(&mut self) {
        self.glyphs.clear();
        self.color.clear();
    }

    /// Returns whether `glyph` (monochrome or color at `variant`) has a
    /// resolved entry in these positions, including an explicit `None` for a
    /// glyph that was missing or could not fit in the atlas.
    #[must_use]
    pub fn has_glyph(&self, font_stack_hash: FontStackHash, glyph: GlyphID, variant: ColorVariant) -> bool {
        if self.glyphs.get(&font_stack_hash).is_some_and(|positions| positions.contains_key(&glyph)) {
            return true;
        }
        let Some(color_map) = self.color.get(&font_stack_hash) else {
            return false;
        };
        if color_map.contains_key(&(glyph, variant)) {
            return true;
        }
        variant.foreground.is_some() && color_map.contains_key(&(glyph, variant.without_foreground()))
    }

    /// Looks up `glyph` for `font_stack_hash` and `variant`, returning the
    /// position and whether it resolved to a `0xFFFF` foreground-dependent
    /// color glyph variant.
    #[must_use]
    pub fn lookup_with_foreground(
        &self,
        font_stack_hash: FontStackHash,
        glyph: GlyphID,
        variant: ColorVariant,
    ) -> Option<(GlyphPosition, bool)> {
        if let Some(color_map) = self.color.get(&font_stack_hash) {
            if let Some(&pos) = color_map.get(&(glyph, variant)) {
                return pos.map(|p| (p, variant.foreground.is_some() && p.metrics.is_color));
            }
            if variant.foreground.is_some()
                && let Some(&pos) = color_map.get(&(glyph, variant.without_foreground()))
            {
                return pos.map(|p| (p, false));
            }
        }
        self.glyphs.get(&font_stack_hash)?.get(&glyph).copied().flatten().map(|p| (p, false))
    }

    /// Whether `(glyph, variant)` is an explicit missing `0xFFFF` foreground
    /// color entry (e.g. its RGBA atlas pack overflowed), so callers can still
    /// record foreground dependency for future paint/feature-state relayouts.
    #[must_use]
    pub fn is_missing_foreground_glyph(
        &self,
        font_stack_hash: FontStackHash,
        glyph: GlyphID,
        variant: ColorVariant,
    ) -> bool {
        variant.foreground.is_some()
            && self.color.get(&font_stack_hash).and_then(|m| m.get(&(glyph, variant))) == Some(&None)
    }

    /// Looks up `glyph` for `font_stack_hash` and `variant`, checking:
    /// 1. Exact color glyph variant `(glyph, variant)` (`0xFFFF`-tinted or matching scale),
    /// 2. Foreground-independent color glyph `(glyph, variant.without_foreground())`,
    /// 3. Monochrome SDF glyph `glyph`.
    #[must_use]
    pub fn lookup(
        &self,
        font_stack_hash: FontStackHash,
        glyph: GlyphID,
        variant: ColorVariant,
    ) -> Option<GlyphPosition> {
        self.lookup_with_foreground(font_stack_hash, glyph, variant).map(|(pos, _)| pos)
    }
}

/// The font file, font, ranges, and color palette configuration a glyph type
/// was handed out for.
type FaceKey = (String, String, Vec<FontFaceRange>, FontPalette, Vec<(u16, [u8; 4])>);

/// The glyph types handed out, a few for each style: by what they were for,
/// and the last one.
struct FaceTypes {
    last: u16,
    types: Vec<(FaceKey, NonZeroU16)>,
}

static FACE_TYPES: Mutex<FaceTypes> = Mutex::new(FaceTypes { last: 0, types: Vec::new() });

/// The glyph type of the face of the font file at `url` that draws `font`'s
/// `ranges` with the default palette.
pub(crate) fn face_type(url: &str, font: &str, ranges: &[FontFaceRange]) -> GlyphFont {
    face_type_with_palette(url, font, ranges, FontPalette::default(), &[])
}

/// The glyph type of the face of `url`/`font`/`ranges` with explicit `CPAL`
/// `palette` and `palette_overrides`.
pub(crate) fn face_type_with_palette(
    url: &str,
    font: &str,
    ranges: &[FontFaceRange],
    palette: FontPalette,
    palette_overrides: &[(u16, [u8; 4])],
) -> GlyphFont {
    let mut types = FACE_TYPES.lock();
    let found = types.types.iter().find(|((u, f, r, p, o), _)| {
        u == url && f == font && r == ranges && *p == palette && o.as_slice() == palette_overrides
    });
    if let Some(&(_, id)) = found {
        return GlyphFont::Face(id);
    }
    // Neither 0 (`FontPBF`) nor `u16::MAX` (`SYSTEM`).
    types.last = if types.last >= u16::MAX - 1 { 1 } else { types.last + 1 };
    let id = NonZeroU16::new(types.last).unwrap_or(NonZeroU16::MIN);
    types.types.push(((url.to_owned(), font.to_owned(), ranges.to_vec(), palette, palette_overrides.to_vec()), id));
    GlyphFont::Face(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_id_order_is_the_union_hash() {
        let a = GlyphID::with_type(0xFFFF, GlyphFont::FontPBF);
        let b = GlyphID::with_type(0, GlyphFont::face(NonZeroU16::MIN));
        assert!(a < b);
        assert_eq!(b.hash(), 0x10000);
        assert_eq!(GlyphID::from_char('\u{FFFF}'), Some(GlyphID::new(0xFFFF)));
        assert_eq!(GlyphID::from_char('\u{1F600}'), None);
    }

    #[test]
    fn glyph_range_is_the_256_glyphs_around_a_glyph() {
        let r = glyph_range(GlyphID::new(0x41));
        assert_eq!((r.first, r.second), (0, 255));
        let r = glyph_range(GlyphID::new(0xFFFF));
        assert_eq!((r.first, r.second), (65280, 65535));
    }

    // Layouts compare and hash glyph IDs by the million.
    #[test]
    fn a_glyph_id_is_two_u16s() {
        assert_eq!(size_of::<GlyphFont>(), 2);
        assert_eq!(size_of::<GlyphID>(), 4);
    }

    /// The offline download's estimate of a font stack's ranges counts those
    /// that local fonts don't draw entirely.
    #[test]
    fn non_ideograph_ranges_are_the_ranges_local_fonts_dont_draw() {
        let local = (0..GLYPH_RANGES_PER_FONT_STACK)
            .filter(|i| mln_style::i18n::glyph_range_is_entirely_locally_generated((i * GLYPHS_PER_GLYPH_RANGE) as u16))
            .count() as u32;
        assert_eq!(GLYPH_RANGES_PER_FONT_STACK - local, NON_IDEOGRAPH_GLYPH_RANGES_PER_FONT_STACK);
    }

    #[test]
    fn face_types_are_stable_per_key() {
        let fs = "Noto Sans Regular";
        let a = face_type("local://a.ttf", fs, &[(0x1780, 0x17FF)]);
        let b = face_type("local://a.ttf", fs, &[(0x1780, 0x17FF)]);
        let c = face_type("local://b.ttf", fs, &[(0x1780, 0x17FF)]);
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, GlyphFont::FontPBF);
    }

    #[test]
    fn style_faces_come_before_fallback_faces() {
        let style_face = mln_style::font_face::FontFace {
            name: "Noto Sans Regular".to_owned(),
            url: "local://a.ttf".to_owned(),
            ranges: vec![(0x1000, 0x109F)],
            palette: FontPalette::default(),
            palette_overrides: Vec::new(),
        };
        let fallback = vec![FontFace::system(vec![(0x0900, 0x097F)])];

        assert_eq!(style_font_faces(None, None), None);
        assert_eq!(style_font_faces(None, Some(&Vec::new())), None);
        assert_eq!(style_font_faces(Some(&Vec::new()), None), Some(Arc::new(Vec::new())));

        let faces = style_font_faces(Some(&vec![style_face.clone()]), Some(&fallback)).unwrap();
        assert_eq!(faces.len(), 2);
        assert_eq!(faces[0].name, style_face.name);
        assert_eq!(faces[0].font, face_type(&style_face.url, &style_face.name, &style_face.ranges));
        assert_eq!(faces[1], fallback[0]);
    }

    #[test]
    fn opaque_black_foreground_variant_does_not_collide_with_foreground_independent_key() {
        let mut positions = GlyphPositions::new();
        let stack = 7;
        let gid = GlyphID::with_type(4, GlyphFont::face(NonZeroU16::MIN));
        let black = ColorVariant::new(2, [0, 0, 0, 255]);
        let red = ColorVariant::new(2, [255, 0, 0, 255]);
        let fixed_key = ColorVariant::scaled(2);
        let color_metrics = GlyphMetrics { is_color: true, ..Default::default() };
        let black_pos = GlyphPosition { rect: RectU16 { x: 1, y: 2, w: 10, h: 10 }, metrics: color_metrics };
        let fixed_pos = GlyphPosition { rect: RectU16 { x: 20, y: 2, w: 10, h: 10 }, metrics: color_metrics };

        // An explicit opaque-black 0xFFFF variant must not satisfy a red request.
        positions.color.entry(stack).or_default().insert((gid, black), Some(black_pos));
        assert_eq!(positions.lookup_with_foreground(stack, gid, black), Some((black_pos, true)));
        assert_eq!(positions.lookup(stack, gid, red), None);
        assert!(!positions.has_glyph(stack, gid, red));

        // A foreground-independent entry (foreground: None) satisfies any color
        // at the same scale and reports `uses_foreground = false`.
        let fixed_gid = GlyphID::with_type(5, GlyphFont::face(NonZeroU16::MIN));
        positions.color.entry(stack).or_default().insert((fixed_gid, fixed_key), Some(fixed_pos));
        assert_eq!(positions.lookup_with_foreground(stack, fixed_gid, red), Some((fixed_pos, false)));
        assert_eq!(positions.lookup_with_foreground(stack, fixed_gid, black), Some((fixed_pos, false)));
        assert!(positions.has_glyph(stack, fixed_gid, red));

        // An explicit missing entry for a foreground variant (e.g. atlas
        // overflow) reports missing foreground dependence while a fixed-color
        // missing entry does not.
        let overflow_gid = GlyphID::with_type(6, GlyphFont::face(NonZeroU16::MIN));
        positions.color.entry(stack).or_default().insert((overflow_gid, red), None);
        positions.color.entry(stack).or_default().insert((overflow_gid, fixed_key), None);
        assert!(positions.is_missing_foreground_glyph(stack, overflow_gid, red));
        assert!(!positions.is_missing_foreground_glyph(stack, overflow_gid, fixed_key));
    }
}
