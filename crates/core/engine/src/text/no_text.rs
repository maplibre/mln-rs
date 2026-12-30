// Text shaping and glyph loading in a build without the `text` feature, which
// drops `buffa`, `unicode-bidi`, `unicode-linebreak`, `unicode-properties`,
// and all Arabic/bidi tables. Types keep their names so `mln_engine` and
// non-symbol layers in `mln_builtins` build cleanly while glyphs remain empty.

/// A no-op glyph cache.
#[derive(Default)]
pub struct GlyphCache;

pub mod local_fonts {
    use std::sync::Arc;

    /// Chooses which of the device's fonts draws a cluster.
    pub trait FontChooser: Send + Sync {}

    /// Draws a character's glyph at once, without a font file.
    pub trait LocalGlyphRasterizer: Send + Sync {}

    /// How a renderer draws glyphs from local fonts.
    #[derive(Clone, Default)]
    pub struct LocalGlyphs {
        pub ideographs: bool,
        pub chooser: Option<Arc<dyn FontChooser>>,
        pub rasterizer: Option<Arc<dyn LocalGlyphRasterizer>>,
    }

    impl std::fmt::Debug for LocalGlyphs {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("LocalGlyphs")
                .field("ideographs", &self.ideographs)
                .field("chooser", &self.chooser.is_some())
                .field("rasterizer", &self.rasterizer.is_some())
                .finish()
        }
    }
}

pub mod font_face_engine {
    use std::sync::Arc;

    /// Loads font files as shapers. Without the `text` feature it does nothing.
    pub trait FontFaceEngine: Send + Sync {}

    #[must_use]
    pub(crate) fn default_engine() -> Arc<dyn FontFaceEngine> {
        struct NoEngine;
        impl FontFaceEngine for NoEngine {}
        Arc::new(NoEngine)
    }
}

pub mod tagged_string {
    use crate::text::font_stack::FontStack;

    pub type FontStackHash = u64;

    #[inline]
    #[must_use]
    pub fn font_stack_hash(_stack: &FontStack) -> FontStackHash {
        0
    }
}

pub mod glyph {
    use std::collections::BTreeMap;
    use std::convert::Infallible;
    use std::num::NonZeroU16;
    use std::sync::Arc;

    use mln_style::size::Size;

    use crate::text::atlas::RectU16;

    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default, mln_wire::Wire)]
    pub enum GlyphFont {
        #[default]
        FontPBF,
        Face(NonZeroU16),
    }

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
        fn cmp(&self, other: &Self) -> std::cmp::Ordering {
            (self.first, self.second, self.font).cmp(&(other.first, other.second, other.font))
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default, mln_wire::Wire)]
    pub struct GlyphID {
        pub code: u16,
        pub(crate) font: GlyphFont,
    }

    impl GlyphID {
        #[must_use]
        pub const fn new(code: u16) -> Self {
            GlyphID { code, font: GlyphFont::FontPBF }
        }
    }

    impl From<u16> for GlyphID {
        fn from(code: u16) -> Self {
            GlyphID::new(code)
        }
    }

    #[cfg(any(test, has_cache_database))]
    #[must_use]
    pub fn glyph_range(glyph: GlyphID) -> GlyphRange {
        let start = glyph.code & !0xFF;
        GlyphRange::new(start, start + 255, glyph.font)
    }

    /// Bitmap of a glyph. Uninhabited without the `text` feature.
    #[derive(Debug, PartialEq)]
    pub struct GlyphBitmap(Infallible);

    impl GlyphBitmap {
        #[inline]
        #[must_use]
        pub fn is_color(&self) -> bool {
            match self.0 {}
        }

        #[inline]
        #[must_use]
        pub fn valid(&self) -> bool {
            match self.0 {}
        }

        #[inline]
        #[must_use]
        pub fn size(&self) -> Size {
            match self.0 {}
        }

        #[inline]
        #[must_use]
        pub fn data(&self) -> &[u8] {
            match self.0 {}
        }
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, mln_wire::Wire)]
    pub struct GlyphMetrics;

    /// A glyph with its bitmap and metrics. Uninhabited without the `text` feature.
    #[derive(Debug, PartialEq)]
    pub struct Glyph {
        pub id: GlyphID,
        pub bitmap: GlyphBitmap,
        pub metrics: GlyphMetrics,
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, mln_wire::Wire)]
    pub struct GlyphPosition {
        pub rect: RectU16,
        pub metrics: GlyphMetrics,
    }

    pub type GlyphMap = BTreeMap<u64, BTreeMap<GlyphID, Option<Arc<Glyph>>>>;
    pub type ColorGlyphMap = BTreeMap<u64, BTreeMap<(GlyphID, u8), Arc<Glyph>>>;

    #[derive(Clone, Debug, Default, mln_wire::Wire)]
    pub struct GlyphPositions {
        pub(crate) glyphs: BTreeMap<u64, BTreeMap<GlyphID, Option<GlyphPosition>>>,
        pub(crate) color: BTreeMap<u64, BTreeMap<(GlyphID, u8), Option<GlyphPosition>>>,
    }

    impl GlyphPositions {
        #[must_use]
        pub fn new() -> Self {
            Self::default()
        }
    }

    #[derive(Clone, Debug, Default, mln_wire::Wire)]
    pub struct GlyphDependencies;

    #[derive(Clone, Debug, Default, PartialEq, Eq, mln_wire::Wire)]
    pub struct ShapeResults;

    impl ShapeResults {
        #[must_use]
        pub fn new() -> Self {
            ShapeResults
        }
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, mln_wire::Wire)]
    pub struct FontFace(u8);

    impl From<&mln_style::font_face::FontFace> for FontFace {
        fn from(_value: &mln_style::font_face::FontFace) -> Self {
            FontFace(0)
        }
    }

    pub type FontFaces = Vec<FontFace>;

    #[inline]
    pub(crate) fn style_font_faces(
        _style: Option<&mln_style::font_face::FontFaces>,
        _fallback: Option<&FontFaces>,
    ) -> Option<Arc<FontFaces>> {
        None
    }

    #[inline]
    pub(crate) fn same_font_faces(_a: Option<&Arc<FontFaces>>, _b: Option<&Arc<FontFaces>>) -> bool {
        true
    }
}

pub(crate) mod glyph_store {
    use std::convert::Infallible;
    use std::sync::Arc;

    use mln_style::collections::VecSet;

    use super::GlyphCache;
    use super::font_face_engine::FontFaceEngine;
    pub(crate) use super::glyph::ShapeResults;
    use super::glyph::{ColorGlyphMap, FontFace, FontFaces, GlyphDependencies, GlyphMap, GlyphRange};
    use super::local_fonts::LocalGlyphs;
    use crate::exec::pool::TaskGroup;
    use crate::render::events::RendererEvent;
    use crate::storage::FileSource;
    use crate::text::font_stack::FontStack;
    use crate::tile_store::inbox::{InboxSender, Waker};

    pub(crate) struct GlyphResult(Infallible);

    pub(crate) type GlyphRanges = VecSet<(FontStack, GlyphRange)>;

    #[derive(Default)]
    pub(crate) struct GlyphWait;

    pub(crate) struct ResolvedGlyphs {
        pub(crate) glyphs: GlyphMap,
        pub(crate) color_glyphs: ColorGlyphMap,
        pub(crate) shaping: ShapeResults,
        pub(crate) failed: GlyphRanges,
    }

    pub(crate) struct GlyphStore;

    impl GlyphStore {
        #[inline]
        pub(crate) fn new(
            _local_glyphs: LocalGlyphs,
            _glyph_cache: Arc<GlyphCache>,
            _pool: TaskGroup,
            _font_face_engine: Arc<dyn FontFaceEngine>,
            _waker: Waker,
        ) -> Self {
            GlyphStore
        }

        #[inline]
        pub(crate) fn set_url(&mut self, _url: &str) {}

        #[inline]
        pub(crate) fn take_events(&mut self) -> Vec<RendererEvent> {
            Vec::new()
        }

        #[inline]
        pub(crate) fn revision(&self) -> u64 {
            0
        }

        #[inline]
        pub(crate) fn take_recovered(&mut self) -> GlyphRanges {
            VecSet::new()
        }

        #[inline]
        pub(crate) fn take_response(
            &mut self,
            _font_stack: &FontStack,
            _range: GlyphRange,
            _id: u64,
            result: GlyphResult,
        ) {
            match result.0 {}
        }

        #[inline]
        pub(crate) fn take_device_fonts(&mut self, _font_stack: &FontStack, _faces: Vec<(Vec<char>, Option<FontFace>)>) {
        }

        #[inline]
        pub(crate) fn update(&mut self) {}

        #[inline]
        pub(crate) fn resolve(
            &mut self,
            _needs: &GlyphDependencies,
            _wait: &mut GlyphWait,
            _file_source: Option<&Arc<dyn FileSource>>,
            _inbox: &InboxSender,
        ) -> Option<ResolvedGlyphs> {
            Some(ResolvedGlyphs {
                glyphs: GlyphMap::new(),
                color_glyphs: ColorGlyphMap::new(),
                shaping: ShapeResults,
                failed: VecSet::new(),
            })
        }

        #[inline]
        pub(crate) fn reduce_memory_use(&mut self) {}

        #[inline]
        pub(crate) fn evict(&mut self, _keep: &VecSet<FontStack>) {}

        #[inline]
        pub(crate) fn set_language(&mut self, _language: Option<&str>) {}

        #[inline]
        pub(crate) fn set_font_faces(&mut self, _faces: Option<Arc<FontFaces>>) {}
    }
}
