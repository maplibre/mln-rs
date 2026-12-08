// Tiles are read with fast-mvt's lazy reader: a layer is decoded when it is
// asked for (once per `MvtLayers`) and a feature when it is read, and tags
// and geometry are read from the tile's bytes.
//
// Errors: a tile whose layers can't be found, or a layer that fast-mvt can't
// decode, fails `MvtTile::layer`; a feature it can't decode (including
// malformed packed tags or geometry varints) or whose tags are malformed fails
// `MvtLayer::feature`, so reading a value afterwards can't fail; a malformed
// geometry command stream fails `MvtFeature::geometry`.

use std::cell::OnceCell;
use std::ops::{Deref, Range};
use std::sync::Arc;

#[cfg(target_family = "wasm")]
use compact_mvt::{MvtLazyFeature, MvtLazyLayer, MvtLazyReader, MvtValueRef};
#[cfg(not(target_family = "wasm"))]
use fast_mvt::{MvtLazyFeature, MvtLazyLayer, MvtLazyReader, MvtValueRef};
use mln_style::constants::EXTENT;
use mln_style::feature::{GeometryCollection, Identifier, PropertyMap, Value, ValueRef};
use mln_style::geometry::{FeatureType, Point};
#[cfg(not(target_family = "wasm"))]
use mln_style::hash::HashMap;
use mln_style::sources::tileset::PromoteId;

use crate::exec::sync::OnceLock;
use crate::tile::TileError;
use crate::tile::geometry_tile_data::fixup_polygons;
#[cfg(not(target_family = "wasm"))]
use crate::tile::tile_data::{FeatureGroups, GroupBuilder};

#[cfg(any(target_family = "wasm", test))]
mod compact_mvt {
    use crate::text::glyph_pbf::pb;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(super) enum MvtValueRef<'a> {
        String(&'a str),
        Float(f32),
        Double(f64),
        Int(i64),
        UInt(u64),
        SInt(i64),
        Bool(bool),
        Null,
    }

    pub(super) struct LayerSlice<'a> {
        name: &'a str,
        data: &'a [u8],
    }

    impl<'a> LayerSlice<'a> {
        pub(super) fn name(&self) -> &'a str {
            self.name
        }

        pub(super) fn data(&self) -> &'a [u8] {
            self.data
        }
    }

    pub(super) struct MvtLazyReader<'a> {
        layers: Vec<LayerSlice<'a>>,
    }

    impl<'a> MvtLazyReader<'a> {
        #[inline(never)]
        pub(super) fn new(mut bytes: &'a [u8]) -> Result<Self, ()> {
            let mut layers = Vec::new();
            while !bytes.is_empty() {
                let (field, wire) = pb::read_tag(&mut bytes)?;
                if field == 3 && wire == 2 {
                    let data = pb::read_bytes(&mut bytes)?;
                    let mut scan = data;
                    let mut name = None;
                    while !scan.is_empty() {
                        let (lf, lw) = pb::read_tag(&mut scan)?;
                        if lf == 1 && lw == 2 {
                            name = Some(pb::read_str(&mut scan)?);
                        } else {
                            pb::skip_field(lw, &mut scan)?;
                        }
                    }
                    let name = name.ok_or(())?;
                    layers.push(LayerSlice { name, data });
                } else {
                    pb::skip_field(wire, &mut bytes)?;
                }
            }
            Ok(Self { layers })
        }

        pub(super) fn layers(&self) -> impl Iterator<Item = &LayerSlice<'a>> {
            self.layers.iter()
        }
    }

    pub(super) struct MvtLazyLayer<'a> {
        name: &'a str,
        version: u32,
        extent: u32,
        keys: Vec<&'a str>,
        values: Vec<MvtValueRef<'a>>,
        features: Vec<&'a [u8]>,
    }

    fn decode_value(mut data: &[u8]) -> Result<MvtValueRef<'_>, ()> {
        let mut value = MvtValueRef::Null;
        while !data.is_empty() {
            let (field, wire) = pb::read_tag(&mut data)?;
            match (field, wire) {
                (1, 2) => value = MvtValueRef::String(pb::read_str(&mut data)?),
                (2, 5) => value = MvtValueRef::Float(f32::from_le_bytes(pb::read_fixed32(&mut data)?)),
                (3, 1) => value = MvtValueRef::Double(f64::from_le_bytes(pb::read_fixed64(&mut data)?)),
                (4, 0) => value = MvtValueRef::Int(pb::read_varint(&mut data)? as i64),
                (5, 0) => value = MvtValueRef::UInt(pb::read_varint(&mut data)?),
                (6, 0) => value = MvtValueRef::SInt(pb::zigzag64(pb::read_varint(&mut data)?)),
                (7, 0) => value = MvtValueRef::Bool(pb::read_varint(&mut data)? != 0),
                _ => pb::skip_field(wire, &mut data)?,
            }
        }
        Ok(value)
    }

    fn validate_packed_u32(mut data: &[u8]) -> Result<(), ()> {
        while !data.is_empty() {
            pb::read_varint(&mut data)?;
        }
        Ok(())
    }

    pub(super) struct PackedU32<'a>(&'a [u8]);

    impl Iterator for PackedU32<'_> {
        type Item = u32;

        fn next(&mut self) -> Option<u32> {
            if self.0.is_empty() {
                return None;
            }
            pb::read_varint(&mut self.0).ok().map(|v| v as u32)
        }
    }

    pub(super) struct MvtLazyFeature<'a, 'b> {
        layer: &'b MvtLazyLayer<'a>,
        id: Option<u64>,
        geom_type: Option<i32>,
        tags: &'a [u8],
        geometry: &'a [u8],
    }

    impl<'a> MvtLazyLayer<'a> {
        #[inline(never)]
        pub(super) fn decode(mut data: &'a [u8]) -> Result<Self, ()> {
            let mut name = None;
            let mut version = 1u32;
            let mut extent = 4096u32;
            let mut keys = Vec::new();
            let mut values = Vec::new();
            let mut features = Vec::new();
            while !data.is_empty() {
                let (field, wire) = pb::read_tag(&mut data)?;
                match (field, wire) {
                    (1, 2) => name = Some(pb::read_str(&mut data)?),
                    (2, 2) => features.push(pb::read_bytes(&mut data)?),
                    (3, 2) => keys.push(pb::read_str(&mut data)?),
                    (4, 2) => values.push(decode_value(pb::read_bytes(&mut data)?)?),
                    (5, 0) => extent = pb::read_varint(&mut data)? as u32,
                    (15, 0) => version = pb::read_varint(&mut data)? as u32,
                    _ => pb::skip_field(wire, &mut data)?,
                }
            }
            let name = name.ok_or(())?;
            Ok(Self { name, version, extent, keys, values, features })
        }

        pub(super) fn name(&self) -> &'a str {
            self.name
        }

        pub(super) fn version(&self) -> u32 {
            self.version
        }

        pub(super) fn extent(&self) -> u32 {
            self.extent
        }

        pub(super) fn keys(&self) -> &[&'a str] {
            &self.keys
        }

        #[cfg(test)]
        pub(super) fn values(&self) -> &[MvtValueRef<'a>] {
            &self.values
        }

        pub(super) fn feature_count(&self) -> usize {
            self.features.len()
        }

        #[inline(never)]
        pub(super) fn feature(&self, index: usize) -> Option<Result<MvtLazyFeature<'a, '_>, ()>> {
            let mut data = *self.features.get(index)?;
            let mut id = None;
            let mut geom_type = None;
            let mut tags = &[][..];
            let mut geometry = &[][..];
            while !data.is_empty() {
                let Ok((field, wire)) = pb::read_tag(&mut data) else { return Some(Err(())) };
                match (field, wire) {
                    (1, 0) => match pb::read_varint(&mut data) {
                        Ok(v) => id = Some(v),
                        Err(()) => return Some(Err(())),
                    },
                    (2, 2) => match pb::read_bytes(&mut data) {
                        Ok(b) if validate_packed_u32(b).is_ok() => tags = b,
                        _ => return Some(Err(())),
                    },
                    (3, 0) => match pb::read_varint(&mut data) {
                        Ok(v) => geom_type = Some(v as i32),
                        Err(()) => return Some(Err(())),
                    },
                    (4, 2) => match pb::read_bytes(&mut data) {
                        Ok(b) if validate_packed_u32(b).is_ok() => geometry = b,
                        _ => return Some(Err(())),
                    },
                    _ => {
                        if pb::skip_field(wire, &mut data).is_err() {
                            return Some(Err(()));
                        }
                    }
                }
            }
            Some(Ok(MvtLazyFeature { layer: self, id, geom_type, tags, geometry }))
        }

        #[cfg(test)]
        pub(super) fn features(&self) -> impl Iterator<Item = Result<MvtLazyFeature<'a, '_>, ()>> {
            (0..self.features.len()).filter_map(move |i| self.feature(i))
        }
    }

    pub(super) struct PropertiesIter<'a, 'b> {
        layer: &'b MvtLazyLayer<'a>,
        tags: PackedU32<'a>,
    }

    impl<'a> Iterator for PropertiesIter<'a, '_> {
        type Item = Result<(&'a str, MvtValueRef<'a>), ()>;

        fn next(&mut self) -> Option<Self::Item> {
            let key_idx = self.tags.next()?;
            let Some(val_idx) = self.tags.next() else {
                return Some(Err(()));
            };
            let Some(&key) = self.layer.keys.get(key_idx as usize) else {
                return Some(Err(()));
            };
            let Some(&val) = self.layer.values.get(val_idx as usize) else {
                return Some(Err(()));
            };
            Some(Ok((key, val)))
        }
    }

    impl<'a, 'b> MvtLazyFeature<'a, 'b> {
        pub(super) fn id(&self) -> Option<u64> {
            self.id
        }

        pub(super) fn geom_type_value(&self) -> Option<i32> {
            self.geom_type
        }

        #[cfg(test)]
        pub(super) fn tags(&self) -> PackedU32<'a> {
            PackedU32(self.tags)
        }

        pub(super) fn geometry_commands(&self) -> PackedU32<'a> {
            PackedU32(self.geometry)
        }

        pub(super) fn properties(&self) -> PropertiesIter<'a, 'b> {
            PropertiesIter { layer: self.layer, tags: PackedU32(self.tags) }
        }
    }
}

/// The MVT geometry types, as fast-mvt reads a feature's type.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
enum MvtGeometryType {
    Point = 1,
    LineString = 2,
    Polygon = 3,
}

impl MvtGeometryType {
    fn from_i32(value: i32) -> Option<Self> {
        match value {
            1 => Some(MvtGeometryType::Point),
            2 => Some(MvtGeometryType::LineString),
            3 => Some(MvtGeometryType::Polygon),
            _ => None,
        }
    }
}

/// A layer of the tile: its name and its message, as ranges of the tile's
/// bytes.
struct LayerEntry {
    name: Range<usize>,
    data: Range<usize>,
}

struct MvtData {
    bytes: Arc<Vec<u8>>,
    promote_id: Option<Arc<PromoteId>>,
    /// The tile's layers in tile order, found on the first lookup.
    layers: OnceLock<Vec<LayerEntry>>,
}

/// Mapbox Vector Tile data. Cloning shares the bytes and the layers found in
/// them.
#[derive(Clone)]
pub struct MvtTile(Arc<MvtData>);

impl MvtTile {
    #[must_use]
    pub fn new(bytes: Arc<Vec<u8>>) -> Self {
        Self::with_promote_id(bytes, None)
    }

    /// Tile data whose features take their ids from the properties that
    /// `promote_id` names.
    #[must_use]
    pub fn with_promote_id(bytes: Arc<Vec<u8>>, promote_id: Option<Arc<PromoteId>>) -> Self {
        MvtTile(Arc::new(MvtData { bytes, promote_id, layers: OnceLock::new() }))
    }

    /// The source's `promoteId` that the features take their ids from.
    #[must_use]
    pub(crate) fn promote_id(&self) -> Option<&Arc<PromoteId>> {
        self.0.promote_id.as_ref()
    }

    /// The tile's bytes.
    #[must_use]
    pub fn bytes(&self) -> &Arc<Vec<u8>> {
        &self.0.bytes
    }

    /// The tile's layers. Only a successful search is kept: a tile that
    /// fails is searched again next time.
    fn layers(&self) -> Result<&[LayerEntry], TileError> {
        if let Some(layers) = self.0.layers.get() {
            return Ok(layers);
        }
        let bytes = &self.0.bytes;
        let range = |slice: &[u8]| {
            let start = slice.as_ptr() as usize - bytes.as_ptr() as usize;
            start..start + slice.len()
        };
        let layers = MvtLazyReader::new(bytes)?
            .layers()
            .map(|layer| LayerEntry { name: range(layer.name().as_bytes()), data: range(layer.data()) })
            .collect();
        Ok(self.0.layers.get_or_init(|| layers))
    }

    /// The first layer named `name`: its place among
    /// [`layers`](Self::layers) and its message.
    fn find(&self, name: &str) -> Result<Option<(usize, &[u8])>, TileError> {
        let bytes = &self.0.bytes;
        let mut layers = self.layers()?.iter().enumerate();
        let found = layers.find(|(_, entry)| bytes.get(entry.name.clone()) == Some(name.as_bytes()));
        Ok(found.and_then(|(index, entry)| Some((index, bytes.get(entry.data.clone())?))))
    }

    /// The first layer named `name`, decoded; `None` if there is none.
    pub(crate) fn layer(&self, name: &str) -> Result<Option<MvtLayer<'_>>, TileError> {
        let Some((_, data)) = self.find(name)? else { return Ok(None) };
        Ok(Some(MvtLayer { layer: Decoded::Owned(MvtLazyLayer::decode(data)?) }))
    }

    /// Whether the tile has a layer named `name`, found without decoding it.
    pub(crate) fn has_layer(&self, name: &str) -> Result<bool, TileError> {
        Ok(self.find(name)?.is_some())
    }

    /// The names of the tile's layers, each once, in byte order.
    #[cfg(test)]
    pub(crate) fn layer_names(&self) -> Result<Vec<String>, TileError> {
        let bytes = &self.0.bytes;
        let names: mln_style::collections::VecSet<&[u8]> =
            self.layers()?.iter().filter_map(|entry| bytes.get(entry.name.clone())).collect();
        Ok(names.into_iter().map(|name| String::from_utf8_lossy(name).into_owned()).collect())
    }
}

/// The layers of an [`MvtTile`], each decoded on its first lookup and kept
/// for the next.
pub(crate) struct MvtLayers<'a> {
    tile: &'a MvtTile,
    /// By place among the tile's layers.
    decoded: Box<[OnceCell<MvtLazyLayer<'a>>]>,
}

impl<'a> MvtLayers<'a> {
    pub(crate) fn new(tile: &'a MvtTile) -> Self {
        // A tile whose layers can't be found keeps none: `layer` fails.
        let count = tile.layers().map_or(0, <[LayerEntry]>::len);
        let mut decoded = Vec::with_capacity(count);
        decoded.resize_with(count, OnceCell::new);
        MvtLayers { tile, decoded: decoded.into_boxed_slice() }
    }

    /// [`MvtTile::layer`], decoded once.
    pub(crate) fn layer(&self, name: &str) -> Result<Option<MvtLayer<'_>>, TileError> {
        let Some((index, data)) = self.tile.find(name)? else { return Ok(None) };
        // `find` succeeded, so the tile's layers, which sized `decoded`, were found.
        let cell = &self.decoded[index];
        let layer = if let Some(layer) = cell.get() {
            layer
        } else {
            let layer = MvtLazyLayer::decode(data)?;
            cell.get_or_init(|| layer)
        };
        Ok(Some(MvtLayer { layer: Decoded::Kept(layer) }))
    }
}

/// A layer of an [`MvtTile`], decoded.
pub struct MvtLayer<'a> {
    layer: Decoded<'a>,
}

/// A decoded layer, its own or one that [`MvtLayers`] keeps.
enum Decoded<'a> {
    Owned(MvtLazyLayer<'a>),
    Kept(&'a MvtLazyLayer<'a>),
}

impl<'a> Deref for Decoded<'a> {
    type Target = MvtLazyLayer<'a>;

    fn deref(&self) -> &MvtLazyLayer<'a> {
        match self {
            Decoded::Owned(layer) => layer,
            Decoded::Kept(layer) => layer,
        }
    }
}

/// Extracted per-feature geometry type and MVT value-table indices for a
/// subset of property keys in one MVT layer, shared across all filters on
/// that source layer so features are scanned once rather than per key subset.
#[cfg(not(target_family = "wasm"))]
pub(crate) struct MvtKeyCodes {
    /// Raw MVT geometry type value per feature (`0` when absent).
    pub(crate) geom_types: Box<[u8]>,
    /// For each extracted key: `Some(codes)` when the key exists in the
    /// layer's key table (each entry is the first tag's value-table index),
    /// or `None` when the layer does not contain the key at all.
    pub(crate) columns: HashMap<String, Option<Box<[ValueCode]>>>,
}

/// A feature's value-table index for one key: the index of the first tag
/// with that key, or [`ValueCode::ABSENT`] for a feature without one.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub(crate) struct ValueCode(u32);

#[cfg(not(target_family = "wasm"))]
impl ValueCode {
    pub(crate) const ABSENT: ValueCode = ValueCode(u32::MAX);

    /// The value-table index; `None` for [`ValueCode::ABSENT`].
    pub(crate) fn get(self) -> Option<u32> {
        (self != Self::ABSENT).then_some(self.0)
    }
}

impl MvtLayer<'_> {
    pub(crate) fn name(&self) -> &str {
        self.layer.name()
    }

    pub(crate) fn extent(&self) -> u32 {
        self.layer.extent()
    }

    pub(crate) fn len(&self) -> usize {
        self.layer.feature_count()
    }

    /// The decoded value-table entry at `index`; `None` for out-of-range or
    /// null.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn value_at(&self, index: u32) -> Option<ValueRef<'_>> {
        match to_value_ref(*self.layer.values().get(index as usize)?) {
            ValueRef::Null => None,
            value => Some(value),
        }
    }

    /// The feature at `i`, with its tags checked. Fails with
    /// [`TileError::OutOfRange`] past the end, and with fast-mvt's error for
    /// a feature it can't decode or a malformed tag.
    pub(crate) fn feature(&self, i: usize) -> Result<MvtFeature<'_>, TileError> {
        let feature = match self.layer.feature(i) {
            Some(feature) => feature?,
            None => return Err(TileError::out_of_range(i, self.layer.feature_count())),
        };
        for property in feature.properties() {
            property?;
        }
        Ok(MvtFeature { layer: &self.layer, feature })
    }

    /// Extracts raw geometry types and value-table indices for every key in
    /// `keys` not yet present in `target`, scanning the layer's features at
    /// most once. Returns `false` if any feature or tag is malformed.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn extract_key_codes(&self, keys: &[String], target: &mut MvtKeyCodes) -> bool {
        let need_geom = target.geom_types.is_empty() && self.layer.feature_count() > 0;
        let mut missing_present: Vec<String> = Vec::new();
        let layer_keys = self.layer.keys();
        for key in keys {
            if target.columns.contains_key(key) {
                continue;
            }
            if layer_keys.iter().any(|k| k == key) {
                missing_present.push(key.clone());
            } else {
                target.columns.insert(key.clone(), None);
            }
        }
        if !need_geom && missing_present.is_empty() {
            return true;
        }
        let count = self.layer.feature_count();
        let value_count = self.layer.values().len();
        let slots = build_key_slots(layer_keys, &missing_present);
        let mut geom_types = if need_geom { vec![0u8; count] } else { Vec::new() };
        let mut cols: Vec<Vec<ValueCode>> = Vec::with_capacity(missing_present.len());
        for _ in 0..missing_present.len() {
            cols.push(vec![ValueCode::ABSENT; count]);
        }
        for (i, feature) in self.layer.features().enumerate() {
            let Ok(feature) = feature else { return false };
            if need_geom {
                geom_types[i] = feature.geom_type_value().unwrap_or(0) as u8;
            }
            if !scan_feature_tags(feature.tags(), &slots, value_count, |slot, value| {
                if cols[slot][i] == ValueCode::ABSENT {
                    cols[slot][i] = ValueCode(value);
                }
            }) {
                return false;
            }
        }
        if need_geom {
            target.geom_types = geom_types.into_boxed_slice();
        }
        for (key, col) in missing_present.into_iter().zip(cols) {
            target.columns.insert(key, Some(col.into_boxed_slice()));
        }
        true
    }

    /// Groups by geometry type and by the value-table index of each key's
    /// first tag, as `value` reads it: equal indices are equal values.
    /// Equal values at distinct indices only split a group. `None` for a
    /// malformed feature, leaving its error to `feature`.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn group_features(&self, keys: &[String]) -> Option<FeatureGroups> {
        const ABSENT: u32 = ValueCode::ABSENT.0;
        let count = self.layer.feature_count();
        let value_count = self.layer.values().len();
        let slots = build_key_slots(self.layer.keys(), keys);
        let mut builder = GroupBuilder::new(count);
        let mut codes = vec![ABSENT; keys.len() + 1];
        for (i, feature) in self.layer.features().enumerate() {
            let feature = feature.ok()?;
            codes.fill(ABSENT);
            codes[keys.len()] = feature.geom_type_value().unwrap_or(0) as u32;
            if !scan_feature_tags(feature.tags(), &slots, value_count, |slot, value| {
                if codes[slot] == ABSENT {
                    codes[slot] = value;
                }
            }) {
                return None;
            }
            if !builder.push(i, &codes) {
                return None;
            }
        }
        Some(builder.finish())
    }
}

#[cfg(not(target_family = "wasm"))]
fn build_key_slots(layer_keys: &[&str], keys: &[String]) -> Vec<u32> {
    let mut out = Vec::with_capacity(layer_keys.len());
    for &key in layer_keys {
        out.push(keys.iter().position(|k| k == key).map_or(u32::MAX, |i| i as u32));
    }
    out
}

#[cfg(not(target_family = "wasm"))]
fn scan_feature_tags(
    mut tags: impl Iterator<Item = u32>,
    slots: &[u32],
    value_count: usize,
    mut on_match: impl FnMut(usize, u32),
) -> bool {
    while let Some(key) = tags.next() {
        let Some(value) = tags.next() else { return false };
        let Some(&slot) = slots.get(key as usize) else { return false };
        if value as usize >= value_count {
            return false;
        }
        if slot != u32::MAX {
            on_match(slot as usize, value);
        }
    }
    true
}

/// Groups features using previously extracted MVT geometry types and value
/// indices (`MvtKeyCodes`), without re-decoding any MVT protobufs.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn group_from_mvt_codes(codes: &MvtKeyCodes, keys: &[String], count: usize) -> Option<FeatureGroups> {
    let mut active_cols: Vec<&[ValueCode]> = Vec::new();
    for key in keys {
        if let Some(Some(col)) = codes.columns.get(key) {
            active_cols.push(col);
        }
    }
    let mut builder = GroupBuilder::new(count);
    let mut tuple = vec![0u32; active_cols.len() + 1];
    for i in 0..count {
        tuple[active_cols.len()] = u32::from(codes.geom_types[i]);
        for (slot, col) in tuple.iter_mut().zip(&active_cols) {
            *slot = col[i].0;
        }
        if !builder.push(i, &tuple) {
            return None;
        }
    }
    Some(builder.finish())
}

/// A feature of an [`MvtLayer`], whose tags are known to be well formed.
pub struct MvtFeature<'a> {
    layer: &'a MvtLazyLayer<'a>,
    feature: MvtLazyFeature<'a, 'a>,
}

impl MvtFeature<'_> {
    /// The tags; [`MvtLayer::feature`] checked them.
    fn tags(&self) -> impl Iterator<Item = (&str, MvtValueRef<'_>)> {
        self.feature.properties().map_while(Result::ok)
    }

    pub(crate) fn feature_type(&self) -> FeatureType {
        match self.feature.geom_type_value().and_then(MvtGeometryType::from_i32) {
            Some(MvtGeometryType::Point) => FeatureType::Point,
            Some(MvtGeometryType::LineString) => FeatureType::LineString,
            Some(MvtGeometryType::Polygon) => FeatureType::Polygon,
            None => FeatureType::Unknown,
        }
    }

    pub(crate) fn id(&self) -> Identifier {
        self.feature.id().map_or(Identifier::Null, Identifier::Uint)
    }

    /// The value of the first tag whose key is `key`; `None` for none or a
    /// null value.
    pub(crate) fn value_ref(&self, key: &str) -> Option<ValueRef<'_>> {
        let (_, value) = self.tags().find(|&(tag_key, _)| tag_key == key)?;
        match to_value_ref(value) {
            ValueRef::Null => None,
            value => Some(value),
        }
    }

    /// Every property. A repeated key keeps its first value. The tags are
    /// sorted by key before they are copied, so that the map is built by
    /// appending and a repeated key is copied once.
    pub(crate) fn properties(&self) -> PropertyMap {
        // A feature seldom has a key twice: room for one tag per key.
        let mut tags = Vec::with_capacity(self.layer.keys().len());
        tags.extend(self.tags());
        // Stable, so the first of a repeated key stays first and is kept.
        mln_style::sort::sort_by_key(&mut tags, |&(key, _)| key);
        tags.dedup_by(|(a, _), (b, _)| a == b);
        tags.into_iter().map(|(key, value)| (key.to_owned(), Value::from(to_value_ref(value)))).collect()
    }

    /// The geometry, scaled to [`EXTENT`]. Version 1 polygons go
    /// through [`fixup_polygons`].
    pub(crate) fn geometry(&self) -> Result<GeometryCollection, TileError> {
        let scale = EXTENT as f32 / self.layer.extent() as f32;
        let lines = GeometryCollection::from(decode_geometry(self.feature.geometry_commands(), scale)?);
        Ok(
            if self.layer.version() < 2
                && self.feature.geom_type_value().and_then(MvtGeometryType::from_i32) == Some(MvtGeometryType::Polygon)
            {
                fixup_polygons(&lines)
            } else {
                lines
            },
        )
    }
}

fn to_value_ref(value: MvtValueRef<'_>) -> ValueRef<'_> {
    match value {
        MvtValueRef::String(value) => ValueRef::String(value),
        MvtValueRef::Float(value) => ValueRef::Double(f64::from(value)),
        MvtValueRef::Double(value) => ValueRef::Double(value),
        MvtValueRef::Int(value) | MvtValueRef::SInt(value) => ValueRef::Int(value),
        MvtValueRef::UInt(value) => ValueRef::Uint(value),
        MvtValueRef::Bool(value) => ValueRef::Bool(value),
        MvtValueRef::Null => ValueRef::Null,
    }
}

/// Decodes a feature's geometry commands into rings, scaling each
/// coordinate by `scale` and rounding it. A `MoveTo` starts a new ring
/// (each point of a multipoint is a ring of its own), a `ClosePath` repeats
/// the ring's first point, and no commands give one empty ring. Fails for
/// an unknown command, a command short of its parameters, or a coordinate
/// outside the `i16` range.
fn decode_geometry(mut commands: impl Iterator<Item = u32>, scale: f32) -> Result<Vec<Vec<Point<i16>>>, TileError> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    #[repr(u32)]
    enum MvtCommand {
        MoveTo = 1,
        LineTo = 2,
        ClosePath = 7,
    }

    impl MvtCommand {
        fn from_u32(value: u32) -> Option<Self> {
            match value {
                1 => Some(MvtCommand::MoveTo),
                2 => Some(MvtCommand::LineTo),
                7 => Some(MvtCommand::ClosePath),
                _ => None,
            }
        }
    }

    /// The most points a command reserves room for: its count comes from
    /// the tile, unchecked, and a malformed tile mustn't reserve much more
    /// than it holds.
    const MAX_RESERVE: usize = 1024 * 1024 / 16;

    let (min, max) = (f32::from(i16::MIN), f32::from(i16::MAX));
    let mut rings = Vec::new();
    let mut ring: Vec<Point<i16>> = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    while let Some(command) = commands.next() {
        let count = (command >> 3) as usize;
        match MvtCommand::from_u32(command & 0x7) {
            Some(id @ (MvtCommand::MoveTo | MvtCommand::LineTo)) => {
                if id == MvtCommand::LineTo {
                    // Room for the ClosePath of a polygon ring.
                    ring.reserve(count.min(MAX_RESERVE) + 1);
                }
                for _ in 0..count {
                    let (Some(dx), Some(dy)) = (commands.next(), commands.next()) else {
                        return Err(TileError::geometry("geometry command parameters past the end"));
                    };
                    if id == MvtCommand::MoveTo && !ring.is_empty() {
                        rings.push(std::mem::take(&mut ring));
                    }
                    x = x.wrapping_add(i64::from(zigzag(dx)));
                    y = y.wrapping_add(i64::from(zigzag(dy)));
                    let px = (x as f32 * scale).round();
                    let py = (y as f32 * scale).round();
                    if px > max || px < min || py > max || py < min {
                        return Err(TileError::geometry("geometry coordinates outside the i16 range"));
                    }
                    // A NaN scale passes the range check and becomes 0.
                    ring.push(Point::new(px as i16, py as i16));
                }
            }
            Some(MvtCommand::ClosePath) => {
                if let Some(&first) = ring.first() {
                    ring.push(first);
                }
            }
            None => return Err(TileError::geometry("unknown command")),
        }
    }
    rings.push(ring);
    Ok(rings)
}

fn zigzag(value: u32) -> i32 {
    (value >> 1) as i32 ^ -((value & 1) as i32)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use fast_mvt::MvtLazyLayer;
    use mln_style::geometry::Point;

    use super::{MvtLayer, MvtLayers, MvtTile, decode_geometry};
    use crate::tile::vector_tile_test::MVT;

    #[test]
    fn layers_decode_each_layer_once() {
        fn decoded<'a>(layer: &'a MvtLayer<'a>) -> *const MvtLazyLayer<'a> {
            &raw const *layer.layer
        }
        let tile = MvtTile::new(Arc::new(MVT.clone()));
        let layers = MvtLayers::new(&tile);
        let [admin, again, water] = ["admin", "admin", "water"].map(|name| layers.layer(name).unwrap().unwrap());
        assert!(std::ptr::eq(decoded(&admin), decoded(&again)));
        assert!(!std::ptr::eq(decoded(&admin), decoded(&water)));
        assert!(layers.layer("missing").unwrap().is_none());
    }

    fn rings(commands: &[u32], scale: f32) -> Vec<Vec<(i16, i16)>> {
        let rings = decode_geometry(commands.iter().copied(), scale).unwrap();
        rings.iter().map(|ring| ring.iter().map(|p: &Point<i16>| (p.x, p.y)).collect()).collect()
    }

    #[test]
    fn decodes_rings() {
        // No commands: one empty ring.
        assert_eq!(rings(&[], 1.0), vec![vec![]]);
        // MoveTo(2): each point is a ring.
        assert_eq!(rings(&[17, 2, 4, 2, 2], 1.0), vec![vec![(1, 2)], vec![(2, 3)]]);
        // MoveTo, LineTo(2), MoveTo, LineTo(1): two lines.
        assert_eq!(
            rings(&[9, 0, 0, 18, 2, 0, 0, 2, 9, 2, 2, 10, 1, 1], 1.0),
            vec![vec![(0, 0), (1, 0), (1, 1)], vec![(2, 2), (1, 1)]]
        );
        // ClosePath repeats the first point; the scale rounds.
        assert_eq!(rings(&[9, 2, 2, 18, 2, 0, 0, 2, 15], 2.5), vec![vec![(3, 3), (5, 3), (5, 5), (3, 3)]]);
    }

    #[test]
    fn rejects_malformed_commands() {
        let error = |commands: &[u32], scale| decode_geometry(commands.iter().copied(), scale).unwrap_err().to_string();
        assert_eq!(error(&[3], 1.0), "unknown command");
        assert_eq!(error(&[17, 2, 4, 2], 1.0), "geometry command parameters past the end");
        assert_eq!(error(&[9, 2, 0], 40000.0), "geometry coordinates outside the i16 range");
    }

    #[test]
    fn compact_mvt_matches_fast_mvt_on_fixture() {
        let bytes: &[u8] = &MVT;
        let ref_reader = fast_mvt::MvtLazyReader::new(bytes).unwrap();
        let cmp_reader = super::compact_mvt::MvtLazyReader::new(bytes).unwrap();
        let ref_layers: Vec<_> = ref_reader.layers().collect();
        let cmp_layers: Vec<_> = cmp_reader.layers().collect();
        assert_eq!(cmp_layers.len(), ref_layers.len());
        for (rl, cl) in ref_layers.iter().zip(&cmp_layers) {
            assert_eq!(cl.name(), rl.name());
            assert_eq!(cl.data(), rl.data());
            let rdec = MvtLazyLayer::decode(rl.data()).unwrap();
            let cdec = super::compact_mvt::MvtLazyLayer::decode(cl.data()).unwrap();
            assert_eq!(cdec.name(), rdec.name());
            assert_eq!(cdec.version(), rdec.version());
            assert_eq!(cdec.extent(), rdec.extent());
            assert_eq!(cdec.keys(), rdec.keys());
            assert_eq!(cdec.values().len(), rdec.values().len());
            assert_eq!(cdec.feature_count(), rdec.feature_count());
            assert_eq!(cdec.features().count(), rdec.feature_count());
            for i in 0..rdec.feature_count() {
                let rf = rdec.feature(i).unwrap().unwrap();
                let cf = cdec.feature(i).unwrap().unwrap();
                assert_eq!(cf.id(), rf.id());
                assert_eq!(cf.geom_type_value(), rf.geom_type_value());
                assert_eq!(cf.tags().collect::<Vec<_>>(), rf.tags().collect::<Vec<_>>());
                assert_eq!(cf.geometry_commands().collect::<Vec<_>>(), rf.geometry_commands().collect::<Vec<_>>());
                let rprops: Vec<_> = rf
                    .properties()
                    .map(|r| {
                        let (k, v) = r.unwrap();
                        (k, super::to_value_ref(v))
                    })
                    .collect();
                let cprops: Vec<_> = cf
                    .properties()
                    .map(|r| {
                        let (k, v) = r.unwrap();
                        let vr = match v {
                            super::compact_mvt::MvtValueRef::String(s) => mln_style::feature::ValueRef::String(s),
                            super::compact_mvt::MvtValueRef::Float(f) => {
                                mln_style::feature::ValueRef::Double(f64::from(f))
                            }
                            super::compact_mvt::MvtValueRef::Double(d) => mln_style::feature::ValueRef::Double(d),
                            super::compact_mvt::MvtValueRef::Int(n) | super::compact_mvt::MvtValueRef::SInt(n) => {
                                mln_style::feature::ValueRef::Int(n)
                            }
                            super::compact_mvt::MvtValueRef::UInt(u) => mln_style::feature::ValueRef::Uint(u),
                            super::compact_mvt::MvtValueRef::Bool(b) => mln_style::feature::ValueRef::Bool(b),
                            super::compact_mvt::MvtValueRef::Null => mln_style::feature::ValueRef::Null,
                        };
                        (k, vr)
                    })
                    .collect();
                assert_eq!(cprops, rprops);
            }
        }
        assert!(super::compact_mvt::MvtLazyReader::new(&bytes[..bytes.len() / 2]).is_err());
    }
}
