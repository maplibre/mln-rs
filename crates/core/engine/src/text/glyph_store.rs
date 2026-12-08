// The store lives on the render thread, owned by the tile store. Tiles
// don't register with it: a tile waiting for glyphs asks it to `resolve`
// them again after it changes (`revision`). A tile laid out without a range
// that failed lays out again once a later request loads it: the store
// reports each such range once (`take_recovered`). Responses arrive in the
// tile store's inbox, from whatever thread answers, and the tile store hands
// them over (`take_response`).
//
// A glyph PBF is parsed on the renderer's thread pool as soon as it arrives,
// so that its bytes don't wait for the next update and its parsing stays off
// the render thread. Its glyphs go through the `GlyphCache` the store is
// given there (thread-safe, so renderers on other threads can share it), and
// each range keeps its glyphs in one shared map; `Entry::glyphs` holds only
// the local and font-face glyphs.
//
// A character that glyph PBFs can draw takes its glyph from the first
// source that has it, in the order `pbf_first` gives: the stack's glyph PBF,
// unless the style has no glyph URL; and local glyphs, from the style's
// fallback font faces that cover it, then the face of the device's font
// that `LocalGlyphs`' chooser chose for it, then `LocalGlyphs`' rasterizer
// (the browser's). Local glyphs come first for CJK when
// `LocalGlyphs::ideographs` is set, and otherwise draw what the PBF lacks.
// Either way the glyph keeps its PBF glyph ID, so the layout doesn't change.
// A glyph drawn because a source before it failed stands in until a failed
// range of its stack loads; the next resolve then draws it again.
//
// Font faces: the style's "font-faces" are fetched as font files
// (`Resource::font_face`), or read from the bytes a face holds (an app's
// fallback faces can), and shaped here, on the render thread, with the
// `FontFaceEngine` (font_face_engine.rs): `Shaper` (HarfRust)
// natively, ready at once. An engine that needs time to get ready (the
// browser build loads its shaper as a second wasm module) is asked to as
// soon as the style has font faces; a font file that arrives before it is
// ready waits, parsed in the update after the engine reports back.
//
// The device's fonts: text that they shape (`GlyphFont::SYSTEM`) is
// shaped a piece at a time, each piece the clusters (`clusters`) that one
// face was chosen for, and a local glyph comes from the face chosen for its
// character. The chooser can block on the platform's font matcher and font
// files, so it runs on a serial lane of the pool, never here: a resolve that
// meets a cluster not chosen yet asks about it and waits, as for a glyph
// range, and the answer arrives in the inbox (`take_device_fonts`). A chosen
// face holds its font file, and loads, waits for the engine and shapes as
// the style's faces do.
//
// Text shapes in the store's language (`set_language`), with the forms each
// font draws for it.
//
// Shaped text is kept across the tiles that shape it (`ShapeCache`): the
// same label is shaped once, not once per tile, and non-system font faces are
// shared across font stacks. What a text shapes to changes only when a shaper
// loads, a device font is chosen, a stack is evicted, or the style's font
// faces or the language change — each of which moves `shaping_revision`
// (while PBF range loads leave the cache intact). The cache also empties when
// it is full.

use std::rc::Rc;
use std::sync::Arc;

use mln_style::collections::{VecMap, VecSet};
use mln_style::error::Error;
use mln_style::hash::HashMap;
use mln_style::{i18n, sort};

use crate::exec::pool::TaskGroup;
use crate::exec::sync::Mutex;
use crate::log_target;
use crate::render::events::RendererEvent;
use crate::storage::{FileSource, Request, Resource, Response};
use crate::text::font_face_engine::{FontFaceEngine, FontFaceShaper};
use crate::text::font_stack::FontStack;
pub(crate) use crate::text::glyph::ShapeResults;
use crate::text::glyph::{
    FontData, FontFace, FontFaces, Glyph, GlyphDependencies, GlyphFont, GlyphID, GlyphMap, GlyphRange, ShapeRequests,
    TextOrientation, glyph_range,
};
use crate::text::glyph_cache::{GlyphCache, GlyphCacheRange};
use crate::text::glyph_pbf::parse_glyph_pbf;
use crate::text::local_fonts::LocalGlyphs;
use crate::text::tagged_string::font_stack_hash;
use crate::text::tiny_sdf::{SdfScratch, transform_raster_to_sdf, transform_raster_to_sdf_with};
use crate::text::weight::REGULAR_WEIGHT;
use crate::text::{BiDiRun, ShapeDirection, ShapedText, visual_runs};
use crate::tile_store::inbox::{InboxSender, TileEvent, Waker};

/// Adapts a thread-safe `Arc<dyn FontFaceShaper + Send + Sync>` returned from
/// background loading so it fits in `Rc<dyn FontFaceShaper>`.
#[cfg(not(target_family = "wasm"))]
struct SharedShaper(Arc<dyn FontFaceShaper + Send + Sync>);

#[cfg(not(target_family = "wasm"))]
impl FontFaceShaper for SharedShaper {
    fn shape(&self, text: &[char], direction: ShapeDirection, language: Option<&str>, shaped: &mut ShapedText) {
        self.0.shape(text, direction, language, shaped);
    }

    fn glyph_of(&self, c: char) -> Option<GlyphID> {
        self.0.glyph_of(c)
    }

    fn rasterize(&self, glyph: GlyphID) -> Glyph {
        self.0.rasterize(glyph)
    }

    fn shape_batch(&self, runs: &[(&[char], ShapeDirection)], language: Option<&str>) -> Vec<ShapedText> {
        self.0.shape_batch(runs, language)
    }

    fn rasterize_sdf_batch(&self, glyphs: &[GlyphID]) -> Vec<Glyph> {
        self.0.rasterize_sdf_batch(glyphs)
    }
}

/// What a glyph range's response brought.
pub(crate) enum GlyphData {
    /// The glyphs of a glyph PBF, from the store's cache.
    Glyphs(Arc<GlyphCacheRange>),
    /// A font file, which the font-face engine loads on the render thread.
    Font(FontData),
    /// A font face already decoded and opened off the render thread.
    #[cfg(not(target_family = "wasm"))]
    Shaper(Option<Arc<dyn FontFaceShaper + Send + Sync>>),
}

/// The answer to a glyph range's request: `None` for a response without
/// content.
pub(crate) type GlyphResult = Result<Option<GlyphData>, Error>;

/// Glyph ranges, each with its font stack.
pub(crate) type GlyphRanges = VecSet<(FontStack, GlyphRange)>;

/// Where a glyph range is.
enum RangeState {
    /// Requested and not answered yet, by the store's `id`th request, which
    /// `request` holds open; `None` for a font file that waits for the
    /// engine. A response to another request is stale. `retry` if the
    /// range's last request failed.
    Loading {
        id: u64,
        #[expect(dead_code, reason = "dropping the request cancels it")]
        request: Option<Request>,
        retry: bool,
    },
    /// Parsed: the glyphs of a glyph PBF, or `None` for a font file or a
    /// response without content.
    Loaded(Option<Arc<GlyphCacheRange>>),
    /// The last request failed, as the store's `at`th failure.
    Failed { at: u64 },
}

#[derive(Default)]
struct Entry {
    ranges: VecMap<GlyphRange, RangeState>,
    /// Local glyphs and the glyphs of font files. PBF glyphs are in the
    /// ranges.
    glyphs: HashMap<GlyphID, Arc<Glyph>>,
    /// The PBF glyph IDs that no local font has, of the faces that loaded.
    no_local: mln_style::hash::HashSet<GlyphID>,
    /// The local glyphs in `glyphs` drawn because a source before theirs
    /// failed. They go once a failed range of the stack loads, so that the
    /// next resolve draws them from the first source again.
    stand_ins: mln_style::hash::HashSet<GlyphID>,
    /// The device fonts of the characters asked about.
    #[cfg(not(target_family = "wasm"))]
    device: HashMap<Vec<char>, DeviceFont>,
}

/// Where the device font of a character of a font stack stands.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy)]
enum DeviceFont {
    /// Asked of the chooser, not answered yet.
    Asked,
    /// The chosen face's type, or `None` where no device font draws it.
    Chosen(Option<GlyphFont>),
}

impl Entry {
    fn find_glyph(&self, glyph_id: GlyphID) -> Option<Arc<Glyph>> {
        if let Some(glyph) = self.glyphs.get(&glyph_id) {
            return Some(Arc::clone(glyph));
        }
        if glyph_id.font != GlyphFont::FontPBF {
            return None;
        }
        match self.ranges.get(&glyph_range(glyph_id))? {
            RangeState::Loaded(Some(glyphs)) => glyphs.get(&glyph_id).cloned(),
            _ => None,
        }
    }
}

/// The loaded shapers, shared across all font stacks by font face type.
type Shapers = Vec<(GlyphFont, Rc<dyn FontFaceShaper>)>;

/// The most texts `ShapeCache` keeps.
const SHAPE_CACHE_TEXTS: usize = 8192;

/// Texts and their shaping by one face.
type ShapedTexts = HashMap<Vec<char>, Arc<ShapedText>>;

/// The texts shaped since `shaping_revision` was `revision`. Non-system font
/// faces are keyed by [`GlyphFont`] and orientation so identical labels across
/// different font stacks share one shaping; `GlyphFont::SYSTEM` is keyed by
/// [`FontStack`] because device font choices are per stack, and shapes only
/// horizontally.
#[derive(Default)]
struct ShapeCache {
    revision: u64,
    texts: usize,
    faces: HashMap<(GlyphFont, TextOrientation), ShapedTexts>,
    #[cfg(not(target_family = "wasm"))]
    system: HashMap<FontStack, ShapedTexts>,
}

impl ShapeCache {
    /// Empties the cache, which then keeps what is shaped at `revision`.
    fn clear(&mut self, revision: u64) {
        self.revision = revision;
        self.texts = 0;
        self.faces.clear();
        #[cfg(not(target_family = "wasm"))]
        self.system.clear();
    }

    fn get(
        &self,
        font_stack: &FontStack,
        key: (GlyphFont, TextOrientation),
        text: &[char],
    ) -> Option<&Arc<ShapedText>> {
        #[cfg(not(target_family = "wasm"))]
        if key.0 == GlyphFont::SYSTEM {
            return self.system.get(font_stack)?.get(text);
        }
        #[cfg(target_family = "wasm")]
        let _ = font_stack;
        self.faces.get(&key)?.get(text)
    }

    /// Keeps `shaped`, the shaping of `text`, emptying the cache first if it
    /// is full.
    fn insert(
        &mut self,
        font_stack: &FontStack,
        key: (GlyphFont, TextOrientation),
        text: &[char],
        shaped: Arc<ShapedText>,
    ) {
        if self.texts >= SHAPE_CACHE_TEXTS {
            self.clear(self.revision);
        }
        #[cfg(not(target_family = "wasm"))]
        let table = if key.0 == GlyphFont::SYSTEM {
            match self.system.get_mut(font_stack) {
                Some(table) => table,
                None => self.system.entry(font_stack.clone()).or_default(),
            }
        } else {
            self.faces.entry(key).or_default()
        };
        #[cfg(target_family = "wasm")]
        let table = {
            let _ = font_stack;
            self.faces.entry(key).or_default()
        };
        if table.insert(text.to_vec(), shaped).is_none() {
            self.texts += 1;
        }
    }
}

/// What the font-face engine's `prepare` reported, and whether a font file
/// waits for it, so that the report asks for an update; shared with its
/// `ready` callback, which may run on another thread.
#[derive(Default)]
struct EngineReadiness {
    result: Option<Result<(), String>>,
    waiting: bool,
}

/// One wait for glyphs, across the resolves it takes. A range that failed
/// before the wait began is requested again; one that fails during it
/// resolves as missing.
#[derive(Clone, Debug, Default)]
pub(crate) struct GlyphWait {
    /// The store's failure count when the wait began.
    since: Option<u64>,
    /// Local glyphs whose rasterizer returned `None` during this wait while a
    /// fallback face had failed, so this wait advances to PBF without
    /// permanently suppressing fallback-face retries in later waits.
    no_local: Vec<(FontStack, GlyphID)>,
}

/// What a tile's glyph dependencies resolved to.
pub(crate) struct ResolvedGlyphs {
    /// The glyphs, the shaped glyphs of font-face text included: `None` for
    /// one that no font has or whose range failed.
    pub(crate) glyphs: GlyphMap,
    /// The shaping of the font-face text.
    pub(crate) shaping: ShapeResults,
    /// The ranges they lacked glyphs of because the ranges failed to load,
    /// so that the tile lays out again once one loads.
    pub(crate) failed: GlyphRanges,
}

pub(crate) struct GlyphStore {
    glyph_url: String,
    entries: HashMap<FontStack, Entry>,
    /// What the store reported since the last `take_events`: the ranges it
    /// requested, loaded or failed to load.
    events: Vec<RendererEvent>,
    local: LocalGlyphs,
    glyph_cache: Arc<GlyphCache>,
    /// Where glyph PBFs are parsed.
    pool: TaskGroup,
    /// Where the chooser runs: one choice at a time, off the render thread.
    /// Never waited on, since `TaskGroup::wait` runs queued tasks on the
    /// waiting thread.
    #[cfg(not(target_family = "wasm"))]
    choices: TaskGroup,
    /// The characters to ask the chooser about at the end of this resolve.
    #[cfg(not(target_family = "wasm"))]
    asks: Vec<(FontStack, Vec<Vec<char>>)>,
    /// The device faces chosen so far, found by type after the style's faces.
    #[cfg(not(target_family = "wasm"))]
    device_faces: Vec<FontFace>,
    /// Asks the renderer for an update, from any thread, for the engine's
    /// report.
    wake: Waker,
    /// How many requests failed.
    failures: u64,
    /// How many ranges were requested.
    requests: u64,
    /// Changes whenever a range is answered or dropped, so waiting tiles
    /// resolve again.
    revision: u64,
    /// Changes only when a font face loads, device fonts change, or stacks are
    /// evicted — not on PBF range arrivals — so `ShapeCache` survives PBF loads.
    shaping_revision: u64,
    /// The ranges that loaded after failing, since the last
    /// `take_recovered`.
    recovered: GlyphRanges,

    // Shaping objects
    /// The language text shapes in, a BCP 47 tag: `None` for the fonts'
    /// default forms.
    language: Option<Box<str>>,
    font_faces: Option<Arc<FontFaces>>,
    engine: Arc<dyn FontFaceEngine>,
    /// Whether `engine.prepare` was called.
    engine_prepared: bool,
    engine_readiness: Arc<Mutex<EngineReadiness>>,
    /// Font files that arrived before the engine was ready, with the
    /// request each answers.
    deferred_responses: Vec<(FontData, FontStack, GlyphRange, u64)>,
    shapers: Shapers,
    /// SDF glyphs rasterized from font faces (`glyph_id.font != FontPBF`),
    /// shared across font stacks so identical glyphs are rasterized once.
    face_glyphs: HashMap<GlyphID, Arc<Glyph>>,
    shape_cache: ShapeCache,
}

impl GlyphStore {
    /// A store that draws `local` glyphs, shares `glyph_cache`, parses glyph
    /// PBFs and chooses device fonts on `pool`, and loads font faces with
    /// `engine`. When the engine reports back while font files wait for it,
    /// it calls `wake`, on the engine's thread, for the `update` that takes
    /// them in.
    pub(crate) fn new(
        local: LocalGlyphs,
        glyph_cache: Arc<GlyphCache>,
        pool: TaskGroup,
        engine: Arc<dyn FontFaceEngine>,
        wake: Waker,
    ) -> GlyphStore {
        GlyphStore {
            glyph_url: String::new(),
            entries: HashMap::default(),
            events: Vec::new(),
            local,
            glyph_cache,
            #[cfg(not(target_family = "wasm"))]
            choices: TaskGroup::serial(pool.pool()),
            pool,
            #[cfg(not(target_family = "wasm"))]
            asks: Vec::new(),
            #[cfg(not(target_family = "wasm"))]
            device_faces: Vec::new(),
            wake,
            failures: 0,
            requests: 0,
            revision: 0,
            shaping_revision: 0,
            recovered: GlyphRanges::default(),
            language: None,
            font_faces: None,
            engine,
            engine_prepared: false,
            engine_readiness: Arc::default(),
            deferred_responses: Vec::new(),
            shapers: Vec::new(),
            face_glyphs: HashMap::default(),
            shape_cache: ShapeCache::default(),
        }
    }

    pub(crate) fn set_url(&mut self, url: &str) {
        if self.glyph_url != url {
            url.clone_into(&mut self.glyph_url);
        }
    }

    /// What the store reported since the last call, oldest first.
    pub(crate) fn take_events(&mut self) -> Vec<RendererEvent> {
        std::mem::take(&mut self.events)
    }

    /// Changes whenever a resolve that waited could now give another answer.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// The ranges that loaded since the last call after a request for them
    /// failed. A resolve that lacked one of them (`ResolvedGlyphs::failed`)
    /// would now have its glyphs.
    pub(crate) fn take_recovered(&mut self) -> GlyphRanges {
        std::mem::take(&mut self.recovered)
    }

    /// Takes in the answer to request `id`, for `font_stack`'s `range`,
    /// unless the range was dropped or requested again since.
    pub(crate) fn take_response(&mut self, font_stack: &FontStack, range: GlyphRange, id: u64, result: GlyphResult) {
        if self.is_loading(font_stack, range, id) {
            self.process_data(result, font_stack, range, id);
        }
    }

    /// Takes in the chooser's answer for clusters of `font_stack`. Each
    /// cluster still asked about takes its face, which the store keeps, and
    /// waiting resolves look again. An answer for an evicted stack, or for a
    /// cluster not asked about, is dropped.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn take_device_fonts(&mut self, font_stack: &FontStack, faces: Vec<(Vec<char>, Option<FontFace>)>) {
        let Some(entry) = self.entries.get_mut(font_stack) else { return };
        let mut changed = false;
        for (cluster, face) in faces {
            let Some(state @ DeviceFont::Asked) = entry.device.get_mut(&cluster) else { continue };
            *state = DeviceFont::Chosen(face.as_ref().map(|face| face.font));
            changed = true;
            if let Some(face) = face
                && !self.device_faces.iter().any(|known| known.font == face.font)
            {
                self.device_faces.push(face);
            }
        }
        if changed {
            self.revision += 1;
            self.shaping_revision += 1;
        }
    }

    /// Takes in the font files that waited for the engine once it reported
    /// back.
    pub(crate) fn update(&mut self) {
        if !self.deferred_responses.is_empty() && self.engine_readiness.lock().result.is_some() {
            for (data, font_stack, range, id) in std::mem::take(&mut self.deferred_responses) {
                if self.is_loading(&font_stack, range, id) {
                    self.process_data(Ok(Some(GlyphData::Font(data))), &font_stack, range, id);
                }
            }
        }
    }

    /// The state of `font_stack`'s `range`, if tracked.
    fn range_state(&self, font_stack: &FontStack, range: GlyphRange) -> Option<&RangeState> {
        let entry = self.entries.get(font_stack)?;
        entry.ranges.get(&range)
    }

    /// Mutable entry for `font_stack`, creating an empty one if absent.
    #[inline(never)]
    fn entry_mut(&mut self, font_stack: &FontStack) -> &mut Entry {
        self.entries.entry(font_stack.clone()).or_default()
    }

    /// Whether `font_stack`'s `range` waits for request `id`.
    fn is_loading(&self, font_stack: &FontStack, range: GlyphRange, id: u64) -> bool {
        matches!(self.range_state(font_stack, range), Some(RangeState::Loading { id: loading, .. }) if *loading == id)
    }

    /// The glyphs of `dependencies`, and the shaping of their font-face
    /// text, once every device font they need is chosen and every range
    /// loaded or failed during `wait`. Until then `None`, having asked the
    /// chooser about the characters not chosen yet and requested the ranges
    /// not loaded from `file_source`, which answer to `inbox`. A range of a
    /// face that holds its font file loads at once, without a file source;
    /// without one, the others never load.
    pub(crate) fn resolve(
        &mut self,
        dependencies: &GlyphDependencies,
        wait: &mut GlyphWait,
        file_source: Option<&Arc<dyn FileSource>>,
        inbox: &InboxSender,
    ) -> Option<ResolvedGlyphs> {
        let resolved = self.resolve_inner(dependencies, wait, file_source, inbox);
        #[cfg(not(target_family = "wasm"))]
        self.ask_device_fonts(inbox);
        resolved
    }

    /// `resolve`, before it asks about the characters this one queued.
    fn resolve_inner(
        &mut self,
        dependencies: &GlyphDependencies,
        wait: &mut GlyphWait,
        file_source: Option<&Arc<dyn FileSource>>,
        inbox: &InboxSender,
    ) -> Option<ResolvedGlyphs> {
        let since = *wait.since.get_or_insert(self.failures);
        let mut failed = GlyphRanges::default();
        loop {
            let mut waits = false;
            let mut needed: Vec<(&FontStack, GlyphRange)> = Vec::new();
            let mut to_rasterize: Vec<(&FontStack, GlyphID, bool, bool)> = Vec::new();
            for (font_stack, glyph_ids) in &dependencies.glyphs {
                for glyph_id in glyph_ids {
                    let source = if glyph_id.font == GlyphFont::FontPBF {
                        self.pbf_glyph(font_stack, *glyph_id, since, &wait.no_local, &mut failed)
                    } else {
                        Source::Needs(glyph_range(*glyph_id))
                    };
                    match source {
                        Source::Has | Source::Lacks => {}
                        Source::Rasterize { had_failed, fallback_to_pbf } => {
                            to_rasterize.push((font_stack, *glyph_id, had_failed, fallback_to_pbf));
                        }
                        Source::Needs(range) => needed.push((font_stack, range)),
                        #[cfg(not(target_family = "wasm"))]
                        Source::Waits => waits = true,
                    }
                }
            }
            #[cfg(not(target_family = "wasm"))]
            for (font_stack, types) in &dependencies.shapes {
                // The clusters that `shape_with_system_fonts` shapes.
                if let Some(texts) = types.get(&(GlyphFont::SYSTEM, TextOrientation::Horizontal)) {
                    for text in texts {
                        for run in visual_runs(text) {
                            for cluster in clusters(&run.text) {
                                match self.device_font(font_stack, cluster) {
                                    DeviceFont::Asked => waits = true,
                                    DeviceFont::Chosen(Some(font)) => {
                                        needed.push((font_stack, glyph_range(GlyphID::with_type(0, font))));
                                    }
                                    DeviceFont::Chosen(None) => {}
                                }
                            }
                        }
                    }
                }
            }
            sort::sort_by(&mut needed, Ord::cmp);
            needed.dedup();

            let mut to_request: Vec<(FontStack, GlyphRange)> = Vec::new();
            for (font_stack, range) in needed {
                if range.font != GlyphFont::FontPBF && self.has_shaper(range.font) {
                    continue;
                }
                match self.range_state(font_stack, range) {
                    Some(RangeState::Loaded(_)) => {}
                    Some(RangeState::Failed { at }) if *at > since => {
                        failed.insert((font_stack.clone(), range));
                    }
                    Some(RangeState::Loading { .. }) => waits = true,
                    // Never requested, or failed before this wait began.
                    _ => to_request.push((font_stack.clone(), range)),
                }
            }
            if to_request.is_empty() {
                if waits {
                    return None;
                }
                if !to_rasterize.is_empty() && self.rasterize_local_batch(&to_rasterize, &mut wait.no_local) {
                    // A local-first glyph returned `None` from the rasterizer
                    // and needs to fall back to its PBF range.
                    continue;
                }
                break;
            }

            // A font file that a face holds loads at once, and the glyphs
            // that waited for it look again.
            for (font_stack, range) in to_request {
                if range.font != GlyphFont::FontPBF && self.has_shaper(range.font) {
                    continue;
                }
                if let Some(data) = self.face(range.font).and_then(|face| face.data.clone()) {
                    self.load_held(&font_stack, range, data);
                } else if let Some(file_source) = file_source {
                    self.request_range(&font_stack, range, file_source, inbox);
                } else {
                    waits = true;
                    continue;
                }
                waits |= matches!(self.range_state(&font_stack, range), Some(RangeState::Loading { .. }));
            }
            if waits {
                return None;
            }
        }

        let mut glyphs = GlyphMap::new();
        for (font_stack, glyph_ids) in &dependencies.glyphs {
            let font_glyphs = glyphs.entry(font_stack_hash(font_stack)).or_default();
            let entry = self.entries.get(font_stack);
            for glyph_id in glyph_ids {
                // A font face's glyph 0 only marks its file as a dependency.
                let glyph = drawn(*glyph_id)
                    .then(|| {
                        if glyph_id.font == GlyphFont::FontPBF {
                            let entry = entry?;
                            entry.find_glyph(*glyph_id)
                        } else {
                            self.face_glyphs.get(glyph_id).cloned()
                        }
                    })
                    .flatten();
                font_glyphs.entry(*glyph_id).or_insert(glyph);
            }
        }
        let shaping = self.shape(&dependencies.shapes, &mut glyphs);
        Some(ResolvedGlyphs { glyphs, shaping, failed })
    }

    /// Batch-rasterizes deferred local glyphs once no network or device-font
    /// requests are pending. Returns `true` if any local-first glyph could not
    /// be drawn by the rasterizer and must fall back to its PBF range.
    #[inline(never)]
    fn rasterize_local_batch(
        &mut self,
        pending: &[(&FontStack, GlyphID, bool, bool)],
        wait_no_local: &mut Vec<(FontStack, GlyphID)>,
    ) -> bool {
        struct PendingGlyph {
            id: GlyphID,
            had_failed: bool,
            fallback_to_pbf: bool,
        }
        let Some(rasterizer) = self.local.rasterizer.as_ref().map(Arc::clone) else {
            return false;
        };
        let mut by_stack: Vec<(&FontStack, Vec<PendingGlyph>)> = Vec::new();
        for &(font_stack, id, had_failed, fallback_to_pbf) in pending {
            if let Some((_, list)) = by_stack.iter_mut().find(|(stack, _)| *stack == font_stack) {
                if !list.iter().any(|item| item.id == id) {
                    list.push(PendingGlyph { id, had_failed, fallback_to_pbf });
                }
            } else {
                by_stack.push((font_stack, vec![PendingGlyph { id, had_failed, fallback_to_pbf }]));
            }
        }

        let mut sdf_scratch = SdfScratch::default();
        let mut fallback_missed = false;
        for (font_stack, items) in by_stack {
            let mut ids = Vec::with_capacity(items.len());
            for item in &items {
                ids.push(item.id);
            }
            let rasterized = rasterizer.rasterize_glyphs(font_stack, &ids);
            let entry = self.entry_mut(font_stack);
            for (item, maybe_glyph) in items.into_iter().zip(rasterized) {
                if let Some(glyph) = maybe_glyph {
                    let sdf = to_sdf_with(glyph, &mut sdf_scratch);
                    entry.glyphs.insert(item.id, Arc::new(Glyph { id: item.id, ..sdf }));
                    if item.had_failed {
                        entry.stand_ins.insert(item.id);
                    } else {
                        entry.stand_ins.remove(&item.id);
                    }
                } else {
                    if item.had_failed {
                        if !wait_no_local.iter().any(|(stack, id)| *id == item.id && stack == font_stack) {
                            wait_no_local.push((font_stack.clone(), item.id));
                        }
                    } else {
                        entry.no_local.insert(item.id);
                    }
                    if item.fallback_to_pbf {
                        fallback_missed = true;
                    }
                }
            }
        }
        fallback_missed
    }

    /// Draws the PBF glyph `glyph_id` of `font_stack` from the first source
    /// that has it, PBF or local (`pbf_first`): the first source's answer
    /// that isn't `Lacks`, else `Lacks`. Any range of either source that failed
    /// during the wait that began at failure `since` is recorded in `failed`.
    #[inline(never)]
    fn pbf_glyph(
        &mut self,
        font_stack: &FontStack,
        glyph_id: GlyphID,
        since: u64,
        wait_no_local: &[(FontStack, GlyphID)],
        failed: &mut GlyphRanges,
    ) -> Source {
        let pbf_first = self.pbf_first(glyph_id);
        let mut had_failed = false;
        for pbf in [pbf_first, !pbf_first] {
            let source = if pbf {
                self.pbf_source(font_stack, glyph_id, since, failed, &mut had_failed)
            } else {
                self.local_source(font_stack, glyph_id, since, wait_no_local, failed, &mut had_failed)
            };
            match source {
                Source::Lacks => {}
                Source::Has => {
                    if !pbf && let Some(entry) = self.entries.get_mut(font_stack) {
                        if had_failed {
                            entry.stand_ins.insert(glyph_id);
                        } else {
                            entry.stand_ins.remove(&glyph_id);
                        }
                    }
                    return Source::Has;
                }
                Source::Rasterize { .. } => {
                    let fallback_to_pbf = !pbf_first && !self.glyph_url.is_empty();
                    return Source::Rasterize { had_failed, fallback_to_pbf };
                }
                Source::Needs(range) => return Source::Needs(range),
                #[cfg(not(target_family = "wasm"))]
                Source::Waits => return Source::Waits,
            }
        }
        Source::Lacks
    }

    /// Whether the PBF glyph `glyph_id` comes from glyph PBFs before local
    /// fonts.
    fn pbf_first(&self, glyph_id: GlyphID) -> bool {
        !(self.local.ideographs && glyph_id.char().is_some_and(i18n::allows_fixed_width_glyph_generation))
    }

    /// Whether `font_stack`'s glyph PBF has `glyph_id`.
    fn pbf_source(
        &self,
        font_stack: &FontStack,
        glyph_id: GlyphID,
        since: u64,
        failed: &mut GlyphRanges,
        had_failed: &mut bool,
    ) -> Source {
        if self.glyph_url.is_empty() {
            return Source::Lacks;
        }
        let range = glyph_range(glyph_id);
        match self.range_state(font_stack, range) {
            Some(RangeState::Loaded(Some(glyphs))) if glyphs.contains_key(&glyph_id) => Source::Has,
            Some(RangeState::Loaded(_)) => Source::Lacks,
            Some(RangeState::Failed { at }) if *at > since => {
                failed.insert((font_stack.clone(), range));
                *had_failed = true;
                Source::Lacks
            }
            _ => Source::Needs(range),
        }
    }

    /// Draws the PBF glyph `glyph_id` of `font_stack` from local fonts: the
    /// style's fallback font faces that cover it, in order, then the device
    /// font chosen for it, then the rasterizer.
    #[inline(never)]
    fn local_source(
        &mut self,
        font_stack: &FontStack,
        glyph_id: GlyphID,
        since: u64,
        wait_no_local: &[(FontStack, GlyphID)],
        failed: &mut GlyphRanges,
        had_failed: &mut bool,
    ) -> Source {
        if let Some(entry) = self.entries.get(font_stack) {
            // A stand-in's sources are looked at again, so that a failed
            // face is requested again.
            if entry.glyphs.contains_key(&glyph_id) && !entry.stand_ins.contains(&glyph_id) {
                return Source::Has;
            }
            if entry.no_local.contains(&glyph_id) {
                return Source::Lacks;
            }
        }
        let code = u32::from(glyph_id.code);
        let mut faces: Vec<GlyphFont> = Vec::new();
        if let Some(font_faces) = &self.font_faces {
            for face in font_faces.iter() {
                if face.name.is_empty()
                    && face.font != GlyphFont::SYSTEM
                    && face.ranges.iter().any(|&(first, last)| (first..=last).contains(&code))
                {
                    faces.push(face.font);
                }
            }
        }
        let mut local_failed = false;
        let mut glyph = None;
        for font in faces {
            match self.face_source(font_stack, font, glyph_id, since, failed, &mut local_failed) {
                Ok(None) => {}
                Ok(found) => {
                    glyph = found;
                    break;
                }
                Err(range) => return Source::Needs(range),
            }
        }
        #[cfg(not(target_family = "wasm"))]
        if glyph.is_none()
            && let Some(c) = glyph_id.char()
        {
            match self.device_font(font_stack, &[c]) {
                DeviceFont::Asked => return Source::Waits,
                DeviceFont::Chosen(Some(font)) => {
                    match self.face_source(font_stack, font, glyph_id, since, failed, &mut local_failed) {
                        Ok(found) => glyph = found,
                        Err(range) => return Source::Needs(range),
                    }
                }
                DeviceFont::Chosen(None) => {}
            }
        }
        *had_failed |= local_failed;
        if glyph.is_none() && self.entries.get(font_stack).is_some_and(|entry| entry.glyphs.contains_key(&glyph_id)) {
            // The stand-in the rasterizer drew.
            return Source::Has;
        }
        if glyph.is_none()
            && self.local.rasterizer.is_some()
            && !wait_no_local.iter().any(|(stack, id)| *id == glyph_id && stack == font_stack)
        {
            // Defer rasterization until no pending requests are in flight, so
            // all local glyphs for this font stack rasterize in one batch.
            return Source::Rasterize { had_failed: false, fallback_to_pbf: false };
        }
        let entry = self.entry_mut(font_stack);
        if let Some(glyph) = glyph {
            entry.glyphs.insert(glyph_id, Arc::new(Glyph { id: glyph_id, ..glyph }));
            Source::Has
        } else {
            // A face that failed may have the glyph: a later wait requests
            // its file again.
            if !local_failed {
                entry.no_local.insert(glyph_id);
            }
            Source::Lacks
        }
    }

    /// The PBF glyph `glyph_id` from `font_stack`'s font face of `font`:
    /// `Ok(None)` when the loaded face lacks it, or when the face's file
    /// failed to load during the wait that began at failure `since`, which
    /// adds the face's range to `failed`; `Err` with the face's range while
    /// it isn't loaded.
    fn face_source(
        &self,
        font_stack: &FontStack,
        font: GlyphFont,
        glyph_id: GlyphID,
        since: u64,
        failed: &mut GlyphRanges,
        local_failed: &mut bool,
    ) -> Result<Option<Glyph>, GlyphRange> {
        if self.has_shaper(font) {
            return Ok(self.face_glyph(font, glyph_id));
        }
        let range = glyph_range(GlyphID::with_type(0, font));
        match self.range_state(font_stack, range) {
            Some(RangeState::Loaded(_)) => Ok(self.face_glyph(font, glyph_id)),
            Some(RangeState::Failed { at }) if *at > since => {
                failed.insert((font_stack.clone(), range));
                *local_failed = true;
                Ok(None)
            }
            _ => Err(range),
        }
    }

    /// The glyph that the loaded font face of `font` maps the character of
    /// the PBF glyph `glyph_id` to, unshaped, as a PBF draws it.
    fn face_glyph(&self, font: GlyphFont, glyph_id: GlyphID) -> Option<Glyph> {
        let shaper = self.shaper(font)?;
        let mut glyph = shaper.rasterize(shaper.glyph_of(glyph_id.char()?)?);
        glyph.bitmap = transform_raster_to_sdf(&glyph.bitmap, 8.0, 0.25);
        Some(glyph)
    }

    /// Shapes each font-face text with its font, and the device's fonts'
    /// text with theirs, and adds the glyphs it shaped to `glyphs`.
    #[inline(never)]
    fn shape(&mut self, requests: &ShapeRequests, glyphs: &mut GlyphMap) -> ShapeResults {
        if self.shape_cache.revision != self.shaping_revision {
            self.shape_cache.clear(self.shaping_revision);
        }
        let mut results = ShapeResults::new();
        let mut missing_by_font: Vec<(GlyphFont, Vec<GlyphID>)> = Vec::new();
        let mut shaped_refs: Vec<(u64, Arc<ShapedText>)> = Vec::new();

        for (font_stack, font_types) in requests {
            let font_stack_hash = font_stack_hash(font_stack);
            let stack_results = results.entry(font_stack.clone()).or_default();
            for (&key, strs) in font_types {
                let (font, orientation) = key;
                // Snapshot cache hits before inserting new entries so a
                // mid-batch cache clear at `SHAPE_CACHE_TEXTS` never drops
                // results from this batch.
                let mut resolved_texts: Vec<(&Vec<char>, Arc<ShapedText>)> = Vec::with_capacity(strs.len());
                let mut missed_texts: Vec<&Vec<char>> = Vec::new();
                for str_ in strs {
                    if let Some(shaped) = self.shape_cache.get(font_stack, key, str_) {
                        resolved_texts.push((str_, Arc::clone(shaped)));
                    } else {
                        missed_texts.push(str_);
                    }
                }
                #[cfg(not(target_family = "wasm"))]
                if font == GlyphFont::SYSTEM {
                    // The device's fonts shape horizontally.
                    for str_ in std::mem::take(&mut missed_texts) {
                        let mut shaped = ShapedText::default();
                        for run in visual_runs(str_) {
                            self.shape_with_system_fonts(font_stack, &run, &mut shaped);
                        }
                        let shaped = Arc::new(shaped);
                        self.shape_cache.insert(font_stack, key, str_, Arc::clone(&shaped));
                        resolved_texts.push((str_, shaped));
                    }
                }
                if !missed_texts.is_empty() {
                    if let Some(shaper) = self.shaper(font) {
                        let mut all_runs: Vec<(Vec<char>, ShapeDirection)> = Vec::new();
                        let mut run_counts: Vec<usize> = Vec::with_capacity(missed_texts.len());
                        for &str_ in &missed_texts {
                            match orientation {
                                TextOrientation::Horizontal => {
                                    let runs = visual_runs(str_);
                                    run_counts.push(runs.len());
                                    for BiDiRun { text, rtl } in runs {
                                        all_runs.push((text, ShapeDirection::horizontal(rtl)));
                                    }
                                }
                                // Upright text runs down the line as written.
                                TextOrientation::Upright => {
                                    run_counts.push(1);
                                    all_runs.push((str_.clone(), ShapeDirection::TopToBottom));
                                }
                            }
                        }
                        let mut run_slices: Vec<(&[char], ShapeDirection)> = Vec::with_capacity(all_runs.len());
                        for (text, direction) in &all_runs {
                            run_slices.push((text.as_slice(), *direction));
                        }
                        let mut batch_out = shaper.shape_batch(&run_slices, self.language.as_deref()).into_iter();
                        for (str_, count) in missed_texts.into_iter().zip(run_counts) {
                            let mut combined = ShapedText::default();
                            for _ in 0..count {
                                if let Some(part) = batch_out.next() {
                                    combined.glyphs.extend(part.glyphs);
                                    combined.adjusts.extend(part.adjusts);
                                }
                            }
                            let shaped = Arc::new(combined);
                            self.shape_cache.insert(font_stack, key, str_, Arc::clone(&shaped));
                            resolved_texts.push((str_, shaped));
                        }
                    } else {
                        let empty = Arc::new(ShapedText::default());
                        for str_ in missed_texts {
                            self.shape_cache.insert(font_stack, key, str_, Arc::clone(&empty));
                            resolved_texts.push((str_, Arc::clone(&empty)));
                        }
                    }
                }

                let font_results = stack_results.entry(key).or_default();
                for (str_, shaped) in resolved_texts {
                    for &glyph_id in &shaped.glyphs {
                        if glyph_id.font != GlyphFont::FontPBF
                            && drawn(glyph_id)
                            && !self.face_glyphs.contains_key(&glyph_id)
                        {
                            let list = if let Some((_, list)) =
                                missing_by_font.iter_mut().find(|(f, _)| *f == glyph_id.font)
                            {
                                list
                            } else {
                                missing_by_font.push((glyph_id.font, Vec::new()));
                                let last = missing_by_font.len() - 1;
                                &mut missing_by_font[last].1
                            };
                            if !list.contains(&glyph_id) {
                                list.push(glyph_id);
                            }
                        }
                    }
                    shaped_refs.push((font_stack_hash, Arc::clone(&shaped)));
                    font_results.insert(str_.clone(), shaped);
                }
            }
        }

        // Batch-rasterize and SDF-transform all missing font-face glyphs once
        // per face, shared across all font stacks.
        for (font, ids) in missing_by_font {
            if let Some(shaper) = self.shaper(font) {
                for glyph in shaper.rasterize_sdf_batch(&ids) {
                    self.face_glyphs.insert(glyph.id, Arc::new(glyph));
                }
            }
        }

        for (font_stack_hash, shaped) in shaped_refs {
            let entry = glyphs.entry(font_stack_hash).or_default();
            for &glyph_id in &shaped.glyphs {
                entry.entry(glyph_id).or_insert_with(|| {
                    drawn(glyph_id)
                        .then(|| self.face_glyphs.get(&glyph_id).cloned().unwrap_or_else(|| Arc::new(Glyph::default())))
                });
            }
        }
        results
    }

    /// Shapes `run` with the device's fonts, a piece at a time: each piece
    /// the clusters that one face was chosen for. A cluster that no face
    /// draws, or whose face doesn't load, is left out.
    #[cfg(not(target_family = "wasm"))]
    fn shape_with_system_fonts(&self, font_stack: &FontStack, run: &BiDiRun, shaped: &mut ShapedText) {
        let device = self.entries.get(font_stack).map(|entry| &entry.device);
        let mut pieces: Vec<(GlyphFont, Vec<char>)> = Vec::new();
        for cluster in clusters(&run.text) {
            let Some(DeviceFont::Chosen(Some(font))) = device.and_then(|device| device.get(cluster)).copied() else {
                continue;
            };
            match pieces.last_mut() {
                Some((last, piece)) if *last == font => piece.extend_from_slice(cluster),
                _ => pieces.push((font, cluster.to_vec())),
            }
        }
        // A right-to-left run's later pieces lie to the left of its earlier
        // ones.
        if run.rtl {
            pieces.reverse();
        }
        for (font, piece) in pieces {
            if let Some(shaper) = self.shaper(font) {
                shaper.shape(&piece, ShapeDirection::horizontal(run.rtl), self.language.as_deref(), shaped);
            }
        }
    }

    /// `cluster`'s device font for `font_stack`: `Chosen(None)` without a
    /// chooser; `Asked` while it is being chosen, which asks the chooser
    /// about it at the end of the resolve the first time.
    #[cfg(not(target_family = "wasm"))]
    fn device_font(&mut self, font_stack: &FontStack, cluster: &[char]) -> DeviceFont {
        if self.local.chooser.is_none() {
            return DeviceFont::Chosen(None);
        }
        let entry = self.entry_mut(font_stack);
        if let Some(&state) = entry.device.get(cluster) {
            return state;
        }
        entry.device.insert(cluster.to_vec(), DeviceFont::Asked);
        if let Some((_, list)) = self.asks.iter_mut().find(|(stack, _)| stack == font_stack) {
            list.push(cluster.to_vec());
        } else {
            self.asks.push((font_stack.clone(), vec![cluster.to_vec()]));
        }
        DeviceFont::Asked
    }

    /// Has the chooser choose the device fonts of the clusters asked about
    /// since the last call, one task per font stack on `choices`, each of
    /// which sends its answer to `inbox`.
    #[cfg(not(target_family = "wasm"))]
    fn ask_device_fonts(&mut self, inbox: &InboxSender) {
        let Some(chooser) = &self.local.chooser else { return };
        for (font_stack, clusters) in std::mem::take(&mut self.asks) {
            let (chooser, inbox) = (Arc::clone(chooser), inbox.clone());
            self.choices.spawn(move || {
                let mut faces = Vec::with_capacity(clusters.len());
                for cluster in clusters {
                    let face = chooser.choose(&font_stack, &cluster);
                    faces.push((cluster, face));
                }
                inbox.send(TileEvent::DeviceFonts { font_stack, faces });
            });
        }
    }

    /// Loads `range` of `font_stack` from `data`, the font file its face
    /// holds, without a request.
    #[inline(never)]
    fn load_held(&mut self, font_stack: &FontStack, range: GlyphRange, data: FontData) {
        self.requests += 1;
        let id = self.requests;
        let retry = self.has_failed(font_stack, range);
        self.set_range(font_stack, range, RangeState::Loading { id, request: None, retry });
        self.events.push(RendererEvent::GlyphsRequested { font_stack: font_stack.clone(), range });
        self.process_data(Ok(Some(GlyphData::Font(data))), font_stack, range, id);
    }

    #[inline(never)]
    fn request_range(
        &mut self,
        font_stack: &FontStack,
        range: GlyphRange,
        file_source: &Arc<dyn FileSource>,
        inbox: &InboxSender,
    ) {
        enum BackgroundWork {
            Pbf(Arc<GlyphCache>),
            #[cfg(not(target_family = "wasm"))]
            Font(Arc<dyn FontFaceEngine>, u16),
        }

        self.requests += 1;
        let id = self.requests;
        let resource = if range.font == GlyphFont::FontPBF {
            Resource::glyphs(&self.glyph_url, font_stack, (range.first, range.second))
        } else {
            let url = self.face(range.font).map(|face| face.url.as_str()).unwrap_or_default();
            if url.is_empty() {
                // The request of an empty URL fails, as the glyphs do.
                crate::log_error!(target: log_target::STYLE, font_face = range.font.id(), "A font face has no URL");
            }
            Resource::font_face(url)
        };

        self.events.push(RendererEvent::GlyphsRequested { font_stack: font_stack.clone(), range });

        let inbox = inbox.clone();
        let callback_font_stack = font_stack.clone();
        let background = if range.font == GlyphFont::FontPBF {
            Some((self.pool.clone(), BackgroundWork::Pbf(Arc::clone(&self.glyph_cache))))
        } else {
            #[cfg(not(target_family = "wasm"))]
            if self.engine.supports_background_load() {
                let weight = self.face(range.font).map_or(REGULAR_WEIGHT as u16, |face| face.weight);
                Some((self.pool.clone(), BackgroundWork::Font(Arc::clone(&self.engine), weight)))
            } else {
                None
            }
            #[cfg(target_family = "wasm")]
            None
        };
        // Only the first answer applies: the range is no longer loading once
        // it has one. A revalidation's not-modified isn't an answer.
        let mut answered = false;
        let (req, responder) = Request::new(move |response: Response| {
            if response.not_modified || std::mem::replace(&mut answered, true) {
                return;
            }
            let font_stack = callback_font_stack.clone();
            let inbox = inbox.clone();
            match (font_data(response), &background) {
                (Ok(Some(data)), Some((pool, work))) => {
                    let work = match work {
                        BackgroundWork::Pbf(cache) => BackgroundWork::Pbf(Arc::clone(cache)),
                        #[cfg(not(target_family = "wasm"))]
                        BackgroundWork::Font(engine, weight) => BackgroundWork::Font(Arc::clone(engine), *weight),
                    };
                    pool.spawn(move || {
                        let result = match work {
                            BackgroundWork::Pbf(cache) => parse_glyphs(range, &data, &cache),
                            #[cfg(not(target_family = "wasm"))]
                            BackgroundWork::Font(engine, weight) => {
                                Ok(Some(GlyphData::Shaper(engine.load_background(range.font, data, weight))))
                            }
                        };
                        inbox.send(TileEvent::Glyphs { font_stack, range, id, result });
                    });
                }
                (result, _) => {
                    let result = result.map(|data| data.map(GlyphData::Font));
                    inbox.send(TileEvent::Glyphs { font_stack, range, id, result });
                }
            }
        });
        let retry = self.has_failed(font_stack, range);
        file_source.load(&resource, responder);
        self.set_range(font_stack, range, RangeState::Loading { id, request: Some(req), retry });
    }

    /// Whether `font_stack`'s `range` failed to load, or is loading again
    /// after it did.
    fn has_failed(&self, font_stack: &FontStack, range: GlyphRange) -> bool {
        matches!(
            self.range_state(font_stack, range),
            Some(RangeState::Failed { .. } | RangeState::Loading { retry: true, .. })
        )
    }

    fn set_range(&mut self, font_stack: &FontStack, range: GlyphRange, state: RangeState) {
        self.entry_mut(font_stack).ranges.insert(range, state);
    }

    /// Takes in the answer to request `id`, the glyphs of `range` of
    /// `font_stack` or the error that failed it.
    fn process_data(&mut self, result: GlyphResult, font_stack: &FontStack, range: GlyphRange, id: u64) {
        let (data, error) = match result {
            Ok(data) => (data, None),
            Err(error) => (None, Some(error)),
        };
        let mut range_glyphs = None;
        let mut shaper_loaded = false;
        match data {
            Some(GlyphData::Glyphs(glyphs)) => range_glyphs = Some(glyphs),
            Some(GlyphData::Font(data)) => {
                if self.defer_until_engine_ready(&data, font_stack, range, id) {
                    return;
                }
                shaper_loaded = self.load_shaper(range.font, data);
            }
            #[cfg(not(target_family = "wasm"))]
            Some(GlyphData::Shaper(Some(shaper))) => {
                self.insert_shaper(range.font, Rc::new(SharedShaper(shaper)));
                shaper_loaded = true;
            }
            #[cfg(not(target_family = "wasm"))]
            Some(GlyphData::Shaper(None)) => {}
            None => {}
        }
        if shaper_loaded {
            let id = GlyphID::with_type(0, range.font);
            self.entry_mut(font_stack).glyphs.insert(id, Arc::new(Glyph { id, ..Glyph::default() }));
        }

        self.revision += 1;
        if range.font != GlyphFont::FontPBF {
            self.shaping_revision += 1;
        }
        if let Some(error) = error {
            self.failures += 1;
            self.set_range(font_stack, range, RangeState::Failed { at: self.failures });
            #[cfg(not(target_family = "wasm"))]
            {
                let range_name = if range.font == GlyphFont::FontPBF {
                    format!("{}-{}", range.first, range.second)
                } else {
                    format!("{} (font file)", range.font.id())
                };
                crate::log_error!(
                    target: log_target::STYLE,
                    range = range_name,
                    font_stack = crate::text::font_stack::font_stack_to_string(font_stack),
                    error = %error,
                    "Failed to load a glyph range"
                );
            }
            #[cfg_attr(target_family = "wasm", expect(clippy::clone_on_copy, reason = "Error is !Copy on native"))]
            self.events.push(RendererEvent::GlyphsError {
                font_stack: font_stack.clone(),
                range,
                error: error.clone(),
            });
            self.events.push(RendererEvent::ResourceError(error));
        } else {
            let clear_stand_ins = |entry: &mut Entry| {
                for glyph_id in std::mem::take(&mut entry.stand_ins) {
                    entry.glyphs.remove(&glyph_id);
                }
            };
            if range.font == GlyphFont::FontPBF {
                if self.has_failed(font_stack, range) {
                    self.recovered.insert((font_stack.clone(), range));
                    if let Some(entry) = self.entries.get_mut(font_stack) {
                        clear_stand_ins(entry);
                    }
                }
            } else {
                // Shared font faces satisfy every stack that previously failed
                // to load `range`, so report recovery and clear stand-ins for
                // all affected stacks.
                for (stack, entry) in &mut self.entries {
                    let failed_before = matches!(
                        entry.ranges.get(&range),
                        Some(RangeState::Failed { .. } | RangeState::Loading { retry: true, .. })
                    );
                    if failed_before {
                        self.recovered.insert((stack.clone(), range));
                        clear_stand_ins(entry);
                        if stack != font_stack {
                            entry.ranges.insert(range, RangeState::Loaded(None));
                        }
                    }
                }
            }
            self.set_range(font_stack, range, RangeState::Loaded(range_glyphs));
            self.events.push(RendererEvent::GlyphsLoaded { font_stack: font_stack.clone(), range });
        }
    }

    /// Drops the glyphs and pending requests of the font stacks not in
    /// `keep`. A tile still waiting for them requests them again.
    pub(crate) fn evict(&mut self, keep: &VecSet<FontStack>) {
        let before = self.entries.len();
        self.entries.retain(|font_stack, _| keep.contains(font_stack));
        if self.entries.len() != before {
            self.revision += 1;
            self.shaping_revision += 1;
        }
    }

    #[cfg(test)]
    pub(crate) fn glyph(&self, font_stack: &FontStack, glyph_id: GlyphID) -> Arc<Glyph> {
        if glyph_id.font != GlyphFont::FontPBF {
            return self.face_glyphs.get(&glyph_id).cloned().unwrap_or_else(|| Arc::new(Glyph::default()));
        }
        self.entries
            .get(font_stack)
            .and_then(|entry| entry.find_glyph(glyph_id))
            .unwrap_or_else(|| Arc::new(Glyph::default()))
    }

    /// Shapes text from font files in `language`, a BCP 47 tag, from now on:
    /// `None` for the fonts' default forms.
    pub(crate) fn set_language(&mut self, language: Option<&str>) {
        if self.language.as_deref() != language {
            self.language = language.map(Box::from);
            self.revision += 1;
            self.shaping_revision += 1;
            self.shape_cache.clear(self.shaping_revision);
        }
    }

    /// Sets the style's font faces. Once a style has font faces, the engine
    /// gets ready to load them while their files download.
    pub(crate) fn set_font_faces(&mut self, faces: Option<Arc<FontFaces>>) {
        let has_faces = faces.as_ref().is_some_and(|faces| !faces.is_empty());
        let same = match (&self.font_faces, &faces) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.revision += 1;
            self.shaping_revision += 1;
            self.shape_cache.clear(self.shaping_revision);
            // Style face IDs can be reassigned when the style changes; keep
            // only loaded device fonts and invalidate style font-face ranges
            // so the new style's faces are requested and loaded.
            #[cfg(not(target_family = "wasm"))]
            let is_device = |font: GlyphFont| self.device_faces.iter().any(|face| face.font == font);
            #[cfg(target_family = "wasm")]
            let is_device = |_font: GlyphFont| false;
            #[cfg(not(target_family = "wasm"))]
            {
                let mut i = 0;
                while i < self.shapers.len() {
                    if is_device(self.shapers[i].0) {
                        i += 1;
                    } else {
                        self.shapers.swap_remove(i);
                    }
                }
                self.face_glyphs.retain(|id, _| is_device(id.font));
                let mut i = 0;
                while i < self.deferred_responses.len() {
                    if is_device(self.deferred_responses[i].2.font) {
                        i += 1;
                    } else {
                        self.deferred_responses.swap_remove(i);
                    }
                }
            }
            #[cfg(target_family = "wasm")]
            {
                self.shapers.clear();
                self.face_glyphs.clear();
                self.deferred_responses.clear();
            }
            for entry in self.entries.values_mut() {
                for (range, state) in std::mem::take(&mut entry.ranges) {
                    if range.font == GlyphFont::FontPBF || is_device(range.font) {
                        entry.ranges.insert(range, state);
                    }
                }
                entry.glyphs.retain(|id, _| id.font == GlyphFont::FontPBF || is_device(id.font));
                entry.no_local.clear();
            }
        }
        self.font_faces = faces;
        if has_faces {
            self.prepare_engine();
        }
    }

    /// Asks the engine to get ready, once.
    fn prepare_engine(&mut self) {
        if std::mem::replace(&mut self.engine_prepared, true) {
            return;
        }
        let (readiness, wake) = (Arc::clone(&self.engine_readiness), Arc::clone(&self.wake));
        self.engine.prepare(Box::new(move |result| {
            if let Err(error) = &result {
                crate::log_error!(target: log_target::GLYPH, error = %error, "Font faces can't be loaded");
            }
            let waiting = {
                let mut readiness = readiness.lock();
                readiness.result = Some(result);
                std::mem::take(&mut readiness.waiting)
            };
            if waiting {
                wake();
            }
        }));
    }

    /// Whether `data`, a font file, has to wait for the engine: if so, keeps
    /// it for `update`, which parses it once the engine reports back.
    fn defer_until_engine_ready(
        &mut self,
        data: &FontData,
        font_stack: &FontStack,
        range: GlyphRange,
        id: u64,
    ) -> bool {
        self.prepare_engine();
        let mut readiness = self.engine_readiness.lock();
        if readiness.result.is_some() {
            return false;
        }
        self.deferred_responses.push((data.clone(), font_stack.clone(), range, id));
        readiness.waiting = true;
        true
    }

    fn has_shaper(&self, font: GlyphFont) -> bool {
        self.shapers.iter().any(|(f, _)| *f == font)
    }

    fn insert_shaper(&mut self, font: GlyphFont, shaper: Rc<dyn FontFaceShaper>) {
        if let Some((_, existing)) = self.shapers.iter_mut().find(|(f, _)| *f == font) {
            *existing = shaper;
        } else {
            self.shapers.push((font, shaper));
        }
    }

    /// The loaded shaper of the face `font`, shared across font stacks.
    fn shaper(&self, font: GlyphFont) -> Option<Rc<dyn FontFaceShaper>> {
        self.shapers.iter().find(|(f, _)| *f == font).map(|(_, s)| Rc::clone(s))
    }

    /// Loads the font face `data`; false, as for an invalid font, when the
    /// engine failed to get ready.
    fn load_shaper(&mut self, font: GlyphFont, data: FontData) -> bool {
        if self.has_shaper(font) {
            return true;
        }
        if !matches!(self.engine_readiness.lock().result, Some(Ok(()))) {
            return false;
        }
        let weight = self.face(font).map_or(REGULAR_WEIGHT as u16, |face| face.weight);
        let Some(shaper) = self.engine.load(font, data, weight) else {
            return false;
        };
        self.insert_shaper(font, Rc::from(shaper));
        true
    }

    /// The style's or app's face of `font`, else the device's.
    fn face(&self, font: GlyphFont) -> Option<&FontFace> {
        if font == GlyphFont::FontPBF {
            return None;
        }
        if let Some(faces) = &self.font_faces {
            for face in faces.iter() {
                if face.font == font {
                    return Some(face);
                }
            }
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.device_faces.iter().find(|face| face.font == font)
        }
        #[cfg(target_family = "wasm")]
        None
    }
}

/// `text`'s clusters, which one font draws: each character with the marks
/// and joiners after it (`i18n::extends_previous`).
#[cfg(not(target_family = "wasm"))]
fn clusters(text: &[char]) -> impl Iterator<Item = &[char]> {
    text.chunk_by(|_, &next| i18n::extends_previous(next))
}

/// What `response`, which isn't a not-modified one, brought: `None` when it
/// had no content.
fn font_data(response: Response) -> Result<Option<FontData>, Error> {
    match response.error {
        Some(error) => Err(Error::failed(error.message)),
        None => Ok((!response.no_content).then(|| FontData::from(response.data.unwrap_or_default()))),
    }
}

/// The glyphs of `range`'s glyph PBF `data`, interned in `cache`.
fn parse_glyphs(range: GlyphRange, data: &FontData, cache: &GlyphCache) -> GlyphResult {
    let glyphs = parse_glyph_pbf(range, data.as_bytes()).map_err(|error| crate::eng_err!(Failed, error.to_string()))?;
    Ok(Some(GlyphData::Glyphs(cache.intern_range(glyphs))))
}

/// Whether `glyph_id` is a glyph a layout draws: a font face's glyph 0 only
/// marks its font file as a dependency.
fn drawn(glyph_id: GlyphID) -> bool {
    glyph_id.code != 0 || glyph_id.font == GlyphFont::FontPBF
}

/// A local glyph's coverage as a signed distance field, reusing `scratch`.
fn to_sdf_with(mut glyph: Glyph, scratch: &mut SdfScratch) -> Glyph {
    let radius = if glyph.metrics.is_double_resolution { 16.0 } else { 8.0 };
    glyph.bitmap = transform_raster_to_sdf_with(&glyph.bitmap, radius, 0.25, scratch);
    glyph
}

/// What a source of a PBF glyph has of it.
#[derive(Clone, Copy)]
enum Source {
    /// The glyph, now in the store.
    Has,
    /// Not the glyph.
    Lacks,
    /// Deferred to the local glyph rasterizer once no requests are pending.
    Rasterize { had_failed: bool, fallback_to_pbf: bool },
    /// The range it waits for.
    Needs(GlyphRange),
    /// Its device font is being chosen.
    #[cfg(not(target_family = "wasm"))]
    Waits,
}

#[cfg(test)]
#[path = "glyph_store_test.rs"]
mod tests;
