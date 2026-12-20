//! Cuts GeoJSON features into vector tiles, as geojson-vt does, from their
//! places in the world square that tile 0/0/0 covers, with y down.
//!
//! [`TileIndex`] takes the features once, simplifies their lines for its
//! maximum zoom and ranks each point by how much it matters, so that a tile
//! at any zoom keeps the points that matter at that zoom. It cuts tiles down
//! to a shallow zoom up front, and deeper ones on request, from the nearest
//! tile above that it kept the features of. Tile output coordinates are
//! materialized lazily on first request, and dynamically sliced tiles are
//! bounded by an LRU cap while preserving the pinned base index tiles.
//! [`cut_tile`] cuts one tile without an index.
//!
//! A tile of the index that holds a part of a polygon holds the polygon
//! whole beside it, if it is under [`WHOLE_POLYGON_TILES`] tiles across and
//! has no more points than a building's footprint
//! ([`FeatureParts::whole_polygons`]): what a layer lays out over a whole
//! polygon, such as a pitched roof, then comes out the same in each tile
//! that the polygon reaches into.

mod clip;
mod convert;
mod geometry;
mod output;
mod simplify;

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use clip::{NONE_WHOLE, clip as clip_axis};
use geometry::{Bbox, SharedFeature, X, Y};
use mln_engine::tile::FeatureParts;
use mln_engine::tile::cut::WHOLE_POLYGON_TILES;
use mln_style::hash::HashMap;
use output::Tile;
use parking_lot::{Mutex, RwLock};

use crate::sources::geojson::TileFeatures;

/// Default maximum number of dynamically sliced (non-pinned) tiles retained in
/// a [`TileIndex`]. Exceeding this triggers LRU eviction down to 75% capacity,
/// always preserving the pinned base tiles built during construction.
const DEFAULT_MAX_DYNAMIC_TILES: usize = 512;

/// How tiles are cut and written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileOptions {
    /// How far simplifying may move a line, in tile units.
    pub tolerance: f64,
    /// The size of a tile, in tile units.
    pub extent: u16,
    /// How far past its edges a tile has its features, in tile units.
    pub buffer: u16,
    /// Whether a line's pieces say where along the line they start and end,
    /// for line gradients.
    pub line_metrics: bool,
}

impl Default for TileOptions {
    fn default() -> Self {
        TileOptions { tolerance: 3.0, extent: 4096, buffer: 64, line_metrics: false }
    }
}

impl TileOptions {
    /// How many tiles across a polygon has to be for a tile that holds a
    /// part of it not to hold the whole of it too: [`WHOLE_POLYGON_TILES`],
    /// or fewer with a buffer so wide that a whole polygon reaching into it
    /// could end past the coordinates a tile holds.
    fn whole_polygon_tiles(&self) -> f64 {
        let (extent, buffer) = (f64::from(self.extent), f64::from(self.buffer));
        ((f64::from(i16::MAX) - buffer) / extent - 1.0).clamp(0.0, f64::from(WHOLE_POLYGON_TILES))
    }
}

/// How a [`TileIndex`] cuts tiles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub tile: TileOptions,
    /// The deepest zoom with tiles, at most [`MAX_ZOOM`]. Its tiles keep
    /// every point.
    pub max_zoom: u8,
    /// The deepest zoom that the index cuts up front.
    pub index_max_zoom: u8,
    /// The most points that a tile cut up front keeps without being cut
    /// further.
    pub index_max_points: u32,
    /// Whether the world wraps around the antimeridian, so that a tile at
    /// its left or right edge has what lies past it, from the other side.
    /// A world that doesn't ends at the square's edges: the index cuts its
    /// features at the tile buffer around the square, and a tile past its
    /// last column is empty.
    pub wrap: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { tile: TileOptions::default(), max_zoom: 18, index_max_zoom: 5, index_max_points: 100_000, wrap: true }
    }
}

/// The deepest [`Options::max_zoom`]. A deeper one counts as this.
pub const MAX_ZOOM: u8 = 31;

/// Why a tile can't be cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("tile zoom {0} is past the maximum zoom")]
    ZoomPastMax(u8),
    #[error("tile row {y} is past the last row of zoom {z}")]
    RowPastEnd { z: u8, y: u32 },
}

/// A tile's position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct TileId {
    z: u8,
    x: u32,
    y: u32,
}

impl TileId {
    const ROOT: TileId = TileId { z: 0, x: 0, y: 0 };

    fn parent(self) -> Option<TileId> {
        (self.z > 0).then(|| TileId { z: self.z - 1, x: self.x / 2, y: self.y / 2 })
    }

    fn child(self, dx: u32, dy: u32) -> TileId {
        TileId { z: self.z + 1, x: self.x * 2 + dx, y: self.y * 2 + dy }
    }

    /// The tile below `self` on the way to `other`, which is below it.
    fn child_toward(self, other: TileId) -> TileId {
        let shift = other.z - self.z - 1;
        TileId { z: self.z + 1, x: other.x >> shift, y: other.y >> shift }
    }

    /// Whether `self` is `other` or above it.
    fn contains(self, other: TileId) -> bool {
        self.z <= other.z && other.x >> (other.z - self.z) == self.x && other.y >> (other.z - self.z) == self.y
    }
}

/// A tile that the index cut.
struct Node {
    /// Output tile features, materialized lazily on first request so
    /// intermediate zoom levels and unrequested sibling quadrants avoid
    /// projecting, filtering, and rewinding coordinates.
    parts: OnceLock<Arc<FeatureParts>>,
    bbox: Bbox,
    /// The features clipped to this tile, kept so descendants can be cut (or
    /// re-cut after eviction) and so `parts` can be materialized on demand.
    source: Vec<SharedFeature>,
    /// Serializes cutting this node's four children so concurrent requests
    /// cut them once. Lock order is strictly top-down (`z` before `z + 1`),
    /// and `tiles` is never held while acquiring `cutting`.
    cutting: Mutex<()>,
    /// Whether this node belongs to the up-front base index and is exempt from
    /// LRU eviction.
    pinned: bool,
    /// Monotonic access tick for LRU eviction of dynamically sliced nodes.
    last_used: AtomicU64,
}

impl Node {
    fn parts(&self, id: TileId, options: &Options) -> Arc<FeatureParts> {
        Arc::clone(self.parts.get_or_init(|| {
            if self.source.is_empty() {
                return Arc::default();
            }
            let tolerance = if id.z == options.max_zoom {
                0.0
            } else {
                options.tile.tolerance / (2f64.powi(i32::from(id.z)) * f64::from(options.tile.extent))
            };
            let whole_under = options.tile.whole_polygon_tiles() / 2f64.powi(i32::from(id.z));
            let tile =
                Tile::new(&self.source, id, options.tile.extent, tolerance, whole_under, options.tile.line_metrics);
            Arc::new(FeatureParts { features: Arc::new(tile.features), whole_polygons: tile.whole_polygons })
        }))
    }
}

/// GeoJSON features, cut into tiles up to a maximum zoom. Tiles can be cut
/// from several threads at once.
pub struct TileIndex {
    options: Options,
    tiles: RwLock<HashMap<TileId, Arc<Node>>>,
    max_dynamic_tiles: usize,
    dynamic_count: AtomicUsize,
    clock: AtomicU64,
}

impl std::fmt::Debug for TileIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TileIndex").field("options", &self.options).finish_non_exhaustive()
    }
}

impl TileIndex {
    /// Indexes `features`, whose positions are their places in the world
    /// square, for tiles. It keeps what lies within the tile buffer above
    /// and below the square, and in a world that doesn't wrap, beside it.
    #[must_use]
    pub fn new(features: &[mln_style::feature::Feature<f64>], options: Options) -> Self {
        let options = Options { max_zoom: options.max_zoom.min(MAX_ZOOM), ..options };
        let tile = &options.tile;
        let tolerance = tile.tolerance / f64::from(tile.extent) / 2f64.powi(i32::from(options.max_zoom));
        let converted = convert::convert(features, tolerance, tile.line_metrics);
        Self::from_converted(converted, options, DEFAULT_MAX_DYNAMIC_TILES)
    }

    /// Like [`new`](Self::new), taking ownership of `features` so each
    /// feature's property map and id are moved instead of cloned.
    #[must_use]
    pub fn from_features(features: Vec<mln_style::feature::Feature<f64>>, options: Options) -> Self {
        let options = Options { max_zoom: options.max_zoom.min(MAX_ZOOM), ..options };
        let tile = &options.tile;
        let tolerance = tile.tolerance / f64::from(tile.extent) / 2f64.powi(i32::from(options.max_zoom));
        let converted = convert::convert_owned(features, tolerance, tile.line_metrics);
        Self::from_converted(converted, options, DEFAULT_MAX_DYNAMIC_TILES)
    }

    #[cfg(test)]
    fn with_max_dynamic_tiles(
        features: &[mln_style::feature::Feature<f64>],
        options: Options,
        max_dynamic_tiles: usize,
    ) -> Self {
        let options = Options { max_zoom: options.max_zoom.min(MAX_ZOOM), ..options };
        let tile = &options.tile;
        let tolerance = tile.tolerance / f64::from(tile.extent) / 2f64.powi(i32::from(options.max_zoom));
        let converted = convert::convert(features, tolerance, tile.line_metrics);
        Self::from_converted(converted, options, max_dynamic_tiles)
    }

    fn from_converted(features: Vec<SharedFeature>, options: Options, max_dynamic_tiles: usize) -> Self {
        let tile = &options.tile;
        let buffer = f64::from(tile.buffer) / f64::from(tile.extent);
        let features = if options.wrap {
            clip::wrap(features, buffer, tile.line_metrics)
        } else {
            clip::clip_to_world::<X>(features, buffer, tile.line_metrics)
        };
        let features = clip::clip_to_world::<Y>(features, buffer, tile.line_metrics);
        let index = TileIndex {
            options,
            tiles: RwLock::new(HashMap::default()),
            max_dynamic_tiles,
            dynamic_count: AtomicUsize::new(0),
            clock: AtomicU64::new(1),
        };
        let _ = index.add(Cow::Owned(features), TileId::ROOT, None);
        index
    }

    fn next_tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::Relaxed)
    }

    fn touch(&self, node: &Node) {
        if !node.pinned {
            node.last_used.store(self.next_tick(), Ordering::Relaxed);
        }
    }

    /// Evicts the least-recently-used dynamically sliced tiles down to 75% of
    /// `max_dynamic_tiles`, always retaining pinned base tiles.
    fn maybe_evict(&self) {
        if self.dynamic_count.load(Ordering::Relaxed) <= self.max_dynamic_tiles {
            return;
        }
        let mut tiles = self.tiles.write();
        let mut dynamic: Vec<(TileId, u64)> = tiles
            .iter()
            .filter(|(_, node)| !node.pinned)
            .map(|(&id, node)| (id, node.last_used.load(Ordering::Relaxed)))
            .collect();
        if dynamic.len() <= self.max_dynamic_tiles {
            self.dynamic_count.store(dynamic.len(), Ordering::Relaxed);
            return;
        }
        let keep = self.max_dynamic_tiles * 3 / 4;
        let evict_count = dynamic.len().saturating_sub(keep);
        if evict_count > 0 {
            dynamic.select_nth_unstable_by_key(evict_count - 1, |&(_, tick)| tick);
            for &(id, _) in &dynamic[..evict_count] {
                tiles.remove(&id);
            }
        }
        self.dynamic_count.store(dynamic.len().saturating_sub(evict_count), Ordering::Relaxed);
    }

    /// The features of tile `x`, `y` at zoom `z`, cut now if they aren't
    /// yet. Columns wrap around a world that wraps; in one that doesn't, a
    /// tile past the last column is empty.
    pub fn tile(&self, z: u8, x: u32, y: u32) -> Result<Arc<TileFeatures>, Error> {
        self.parts(z, x, y).map(|parts| Arc::clone(&parts.features))
    }

    /// [`tile`](Self::tile), with the polygons whole that the tile holds a
    /// part of.
    pub fn parts(&self, z: u8, x: u32, y: u32) -> Result<Arc<FeatureParts>, Error> {
        if z > self.options.max_zoom {
            return Err(Error::ZoomPastMax(z));
        }
        let z2 = 1u64 << z;
        if u64::from(y) >= z2 {
            return Err(Error::RowPastEnd { z, y });
        }
        if !self.options.wrap && u64::from(x) >= z2 {
            return Ok(Arc::default());
        }
        // `x % z2` is less than `z2`, at most 2^31.
        let id = TileId { z, x: (u64::from(x) % z2) as u32, y };

        loop {
            let (ancestor, node) = {
                let tiles = self.tiles.read();
                if let Some(node) = tiles.get(&id) {
                    let node = Arc::clone(node);
                    drop(tiles);
                    self.touch(&node);
                    return Ok(node.parts(id, &self.options));
                }
                // The root tile is always there.
                let Some(nearest) = std::iter::successors(id.parent(), |t| t.parent())
                    .find_map(|t| tiles.get(&t).map(|node| (t, Arc::clone(node))))
                else {
                    return Ok(Arc::default());
                };
                nearest
            };
            self.touch(&node);
            let cutting = node.cutting.lock();
            // Another request may have cut the tiles below while this one
            // waited for the lock: then it starts over from them.
            if self.tiles.read().contains_key(&ancestor.child_toward(id)) {
                continue;
            }
            let target_node =
                if node.source.is_empty() { None } else { self.cut_below(&node.source, ancestor, node.bbox, Some(id)) };
            drop(cutting);
            self.maybe_evict();
            return Ok(target_node.map_or_else(Arc::default, |node| node.parts(id, &self.options)));
        }
    }

    /// Adds tile `id`, cut from `features`, and cuts the tiles below it: down
    /// to `target` with one, or down to the index's limits without. Returns
    /// the node for `target` when `Some(target)` is reached.
    fn add(&self, features: Cow<'_, [SharedFeature]>, id: TileId, target: Option<TileId>) -> Option<Arc<Node>> {
        let options = &self.options;
        let mut bbox = Bbox::EMPTY;
        let mut num_points = 0u32;
        for feature in features.iter() {
            bbox.extend(feature.bbox);
            num_points = num_points.saturating_add(feature.num_points);
        }

        let deeper = !features.is_empty() && id.z < options.max_zoom;
        let cut_below = deeper
            && match target {
                None => id.z < options.index_max_zoom && num_points > options.index_max_points,
                Some(target) => id.z < target.z && id.contains(target),
            };
        let pinned = target.is_none();
        let tick = if pinned { 0 } else { self.next_tick() };
        let node = Arc::new(Node {
            parts: OnceLock::new(),
            bbox,
            source: features.into_owned(),
            cutting: Mutex::new(()),
            pinned,
            last_used: AtomicU64::new(tick),
        });
        // A request that finds the tile before the tiles below it are cut
        // waits for them.
        let cutting = cut_below.then(|| node.cutting.lock());
        {
            let mut tiles = self.tiles.write();
            match tiles.entry(id) {
                Entry::Vacant(slot) => {
                    slot.insert(Arc::clone(&node));
                    if !pinned {
                        self.dynamic_count.fetch_add(1, Ordering::Relaxed);
                    }
                }
                Entry::Occupied(slot) => {
                    let existing = Arc::clone(slot.get());
                    drop(tiles);
                    drop(cutting);
                    return (target == Some(id)).then_some(existing);
                }
            }
        }
        let result = if cut_below {
            self.cut_below(&node.source, id, bbox, target)
        } else {
            (target == Some(id)).then_some(Arc::clone(&node))
        };
        drop(cutting);
        result
    }

    /// Cuts the four tiles below tile `id` from `features`, its features,
    /// which `bbox` bounds.
    fn cut_below(
        &self,
        features: &[SharedFeature],
        id: TileId,
        bbox: Bbox,
        target: Option<TileId>,
    ) -> Option<Arc<Node>> {
        let line_metrics = self.options.tile.line_metrics;
        let z2 = 2f64.powi(i32::from(id.z));
        let p = 0.5 * f64::from(self.options.tile.buffer) / f64::from(self.options.tile.extent);
        // The tiles below are half as wide.
        let whole = 0.5 * self.options.tile.whole_polygon_tiles() / z2;
        let mut found = None;
        for dx in 0..2 {
            let c0 = id.child(dx, 0);
            let c1 = id.child(dx, 1);
            if let Some(t) = target
                && !c0.contains(t)
                && !c1.contains(t)
            {
                let tiles = self.tiles.read();
                if tiles.contains_key(&c0) && tiles.contains_key(&c1) {
                    continue;
                }
            }
            let x = f64::from(id.x) + 0.5 * f64::from(dx);
            let (x1, x2) = ((x - p) / z2, (x + 0.5 + p) / z2);
            let column = clip_axis::<X>(features, x1, x2, bbox.min.x, bbox.max.x, whole, line_metrics);
            for dy in 0..2 {
                let child_id = id.child(dx, dy);
                if let Some(t) = target
                    && !child_id.contains(t)
                    && self.tiles.read().contains_key(&child_id)
                {
                    continue;
                }
                let y = f64::from(id.y) + 0.5 * f64::from(dy);
                let (y1, y2) = ((y - p) / z2, (y + 0.5 + p) / z2);
                let quadrant = clip_axis::<Y>(&column, y1, y2, bbox.min.y, bbox.max.y, whole, line_metrics);
                if let Some(node) = self.add(quadrant, child_id, target) {
                    found = Some(node);
                }
            }
        }
        found
    }
}

/// Cuts tile `x`, `y` at zoom `z` from `features`, whose positions are their
/// places in the world square, without an index. `wrap` also gives it what
/// lies past the antimeridian. `clip` cuts away what lies past its buffer;
/// without it, the tile also keeps what lies farther, up to the coordinates
/// that its layers' vertices hold, which is about two tiles before its edges
/// and one after them. A vertex past those would move onto them one axis at
/// a time, and bend its line. The tile has no polygon whole beside a part of it, as an index's
/// tiles do.
#[must_use]
pub fn cut_tile(
    features: &[mln_style::feature::Feature<f64>],
    z: u8,
    x: u32,
    y: u32,
    options: &TileOptions,
    wrap: bool,
    clip: bool,
) -> TileFeatures {
    let z2 = 2f64.powi(i32::from(z));
    let tolerance = options.tolerance / f64::from(options.extent) / z2;
    let converted = convert::convert(features, tolerance, options.line_metrics);
    cut_converted(converted, TileId { z, x, y }, z2, tolerance, options, wrap, clip)
}

/// Like [`cut_tile`], taking ownership of `features` so property maps and ids
/// are moved instead of cloned.
#[must_use]
pub fn cut_tile_owned(
    features: Vec<mln_style::feature::Feature<f64>>,
    z: u8,
    x: u32,
    y: u32,
    options: &TileOptions,
    wrap: bool,
    clip: bool,
) -> TileFeatures {
    let z2 = 2f64.powi(i32::from(z));
    let tolerance = options.tolerance / f64::from(options.extent) / z2;
    let converted = convert::convert_owned(features, tolerance, options.line_metrics);
    cut_converted(converted, TileId { z, x, y }, z2, tolerance, options, wrap, clip)
}

fn cut_converted(
    mut features: Vec<SharedFeature>,
    id: TileId,
    z2: f64,
    tolerance: f64,
    options: &TileOptions,
    wrap: bool,
    clip: bool,
) -> TileFeatures {
    let buffer = f64::from(options.buffer) / f64::from(options.extent);
    if wrap {
        features = clip::wrap(features, buffer, options.line_metrics);
    }
    // How far before and after the tile's edges a vertex holds a coordinate,
    // in tiles: half an `i16`'s range, as a vertex keeps a flag beside it. A
    // buffer wider than that is cut there too.
    let extent = f64::from(options.extent);
    let (before, after) = (-f64::from(i16::MIN / 2) / extent, f64::from(i16::MAX / 2) / extent - 1.0);
    let (before, after) =
        if clip || options.line_metrics { (buffer.min(before), buffer.min(after)) } else { (before, after) };
    let mut bbox = Bbox::EMPTY;
    for feature in &features {
        bbox.extend(feature.bbox);
    }
    let line_metrics = options.line_metrics;
    let (x1, x2) = ((f64::from(id.x) - before) / z2, (f64::from(id.x) + 1.0 + after) / z2);
    let (y1, y2) = ((f64::from(id.y) - before) / z2, (f64::from(id.y) + 1.0 + after) / z2);
    let column = clip_axis::<X>(&features, x1, x2, bbox.min.x, bbox.max.x, NONE_WHOLE, line_metrics);
    let features = clip_axis::<Y>(&column, y1, y2, bbox.min.y, bbox.max.y, NONE_WHOLE, line_metrics);
    Tile::new(&features, id, options.extent, tolerance, NONE_WHOLE, line_metrics).features
}

#[cfg(test)]
mod tests;
