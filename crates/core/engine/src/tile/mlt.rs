// MapLibre Tiles are decoded by the mlt-core crate. Layer headers are indexed
// on the first read so `has_layer` and `layer` only decode layers the style
// actually uses. Each decoded layer owns its geometry and compact property
// columns; string dictionaries and shared-dictionary corpora are preserved
// without copying strings per feature. A feature is an index into the columns,
// and reads its geometry (and lazily rebased triangles) from them when asked.
//
// A tile mlt-core can't decode is logged and reads as a tile without layers.

#[cfg(not(target_family = "wasm"))]
use std::cell::Cell;
use std::ops::Range;
use std::sync::Arc;

use mln_style::constants::EXTENT;
use mln_style::feature::{
    GeometryCollection, GeometryCoordinate, GeometryCoordinates, Identifier, PropertyMap, Value, ValueRef,
};
use mln_style::geometry::FeatureType;
use mln_style::hash::HashMap;
use mln_style::sources::tileset::PromoteId;
use mlt_core::{GeometryType, GeometryValues, ParsedLayer01, ParsedProperty};

use crate::exec::sync::OnceLock;
use crate::log_target;
use crate::tile::TileError;
#[cfg(not(target_family = "wasm"))]
use crate::tile::tile_data::{FeatureGroups, GroupBuilder};

/// A single layer's framed byte range in an MLT tile and its lazily decoded
/// columns.
struct LayerSlot {
    name: String,
    /// Framed byte range (`varint(size) + tag + body`) in `MltData::bytes`.
    bytes: Range<usize>,
    /// Decoded on first [`MltTile::layer`] call; `None` if decoding failed.
    decoded: OnceLock<Option<Layer>>,
}

struct MltData {
    bytes: Arc<Vec<u8>>,
    promote_id: Option<Arc<PromoteId>>,
    /// The tile's Tag01 layers, indexed from headers on first read without
    /// decompressing any layer streams.
    slots: OnceLock<Vec<LayerSlot>>,
}

/// MapLibre Tile data. Cloning shares the bytes and the decoded layers.
#[derive(Clone)]
pub struct MltTile(Arc<MltData>);

impl MltTile {
    /// Tile data that decodes `bytes`.
    #[must_use]
    pub fn new(bytes: Arc<Vec<u8>>) -> Self {
        Self::with_promote_id(bytes, None)
    }

    /// Tile data whose features take their ids from the properties that
    /// `promote_id` names.
    #[must_use]
    pub fn with_promote_id(bytes: Arc<Vec<u8>>, promote_id: Option<Arc<PromoteId>>) -> Self {
        MltTile(Arc::new(MltData { bytes, promote_id, slots: OnceLock::new() }))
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

    fn slots(&self) -> &[LayerSlot] {
        self.0.slots.get_or_init(|| {
            index_layers(&self.0.bytes).unwrap_or_else(|e| {
                crate::log_warn!(target: log_target::PARSE_TILE, error = %e, "MLT parse failed");
                Vec::new()
            })
        })
    }

    /// Whether the tile has a layer named `name`, checked from headers without
    /// decompressing layer streams.
    pub(crate) fn has_layer(&self, name: &str) -> bool {
        self.slots().iter().any(|slot| slot.name == name)
    }

    /// The first layer named `name`, decoded on first access.
    pub(crate) fn layer(&self, name: &str) -> Option<MltLayer<'_>> {
        let slot = self.slots().iter().find(|slot| slot.name == name)?;
        let layer = slot
            .decoded
            .get_or_init(|| match decode_layer(&self.0.bytes[slot.bytes.clone()]) {
                Ok(layer) => Some(layer),
                Err(e) => {
                    crate::log_warn!(target: log_target::PARSE_TILE, error = %e, "MLT parse failed");
                    None
                }
            })
            .as_ref()?;
        Some(MltLayer(layer))
    }

    /// The names of the tile's layers, in tile order, duplicates included.
    #[cfg(test)]
    pub(crate) fn layer_names(&self) -> Vec<String> {
        self.slots().iter().map(|slot| slot.name.clone()).collect()
    }
}

/// Reads an unsigned LEB128 varint (at most 5 bytes for `u32`).
fn read_varint_u32(bytes: &[u8]) -> Option<(u32, usize)> {
    let mut result = 0u32;
    let mut shift = 0u32;
    for (i, &byte) in bytes.iter().take(5).enumerate() {
        result |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some((result, i + 1));
        }
        shift += 7;
    }
    None
}

/// Scans layer framing headers and records each Tag01 layer's name and byte
/// range without parsing column headers or decompressing any streams.
#[cfg_attr(target_family = "wasm", inline(never))]
fn index_layers(data: &[u8]) -> Result<Vec<LayerSlot>, &'static str> {
    #[cfg(target_family = "wasm")]
    const ERR: &str = "MLT";
    let mut slots = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let start = pos;
        #[cfg(target_family = "wasm")]
        let (size, varint_len) = read_varint_u32(&data[pos..]).ok_or(ERR)?;
        #[cfg(not(target_family = "wasm"))]
        let (size, varint_len) = read_varint_u32(&data[pos..]).ok_or("truncated MLT layer header")?;
        #[cfg(target_family = "wasm")]
        let body_len = size.checked_sub(1).ok_or(ERR)? as usize;
        #[cfg(not(target_family = "wasm"))]
        let body_len = size.checked_sub(1).ok_or("zero MLT layer size")? as usize;
        #[cfg(target_family = "wasm")]
        let tag_pos = pos.checked_add(varint_len).ok_or(ERR)?;
        #[cfg(not(target_family = "wasm"))]
        let tag_pos = pos.checked_add(varint_len).ok_or("MLT layer size overflow")?;
        #[cfg(target_family = "wasm")]
        let body_start = tag_pos.checked_add(1).ok_or(ERR)?;
        #[cfg(not(target_family = "wasm"))]
        let body_start = tag_pos.checked_add(1).ok_or("MLT layer size overflow")?;
        #[cfg(target_family = "wasm")]
        let end = body_start.checked_add(body_len).filter(|&end| end <= data.len()).ok_or(ERR)?;
        #[cfg(not(target_family = "wasm"))]
        let end =
            body_start.checked_add(body_len).filter(|&end| end <= data.len()).ok_or("MLT layer size out of bounds")?;
        let tag = data[tag_pos];
        if tag >= 0x80 {
            #[cfg(target_family = "wasm")]
            return Err(ERR);
            #[cfg(not(target_family = "wasm"))]
            return Err("invalid MLT layer tag");
        }
        if tag == 1 {
            let body = &data[body_start..end];
            #[cfg(target_family = "wasm")]
            let (name_len, name_varint_len) = read_varint_u32(body).ok_or(ERR)?;
            #[cfg(not(target_family = "wasm"))]
            let (name_len, name_varint_len) = read_varint_u32(body).ok_or("truncated MLT layer name")?;
            #[cfg(target_family = "wasm")]
            let name_end =
                name_varint_len.checked_add(name_len as usize).filter(|&end| end <= body.len()).ok_or(ERR)?;
            #[cfg(not(target_family = "wasm"))]
            let name_end = name_varint_len
                .checked_add(name_len as usize)
                .filter(|&end| end <= body.len())
                .ok_or("truncated MLT layer name")?;
            #[cfg(target_family = "wasm")]
            let name = std::str::from_utf8(&body[name_varint_len..name_end]).map_err(|_| ERR)?;
            #[cfg(not(target_family = "wasm"))]
            let name =
                std::str::from_utf8(&body[name_varint_len..name_end]).map_err(|_| "invalid UTF-8 in MLT layer name")?;
            if name.is_empty() {
                #[cfg(target_family = "wasm")]
                return Err(ERR);
                #[cfg(not(target_family = "wasm"))]
                return Err("missing MLT layer name");
            }
            slots.push(LayerSlot { name: name.to_owned(), bytes: start..end, decoded: OnceLock::new() });
        }
        pos = end;
    }
    Ok(slots)
}

#[cfg(not(target_family = "wasm"))]
thread_local! {
    /// Per-thread `mlt_core::Decoder` whose scratch buffers are reused across
    /// layer decodes while resetting the memory budget each call.
    static MLT_DECODER: Cell<mlt_core::Decoder> = Cell::new(mlt_core::Decoder::default());
}

/// Decodes a single framed Tag01 layer slice.
fn decode_layer(bytes: &[u8]) -> Result<Layer, String> {
    #[cfg(target_family = "wasm")]
    let error = |_: mlt_core::MltError| "MLT decode failed".to_owned();
    #[cfg(not(target_family = "wasm"))]
    let error = |e: mlt_core::MltError| e.to_string();
    let mut parser = mlt_core::Parser::default();
    let mut layers = parser.parse_layers(bytes).map_err(error)?;
    let Some(mlt_core::Layer::Tag01(layer)) = layers.pop() else {
        return Err("missing MLT layer".to_owned());
    };
    #[cfg(target_family = "wasm")]
    {
        let mut decoder = mlt_core::Decoder::default();
        let mut parsed = layer.decode_all(&mut decoder).map_err(error)?;
        Layer::new(&mut parsed)
    }
    #[cfg(not(target_family = "wasm"))]
    MLT_DECODER.with(|cell| {
        let mut decoder = cell.take();
        decoder.reset_budget();
        let result = layer.decode_all(&mut decoder).map_err(error).and_then(|mut parsed| Layer::new(&mut parsed));
        cell.set(decoder);
        result
    })
}

/// Packs `is_present(0..feature_count)` into a `u64` bitmask.
#[cfg_attr(target_family = "wasm", inline(never))]
fn build_presence(feature_count: usize, is_present: &dyn Fn(usize) -> bool) -> Box<[u64]> {
    let mut present = vec![0u64; feature_count.div_ceil(64)];
    for i in 0..feature_count {
        if is_present(i) {
            present[i / 64] |= 1u64 << (i % 64);
        }
    }
    present.into_boxed_slice()
}

/// Compact per-feature storage for a scalar column: avoids `Option<T>` padding
/// and stores raw unsigned bit patterns at native widths (`u8`, `u32`, `u64`)
/// so all eight scalar types share three storage instantiations.
enum PresentVec<T: Copy> {
    All(Box<[T]>),
    Optional {
        values: Box<[T]>,
        /// Bit `i` is set iff feature `i` has a value.
        present: Box<[u64]>,
    },
}

impl<T: Copy + Default> PresentVec<T> {
    #[cfg_attr(target_family = "wasm", inline(never))]
    fn from_present(dense: &[T], feature_count: usize, is_present: &dyn Fn(usize) -> bool) -> Self {
        if dense.len() == feature_count {
            return PresentVec::All(dense.into());
        }
        let present = build_presence(feature_count, is_present);
        let mut values = vec![T::default(); feature_count];
        let mut d = 0usize;
        for (i, slot) in values.iter_mut().enumerate() {
            if (present[i / 64] >> (i % 64)) & 1 != 0
                && let Some(&value) = dense.get(d)
            {
                *slot = value;
                d += 1;
            }
        }
        PresentVec::Optional { values: values.into_boxed_slice(), present }
    }

    #[inline]
    fn get(&self, i: usize) -> Option<T> {
        match self {
            PresentVec::All(values) => values.get(i).copied(),
            PresentVec::Optional { values, present } => {
                let value = *values.get(i)?;
                ((present[i / 64] >> (i % 64)) & 1 != 0).then_some(value)
            }
        }
    }
}

/// Sentinel span start marking an absent string value.
const ABSENT_SPAN: u32 = u32::MAX;

#[derive(Clone, Copy)]
enum Kind4 {
    I32,
    U32,
    F32,
}

#[derive(Clone, Copy)]
enum Kind8 {
    I64,
    U64,
    F64,
}

/// A property column: each feature's value, `None` for an absent one.
enum Values {
    /// 0 = absent, 1 = false, 2 = true.
    Bool(Box<[u8]>),
    #[cfg(not(target_family = "wasm"))]
    B1 {
        signed: bool,
        data: PresentVec<u8>,
    },
    B4 {
        kind: Kind4,
        data: PresentVec<u32>,
    },
    B8 {
        kind: Kind8,
        data: PresentVec<u64>,
    },
    /// Strings back to back (possibly shared across `SharedDict` children),
    /// and each feature's byte range (`(ABSENT_SPAN, 0)` for absent).
    Str {
        data: Arc<str>,
        spans: Box<[(u32, u32)]>,
        /// True when `spans` point into a deduplicated `SharedDict` corpus,
        /// so `(start, end)` already acts as a direct value code.
        #[cfg(not(target_family = "wasm"))]
        shared_dict: bool,
    },
    /// Dictionary-coded string column: unique entries back to back, entry
    /// spans, and each feature's dictionary index (`u32::MAX` for absent).
    Dict {
        data: String,
        entries: Box<[(u32, u32)]>,
        codes: Box<[u32]>,
    },
}

impl Values {
    #[cfg_attr(target_family = "wasm", inline(never))]
    fn from_bools(dense: &[bool], feature_count: usize, is_present: &dyn Fn(usize) -> bool) -> Values {
        let mut packed = Vec::with_capacity(feature_count);
        if dense.len() == feature_count {
            for &b in dense {
                packed.push(if b { 2 } else { 1 });
            }
        } else {
            let mut d = 0usize;
            for i in 0..feature_count {
                if is_present(i) {
                    let b = dense.get(d).copied().unwrap_or(false);
                    d += 1;
                    packed.push(if b { 2 } else { 1 });
                } else {
                    packed.push(0);
                }
            }
        }
        Values::Bool(packed.into_boxed_slice())
    }

    fn plain_strings<'a>(len: usize, get: impl Fn(usize) -> Option<&'a str>) -> Values {
        let mut data = String::new();
        let mut spans = Vec::with_capacity(len);
        for i in 0..len {
            let span = match get(i) {
                Some(s) => {
                    let start = data.len() as u32;
                    data.push_str(s);
                    (start, data.len() as u32)
                }
                None => (ABSENT_SPAN, 0),
            };
            spans.push(span);
        }
        Values::Str {
            data: Arc::from(data),
            spans: spans.into_boxed_slice(),
            #[cfg(not(target_family = "wasm"))]
            shared_dict: false,
        }
    }

    fn dict_strings<'a>(entries_iter: impl ExactSizeIterator<Item = &'a str>, codes: &[u32]) -> Values {
        let mut data = String::new();
        let mut entries = Vec::with_capacity(entries_iter.len());
        for entry in entries_iter {
            let start = data.len() as u32;
            data.push_str(entry);
            entries.push((start, data.len() as u32));
        }
        Values::Dict { data, entries: entries.into_boxed_slice(), codes: codes.into() }
    }

    /// The value of feature `i`; `None` for an absent value, also past the
    /// end of the column.
    fn get(&self, i: usize) -> Option<ValueRef<'_>> {
        match self {
            Values::Bool(v) => match v.get(i).copied().unwrap_or(0) {
                1 => Some(ValueRef::Bool(false)),
                2 => Some(ValueRef::Bool(true)),
                _ => None,
            },
            #[cfg(not(target_family = "wasm"))]
            Values::B1 { signed, data } => data
                .get(i)
                .map(|x| if *signed { ValueRef::Int(i64::from(x as i8)) } else { ValueRef::Uint(u64::from(x)) }),
            Values::B4 { kind, data } => data.get(i).map(|x| match kind {
                Kind4::I32 => ValueRef::Int(i64::from(x as i32)),
                Kind4::U32 => ValueRef::Uint(u64::from(x)),
                Kind4::F32 => ValueRef::Double(f64::from(f32::from_bits(x))),
            }),
            Values::B8 { kind, data } => data.get(i).map(|x| match kind {
                Kind8::I64 => ValueRef::Int(x as i64),
                Kind8::U64 => ValueRef::Uint(x),
                Kind8::F64 => ValueRef::Double(f64::from_bits(x)),
            }),
            Values::Str { data, spans, .. } => {
                let &(start, end) = spans.get(i)?;
                (start != ABSENT_SPAN).then(|| ValueRef::String(&data[start as usize..end as usize]))
            }
            Values::Dict { data, entries, codes } => {
                let &code = codes.get(i)?;
                if code == u32::MAX {
                    return None;
                }
                let &(start, end) = entries.get(code as usize)?;
                Some(ValueRef::String(&data[start as usize..end as usize]))
            }
        }
    }
}

struct Column {
    values: Values,
    /// Each string's code for plain (non-dictionary) string columns, numbered
    /// by first use on the first [`Column::codes`]; `None` if the strings are
    /// too varied to be worth coding.
    #[cfg(not(target_family = "wasm"))]
    string_codes: OnceLock<Option<Box<[u32]>>>,
}

/// Equal codes for equal values ([`Column::codes`]).
#[cfg(not(target_family = "wasm"))]
struct ValueCodes<'a> {
    values: &'a Values,
    strings: &'a [u32],
}

#[cfg(not(target_family = "wasm"))]
impl ValueCodes<'_> {
    /// The code of feature `i`'s value, `None` for an absent value.
    fn get(&self, i: usize) -> Option<u64> {
        match self.values {
            Values::Bool(v) => match v.get(i).copied().unwrap_or(0) {
                1 => Some(0),
                2 => Some(1),
                _ => None,
            },
            #[cfg(not(target_family = "wasm"))]
            Values::B1 { signed, data } => {
                data.get(i).map(|x| if *signed { i64::from(x as i8) as u64 } else { u64::from(x) })
            }
            Values::B4 { kind, data } => data.get(i).map(|x| match kind {
                Kind4::I32 => i64::from(x as i32) as u64,
                Kind4::U32 => u64::from(x),
                Kind4::F32 => f64::from(f32::from_bits(x)).to_bits(),
            }),
            Values::B8 { data, .. } => data.get(i),
            Values::Dict { codes, .. } => codes.get(i).copied().filter(|&code| code != u32::MAX).map(u64::from),
            Values::Str { spans, shared_dict: true, .. } => {
                let &(start, end) = spans.get(i)?;
                (start != ABSENT_SPAN).then_some((u64::from(start) << 32) | u64::from(end))
            }
            Values::Str { shared_dict: false, .. } => {
                self.strings.get(i).copied().filter(|&code| code != u32::MAX).map(u64::from)
            }
        }
    }
}

impl Column {
    fn new(values: Values) -> Self {
        Column {
            values,
            #[cfg(not(target_family = "wasm"))]
            string_codes: OnceLock::new(),
        }
    }

    /// A code for each value, equal codes for equal values (equal values may
    /// differ in code). Numbers, booleans, dictionary-coded strings, and
    /// shared-dictionary strings yield codes directly; plain strings are
    /// numbered on the first call. `None` for a string column with more
    /// distinct strings than about a quarter of its values.
    #[cfg(not(target_family = "wasm"))]
    fn codes(&self) -> Option<ValueCodes<'_>> {
        let strings = match &self.values {
            Values::Dict { entries, codes, .. } => {
                if entries.len() > codes.len() / 4 + 8 {
                    return None;
                }
                &[]
            }
            Values::Str { data, spans, shared_dict: false } => self
                .string_codes
                .get_or_init(|| {
                    // Past about a quarter as many strings as values, the codes
                    // would group little and cost about as much as reading
                    // every value.
                    let limit = spans.len() / 4 + 8;
                    let mut index: HashMap<&str, u32> = HashMap::default();
                    let mut codes = Vec::with_capacity(spans.len());
                    for &(start, end) in spans {
                        codes.push(if start == ABSENT_SPAN {
                            u32::MAX
                        } else {
                            let next = index.len() as u32;
                            let code = *index.entry(&data[start as usize..end as usize]).or_insert(next);
                            if index.len() > limit {
                                return None;
                            }
                            code
                        });
                    }
                    Some(codes.into_boxed_slice())
                })
                .as_deref()?,
            _ => &[],
        };
        Some(ValueCodes { values: &self.values, strings })
    }
}

/// The triangles of a layer's tessellated polygons.
struct Triangles {
    /// Three indices per triangle, each into its feature's decoded vertices
    /// (see [`GeometryCollection::triangles`]).
    indices: Arc<[u32]>,
    /// Each feature's range of `indices`; `None` for a feature without
    /// triangles.
    of_feature: Vec<Option<Range<usize>>>,
}

/// The lines or rings of a feature, as the vertices they take.
enum Parts {
    /// A point, or the points of a multi-point, as one line.
    Points(Vec<usize>),
    Lines(Vec<Range<usize>>),
    /// Polygon rings, which decoding closes.
    Rings(Vec<Range<usize>>),
}

struct Layer {
    name: String,
    extent: u32,
    geometry: GeometryValues,
    ids: Option<PresentVec<u64>>,
    /// The property columns in wire order; of two with the same name, the
    /// first.
    columns: Vec<(String, Column)>,
    column_index: HashMap<String, usize>,
    /// Pre-tessellated polygon triangles, rebased lazily on first geometry read.
    triangles: OnceLock<Option<Triangles>>,
}

#[cold]
#[inline(never)]
fn offset_out_of_range(what: &str) -> TileError {
    #[cfg(target_family = "wasm")]
    {
        let _ = what;
        TileError
    }
    #[cfg(not(target_family = "wasm"))]
    {
        TileError::Geometry(format!("MLT {what} out of range"))
    }
}

#[cold]
#[inline(never)]
fn missing_topology(geometry_type: GeometryType) -> TileError {
    #[cfg(target_family = "wasm")]
    {
        let _ = geometry_type;
        TileError
    }
    #[cfg(not(target_family = "wasm"))]
    {
        TileError::Geometry(format!("MLT {geometry_type} geometry without topology"))
    }
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn mlt_offset(level: &[u32], i: usize, what: &str) -> Result<usize, TileError> {
    level.get(i).map(|&v| v as usize).ok_or_else(|| offset_out_of_range(what))
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn mlt_span(level: &[u32], i: usize, what: &str) -> Result<Range<usize>, TileError> {
    Ok(mlt_offset(level, i, what)?..mlt_offset(level, i + 1, what)?)
}

impl Layer {
    #[cfg_attr(target_family = "wasm", inline(never))]
    fn new(parsed: &mut ParsedLayer01<'_>) -> Result<Layer, String> {
        #[cfg(target_family = "wasm")]
        let geometry = parsed.take_geometry();
        #[cfg(not(target_family = "wasm"))]
        let geometry = parsed.geometry_values().clone();
        let mut layer = Layer {
            name: parsed.name().to_owned(),
            extent: parsed.extent().get(),
            geometry,
            ids: parsed
                .id()
                .map(|id| PresentVec::from_present(id.dense_values(), id.feature_count(), &|i| id.is_present(i))),
            columns: Vec::new(),
            column_index: HashMap::default(),
            triangles: OnceLock::new(),
        };
        #[cfg(target_family = "wasm")]
        let mut names = parsed.iterate_prop_names().map(mlt_core::PropName::to_owned_name);
        #[cfg(not(target_family = "wasm"))]
        let mut names = parsed.iterate_prop_names().map(|name| name.to_string());
        let mut next_name = || names.next().ok_or_else(|| "property column count mismatch".to_owned());
        for column in parsed.properties() {
            let values = match column {
                ParsedProperty::Bool(s) => {
                    Values::from_bools(s.dense_values(), s.feature_count(), &|i| s.is_present(i))
                }
                #[cfg(target_family = "wasm")]
                ParsedProperty::I32(s) | ParsedProperty::U32(s) | ParsedProperty::F32(s) => {
                    let kind = match column {
                        ParsedProperty::I32(_) => Kind4::I32,
                        ParsedProperty::U32(_) => Kind4::U32,
                        _ => Kind4::F32,
                    };
                    Values::B4 {
                        kind,
                        data: PresentVec::from_present(s.dense_values(), s.feature_count(), &|i| s.is_present(i)),
                    }
                }
                #[cfg(target_family = "wasm")]
                ParsedProperty::I64(s) | ParsedProperty::U64(s) | ParsedProperty::F64(s) => {
                    let kind = match column {
                        ParsedProperty::I64(_) => Kind8::I64,
                        ParsedProperty::U64(_) => Kind8::U64,
                        _ => Kind8::F64,
                    };
                    Values::B8 {
                        kind,
                        data: PresentVec::from_present(s.dense_values(), s.feature_count(), &|i| s.is_present(i)),
                    }
                }
                #[cfg(not(target_family = "wasm"))]
                ParsedProperty::I8(s) => Values::B1 {
                    signed: true,
                    data: PresentVec::from_present(bytemuck::cast_slice(s.dense_values()), s.feature_count(), &|i| {
                        s.is_present(i)
                    }),
                },
                #[cfg(not(target_family = "wasm"))]
                ParsedProperty::U8(s) => Values::B1 {
                    signed: false,
                    data: PresentVec::from_present(s.dense_values(), s.feature_count(), &|i| s.is_present(i)),
                },
                #[cfg(not(target_family = "wasm"))]
                ParsedProperty::I32(s) => Values::B4 {
                    kind: Kind4::I32,
                    data: PresentVec::from_present(bytemuck::cast_slice(s.dense_values()), s.feature_count(), &|i| {
                        s.is_present(i)
                    }),
                },
                #[cfg(not(target_family = "wasm"))]
                ParsedProperty::U32(s) => Values::B4 {
                    kind: Kind4::U32,
                    data: PresentVec::from_present(s.dense_values(), s.feature_count(), &|i| s.is_present(i)),
                },
                #[cfg(not(target_family = "wasm"))]
                ParsedProperty::I64(s) => Values::B8 {
                    kind: Kind8::I64,
                    data: PresentVec::from_present(bytemuck::cast_slice(s.dense_values()), s.feature_count(), &|i| {
                        s.is_present(i)
                    }),
                },
                #[cfg(not(target_family = "wasm"))]
                ParsedProperty::U64(s) => Values::B8 {
                    kind: Kind8::U64,
                    data: PresentVec::from_present(s.dense_values(), s.feature_count(), &|i| s.is_present(i)),
                },
                #[cfg(not(target_family = "wasm"))]
                ParsedProperty::F32(s) => Values::B4 {
                    kind: Kind4::F32,
                    data: PresentVec::from_present(bytemuck::cast_slice(s.dense_values()), s.feature_count(), &|i| {
                        s.is_present(i)
                    }),
                },
                #[cfg(not(target_family = "wasm"))]
                ParsedProperty::F64(s) => Values::B8 {
                    kind: Kind8::F64,
                    data: PresentVec::from_present(bytemuck::cast_slice(s.dense_values()), s.feature_count(), &|i| {
                        s.is_present(i)
                    }),
                },
                ParsedProperty::Str(s) => match s.dictionary() {
                    Some((entries, codes)) => Values::dict_strings(entries, codes),
                    None => Values::plain_strings(s.feature_count(), |i| s.get(i as u32)),
                },
                ParsedProperty::SharedDict(dict) => {
                    // Share one owned corpus across all child columns instead
                    // of copying string bytes per feature per child column.
                    let raw_corpus = dict.corpus();
                    let corpus: Arc<str> = Arc::from(raw_corpus);
                    let corpus_base = raw_corpus.as_ptr() as usize;
                    for item in dict.items() {
                        let count = item.feature_count();
                        let mut spans = Vec::with_capacity(count);
                        for i in 0..count {
                            let span = match item.get(dict, i) {
                                Some(s) => {
                                    let start = (s.as_ptr() as usize - corpus_base) as u32;
                                    (start, start + s.len() as u32)
                                }
                                None => (ABSENT_SPAN, 0),
                            };
                            spans.push(span);
                        }
                        layer.insert_column(
                            next_name()?,
                            Values::Str {
                                data: Arc::clone(&corpus),
                                spans: spans.into_boxed_slice(),
                                #[cfg(not(target_family = "wasm"))]
                                shared_dict: true,
                            },
                        );
                    }
                    continue;
                }
                _ => {
                    #[cfg(target_family = "wasm")]
                    return Err("unsupported property column type".to_owned());
                    #[cfg(not(target_family = "wasm"))]
                    return Err(format!("unsupported property column type {:?}", column.kind()));
                }
            };
            layer.insert_column(next_name()?, values);
        }
        Ok(layer)
    }

    fn insert_column(&mut self, name: String, values: Values) {
        if !self.column_index.contains_key(&name) {
            self.column_index.insert(name.clone(), self.columns.len());
            self.columns.push((name, Column::new(values)));
        }
    }

    fn column(&self, key: &str) -> Option<&Column> {
        self.column_index.get(key).map(|&i| &self.columns[i].1)
    }

    fn len(&self) -> usize {
        self.geometry.feature_count()
    }

    fn feature_type(&self, index: usize) -> FeatureType {
        match self.geometry.vector_types()[index] {
            GeometryType::Point | GeometryType::MultiPoint => FeatureType::Point,
            GeometryType::LineString | GeometryType::MultiLineString => FeatureType::LineString,
            GeometryType::Polygon | GeometryType::MultiPolygon => FeatureType::Polygon,
        }
    }

    /// The lines or rings of feature `index`.
    fn parts(&self, index: usize) -> Result<Parts, TileError> {
        let values = &self.geometry;
        let geometry_type = values.vector_types()[index];
        let geoms = values.geometry_offsets();
        let parts = values.part_offsets();
        let rings = values.ring_offsets();
        let is_multi = matches!(
            geometry_type,
            GeometryType::MultiPoint | GeometryType::MultiLineString | GeometryType::MultiPolygon
        );
        let geom_range = || -> Result<Range<usize>, TileError> {
            if is_multi {
                let g = geoms.ok_or_else(|| missing_topology(geometry_type))?;
                mlt_span(g, index, "geometry offset")
            } else {
                let i = geoms.map_or(Ok(index), |g| mlt_offset(g, index, "geometry offset"))?;
                Ok(i..i + 1)
            }
        };

        if parts.is_none() && values.index_buffer().is_some() {
            // Tessellated without topology: only points can be read.
            return match geometry_type {
                GeometryType::Point => Ok(Parts::Points(vec![index])),
                _ => Err(missing_topology(geometry_type)),
            };
        }
        if matches!(geometry_type, GeometryType::Point | GeometryType::MultiPoint) {
            let mut points = Vec::new();
            for mut i in geom_range()? {
                if let Some(p) = parts {
                    i = mlt_offset(p, i, "part offset")?;
                }
                if let Some(r) = rings
                    && (geometry_type == GeometryType::Point || parts.is_some())
                {
                    i = mlt_offset(r, i, "ring offset")?;
                }
                points.push(i);
            }
            return Ok(Parts::Points(points));
        }

        let p = parts.ok_or_else(|| missing_topology(geometry_type))?;
        let mut ranges = Vec::new();
        if matches!(geometry_type, GeometryType::LineString | GeometryType::MultiLineString) {
            for i in geom_range()? {
                let range = match rings {
                    Some(r) => mlt_span(r, mlt_offset(p, i, "part offset")?, "ring offset")?,
                    None => mlt_span(p, i, "part offset")?,
                };
                ranges.push(range);
            }
            Ok(Parts::Lines(ranges))
        } else {
            let r = rings.ok_or_else(|| missing_topology(geometry_type))?;
            for polygon in geom_range()? {
                for i in mlt_span(p, polygon, "part offset")? {
                    ranges.push(mlt_span(r, i, "ring offset")?);
                }
            }
            Ok(Parts::Rings(ranges))
        }
    }

    /// The geometry of feature `index`, scaled to [`EXTENT`]. Decoding
    /// closes polygon rings, which the tile stores without their closing
    /// vertex.
    fn geometry(&self, index: usize) -> Result<GeometryCollection, TileError> {
        let vertices = self.geometry.vertices().unwrap_or(&[]);
        let scale = f64::from(EXTENT) / f64::from(self.extent);
        let vertex = |i: usize| -> Result<GeometryCoordinate, TileError> {
            let v = vertices.get(2 * i..2 * i + 2).ok_or_else(|| TileError::geometry("MLT vertex out of range"))?;
            let convert = |c: i32| (f64::from(c) * scale).round() as i16;
            Ok(GeometryCoordinate::new(convert(v[0]), convert(v[1])))
        };
        let line = |range: Range<usize>, close: bool| -> Result<GeometryCoordinates, TileError> {
            let mut coords = Vec::with_capacity(range.len() + usize::from(close));
            for i in range {
                coords.push(vertex(i)?);
            }
            if close && let Some(&first) = coords.first() {
                coords.push(first);
            }
            Ok(coords)
        };
        let mut geometry = match self.parts(index)? {
            Parts::Points(points) => {
                let mut coords = Vec::with_capacity(points.len());
                for p in points {
                    coords.push(vertex(p)?);
                }
                GeometryCollection::from(vec![coords])
            }
            Parts::Lines(lines) => {
                let mut out = Vec::with_capacity(lines.len());
                for l in lines {
                    out.push(line(l, false)?);
                }
                GeometryCollection::from(out)
            }
            Parts::Rings(rings) => {
                let mut out = Vec::with_capacity(rings.len());
                for r in rings {
                    out.push(line(r, true)?);
                }
                GeometryCollection::from(out)
            }
        };
        if self.geometry.index_buffer().is_some()
            && let Some(triangles) = self.triangles.get_or_init(|| self.triangles())
            && let Some(Some(range)) = triangles.of_feature.get(index)
        {
            geometry.set_triangles(Arc::clone(&triangles.indices), range.clone());
        }
        Ok(geometry)
    }

    /// The triangles of the tessellated polygons: each polygon and
    /// multi-polygon takes the next count of triangles from the index
    /// buffer. A feature whose triangles name a vertex it doesn't have, or
    /// that the counts run out before, has none.
    fn triangles(&self) -> Option<Triangles> {
        let values = &self.geometry;
        let (indices, counts) = (values.index_buffer()?, values.triangle_offsets()?);
        let mut rebased = Vec::with_capacity(indices.len());
        let mut of_feature = vec![None; self.len()];
        let (mut ring_lens, mut ring_shifts) = (Vec::new(), Vec::new());
        let mut runs = counts.windows(2);
        for (index, &t) in values.vector_types().iter().enumerate() {
            if !matches!(t, GeometryType::Polygon | GeometryType::MultiPolygon) {
                continue;
            }
            let Some(run) = runs.next() else { break };
            let Some(corners) = indices.get(run[0] as usize * 3..run[1] as usize * 3) else { break };
            if corners.is_empty() {
                continue;
            }
            let (Ok(Parts::Rings(rings)), Ok(vertices)) = (self.parts(index), values.vertex_range(index)) else {
                continue;
            };
            ring_lens.clear();
            for r in &rings {
                ring_lens.push((r.len() as u32, (r.len() + usize::from(!r.is_empty())) as u32));
            }
            let first = rebased.len();
            if rebase_triangles(corners, vertices.start as u32, &ring_lens, &mut ring_shifts, &mut rebased) {
                of_feature[index] = Some(first..rebased.len());
            }
        }
        Some(Triangles { indices: Arc::from(rebased), of_feature })
    }

    /// Groups by geometry type and by each key's value code
    /// ([`Column::codes`]): equal codes are equal values, and equal values
    /// with distinct codes only split a group. A key without a column is
    /// absent from every feature.
    #[cfg(not(target_family = "wasm"))]
    fn group_features(&self, keys: &[String]) -> Option<FeatureGroups> {
        let count = self.len();
        let mut columns = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(column) = self.column(key) {
                columns.push(column.codes()?);
            }
        }
        let mask_words = columns.len().div_ceil(32);
        let mut builder = GroupBuilder::new(count);
        let mut tuple = vec![0u32; 1 + mask_words + columns.len() * 2];
        for i in 0..count {
            tuple[0] = self.feature_type(i) as u32;
            tuple[1..=mask_words].fill(0);
            for (col_idx, column) in columns.iter().enumerate() {
                let base = 1 + mask_words + col_idx * 2;
                if let Some(code) = column.get(i) {
                    tuple[1 + col_idx / 32] |= 1u32 << (col_idx % 32);
                    tuple[base] = code as u32;
                    tuple[base + 1] = (code >> 32) as u32;
                } else {
                    tuple[base] = 0;
                    tuple[base + 1] = 0;
                }
            }
            if !builder.push(i, &tuple) {
                return None;
            }
        }
        Some(builder.finish())
    }
}

/// A layer of an [`MltTile`].
#[derive(Clone, Copy)]
pub struct MltLayer<'a>(&'a Layer);

impl<'a> MltLayer<'a> {
    pub(crate) fn name(self) -> &'a str {
        &self.0.name
    }

    pub(crate) fn extent(self) -> u32 {
        self.0.extent
    }

    pub(crate) fn len(self) -> usize {
        self.0.len()
    }

    /// The feature at `index`; fails with [`TileError::OutOfRange`] past the
    /// end.
    pub(crate) fn feature(self, index: usize) -> Result<MltFeature<'a>, TileError> {
        if index < self.len() {
            Ok(MltFeature { layer: self.0, index })
        } else {
            Err(TileError::out_of_range(index, self.len()))
        }
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn group_features(self, keys: &[String]) -> Option<FeatureGroups> {
        self.0.group_features(keys)
    }
}

/// A feature of an [`MltLayer`].
#[derive(Clone, Copy)]
pub struct MltFeature<'a> {
    layer: &'a Layer,
    index: usize,
}

impl MltFeature<'_> {
    pub(crate) fn feature_type(&self) -> FeatureType {
        self.layer.feature_type(self.index)
    }

    pub(crate) fn id(&self) -> Identifier {
        let id = self.layer.ids.as_ref().and_then(|ids| ids.get(self.index));
        id.map_or(Identifier::Null, Identifier::Uint)
    }

    pub(crate) fn value_ref(&self, key: &str) -> Option<ValueRef<'_>> {
        self.layer.column(key)?.values.get(self.index)
    }

    /// Every property; an absent value is a null.
    pub(crate) fn properties(&self) -> PropertyMap {
        let mut map = PropertyMap::new();
        for (key, column) in &self.layer.columns {
            map.insert(key.clone(), column.values.get(self.index).map_or(Value::Null, Value::from));
        }
        map
    }

    pub(crate) fn geometry(&self) -> Result<GeometryCollection, TileError> {
        self.layer.geometry(self.index)
    }
}

/// Appends `corners`, the triangles of a feature as indices of the layer's
/// vertices, to `out` as indices of the feature's decoded vertices; returns
/// `false`, appending nothing, when a corner is not one of the feature's
/// vertices.
///
/// `first_vertex` is the feature's first vertex in the layer, and `rings`
/// the stored and decoded vertex counts of its rings. A ring decodes one
/// vertex longer than it is stored when decoding closes it, which moves the
/// vertices of the rings after it up by one. `ring_shifts` is scratch space.
fn rebase_triangles(
    corners: &[u32],
    first_vertex: u32,
    rings: &[(u32, u32)],
    ring_shifts: &mut Vec<(u32, u32)>,
    out: &mut Vec<u32>,
) -> bool {
    // The first stored vertex of each ring, and how far decoding moves it.
    ring_shifts.clear();
    let (mut stored, mut decoded) = (0u32, 0u32);
    for &(stored_len, decoded_len) in rings {
        ring_shifts.push((stored, decoded - stored));
        stored += stored_len;
        decoded += decoded_len;
    }
    // Only a closing vertex before the last ring moves any corner.
    let moved = ring_shifts.last().is_some_and(|&(_, shift)| shift > 0);
    let first = out.len();
    for &corner in corners {
        let i = corner.wrapping_sub(first_vertex);
        if i >= stored {
            out.truncate(first);
            return false;
        }
        let shift = if moved { ring_shifts[ring_shifts.partition_point(|&(start, _)| start <= i) - 1].1 } else { 0 };
        out.push(i + shift);
    }
    true
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use mln_style::geometry::Point;
    use mlt_core::encoder::{EncoderConfig, Network, Profile};
    use mlt_core::geo_types::Coord;
    use mlt_core::{LayerWriter, PropKind};

    use super::*;

    /// A layer "l" with a multi-point, a polygon and a line, an 8-bit
    /// integer column, and a string column the line lacks.
    fn tile() -> Vec<u8> {
        let mut layer = LayerWriter::new("l", 2 * EXTENT as u32).unwrap();
        let small = layer.add_property("small", PropKind::I8).unwrap();
        let name = layer.add_property("name", PropKind::Str).unwrap();
        let points = [Coord { x: 2, y: 4 }, Coord { x: 6, y: 8 }];
        let ring = [Coord { x: 0, y: 0 }, Coord { x: 100, y: 0 }, Coord { x: 100, y: 100 }];
        for (i, geometry_type) in
            [GeometryType::MultiPoint, GeometryType::Polygon, GeometryType::LineString].into_iter().enumerate()
        {
            let mut feature = layer.feature(geometry_type);
            match geometry_type {
                GeometryType::MultiPoint => feature.points(points),
                GeometryType::Polygon => feature.exterior_ring(ring),
                _ => feature.line(points),
            }
            .unwrap();
            feature.id(Some(i as u64 + 10));
            feature.property(small, -(i as i8)).unwrap();
            if geometry_type != GeometryType::LineString {
                feature.property(name, "n").unwrap();
            }
            feature.finish().unwrap();
        }
        layer.encode(EncoderConfig::from_profile(Profile::Web(Network::Offline))).unwrap()
    }

    #[test]
    fn features_read_their_columns() {
        let tile = MltTile::new(Arc::new(tile()));
        let layer = tile.layer("l").unwrap();
        assert_eq!((layer.name(), layer.len()), ("l", 3));
        let [multi_point, polygon, line] = [0, 1, 2].map(|i| layer.feature(i).unwrap());
        assert!(layer.feature(3).is_err());

        // A multi-point is a point feature, its points one line; an extent
        // of twice `util::EXTENT` halves the coordinates.
        assert_eq!(multi_point.feature_type(), FeatureType::Point);
        assert_eq!(*multi_point.geometry().unwrap(), [vec![Point::new(1, 2), Point::new(3, 4)]]);
        assert_eq!(multi_point.id(), Identifier::Uint(10));
        // Decoding closes a polygon's rings.
        assert_eq!(polygon.feature_type(), FeatureType::Polygon);
        assert_eq!(
            *polygon.geometry().unwrap(),
            [vec![Point::new(0, 0), Point::new(50, 0), Point::new(50, 50), Point::new(0, 0)]]
        );
        assert_eq!(line.feature_type(), FeatureType::LineString);

        // 8-bit integers read as integers; an absent value is none, and a
        // null among the properties.
        assert_eq!(polygon.value_ref("small"), Some(ValueRef::Int(-1)));
        assert_eq!(polygon.value_ref("name"), Some(ValueRef::String("n")));
        assert_eq!(line.value_ref("name"), None);
        assert_eq!(line.properties().get("name"), Some(&Value::Null));
        assert_eq!(line.value_ref("nothing"), None);
    }

    /// Clones share one decoding, which threads may race to make.
    #[test]
    fn clones_share_the_decoded_layers() {
        let path = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("testdata/test/fixtures/map/issue12432/0-0-0.mlt");
        let tile = MltTile::new(Arc::new(std::fs::read(path).unwrap()));
        let layers: Vec<usize> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..4)
                .map(|_| {
                    let tile = tile.clone();
                    scope.spawn(move || std::ptr::from_ref(tile.layer("admin").unwrap().0) as usize)
                })
                .collect();
            threads.into_iter().map(|thread| thread.join().unwrap()).collect()
        });
        let here = std::ptr::from_ref(tile.layer("admin").unwrap().0) as usize;
        assert!(layers.iter().all(|&layer| layer == here));
    }

    fn rebase(corners: &[u32], first_vertex: u32, rings: &[(u32, u32)]) -> Option<Vec<u32>> {
        let mut out = vec![7];
        let ok = rebase_triangles(corners, first_vertex, rings, &mut Vec::new(), &mut out);
        assert_eq!(out[0], 7, "kept what was there");
        ok.then(|| out[1..].to_vec())
    }

    #[test]
    fn rebases_corners_past_closing_vertices() {
        // A ring of 4 stored vertices closed by decoding, an empty ring, a
        // ring stored closed, and a ring closed by decoding.
        let rings = [(4, 5), (0, 0), (3, 3), (3, 4)];
        assert_eq!(rebase(&[10, 13, 14, 16, 17, 19], 10, &rings), Some(vec![0, 3, 5, 7, 8, 10]));
        // One ring: its closing vertex moves nothing.
        assert_eq!(rebase(&[2, 3, 5], 2, &[(4, 5)]), Some(vec![0, 1, 3]));
    }

    #[test]
    fn rejects_corners_outside_the_feature() {
        let rings = [(4, 5), (3, 4)];
        // Past the feature's last vertex.
        assert_eq!(rebase(&[0, 1, 7], 0, &rings), None);
        // Before its first.
        assert_eq!(rebase(&[5, 6, 4], 5, &rings), None);
        assert_eq!(rebase(&[0, 1, 2], 0, &[]), None);
    }

    #[test]
    fn has_layer_and_layer_decode_lazily_per_layer() {
        let path = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("testdata/test/fixtures/map/issue12432/0-0-0.mlt");
        let tile = MltTile::new(Arc::new(std::fs::read(path).unwrap()));
        assert!(tile.has_layer("admin"));
        assert!(tile.has_layer("water"));
        assert!(!tile.has_layer("nonexistent"));
        assert!(tile.slots().iter().all(|slot| slot.decoded.get().is_none()));

        let admin = tile.layer("admin").unwrap();
        assert!(admin.len() > 0);
        let decoded_names: Vec<&str> =
            tile.slots().iter().filter(|slot| slot.decoded.get().is_some()).map(|slot| slot.name.as_str()).collect();
        assert_eq!(decoded_names, ["admin"]);
    }

    #[test]
    fn shared_dict_children_share_one_corpus_and_group() {
        let mut layer = LayerWriter::new("places", 4096).unwrap();
        let name_en = layer.add_property("name:en", PropKind::Str).unwrap();
        let name_fr = layer.add_property("name:fr", PropKind::Str).unwrap();
        let names = [("London", "Londres"), ("Paris", "Paris"), ("London", "Londres"), ("Rome", "Rome")];
        for (i, &(en, fr)) in names.iter().enumerate() {
            let mut f = layer.feature(GeometryType::Point);
            f.points([Coord { x: i as i32 * 10, y: 0 }]).unwrap();
            f.property(name_en, en).unwrap();
            if i != 1 {
                f.property(name_fr, fr).unwrap();
            }
            f.finish().unwrap();
        }
        let bytes = layer.encode(EncoderConfig::from_profile(Profile::Native(Network::Cellular4G))).unwrap();
        let tile = MltTile::new(Arc::new(bytes));
        let decoded = tile.layer("places").unwrap();
        assert_eq!(decoded.feature(0).unwrap().value_ref("name:en"), Some(ValueRef::String("London")));
        assert_eq!(decoded.feature(0).unwrap().value_ref("name:fr"), Some(ValueRef::String("Londres")));
        assert_eq!(decoded.feature(1).unwrap().value_ref("name:fr"), None);
        if let (
            Some(Column { values: Values::Str { data: a, shared_dict: true, .. }, .. }),
            Some(Column { values: Values::Str { data: b, shared_dict: true, .. }, .. }),
        ) = (decoded.0.column("name:en"), decoded.0.column("name:fr"))
        {
            assert!(Arc::ptr_eq(a, b));
        }
        let groups = decoded.group_features(&["name:en".to_owned(), "name:fr".to_owned()]).unwrap();
        assert_eq!(groups.first.len(), 3);
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn wasm_decoder_matches_upstream_on_fixtures_and_generated_tiles() {
        use mlt_core::wasm_decoder as wd;

        fn assert_parity(label: &str, bytes: &[u8]) {
            let up_res = mlt_core::Parser::default().parse_layers(bytes).and_then(|layers| {
                let mut dec = mlt_core::Decoder::default();
                layers
                    .into_iter()
                    .map(|l| match l {
                        mlt_core::Layer::Tag01(l) => Ok(Some(l.decode_all(&mut dec)?)),
                        _ => Ok(None),
                    })
                    .collect::<Result<Vec<_>, _>>()
            });
            let wd_res = wd::Parser::default().parse_layers(bytes).and_then(|layers| {
                let mut dec = wd::Decoder::default();
                layers
                    .into_iter()
                    .map(|l| match l {
                        wd::Layer::Tag01(l) => Ok(Some(l.decode_all(&mut dec)?)),
                        wd::Layer::Unknown(_) => Ok(None),
                    })
                    .collect::<Result<Vec<_>, _>>()
            });
            match (up_res, wd_res) {
                (Err(_), Err(_)) => {}
                (Ok(up_layers), Ok(wd_layers)) => {
                    assert_eq!(up_layers.len(), wd_layers.len(), "{label}: layer count");
                    for (up, wd_l) in up_layers.iter().zip(wd_layers.iter()) {
                        match (up, wd_l) {
                            (None, None) => {}
                            (Some(u), Some(w)) => {
                                assert_eq!(u.name(), w.name(), "{label}: name");
                                assert_eq!(u.extent().get(), w.extent().get(), "{label}: extent");
                                let (ug, wg) = (u.geometry_values(), w.geometry_values());
                                assert_eq!(ug.feature_count(), wg.feature_count(), "{label}: feature_count");
                                let ut: Vec<u8> = ug.vector_types().iter().map(|t| *t as u8).collect();
                                let wt: Vec<u8> = wg.vector_types().iter().map(|t| *t as u8).collect();
                                assert_eq!(ut, wt, "{label}: vector_types");
                                assert_eq!(ug.geometry_offsets(), wg.geometry_offsets(), "{label}: geom_offsets");
                                assert_eq!(ug.part_offsets(), wg.part_offsets(), "{label}: part_offsets");
                                assert_eq!(ug.ring_offsets(), wg.ring_offsets(), "{label}: ring_offsets");
                                assert_eq!(ug.vertices(), wg.vertices(), "{label}: vertices");
                                assert_eq!(ug.index_buffer(), wg.index_buffer(), "{label}: index_buffer");
                                assert_eq!(ug.triangle_offsets(), wg.triangle_offsets(), "{label}: tri_offsets");
                                for i in 0..ug.feature_count() {
                                    assert_eq!(ug.vertex_range(i).ok(), wg.vertex_range(i).ok(), "{label}: vr {i}");
                                }
                                match (u.id(), w.id()) {
                                    (None, None) => {}
                                    (Some(ui), Some(wi)) => {
                                        assert_eq!(ui.feature_count(), wi.feature_count(), "{label}: id count");
                                        assert_eq!(ui.dense_values(), wi.dense_values(), "{label}: id vals");
                                        for i in 0..ui.feature_count() {
                                            assert_eq!(ui.is_present(i), wi.is_present(i), "{label}: id pres {i}");
                                        }
                                    }
                                    _ => panic!("{label}: id presence mismatch"),
                                }
                                let un: Vec<String> = u.iterate_prop_names().map(|n| n.to_string()).collect();
                                let wn: Vec<String> = w.iterate_prop_names().map(|n| n.to_string()).collect();
                                assert_eq!(un, wn, "{label}: prop names");
                                assert_eq!(u.properties().len(), w.properties().len(), "{label}: prop len");
                                for (up, wp) in u.properties().iter().zip(w.properties().iter()) {
                                    match (up, wp) {
                                        (ParsedProperty::Bool(a), wd::ParsedProperty::Bool(b)) => {
                                            assert_eq!(a.dense_values(), b.dense_values(), "{label}");
                                            assert_eq!(a.feature_count(), b.feature_count(), "{label}");
                                            for i in 0..a.feature_count() {
                                                assert_eq!(a.is_present(i), b.is_present(i), "{label}");
                                            }
                                        }
                                        (ParsedProperty::I32(a), wd::ParsedProperty::I32(b)) => {
                                            assert_eq!(
                                                bytemuck::cast_slice::<i32, u32>(a.dense_values()),
                                                b.dense_values(),
                                                "{label}"
                                            );
                                            assert_eq!(a.feature_count(), b.feature_count(), "{label}");
                                        }
                                        (ParsedProperty::U32(a), wd::ParsedProperty::U32(b)) => {
                                            assert_eq!(a.dense_values(), b.dense_values(), "{label}");
                                            assert_eq!(a.feature_count(), b.feature_count(), "{label}");
                                        }
                                        (ParsedProperty::I64(a), wd::ParsedProperty::I64(b)) => {
                                            assert_eq!(
                                                bytemuck::cast_slice::<i64, u64>(a.dense_values()),
                                                b.dense_values(),
                                                "{label}"
                                            );
                                            assert_eq!(a.feature_count(), b.feature_count(), "{label}");
                                        }
                                        (ParsedProperty::U64(a), wd::ParsedProperty::U64(b)) => {
                                            assert_eq!(a.dense_values(), b.dense_values(), "{label}");
                                            assert_eq!(a.feature_count(), b.feature_count(), "{label}");
                                        }
                                        (ParsedProperty::F32(a), wd::ParsedProperty::F32(b)) => {
                                            assert_eq!(
                                                bytemuck::cast_slice::<f32, u32>(a.dense_values()),
                                                b.dense_values(),
                                                "{label}"
                                            );
                                            assert_eq!(a.feature_count(), b.feature_count(), "{label}");
                                        }
                                        (ParsedProperty::F64(a), wd::ParsedProperty::F64(b)) => {
                                            assert_eq!(
                                                bytemuck::cast_slice::<f64, u64>(a.dense_values()),
                                                b.dense_values(),
                                                "{label}"
                                            );
                                            assert_eq!(a.feature_count(), b.feature_count(), "{label}");
                                        }
                                        (ParsedProperty::Str(a), wd::ParsedProperty::Str(b)) => {
                                            assert_eq!(a.feature_count(), b.feature_count(), "{label}");
                                            for i in 0..a.feature_count() {
                                                assert_eq!(a.get(i as u32), b.get(i as u32), "{label}");
                                            }
                                            assert_eq!(a.dictionary().is_some(), b.dictionary().is_some(), "{label}");
                                            if let (Some((ae, ac)), Some((be, bc))) = (a.dictionary(), b.dictionary()) {
                                                assert_eq!(ae.collect::<Vec<_>>(), be.collect::<Vec<_>>(), "{label}");
                                                assert_eq!(ac, bc, "{label}");
                                            }
                                        }
                                        (ParsedProperty::SharedDict(a), wd::ParsedProperty::SharedDict(b)) => {
                                            assert_eq!(a.corpus(), b.corpus(), "{label}");
                                            assert_eq!(a.items().len(), b.items().len(), "{label}");
                                            for (ai, bi) in a.items().iter().zip(b.items().iter()) {
                                                assert_eq!(ai.feature_count(), bi.feature_count(), "{label}");
                                                for i in 0..ai.feature_count() {
                                                    assert_eq!(ai.get(a, i), bi.get(b, i), "{label}");
                                                }
                                            }
                                        }
                                        _ => panic!("{label}: property variant mismatch"),
                                    }
                                }
                            }
                            _ => panic!("{label}: layer variant mismatch"),
                        }
                    }
                }
                (u, w) => panic!("{label}: result mismatch upstream={:?} wasm={:?}", u.is_ok(), w.is_ok()),
            }
        }

        // Check shipped engine fixtures (including FastPFOR + Morton + SharedDict + FSST).
        let base =
            Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("testdata/test/fixtures/map/issue12432");
        for file in ["0-0-0.mlt", "0-0-0-fastpfor.mlt"] {
            let bytes = std::fs::read(base.join(file)).unwrap();
            assert_parity(file, &bytes);
            assert_parity("truncated", &bytes[..bytes.len() / 2]);
        }

        // Check style-spec render test MLT tiles when present.
        let spec_tiles = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("../../../tools/render-test/testdata/style-spec/assets/tiles");
        if spec_tiles.exists() {
            for rel in [
                "0-0-0.mlt",
                "counties-7-37-48.mlt",
                "extent1024-14-8802-5374.mlt",
                "14-8802-5374.mlt",
                "mlt/5/17/10.mlt",
                "mlt/5/22/12.mlt",
                "mlt/14/8716/5685.mlt",
                "mlt/14/8717/5679.mlt",
                "mlt-untessellated/5/22/12.mlt",
                "mlt-untessellated/14/8716/5685.mlt",
            ] {
                let path = spec_tiles.join(rel);
                if let Ok(bytes) = std::fs::read(&path) {
                    assert_parity(rel, &bytes);
                }
            }
        }

        // Check generated tiles across profiles and networks (covering all scalar/string/geometry types).
        assert_parity("generated-basic", &tile());
        for profile in [
            Profile::Web(Network::Offline),
            Profile::Web(Network::Cellular4G),
            Profile::Native(Network::Offline),
            Profile::Native(Network::Cellular4G),
        ] {
            let mut layer = LayerWriter::new("all", 4096).unwrap();
            let p_bool = layer.add_property("b", PropKind::Bool).unwrap();
            let p_i32 = layer.add_property("i32", PropKind::I32).unwrap();
            let p_u32 = layer.add_property("u32", PropKind::U32).unwrap();
            let p_i64 = layer.add_property("i64", PropKind::I64).unwrap();
            let p_u64 = layer.add_property("u64", PropKind::U64).unwrap();
            let p_f32 = layer.add_property("f32", PropKind::F32).unwrap();
            let p_f64 = layer.add_property("f64", PropKind::F64).unwrap();
            let p_str = layer.add_property("s", PropKind::Str).unwrap();
            let p_en = layer.add_property("name:en", PropKind::Str).unwrap();
            let p_fr = layer.add_property("name:fr", PropKind::Str).unwrap();
            for i in 0..32i32 {
                let gt = match i % 6 {
                    0 => GeometryType::Point,
                    1 => GeometryType::MultiPoint,
                    2 => GeometryType::LineString,
                    3 => GeometryType::MultiLineString,
                    4 => GeometryType::Polygon,
                    _ => GeometryType::MultiPolygon,
                };
                let mut f = layer.feature(gt);
                match gt {
                    GeometryType::Point => f.points([Coord { x: i * 10, y: i * 20 }]),
                    GeometryType::MultiPoint => f.points([Coord { x: i, y: i }, Coord { x: i + 5, y: i + 10 }]),
                    GeometryType::LineString => f.line([Coord { x: 0, y: 0 }, Coord { x: i * 10, y: 50 }]),
                    GeometryType::MultiLineString => {
                        f.line([Coord { x: 0, y: 0 }, Coord { x: 10, y: 20 }]).unwrap();
                        f.line([Coord { x: 30, y: 40 }, Coord { x: 50, y: 60 }])
                    }
                    GeometryType::Polygon => {
                        f.exterior_ring([Coord { x: 0, y: 0 }, Coord { x: 100, y: 0 }, Coord { x: 100, y: 100 }])
                    }
                    GeometryType::MultiPolygon => {
                        f.exterior_ring([Coord { x: 0, y: 0 }, Coord { x: 50, y: 0 }, Coord { x: 50, y: 50 }]).unwrap();
                        f.exterior_ring([Coord { x: 100, y: 100 }, Coord { x: 150, y: 100 }, Coord { x: 150, y: 150 }])
                    }
                }
                .unwrap();
                if i % 3 != 0 {
                    f.id(Some(1_000_000_000_000u64 + i as u64));
                }
                if i % 2 == 0 {
                    f.property(p_bool, i % 4 == 0).unwrap();
                    f.property(p_i32, -i * 17 + 3).unwrap();
                    f.property(p_u32, (i as u32) * 1000).unwrap();
                    f.property(p_i64, -i64::from(i) * 1_000_000_000).unwrap();
                    f.property(p_u64, (i as u64) * 999_999_999).unwrap();
                    f.property(p_f32, i as f32 * 0.25).unwrap();
                    f.property(p_f64, f64::from(i) * 0.125).unwrap();
                }
                if i % 5 != 0 {
                    let s = match i % 4 {
                        0 => "San Francisco Bay Area",
                        1 => "Golden Gate Bridge",
                        2 => "Pacific Ocean",
                        _ => "Market Street",
                    };
                    f.property(p_str, s).unwrap();
                    f.property(p_en, s).unwrap();
                    if i % 2 == 0 {
                        f.property(p_fr, "Baie de San Francisco").unwrap();
                    }
                }
                f.finish().unwrap();
            }
            let bytes = layer.encode(EncoderConfig::from_profile(profile)).unwrap();
            assert_parity("generated-all", &bytes);
        }

        for bad in [&[0u8][..], &[1, 1], &[5, 1, 0, 0x80, 0x20, 0], &[0x80, 0x80, 0x80]] {
            assert_parity("malformed", bad);
        }
    }
}
