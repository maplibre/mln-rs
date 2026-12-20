//! Tiles deeper than their tileset's last zoom, cut from its tiles there.
//!
//! The tiles cut from one tile share its data as an [`Ancestor`], which
//! decodes each layer they read once, and keeps where each feature lies, so
//! that a cut tile clips only the features that reach it ([`CutData`]).

use std::borrow::Cow;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

use mln_style::constants::EXTENT;
use mln_style::feature::{
    GeometryCollection, GeometryCoordinates, GeometryTileFeature, Identifier, PropertyMap, Value, ValueRef,
    classify_rings,
};
use mln_style::geometry::{FeatureType, Point};
use mln_style::hash::HashMap;
use mln_style::tile_id::CanonicalTileID;
use mln_wire::{Reader, Wire, Writer, shared};
use parking_lot::Mutex;

use crate::tile::TileError;
use crate::tile::mvt::{MvtKeyCodes, MvtLayer, ValueCode};
use crate::tile::tile_data::{FeatureGroups, TileData, TileLayer};

/// How far a cut tile's geometry reaches past its edges, in its units, for
/// a source layer of `extent` units across: 128 of these, and no less than 16
/// pixels of a 512-pixel tile, so that the ends that clipping
/// makes of lines stay off screen.
fn buffer(extent: u32) -> i64 {
    let extent = i64::from(extent.max(1));
    let units = ((extent + 16) / 32).max(128);
    units * i64::from(EXTENT) / extent
}

/// How many tiles across a polygon has to be for a tile that holds a part of
/// it not to hold the whole of it too
/// ([`GeometryTileFeature::whole_polygons`]). The whole of a smaller polygon
/// that reaches into a tile's buffer, which is at most a tile wide, fits the
/// tile's coordinates.
pub const WHOLE_POLYGON_TILES: u8 = 2;

/// Where a tile lies in the tile of a shallower zoom it's cut from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
    /// How many zooms deeper the tile is.
    pub(crate) dz: u8,
    /// The tile's column and row among the `2^dz` by `2^dz` tiles that the
    /// source tile holds.
    pub(crate) x: u32,
    pub(crate) y: u32,
}

impl Cut {
    /// Where `tile` lies in its ancestor at zoom `z`; `None` unless `tile`
    /// is deeper.
    #[must_use]
    pub fn of(tile: &CanonicalTileID, z: u8) -> Option<Cut> {
        let dz = tile.z.checked_sub(z).filter(|&dz| dz > 0)?;
        let mask = (1u64 << dz) - 1;
        Some(Cut { dz, x: (u64::from(tile.x) & mask) as u32, y: (u64::from(tile.y) & mask) as u32 })
    }

    /// The part of the source tile, in its units and widened to whole ones,
    /// that the cut tile and `buffer` around it cover.
    fn reach(&self, buffer: i64) -> Bounds {
        let size = 1i64 << self.dz;
        let edge = |at: u32, end: i64| (i64::from(at) + end) * i64::from(EXTENT);
        let min = [(edge(self.x, 0) - buffer).div_euclid(size), (edge(self.y, 0) - buffer).div_euclid(size)];
        let ceil = |at: i64| (at + size - 1).div_euclid(size);
        let max = [ceil(edge(self.x, 1) + buffer), ceil(edge(self.y, 1) + buffer)];
        Bounds { min, max }
    }

    /// The rings of `polygon` of the source tile, which `bounds` bound, in
    /// the cut tile's units, where they reach past its buffer; `None` for a
    /// polygon [`WHOLE_POLYGON_TILES`] tiles across or more, and for one
    /// past the cut tile's coordinates.
    fn whole(&self, polygon: &GeometryCollection, bounds: &Bounds) -> Option<Vec<GeometryCoordinates>> {
        let scale = 1i64 << self.dz;
        let extent = i64::from(EXTENT);
        let limit = i64::from(WHOLE_POLYGON_TILES) * extent;
        if (0..2).any(|axis| (bounds.max[axis] - bounds.min[axis]) * scale >= limit) {
            return None;
        }
        let in_tile = |at: i16, tile: u32| i16::try_from(i64::from(at) * scale - i64::from(tile) * extent).ok();
        let ring = |ring: &GeometryCoordinates| {
            ring.iter().map(|p| Some(Point::new(in_tile(p.x, self.x)?, in_tile(p.y, self.y)?))).collect()
        };
        polygon.iter().map(ring).collect()
    }

    /// `geometry` of the source tile, as a feature of `kind` of a layer of
    /// `extent` units across, in the cut tile's units, clipped to the cut
    /// tile and its buffer: each point of a multipoint, each piece of a line
    /// that leaves and comes back, and each ring are geometries of their own,
    /// and a ring that leaves runs along the edge it left by. Empty if nothing
    /// is left.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn geometry(&self, kind: FeatureType, geometry: &GeometryCollection, extent: u32) -> GeometryCollection {
        self.geometry_with(kind, geometry, None, extent, &mut ClipScratch::default())
    }

    fn geometry_with(
        &self,
        kind: FeatureType,
        geometry: &GeometryCollection,
        bounds: Option<Bounds>,
        extent: u32,
        scratch: &mut ClipScratch,
    ) -> GeometryCollection {
        if kind == FeatureType::Unknown || geometry.is_empty() {
            return GeometryCollection::new();
        }
        let buf = buffer(extent);
        let (start_i, end_i) = (-buf, i64::from(EXTENT) + buf);
        let (start, end) = (start_i as f64, end_i as f64);

        if kind == FeatureType::Point {
            return self.clip_points(geometry, start_i, end_i, start, end);
        }

        let polygon = kind == FeatureType::Polygon;
        if self.dz <= 32 {
            let scale_i = 1i64 << self.dz;
            let offset_i = [i64::from(self.x) * i64::from(EXTENT), i64::from(self.y) * i64::from(EXTENT)];
            // Fast path: when the whole feature lies within `[start, end]` on
            // both axes, scale directly with integer arithmetic and zero
            // clipping passes.
            if let Some(b) = bounds
                && b.min[0] * scale_i - offset_i[0] >= start_i
                && b.max[0] * scale_i - offset_i[0] <= end_i
                && b.min[1] * scale_i - offset_i[1] >= start_i
                && b.max[1] * scale_i - offset_i[1] <= end_i
            {
                let mut out = Vec::with_capacity(geometry.len());
                for ring in geometry.iter() {
                    if !ring.is_empty() {
                        out.push(scale_ring_int(ring, scale_i, offset_i, polygon));
                    }
                }
                return GeometryCollection::from(out);
            }

            let mut out = Vec::new();
            for ring in geometry.iter() {
                let Some(rb) = ring_bounds(ring) else { continue };
                let min_x = rb.min[0] * scale_i - offset_i[0];
                let max_x = rb.max[0] * scale_i - offset_i[0];
                let min_y = rb.min[1] * scale_i - offset_i[1];
                let max_y = rb.max[1] * scale_i - offset_i[1];
                if max_x < start_i || min_x > end_i || max_y < start_i || min_y > end_i {
                    continue;
                }
                if min_x >= start_i && max_x <= end_i && min_y >= start_i && max_y <= end_i {
                    out.push(scale_ring_int(ring, scale_i, offset_i, polygon));
                    continue;
                }
                scratch.scaled.clear();
                scratch.scaled.reserve(ring.len());
                for p in ring {
                    scratch.scaled.push([
                        (i64::from(p.x) * scale_i - offset_i[0]) as f64,
                        (i64::from(p.y) * scale_i - offset_i[1]) as f64,
                    ]);
                }
                clip_scaled_ring(scratch, start, end, polygon, &mut out);
            }
            return GeometryCollection::from(out);
        }

        let scale = 2.0_f64.powi(i32::from(self.dz));
        let offset = [f64::from(self.x) * f64::from(EXTENT), f64::from(self.y) * f64::from(EXTENT)];
        let mut out = Vec::new();
        for ring in geometry.iter() {
            if ring.is_empty() {
                continue;
            }
            scratch.scaled.clear();
            scratch.scaled.reserve(ring.len());
            for p in ring {
                scratch.scaled.push([f64::from(p.x) * scale - offset[0], f64::from(p.y) * scale - offset[1]]);
            }
            clip_scaled_ring(scratch, start, end, polygon, &mut out);
        }
        GeometryCollection::from(out)
    }

    fn clip_points(
        &self,
        geometry: &GeometryCollection,
        start_i: i64,
        end_i: i64,
        start: f64,
        end: f64,
    ) -> GeometryCollection {
        let mut out = Vec::new();
        if self.dz <= 32 {
            let scale = 1i64 << self.dz;
            let offset_x = i64::from(self.x) * i64::from(EXTENT);
            let offset_y = i64::from(self.y) * i64::from(EXTENT);
            for p in geometry.iter().flatten() {
                let x = i64::from(p.x) * scale - offset_x;
                if !(start_i..=end_i).contains(&x) {
                    continue;
                }
                let y = i64::from(p.y) * scale - offset_y;
                if !(start_i..=end_i).contains(&y) {
                    continue;
                }
                out.push(vec![Point::new(clamp_i16(x), clamp_i16(y))]);
            }
        } else {
            let scale = 2.0_f64.powi(i32::from(self.dz));
            let offset_x = f64::from(self.x) * f64::from(EXTENT);
            let offset_y = f64::from(self.y) * f64::from(EXTENT);
            for p in geometry.iter().flatten() {
                let x = f64::from(p.x) * scale - offset_x;
                if !(start..=end).contains(&x) {
                    continue;
                }
                let y = f64::from(p.y) * scale - offset_y;
                if !(start..=end).contains(&y) {
                    continue;
                }
                out.push(vec![Point::new(x.round() as i16, y.round() as i16)]);
            }
        }
        GeometryCollection::from(out)
    }
}

/// Saturating conversion from an `i64` coordinate to `i16`, matching
/// `f64::round() as i16` on exact integer coordinates.
#[inline]
fn clamp_i16(value: i64) -> i16 {
    value.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16
}

fn scale_ring_int(ring: &[Point<i16>], scale: i64, offset: [i64; 2], polygon: bool) -> GeometryCoordinates {
    let close = polygon && ring.first() != ring.last();
    let mut coords = Vec::with_capacity(ring.len() + usize::from(close));
    for p in ring {
        coords.push(Point::new(
            clamp_i16(i64::from(p.x) * scale - offset[0]),
            clamp_i16(i64::from(p.y) * scale - offset[1]),
        ));
    }
    if close && let Some(&first) = coords.first() {
        coords.push(first);
    }
    coords
}

fn ring_bounds(ring: &[Point<i16>]) -> Option<Bounds> {
    let (&first, rest) = ring.split_first()?;
    let (mut min_x, mut max_x) = (first.x, first.x);
    let (mut min_y, mut max_y) = (first.y, first.y);
    for p in rest {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    Some(Bounds { min: [i64::from(min_x), i64::from(min_y)], max: [i64::from(max_x), i64::from(max_y)] })
}

/// Reusable scratch buffers for boundary-crossing clipping, avoiding
/// per-feature intermediate allocations across rings and features.
#[derive(Default)]
struct ClipScratch {
    scaled: Vec<P>,
    slice: Vec<P>,
    x_points: Vec<P>,
    x_ranges: Vec<Range<usize>>,
}

fn clip_scaled_ring(
    scratch: &mut ClipScratch,
    start: f64,
    end: f64,
    polygon: bool,
    out: &mut Vec<GeometryCoordinates>,
) {
    scratch.x_points.clear();
    scratch.x_ranges.clear();
    clip_line_into(&scratch.scaled, start, end, 0, polygon, &mut scratch.slice, |part| {
        let begin = scratch.x_points.len();
        scratch.x_points.extend_from_slice(part);
        scratch.x_ranges.push(begin..scratch.x_points.len());
    });
    for range in &scratch.x_ranges {
        let Some(x_part) = scratch.x_points.get(range.clone()) else { continue };
        clip_line_into(x_part, start, end, 1, polygon, &mut scratch.slice, |part| {
            // Every coordinate is within the buffer, so an `i16`.
            out.push(part.iter().map(|p| Point::new(p[0].round() as i16, p[1].round() as i16)).collect());
        });
    }
}

/// A point, its `x` then `y`, for code that works on either axis.
type P = [f64; 2];

/// Clips a closed ring to the box, keeping the edges where it crosses
/// the box. The returned ring is closed, or empty.
#[must_use]
pub fn clip_ring(ring: &[[f64; 2]], [left, top, right, bottom]: [f64; 4]) -> Vec<[f64; 2]> {
    let Some(slice) = clip_line(ring, left, right, 0, true).pop() else { return Vec::new() };
    clip_line(&slice, top, bottom, 1, true).pop().unwrap_or_default()
}

/// The parts of `line` within `start..=end` on `axis`; for a `polygon`'s
/// ring, the one ring that runs along the bounds where it left them.
pub(crate) fn clip_line(line: &[P], start: f64, end: f64, axis: usize, polygon: bool) -> Vec<Vec<P>> {
    let mut slice = Vec::new();
    let mut parts = Vec::new();
    clip_line_into(line, start, end, axis, polygon, &mut slice, |part| {
        parts.push(part.to_vec());
    });
    parts
}

fn clip_line_into(
    line: &[P],
    start: f64,
    end: f64,
    axis: usize,
    polygon: bool,
    slice: &mut Vec<P>,
    mut emit: impl FnMut(&[P]),
) {
    let Some(&last) = line.last() else { return };
    slice.clear();
    for pair in line.windows(2) {
        let (p1, p2) = (pair[0], pair[1]);
        let (a, b) = (p1[axis], p2[axis]);
        let mut exited = false;
        if a < start {
            if b >= start {
                slice.push(intersection(p1, p2, start, axis));
            }
        } else if a > end {
            if b <= end {
                slice.push(intersection(p1, p2, end, axis));
            }
        } else {
            slice.push(p1);
        }
        if b < start && a >= start {
            slice.push(intersection(p1, p2, start, axis));
            exited = true;
        }
        if b > end && a <= end {
            slice.push(intersection(p1, p2, end, axis));
            exited = true;
        }
        if !polygon && exited {
            emit(slice);
            slice.clear();
        }
    }
    if (start..=end).contains(&last[axis]) {
        slice.push(last);
    }
    if polygon
        && let (Some(&first), Some(&closing)) = (slice.first(), slice.last())
        && first != closing
    {
        slice.push(first);
    }
    if !slice.is_empty() {
        emit(slice);
        slice.clear();
    }
}

/// The point of `p1`–`p2` whose `axis` coordinate is `at`.
fn intersection(p1: P, p2: P, at: f64, axis: usize) -> P {
    let other = 1 - axis;
    let t = (at - p1[axis]) / (p2[axis] - p1[axis]);
    let mut p = [0.0; 2];
    p[axis] = at;
    p[other] = p1[other] + (p2[other] - p1[other]) * t;
    p
}

/// A box in a tile's units, its edges included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bounds {
    min: [i64; 2],
    max: [i64; 2],
}

impl Bounds {
    /// The bounds of `geometry`'s points; `None` if it has none.
    fn of(geometry: &GeometryCollection) -> Option<Bounds> {
        let mut points = geometry.iter().flatten();
        let first = points.next()?;
        let mut bounds = Bounds { min: [first.x.into(), first.y.into()], max: [first.x.into(), first.y.into()] };
        for p in points {
            for (axis, at) in [i64::from(p.x), i64::from(p.y)].into_iter().enumerate() {
                bounds.min[axis] = bounds.min[axis].min(at);
                bounds.max[axis] = bounds.max[axis].max(at);
            }
        }
        Some(bounds)
    }

    fn overlaps(&self, other: &Bounds) -> bool {
        (0..2).all(|axis| self.min[axis] <= other.max[axis] && other.min[axis] <= self.max[axis])
    }
}

/// A feature's bounding box in ancestor tile units, edges included.
/// `min[0] > max[0]` marks an empty geometry (no points).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TileBounds {
    min: [i16; 2],
    max: [i16; 2],
}

impl TileBounds {
    const EMPTY: TileBounds = TileBounds { min: [1, 0], max: [0, 0] };

    fn of(geometry: &GeometryCollection) -> TileBounds {
        let mut points = geometry.iter().flatten();
        let Some(first) = points.next() else { return Self::EMPTY };
        let mut bounds = TileBounds { min: [first.x, first.y], max: [first.x, first.y] };
        for p in points {
            bounds.min[0] = bounds.min[0].min(p.x);
            bounds.max[0] = bounds.max[0].max(p.x);
            bounds.min[1] = bounds.min[1].min(p.y);
            bounds.max[1] = bounds.max[1].max(p.y);
        }
        bounds
    }

    fn is_empty(self) -> bool {
        self.min[0] > self.max[0]
    }

    fn to_bounds(self) -> Option<Bounds> {
        (!self.is_empty()).then(|| Bounds {
            min: [i64::from(self.min[0]), i64::from(self.min[1])],
            max: [i64::from(self.max[0]), i64::from(self.max[1])],
        })
    }

    fn overlaps(self, other: &Bounds) -> bool {
        !self.is_empty()
            && i64::from(self.min[0]) <= other.max[0]
            && other.min[0] <= i64::from(self.max[0])
            && i64::from(self.min[1]) <= other.max[1]
            && other.min[1] <= i64::from(self.max[1])
    }
}

/// Shared backing data for lazy lookups on [`AncestorFeature`]s.
struct AncestorLayerSource {
    data: TileData,
    /// The layer name requested from `data`.
    name: String,
}

/// Cached per-key MVT codes for an ancestor layer, shared across all tiles
/// cut from it.
enum MvtCodesCache {
    Ready(MvtKeyCodes),
    Malformed,
}

/// Cached ancestor-level feature groups for non-MVT layers (such as MLT),
/// mapping each ancestor feature index to its group id.
type AncestorGroupCache = Vec<(Box<[String]>, Option<Arc<[u32]>>)>;

/// A tile's data at its tileset's last zoom, which the deeper tiles cut from
/// it share, and each of its layers that they have read, indexed once for
/// all of them and kept while any of them is.
pub struct Ancestor {
    data: TileData,
    /// By layer name; `None` for a layer the data lacks.
    layers: Mutex<HashMap<String, Option<Arc<AncestorLayer>>>>,
}

/// An ancestor's layer, indexed once for all the tiles cut from it.
/// Stores only lightweight per-feature spatial metadata; feature properties
/// and geometries remain in the ancestor's [`TileData`] and are read on
/// demand.
struct AncestorLayer {
    name: String,
    /// The units across the tile of the layer as encoded.
    extent: u32,
    features: Vec<AncestorFeature>,
    mvt_codes: Mutex<MvtCodesCache>,
    ancestor_groups: Mutex<AncestorGroupCache>,
}

/// Lazily decoded properties and id for an [`AncestorFeature`] whose backing
/// [`TileData`] (such as MVT) cannot borrow them directly.
struct LoadedProps {
    id: Identifier,
    properties: PropertyMap,
}

/// A feature of an ancestor's layer, and where it lies.
///
/// Retains only its geometry type, bounding box, and index in the ancestor
/// layer; geometry and properties are loaded lazily on demand when accessed
/// via [`Uncut::geometry`] or [`Uncut::nearby`].
pub struct AncestorFeature {
    source: Arc<AncestorLayerSource>,
    index: u32,
    kind: FeatureType,
    bounds: TileBounds,
    geometry: OnceLock<Box<GeometryCollection>>,
    props: OnceLock<Box<LoadedProps>>,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Ancestor>();
    assert_send_sync::<AncestorFeature>();
    assert_send_sync::<CutData>();
    assert_send_sync::<CutLayer>();
};

impl Ancestor {
    #[must_use]
    pub fn new(data: TileData) -> Self {
        Ancestor { data, layers: Mutex::default() }
    }

    #[must_use]
    pub fn data(&self) -> &TileData {
        &self.data
    }

    /// Layer `name`, indexed; `None` if the data has none.
    #[cfg(test)]
    fn layer(&self, name: &str) -> Result<Option<Arc<AncestorLayer>>, TileError> {
        if let Some(layer) = self.layers.lock().get(name) {
            return Ok(layer.clone());
        }
        // Decoded unlocked: a cut tile reading another layer needn't wait.
        let layer = match self.data.layer(name)? {
            Some(layer) => Some(Arc::new(AncestorLayer::decode(name, &self.data, &layer)?)),
            None => None,
        };
        Ok(self.layers.lock().entry(name.to_owned()).or_insert(layer).clone())
    }

    /// Layer `name`, indexed using an already-opened ancestor `tile_layer`.
    fn layer_with(&self, name: &str, tile_layer: &TileLayer<'_>) -> Result<Arc<AncestorLayer>, TileError> {
        if let Some(Some(layer)) = self.layers.lock().get(name) {
            return Ok(Arc::clone(layer));
        }
        // Decoded unlocked: a cut tile reading another layer needn't wait.
        let decoded = Arc::new(AncestorLayer::decode(name, &self.data, tile_layer)?);
        let mut guard = self.layers.lock();
        if let Some(Some(existing)) = guard.get(name) {
            return Ok(Arc::clone(existing));
        }
        guard.insert(name.to_owned(), Some(Arc::clone(&decoded)));
        Ok(decoded)
    }
}

impl AncestorLayer {
    fn decode(requested_name: &str, data: &TileData, layer: &TileLayer<'_>) -> Result<AncestorLayer, TileError> {
        let source = Arc::new(AncestorLayerSource { data: data.clone(), name: requested_name.to_owned() });
        let mut features = Vec::with_capacity(layer.len());
        for index in 0..layer.len() {
            let feature = layer.feature(index)?;
            let geometry = feature.geometry()?;
            let bounds = TileBounds::of(geometry.as_ref());
            let kind = feature.feature_type();
            let index = u32::try_from(index).map_err(|_| TileError::out_of_range(index, u32::MAX as usize))?;
            features.push(AncestorFeature {
                source: Arc::clone(&source),
                index,
                kind,
                bounds,
                geometry: OnceLock::new(),
                props: OnceLock::new(),
            });
        }
        Ok(AncestorLayer {
            name: layer.name().to_owned(),
            extent: layer.extent(),
            features,
            mvt_codes: Mutex::new(MvtCodesCache::Ready(MvtKeyCodes {
                geom_types: Box::new([]),
                columns: HashMap::default(),
            })),
            ancestor_groups: Mutex::default(),
        })
    }
}

impl AncestorFeature {
    fn geometry_with(&self, ancestor_layer: Option<&TileLayer<'_>>) -> Option<&GeometryCollection> {
        if let Some(geom) = self.geometry.get() {
            return Some(geom);
        }
        let decoded = if let Some(layer) = ancestor_layer {
            layer.feature(self.index as usize).ok()?.geometry().ok()?.into_owned()
        } else {
            let layer = self.source.data.layer(&self.source.name).ok()??;
            layer.feature(self.index as usize).ok()?.geometry().ok()?.into_owned()
        };
        Some(self.geometry.get_or_init(|| Box::new(decoded)))
    }

    fn loaded_props(&self) -> Option<&LoadedProps> {
        if let Some(props) = self.props.get() {
            return Some(props);
        }
        let layer = self.source.data.layer(&self.source.name).ok()??;
        let feature = layer.feature(self.index as usize).ok()?;
        let loaded = LoadedProps { id: feature.id(), properties: feature.properties().into_owned() };
        Some(self.props.get_or_init(|| Box::new(loaded)))
    }
}

/// The `shared::Kind` of ancestors, which cross to a worker once for all the
/// tiles cut from them.
pub(crate) struct SharedAncestor;

impl shared::Kind for SharedAncestor {
    type Value = Ancestor;

    fn write(ancestor: &Ancestor, w: &mut Writer<'_>) {
        ancestor.data.write(w);
    }

    fn read(r: &mut Reader<'_>) -> Option<Arc<Ancestor>> {
        TileData::read(r).map(|data| Arc::new(Ancestor::new(data)))
    }
}

impl GeometryTileFeature for AncestorFeature {
    fn feature_type(&self) -> FeatureType {
        self.kind
    }

    fn value_ref(&self, key: &str) -> Option<ValueRef<'_>> {
        match &self.source.data {
            TileData::Features(features) => features
                .get(self.index as usize)?
                .properties
                .get(key)
                .filter(|value| !matches!(value, Value::Null))
                .map(ValueRef::from),
            TileData::Parts(parts) => parts
                .features
                .get(self.index as usize)?
                .properties
                .get(key)
                .filter(|value| !matches!(value, Value::Null))
                .map(ValueRef::from),
            TileData::Mlt(_) | TileData::Mvt(_) | TileData::Cut(_) => self
                .loaded_props()?
                .properties
                .get(key)
                .filter(|value| !matches!(value, Value::Null))
                .map(ValueRef::from),
        }
    }

    fn properties(&self) -> Cow<'_, PropertyMap> {
        match &self.source.data {
            TileData::Features(features) => match features.get(self.index as usize) {
                Some(feature) => Cow::Borrowed(&feature.properties),
                None => Cow::Owned(PropertyMap::new()),
            },
            TileData::Parts(parts) => match parts.features.get(self.index as usize) {
                Some(feature) => Cow::Borrowed(&feature.properties),
                None => Cow::Owned(PropertyMap::new()),
            },
            TileData::Mlt(tile) => {
                match tile.layer(&self.source.name).and_then(|layer| layer.feature(self.index as usize).ok()) {
                    Some(feature) => Cow::Owned(feature.properties()),
                    None => Cow::Owned(PropertyMap::new()),
                }
            }
            TileData::Mvt(_) | TileData::Cut(_) => match self.loaded_props() {
                Some(loaded) => Cow::Borrowed(&loaded.properties),
                None => Cow::Owned(PropertyMap::new()),
            },
        }
    }

    fn id(&self) -> Identifier {
        match &self.source.data {
            TileData::Features(features) => {
                features.get(self.index as usize).map_or(Identifier::Null, |feature| feature.id.clone())
            }
            TileData::Parts(parts) => {
                parts.features.get(self.index as usize).map_or(Identifier::Null, |feature| feature.id.clone())
            }
            TileData::Mlt(tile) => {
                let Some(layer) = tile.layer(&self.source.name) else { return Identifier::Null };
                let Ok(feature) = layer.feature(self.index as usize) else { return Identifier::Null };
                if let Some(property) = tile.promote_id().and_then(|p| p.property(&self.source.name)) {
                    Identifier::promoted(feature.value_ref(property).map(Value::from).as_ref())
                } else {
                    feature.id()
                }
            }
            TileData::Mvt(_) | TileData::Cut(_) => {
                self.loaded_props().map_or(Identifier::Null, |loaded| loaded.id.clone())
            }
        }
    }

    /// The feature's whole geometry, in its ancestor's units.
    fn geometries(&self) -> Result<Cow<'_, GeometryCollection>, mln_style::error::Error> {
        match self.geometry_with(None) {
            Some(geom) => Ok(Cow::Borrowed(geom)),
            None => Ok(Cow::Owned(GeometryCollection::new())),
        }
    }
}

/// A tile's data cut from its ancestor's, and each layer's cut once read.
pub struct CutData {
    ancestor: Arc<Ancestor>,
    cut: Cut,
    /// By layer name; `None` for a layer the ancestor lacks.
    layers: Mutex<HashMap<String, Option<Arc<CutLayer>>>>,
}

/// The features of an ancestor's layer that reach a cut tile. They keep their
/// clipped geometry and index into the ancestor's layer, delegating property
/// and id lookups directly to the ancestor's data.
pub struct CutLayer {
    name: String,
    features: Vec<CutFeature>,
    ancestor: Arc<AncestorLayer>,
    cut: Cut,
}

impl CutLayer {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn features(&self) -> &[CutFeature] {
        &self.features
    }

    /// The layer as its ancestor holds it, for layouts that read features
    /// whole.
    #[must_use]
    pub fn uncut(&self) -> Uncut<'_> {
        Uncut { layer: self, ancestor_layer: None }
    }

    pub(crate) fn uncut_with<'a>(&'a self, ancestor_layer: &'a TileLayer<'a>) -> Uncut<'a> {
        Uncut { layer: self, ancestor_layer: Some(ancestor_layer) }
    }

    /// Groups the cut tile's features by geometry type and values under
    /// `keys`, reusing ancestor-level MVT key codes or ancestor feature groups
    /// mapped down to the cut tile's included `ancestor_index`es.
    pub(crate) fn group_features(&self, ancestor_layer: &TileLayer<'_>, keys: &[String]) -> Option<FeatureGroups> {
        match ancestor_layer {
            TileLayer::Mvt(mvt, _) => self.group_mvt_features(mvt, keys),
            TileLayer::Mlt(..) | TileLayer::Cut(..) => self.group_remapped_features(ancestor_layer, keys),
            TileLayer::Features(..) | TileLayer::Transformed(..) => None,
        }
    }

    fn group_mvt_features(&self, mvt: &MvtLayer<'_>, keys: &[String]) -> Option<FeatureGroups> {
        if self.features.is_empty() {
            return Some(FeatureGroups::from_assignments(&[], Vec::new()));
        }
        let mut cache = self.ancestor.mvt_codes.lock();
        let MvtCodesCache::Ready(codes) = &mut *cache else {
            return None;
        };
        if !mvt.extract_key_codes(keys, codes) {
            *cache = MvtCodesCache::Malformed;
            return None;
        }
        let count = self.features.len();
        let limit = count / 4 + 8;
        let active_cols: Vec<&[ValueCode]> = keys.iter().filter_map(|key| codes.columns.get(key)?.as_deref()).collect();
        let mut index: HashMap<Box<[u32]>, u32> = HashMap::default();
        let mut tuple = vec![0u32; active_cols.len() + 1];
        let mut of_feature = Vec::with_capacity(count);
        let mut first = Vec::new();
        for (cut_idx, feature) in self.features.iter().enumerate() {
            let anc_idx = feature.ancestor_index;
            tuple[active_cols.len()] = u32::from(*codes.geom_types.get(anc_idx)?);
            for (slot, col) in tuple.iter_mut().zip(&active_cols) {
                *slot = col.get(anc_idx)?.get().unwrap_or(u32::MAX);
            }
            let group = if let Some(&group) = index.get(tuple.as_slice()) {
                group
            } else {
                if first.len() == limit {
                    return None;
                }
                let group = first.len() as u32;
                index.insert(tuple.as_slice().into(), group);
                first.push(cut_idx);
                group
            };
            of_feature.push(group);
        }
        Some(FeatureGroups::from_assignments(&of_feature, first))
    }

    fn group_remapped_features(&self, ancestor_layer: &TileLayer<'_>, keys: &[String]) -> Option<FeatureGroups> {
        if self.features.is_empty() {
            return Some(FeatureGroups::from_assignments(&[], Vec::new()));
        }
        let cached: Option<Option<Arc<[u32]>>> = {
            let cache = self.ancestor.ancestor_groups.lock();
            cache.iter().find(|(k, _)| **k == *keys).map(|(_, g)| g.clone())
        };
        let anc_groups = if let Some(groups) = cached {
            groups
        } else {
            // Compute unlocked so sibling cut tiles aren't blocked.
            let computed = ancestor_layer.group_features(keys).map(|groups| {
                let mut of_anc = vec![0u32; groups.len];
                for g in 0..groups.first.len() {
                    let start = groups.offsets[g] as usize;
                    let end = groups.offsets[g + 1] as usize;
                    if let Some(members) = groups.members.get(start..end) {
                        for &anc_idx in members {
                            if let Some(slot) = of_anc.get_mut(anc_idx as usize) {
                                *slot = g as u32;
                            }
                        }
                    }
                }
                Arc::from(of_anc)
            });
            let mut cache = self.ancestor.ancestor_groups.lock();
            if let Some((_, existing)) = cache.iter().find(|(k, _)| **k == *keys) {
                existing.clone()
            } else {
                cache.push((keys.into(), computed.clone()));
                computed
            }
        }?;
        let count = self.features.len();
        let limit = count / 4 + 8;
        let mut remap: HashMap<u32, u32> = HashMap::default();
        let mut of_feature = Vec::with_capacity(count);
        let mut first = Vec::new();
        for (cut_idx, feature) in self.features.iter().enumerate() {
            let anc_group = *anc_groups.get(feature.ancestor_index)?;
            let group = if let Some(&group) = remap.get(&anc_group) {
                group
            } else {
                if first.len() == limit {
                    return None;
                }
                let group = first.len() as u32;
                remap.insert(anc_group, group);
                first.push(cut_idx);
                group
            };
            of_feature.push(group);
        }
        Some(FeatureGroups::from_assignments(&of_feature, first))
    }

    /// The geometry of `feature`, one of the layer's polygon features, in
    /// the cut tile's units, with each polygon whole that reaches the tile's
    /// buffer and is under [`WHOLE_POLYGON_TILES`] tiles across; a larger
    /// one is clipped to the buffer, as the feature's own geometry is.
    /// `None` for a feature of another type.
    pub(crate) fn whole_polygons_with(
        &self,
        feature: &CutFeature,
        whole: &GeometryCollection,
    ) -> Option<GeometryCollection> {
        if feature.kind != FeatureType::Polygon {
            return None;
        }
        let extent = self.ancestor.extent;
        let reach = self.cut.reach(buffer(extent));
        let mut rings = Vec::new();
        let mut scratch = ClipScratch::default();
        for polygon in classify_rings(whole) {
            let Some(bounds) = Bounds::of(&polygon).filter(|bounds| bounds.overlaps(&reach)) else { continue };
            match self.cut.whole(&polygon, &bounds) {
                Some(whole) => rings.extend(whole),
                None => rings.extend(
                    self.cut
                        .geometry_with(FeatureType::Polygon, &polygon, Some(bounds), extent, &mut scratch)
                        .iter()
                        .cloned(),
                ),
            }
        }
        Some(GeometryCollection::from(rings))
    }

    #[cfg(test)]
    pub(crate) fn whole_polygons(&self, feature: &CutFeature) -> Option<GeometryCollection> {
        if feature.kind != FeatureType::Polygon {
            return None;
        }
        let whole = self.ancestor.features.get(feature.ancestor_index)?.geometry_with(None)?;
        self.whole_polygons_with(feature, whole)
    }
}

/// A cut layer's view of its ancestor's layer: each feature's whole
/// geometry, in the ancestor's units, and the features near the cut tile
/// that don't reach it. A layout that lays a label out along a whole line
/// reads it here, so that where the tile was cut doesn't show.
#[derive(Clone, Copy)]
pub struct Uncut<'a> {
    layer: &'a CutLayer,
    ancestor_layer: Option<&'a TileLayer<'a>>,
}

impl<'a> Uncut<'a> {
    /// The cut tile's units in one of the ancestor's: `2^dz`.
    #[must_use]
    pub fn scale(self) -> f64 {
        (1u64 << self.layer.cut.dz) as f64
    }

    /// `point`, in the ancestor's units, in the cut tile's.
    #[must_use]
    pub fn to_cut(self, point: [f64; 2]) -> [f64; 2] {
        let Cut { x, y, .. } = self.layer.cut;
        let scale = self.scale();
        let extent = f64::from(EXTENT);
        [point[0] * scale - f64::from(x) * extent, point[1] * scale - f64::from(y) * extent]
    }

    /// The whole geometry of the cut layer's feature `index`, in the
    /// ancestor's units; `None` past the end.
    #[must_use]
    pub fn geometry(self, index: usize) -> Option<&'a GeometryCollection> {
        let feature = self.layer.features.get(index)?;
        self.layer.ancestor.features.get(feature.ancestor_index)?.geometry_with(self.ancestor_layer)
    }

    /// The ancestor's features that aren't in the cut layer but come within
    /// `distance` of the cut tile, in its units, in the ancestor's order.
    pub fn nearby(self, distance: i64) -> impl Iterator<Item = &'a AncestorFeature> + 'a {
        let reach = self.layer.cut.reach(distance);
        let cut = &self.layer.features;
        let ancestor_layer = self.ancestor_layer;
        self.layer.ancestor.features.iter().enumerate().filter_map(move |(index, feature)| {
            let near = feature.bounds.overlaps(&reach);
            // The cut layer's features are in the ancestor's order.
            if near && cut.binary_search_by_key(&index, |feature| feature.ancestor_index).is_err() {
                // Populate the feature's geometry using the already-decoded
                // ancestor layer so subsequent `geometries()` calls avoid
                // re-decoding the layer per feature.
                if ancestor_layer.is_some() {
                    let _ = feature.geometry_with(ancestor_layer);
                }
                Some(feature)
            } else {
                None
            }
        })
    }
}

/// A feature of a [`CutLayer`], with its geometry in the cut tile.
pub struct CutFeature {
    kind: FeatureType,
    geometry: GeometryCollection,
    /// The feature's index in its ancestor's layer.
    ancestor_index: usize,
}

impl CutFeature {
    pub(crate) fn geometry(&self) -> &GeometryCollection {
        &self.geometry
    }

    pub(crate) fn ancestor_index(&self) -> usize {
        self.ancestor_index
    }

    pub(crate) fn feature_type(&self) -> FeatureType {
        self.kind
    }
}

impl CutData {
    #[must_use]
    pub fn new(ancestor: Arc<Ancestor>, cut: Cut) -> Self {
        CutData { ancestor, cut, layers: Mutex::default() }
    }

    #[must_use]
    pub(crate) fn ancestor(&self) -> &Arc<Ancestor> {
        &self.ancestor
    }

    #[must_use]
    pub(crate) fn cut(&self) -> Cut {
        self.cut
    }

    /// Layer `name`, cut using an already-opened ancestor `ancestor_tile_layer`.
    pub(crate) fn layer_with(
        &self,
        name: &str,
        ancestor_tile_layer: &TileLayer<'_>,
    ) -> Result<Arc<CutLayer>, TileError> {
        if let Some(Some(layer)) = self.layers.lock().get(name) {
            return Ok(Arc::clone(layer));
        }
        let ancestor_layer = self.ancestor.layer_with(name, ancestor_tile_layer)?;
        let cut = Arc::new(self.cut_layer(&ancestor_layer, ancestor_tile_layer)?);
        let mut guard = self.layers.lock();
        if let Some(Some(existing)) = guard.get(name) {
            return Ok(Arc::clone(existing));
        }
        guard.insert(name.to_owned(), Some(Arc::clone(&cut)));
        Ok(cut)
    }

    #[cfg(test)]
    pub(crate) fn layer(&self, name: &str) -> Result<Option<Arc<CutLayer>>, TileError> {
        if let Some(layer) = self.layers.lock().get(name) {
            return Ok(layer.clone());
        }
        let Some(ancestor_tile_layer) = self.ancestor.data.layer(name)? else {
            self.layers.lock().entry(name.to_owned()).or_insert(None);
            return Ok(None);
        };
        Ok(Some(self.layer_with(name, &ancestor_tile_layer)?))
    }

    /// The features of the ancestor's `layer` that reach the cut tile.
    fn cut_layer(
        &self,
        layer: &Arc<AncestorLayer>,
        ancestor_tile_layer: &TileLayer<'_>,
    ) -> Result<CutLayer, TileError> {
        let reach = self.cut.reach(buffer(layer.extent));
        let mut scratch = ClipScratch::default();
        let mut features = Vec::new();
        for (ancestor_index, feature) in layer.features.iter().enumerate() {
            if !feature.bounds.overlaps(&reach) {
                continue;
            }
            let anc_feature = ancestor_tile_layer.feature(ancestor_index)?;
            let geometry = anc_feature.geometry()?;
            let cut_geometry = self.cut.geometry_with(
                feature.kind,
                geometry.as_ref(),
                feature.bounds.to_bounds(),
                layer.extent,
                &mut scratch,
            );
            if !cut_geometry.is_empty() {
                features.push(CutFeature { kind: feature.kind, geometry: cut_geometry, ancestor_index });
            }
        }
        Ok(CutLayer { name: layer.name.clone(), features, ancestor: Arc::clone(layer), cut: self.cut })
    }

    pub(crate) fn has_layer(&self, name: &str) -> Result<bool, TileError> {
        self.ancestor.data.has_layer(name)
    }

    pub(crate) fn write(&self, w: &mut Writer<'_>) {
        shared::write::<SharedAncestor>(&self.ancestor, w);
        w.push(self.cut.dz);
        self.cut.x.write(w);
        self.cut.y.write(w);
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Option<Self> {
        let ancestor = shared::read::<SharedAncestor>(r)?;
        let cut = Cut { dz: r.byte()?, x: u32::read(r)?, y: u32::read(r)? };
        // What `Cut::of` gives: a tile at most 32 zooms deeper, inside its
        // ancestor.
        let side = 1u64.checked_shl(u32::from(cut.dz)).filter(|_| (1..=32).contains(&cut.dz))?;
        (u64::from(cut.x) < side && u64::from(cut.y) < side).then(|| CutData::new(ancestor, cut))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference 2-pass `f64` axis clipper for parity tests.
    fn clip_on_axis(rings: Vec<Vec<P>>, kind: FeatureType, start: f64, end: f64, axis: usize) -> Vec<Vec<P>> {
        match kind {
            FeatureType::Point => {
                rings.into_iter().flatten().filter(|p| (start..=end).contains(&p[axis])).map(|p| vec![p]).collect()
            }
            FeatureType::LineString => rings.iter().flat_map(|line| clip_line(line, start, end, axis, false)).collect(),
            FeatureType::Polygon => rings.iter().flat_map(|ring| clip_line(ring, start, end, axis, true)).collect(),
            FeatureType::Unknown => Vec::new(),
        }
    }

    fn reference_geometry(
        cut: Cut,
        kind: FeatureType,
        geometry: &GeometryCollection,
        extent: u32,
    ) -> GeometryCollection {
        let scale = (1u64 << cut.dz) as f64;
        let offset = [f64::from(cut.x) * f64::from(EXTENT), f64::from(cut.y) * f64::from(EXTENT)];
        let rings: Vec<Vec<P>> = geometry
            .iter()
            .map(|ring| {
                ring.iter().map(|p| [f64::from(p.x) * scale - offset[0], f64::from(p.y) * scale - offset[1]]).collect()
            })
            .collect();
        let buffer = buffer(extent);
        let (start, end) = (-buffer as f64, (i64::from(EXTENT) + buffer) as f64);
        let clipped = clip_on_axis(clip_on_axis(rings, kind, start, end, 0), kind, start, end, 1);
        let round = |p: P| Point::new(p[0].round() as i16, p[1].round() as i16);
        GeometryCollection::from(
            clipped
                .into_iter()
                .map(|ring| ring.into_iter().map(round).collect::<GeometryCoordinates>())
                .collect::<Vec<_>>(),
        )
    }

    fn clip(kind: FeatureType, rings: &[&[(i32, i32)]]) -> Vec<Vec<(i32, i32)>> {
        let rings =
            rings.iter().map(|ring| ring.iter().map(|&(x, y)| [f64::from(x), f64::from(y)]).collect()).collect();
        let clipped = clip_on_axis(clip_on_axis(rings, kind, 0.0, 10.0, 0), kind, 0.0, 10.0, 1);
        clipped.into_iter().map(|ring| ring.into_iter().map(|p| (p[0] as i32, p[1] as i32)).collect()).collect()
    }

    #[test]
    fn a_tile_finds_its_place_in_an_ancestor() {
        assert_eq!(Cut::of(&CanonicalTileID::new(16, 4 * 10 + 3, 4 * 20 + 1), 14), Some(Cut { dz: 2, x: 3, y: 1 }));
        assert_eq!(Cut::of(&CanonicalTileID::new(14, 10, 20), 14), None);
    }

    #[test]
    fn the_buffer_is_128_units_of_the_layer_or_a_32nd_of_the_tile() {
        let extent = i64::from(EXTENT);
        assert_eq!(buffer(4096), extent / 32);
        assert_eq!(buffer(8192), extent / 32);
        assert_eq!(buffer(1024), extent / 8);
    }

    #[test]
    fn a_cut_reaches_its_buffer_in_the_ancestor() {
        let quarter = i64::from(EXTENT) / 4;
        let reach = Cut { dz: 2, x: 1, y: 0 }.reach(256);
        assert_eq!(reach, Bounds { min: [quarter - 64, -64], max: [2 * quarter + 64, quarter + 64] });
    }

    #[test]
    fn a_line_through_the_tile_keeps_its_middle() {
        assert_eq!(clip(FeatureType::LineString, &[&[(-5, 5), (15, 5)]]), vec![vec![(0, 5), (10, 5)]]);
    }

    #[test]
    fn a_line_leaving_and_coming_back_splits() {
        let parts = clip(FeatureType::LineString, &[&[(2, 2), (2, 20), (8, 20), (8, 2)]]);
        assert_eq!(parts, vec![vec![(2, 2), (2, 10)], vec![(8, 10), (8, 2)]]);
    }

    #[test]
    fn a_ring_around_the_tile_becomes_its_bounds() {
        let ring = clip(FeatureType::Polygon, &[&[(-5, -5), (15, -5), (15, 15), (-5, 15), (-5, -5)]]);
        assert_eq!(ring, vec![vec![(10, 0), (10, 10), (0, 10), (0, 0), (10, 0)]]);
    }

    #[test]
    fn each_point_inside_is_a_geometry_of_its_own() {
        let points = clip(FeatureType::Point, &[&[(1, 1), (20, 1), (9, 9)]]);
        assert_eq!(points, vec![vec![(1, 1)], vec![(9, 9)]]);
    }

    #[test]
    fn a_cut_scales_and_moves_its_part_of_the_ancestor() {
        let half = (EXTENT / 2) as i16;
        let cut = Cut { dz: 1, x: 1, y: 1 };
        let line =
            GeometryCollection::from(vec![vec![Point::new(half + 10, half + 20), Point::new(half + 30, half + 20)]]);
        let geometry = cut.geometry(FeatureType::LineString, &line, 4096);
        assert_eq!(geometry[0], vec![Point::new(20, 40), Point::new(60, 40)]);
        let elsewhere = GeometryCollection::from(vec![vec![Point::new(10, 10), Point::new(30, 10)]]);
        assert!(cut.geometry(FeatureType::LineString, &elsewhere, 4096).is_empty());
    }

    #[test]
    fn the_tiles_cut_from_an_ancestor_share_its_decoded_layer() {
        let (half, quarter) = ((EXTENT / 2) as i16, (EXTENT / 4) as i16);
        let road = mln_style::feature::Feature {
            geometry: Some(geo_types::Geometry::LineString(geo_types::LineString::from(vec![
                (half - 100, quarter),
                (half + 100, quarter),
            ]))),
            properties: Arc::new(PropertyMap::from([("name".to_owned(), Value::String("Main St".to_owned()))])),
            id: Identifier::Uint(1),
        };
        let ancestor = Arc::new(Ancestor::new(TileData::Features(Arc::new(vec![road]))));
        let decoded = ancestor.layer("roads").unwrap().unwrap();
        let [west, east] = [0, 1].map(|x| CutData::new(Arc::clone(&ancestor), Cut { dz: 1, x, y: 0 }));
        let [west, east] = [west, east].map(|cut| cut.layer("roads").unwrap().unwrap());

        assert!(Arc::ptr_eq(&decoded, &ancestor.layer("roads").unwrap().unwrap()), "decoded once");
        assert!(Arc::ptr_eq(&west.ancestor, &east.ancestor), "cut layers share ancestor index");
        assert!(decoded.features[0].props.get().is_none(), "properties stay lazy");
        assert!(decoded.features[0].geometry.get().is_none(), "whole geometry stays lazy");
        assert_eq!(
            west.features()[0].geometry()[0],
            vec![Point::new(EXTENT as i16 - 200, half), Point::new(EXTENT as i16 + 200, half)]
        );
    }

    #[test]
    fn a_cut_layer_holds_its_features_whole_and_finds_those_near_it() {
        let half = (EXTENT / 2) as i16;
        let road = |id: u64, x: i16| mln_style::feature::Feature {
            geometry: Some(geo_types::Geometry::LineString(geo_types::LineString::from(vec![
                (x, 100),
                (x + 100, 100),
            ]))),
            properties: Arc::new(PropertyMap::new()),
            id: Identifier::Uint(id),
        };
        // In the cut tile; past its buffer but within 500 units; further.
        let roads = vec![road(0, 100), road(1, half + 300), road(2, half + 1000)];
        let ancestor = Arc::new(Ancestor::new(TileData::Features(Arc::new(roads))));
        let layer = CutData::new(ancestor, Cut { dz: 1, x: 0, y: 0 }).layer("roads").unwrap().unwrap();
        let uncut = layer.uncut();

        assert_eq!(uncut.geometry(0).unwrap()[0], vec![Point::new(100, 100), Point::new(200, 100)]);
        let near: Vec<_> = uncut.nearby(1000).map(GeometryTileFeature::id).collect();
        assert_eq!(near, [Identifier::Uint(1)]);
        assert_eq!(uncut.to_cut([f64::from(half), 10.0]), [f64::from(EXTENT), 20.0]);
    }

    #[test]
    fn a_cut_layer_holds_whole_the_polygons_under_two_tiles_across() {
        let square = |x: i16, y: i16, width: i16, depth: i16| {
            geo_types::Polygon::new(
                vec![(x, y), (x + width, y), (x + width, y + depth), (x, y + depth), (x, y)].into(),
                Vec::new(),
            )
        };
        let (half, extent) = ((EXTENT / 2) as i16, EXTENT as i16);
        // Tiles half as wide as the ancestor: a square across the edge
        // between the two at the top, a band as wide as both, and a square
        // in the tile below them.
        let across = square(half - 200, 1000, 700, 700);
        let polygons = vec![across, square(0, 3000, extent, 500), square(7000, 7000, 500, 500)];
        let buildings = mln_style::feature::Feature {
            geometry: Some(geo_types::MultiPolygon(polygons).into()),
            properties: Arc::new(PropertyMap::new()),
            id: Identifier::Null,
        };
        let river = mln_style::feature::Feature {
            geometry: Some(geo_types::LineString::from(vec![(half - 200, 100), (half + 500, 100)]).into()),
            ..buildings.clone()
        };
        let ancestor = Arc::new(Ancestor::new(TileData::Features(Arc::new(vec![buildings, river]))));
        let layer = |x| CutData::new(Arc::clone(&ancestor), Cut { dz: 1, x, y: 0 }).layer("any").unwrap().unwrap();
        let ring = |x: i16| {
            vec![(x, 2000), (x + 1400, 2000), (x + 1400, 3400), (x, 3400), (x, 2000)]
                .into_iter()
                .map(|(x, y)| Point::new(x, y))
                .collect::<GeometryCoordinates>()
        };

        let (west, east) = (layer(0), layer(1));
        let [west_buildings, west_river] = west.features() else { panic!("two features") };
        let whole = west.whole_polygons(west_buildings).unwrap();
        // The square, all of it, where the tile's own part ends at its
        // buffer; the band, cut there; and nothing of the square below.
        assert_eq!(whole.len(), 2);
        assert_eq!(whole[0], ring(extent - 400));
        assert_ne!(whole[0], west_buildings.geometry()[0]);
        assert_eq!(whole[1], west_buildings.geometry()[1]);
        // The same square in the tile beside it.
        assert_eq!(east.whole_polygons(&east.features()[0]).unwrap()[0], ring(-400));
        assert_eq!(west.whole_polygons(west_river), None);
    }

    #[test]
    fn interior_fast_path_matches_reference_clipper() {
        let cut = Cut { dz: 2, x: 1, y: 2 };
        let origin_x = (EXTENT / 4) as i16;
        let origin_y = (EXTENT / 2) as i16;

        // Strictly interior linestring, closed polygon, unclosed polygon ring,
        // empty ring mixed in, and exact buffer-boundary coordinates.
        let cases = [
            (
                FeatureType::LineString,
                GeometryCollection::from(vec![
                    vec![Point::new(origin_x + 100, origin_y + 100), Point::new(origin_x + 500, origin_y + 600)],
                    vec![],
                    vec![Point::new(origin_x + 200, origin_y + 300)],
                ]),
            ),
            (
                FeatureType::Polygon,
                GeometryCollection::from(vec![
                    // Closed square strictly inside the cut tile.
                    vec![
                        Point::new(origin_x + 100, origin_y + 100),
                        Point::new(origin_x + 400, origin_y + 100),
                        Point::new(origin_x + 400, origin_y + 400),
                        Point::new(origin_x + 100, origin_y + 400),
                        Point::new(origin_x + 100, origin_y + 100),
                    ],
                    // Unclosed ring (must be closed identically to `clip_line`).
                    vec![
                        Point::new(origin_x + 500, origin_y + 500),
                        Point::new(origin_x + 700, origin_y + 500),
                        Point::new(origin_x + 700, origin_y + 700),
                    ],
                ]),
            ),
            (
                // Exact buffer boundary coordinates (`[-256, 8448]` for extent 4096, dz=2 => [-64, 2112] offset).
                FeatureType::LineString,
                GeometryCollection::from(vec![vec![
                    Point::new(origin_x - 64, origin_y - 64),
                    Point::new(origin_x + 2112, origin_y + 2112),
                ]]),
            ),
            (FeatureType::Unknown, GeometryCollection::from(vec![vec![Point::new(origin_x + 10, origin_y + 10)]])),
        ];

        let mut scratch = ClipScratch::default();
        for (kind, geom) in &cases {
            let bounds = Bounds::of(geom);
            let fast = cut.geometry_with(*kind, geom, bounds, 4096, &mut scratch);
            let expected = reference_geometry(cut, *kind, geom, 4096);
            assert_eq!(fast, expected);
            assert_eq!(cut.geometry(*kind, geom, 4096), expected);
        }
    }

    #[test]
    fn point_fast_path_filters_scales_and_matches_reference() {
        let cut = Cut { dz: 2, x: 1, y: 1 };
        let base = (EXTENT / 4) as i16;
        // Mix of points: strictly inside, on exact buffer boundary (-256 and +8448),
        // one unit past buffer boundary, and far outside across multiple rings.
        let points = GeometryCollection::from(vec![
            vec![
                Point::new(base - 65, base + 10),     // x = -260 (outside)
                Point::new(base - 64, base - 64),     // (-256, -256) (on boundary, inside)
                Point::new(base + 100, base + 200),   // (400, 800) (interior)
                Point::new(base + 2112, base + 2112), // (8448, 8448) (on boundary, inside)
                Point::new(base + 2113, base + 10),   // x = 8452 (outside)
            ],
            vec![Point::new(base + 50, base - 65), Point::new(base + 50, base + 50)],
        ]);
        let actual = cut.geometry(FeatureType::Point, &points, 4096);
        let expected = reference_geometry(cut, FeatureType::Point, &points, 4096);
        assert_eq!(actual, expected);
        assert_eq!(
            *actual,
            vec![
                vec![Point::new(-256, -256)],
                vec![Point::new(400, 800)],
                vec![Point::new(8448, 8448)],
                vec![Point::new(200, 200)],
            ]
        );
    }

    #[test]
    fn boundary_clipping_with_scratch_matches_reference_clipper() {
        let cut = Cut { dz: 2, x: 1, y: 1 };
        let base = (EXTENT / 4) as i16;
        let cases = [
            // Line leaving and re-entering across both X and Y boundaries, plus an
            // interior ring and a completely disjoint ring in the same feature.
            (
                FeatureType::LineString,
                GeometryCollection::from(vec![
                    vec![
                        Point::new(base - 500, base + 500),
                        Point::new(base + 500, base + 500),
                        Point::new(base + 500, base + 2500),
                        Point::new(base + 1500, base + 2500),
                        Point::new(base + 1500, base + 500),
                        Point::new(base + 3000, base + 500),
                    ],
                    vec![Point::new(base + 200, base + 200), Point::new(base + 400, base + 300)],
                    vec![Point::new(0, 0), Point::new(100, 100)],
                ]),
            ),
            // Polygon surrounding the cut tile + interior hole + boundary-crossing hole.
            (
                FeatureType::Polygon,
                GeometryCollection::from(vec![
                    vec![
                        Point::new(base - 300, base - 300),
                        Point::new(base + 2500, base - 300),
                        Point::new(base + 2500, base + 2500),
                        Point::new(base - 300, base + 2500),
                        Point::new(base - 300, base - 300),
                    ],
                    vec![
                        Point::new(base + 400, base + 400),
                        Point::new(base + 400, base + 800),
                        Point::new(base + 800, base + 800),
                        Point::new(base + 800, base + 400),
                        Point::new(base + 400, base + 400),
                    ],
                    vec![
                        Point::new(base - 100, base + 1000),
                        Point::new(base - 100, base + 1400),
                        Point::new(base + 300, base + 1400),
                        Point::new(base + 300, base + 1000),
                        Point::new(base - 100, base + 1000),
                    ],
                ]),
            ),
        ];

        let mut scratch = ClipScratch::default();
        for extent in [1024, 4096, 8192] {
            for (kind, geom) in &cases {
                let bounds = Bounds::of(geom);
                let actual = cut.geometry_with(*kind, geom, bounds, extent, &mut scratch);
                let expected = reference_geometry(cut, *kind, geom, extent);
                assert_eq!(actual, expected, "extent={extent} kind={kind:?}");
            }
        }
    }

    #[test]
    fn cut_mvt_delegates_properties_lazily_and_restores_feature_groups() {
        use crate::tile::MvtTile;
        use crate::tile::tile_data::TileLayers;
        use crate::tile::vector_tile_test::MVT;

        let mvt = TileData::Mvt(MvtTile::new(Arc::new(MVT.clone())));
        let ancestor = Arc::new(Ancestor::new(mvt.clone()));
        let cut_data = TileData::Cut(Arc::new(CutData::new(Arc::clone(&ancestor), Cut { dz: 1, x: 0, y: 0 })));
        let layers = TileLayers::new(&cut_data);

        // Pick a layer with features that reach the (0, 0) quadrant.
        let cut_layer = layers.layer("admin").unwrap().unwrap();
        assert!(!cut_layer.is_empty());

        // Ancestor features stay lazy (no eager PropertyMap materialization).
        let ancestor_layer = ancestor.layer("admin").unwrap().unwrap();
        assert!(ancestor_layer.features.iter().all(|f| f.props.get().is_none()));
        assert!(ancestor_layer.features.iter().all(|f| f.geometry.get().is_none()));

        // Cut features delegate properties, id, and feature_type directly to
        // the underlying MVT layer without populating `AncestorFeature::props`.
        let raw_layer = mvt.layer("admin").unwrap().unwrap();
        let TileLayer::Cut(ref inner_cut, _) = cut_layer else { panic!("expected TileLayer::Cut") };
        for i in 0..cut_layer.len() {
            let cut_feat = cut_layer.feature(i).unwrap();
            let anc_idx = inner_cut.features()[i].ancestor_index();
            let raw_feat = raw_layer.feature(anc_idx).unwrap();
            assert_eq!(cut_feat.feature_type(), raw_feat.feature_type());
            assert_eq!(cut_feat.id(), raw_feat.id());
            assert_eq!(cut_feat.value_ref("admin_level"), raw_feat.value_ref("admin_level"));
            assert_eq!(cut_feat.properties().into_owned(), raw_feat.properties().into_owned());
        }
        assert!(ancestor_layer.features.iter().all(|f| f.props.get().is_none()));

        // `group_features` is restored on `TileLayer::Cut` and every group's
        // members agree on geometry type and requested property values.
        let keys = vec!["admin_level".to_owned(), "disputed".to_owned()];
        let groups = cut_layer.group_features(&keys).expect("cut MVT layer supports grouping");
        assert_eq!(groups.len, cut_layer.len());
        assert_eq!(groups.members.len(), cut_layer.len());
        for (g, &first) in groups.first.iter().enumerate() {
            let rep = cut_layer.feature(first).unwrap();
            let start = groups.offsets[g] as usize;
            let end = groups.offsets[g + 1] as usize;
            assert!(start < end);
            assert_eq!(groups.members[start] as usize, first);
            for &member in &groups.members[start..end] {
                let feat = cut_layer.feature(member as usize).unwrap();
                assert_eq!(feat.feature_type(), rep.feature_type());
                for key in &keys {
                    assert_eq!(feat.value_ref(key), rep.value_ref(key));
                }
            }
        }

        // `Uncut::geometry` and `Uncut::nearby` lazily populate only accessed
        // ancestor features while preserving exact MVT geometry and properties.
        let uncut = cut_layer.uncut().expect("cut layer exposes uncut view");
        let first_anc = inner_cut.features()[0].ancestor_index();
        assert_eq!(uncut.geometry(0), Some(raw_layer.feature(first_anc).unwrap().geometry().unwrap().as_ref()));
        for near in uncut.nearby(i64::from(EXTENT)) {
            let raw_near = raw_layer.feature(near.index as usize).unwrap();
            assert_eq!(near.feature_type(), raw_near.feature_type());
            assert_eq!(near.id(), raw_near.id());
            assert_eq!(near.value_ref("admin_level"), raw_near.value_ref("admin_level"));
            assert_eq!(near.geometries().unwrap().as_ref(), raw_near.geometry().unwrap().as_ref());
        }
    }

    #[test]
    fn cut_mvt_preserves_promoted_ids() {
        use mln_style::sources::tileset::PromoteId;

        use crate::tile::MvtTile;
        use crate::tile::vector_tile_test::MVT;

        let promote_id = Some(Arc::new(PromoteId::ByLayer([("admin".to_owned(), "admin_level".to_owned())].into())));
        let mvt = TileData::Mvt(MvtTile::with_promote_id(Arc::new(MVT.clone()), promote_id));
        let ancestor = Arc::new(Ancestor::new(mvt));
        let cut_data = TileData::Cut(Arc::new(CutData::new(ancestor, Cut { dz: 1, x: 0, y: 0 })));
        let cut_layer = cut_data.layer("admin").unwrap().unwrap();
        let feature = cut_layer.feature(0).unwrap();
        let level = feature.value("admin_level").expect("admin_level property");
        assert_eq!(feature.id(), Identifier::promoted(Some(&level)));
    }

    #[cfg(feature = "mlt")]
    #[test]
    fn cut_mlt_delegates_properties_and_restores_feature_groups() {
        use std::path::Path;

        use crate::tile::MltTile;

        let path = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("testdata/test/fixtures/map/issue12432/0-0-0-fastpfor.mlt");
        let bytes = Arc::new(std::fs::read(path).unwrap());
        let mlt = TileData::Mlt(MltTile::new(bytes));
        let ancestor = Arc::new(Ancestor::new(mlt));
        let cut_data = TileData::Cut(Arc::new(CutData::new(Arc::clone(&ancestor), Cut { dz: 1, x: 0, y: 0 })));

        let cut_layer = cut_data.layer("admin").unwrap().unwrap();
        assert!(!cut_layer.is_empty());

        let keys = vec!["admin_level".to_owned(), "disputed".to_owned()];
        let groups = cut_layer.group_features(&keys).expect("cut MLT layer supports grouping");
        assert_eq!(groups.len, cut_layer.len());
        for (g, &first) in groups.first.iter().enumerate() {
            let rep = cut_layer.feature(first).unwrap();
            let start = groups.offsets[g] as usize;
            let end = groups.offsets[g + 1] as usize;
            for &member in &groups.members[start..end] {
                let feat = cut_layer.feature(member as usize).unwrap();
                assert_eq!(feat.feature_type(), rep.feature_type());
                for key in &keys {
                    assert_eq!(feat.value_ref(key), rep.value_ref(key));
                }
            }
        }
    }
}
