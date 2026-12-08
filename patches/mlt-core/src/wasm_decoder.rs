//! Compact Tag01 MLT decoder for `wasm32` targets.
//!
//! Preserves full Tag01 MLT spec decoding semantics and memory-budget
//! enforcement while avoiding generic monomorphization across integer widths,
//! SIMD expansion on scalar Wasm, `fastpfor`, `bitvec`, and large error enums.

use std::borrow::Cow;
use std::fmt;
use std::ops::{Deref, Range};

/// Default memory budget: 64 MiB (matches upstream `mlt-core`).
const DEFAULT_MAX_BYTES: u32 = 64 * 1024 * 1024;
const ESCAPE_MARKER: u8 = 0xFF;
const MAX_SYMBOL_LEN: usize = 8;
const FASTPFOR_PAGE_SIZE: usize = 65536;
const FASTPFOR_BLOCK_SIZE: usize = 256;

/// Zero-sized decode error for `wasm32`, avoiding error-enum stack copies,
/// drop glue, and static error format strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MltError;

impl fmt::Display for MltError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MLT decode error")
    }
}

impl std::error::Error for MltError {}

pub type MltResult<T> = Result<T, MltError>;

// ── Memory budget ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
struct MemBudget {
    max_bytes: u32,
    bytes_used: u32,
}

impl Default for MemBudget {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_BYTES,
            bytes_used: 0,
        }
    }
}

impl MemBudget {
    #[inline(never)]
    fn consume(&mut self, size: u32) -> MltResult<()> {
        let next = self.bytes_used.checked_add(size).ok_or(MltError)?;
        if next > self.max_bytes {
            return Err(MltError);
        }
        self.bytes_used = next;
        Ok(())
    }

    #[inline(never)]
    fn consume_items(&mut self, count: usize, elem_size: usize) -> MltResult<()> {
        let bytes = count.checked_mul(elem_size).ok_or(MltError)?;
        let bytes_u32 = u32::try_from(bytes).map_err(|_| MltError)?;
        self.consume(bytes_u32)
    }

    #[inline(never)]
    fn adjust_items(&mut self, len: usize, alloc_size: usize, elem_size: usize) -> MltResult<()> {
        if len > alloc_size {
            return Err(MltError);
        }
        let unused = (alloc_size - len) * elem_size;
        if let Ok(unused) = u32::try_from(unused) {
            self.bytes_used = self.bytes_used.saturating_sub(unused);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Parser {
    budget: MemBudget,
}

impl Parser {
    #[must_use]
    pub fn with_max_size(max_bytes: u32) -> Self {
        Self {
            budget: MemBudget {
                max_bytes,
                bytes_used: 0,
            },
        }
    }

    pub fn parse_layers<'a>(&mut self, mut input: &'a [u8]) -> MltResult<Vec<Layer<'a>>> {
        let mut result = Vec::new();
        while !input.is_empty() {
            let size = read_varint_u32(&mut input)?;
            let tag = read_u8(&mut input)?;
            let body_size = size.checked_sub(1).ok_or(MltError)?;
            let value = read_bytes(&mut input, body_size)?;
            let layer = if tag == 1 {
                Layer::Tag01(parse_layer01(value, self)?)
            } else {
                Layer::Unknown(Unknown { tag, value })
            };
            result.push(layer);
        }
        Ok(result)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Decoder {
    budget: MemBudget,
}

impl Decoder {
    #[must_use]
    pub fn with_max_size(max_bytes: u32) -> Self {
        Self {
            budget: MemBudget {
                max_bytes,
                bytes_used: 0,
            },
        }
    }

    pub fn reset_budget(&mut self) {
        self.budget.bytes_used = 0;
    }

    #[inline]
    fn alloc<T>(&mut self, capacity: usize) -> MltResult<Vec<T>> {
        self.budget.consume_items(capacity, size_of::<T>())?;
        Ok(Vec::with_capacity(capacity))
    }

    #[inline(never)]
    fn alloc_u32(&mut self, capacity: usize) -> MltResult<Vec<u32>> {
        self.alloc(capacity)
    }

    #[inline]
    fn adjust_alloc<T>(&mut self, len: usize, alloc_size: usize) -> MltResult<()> {
        self.budget.adjust_items(len, alloc_size, size_of::<T>())
    }
}

// ── Primitive wire helpers ───────────────────────────────────────────────────

#[inline(never)]
fn read_bytes<'a>(input: &mut &'a [u8], size: u32) -> MltResult<&'a [u8]> {
    let size = usize::try_from(size).map_err(|_| MltError)?;
    let (head, tail) = input.split_at_checked(size).ok_or(MltError)?;
    *input = tail;
    Ok(head)
}

#[inline(never)]
fn read_u8(input: &mut &[u8]) -> MltResult<u8> {
    let (&byte, rest) = input.split_first().ok_or(MltError)?;
    *input = rest;
    Ok(byte)
}

/// Canonical unsigned LEB128 varint (up to 64 bits).
#[inline(never)]
fn read_varint_u64(input: &mut &[u8]) -> MltResult<u64> {
    let mut value = 0u64;
    let mut shift = 0u32;
    for (i, &byte) in input.iter().take(10).enumerate() {
        if i == 9 && byte > 1 {
            return Err(MltError);
        }
        value |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            if i > 0 && byte == 0 {
                return Err(MltError);
            }
            *input = &input[i + 1..];
            return Ok(value);
        }
        shift += 7;
    }
    Err(MltError)
}

#[inline(never)]
fn read_varint_u32(input: &mut &[u8]) -> MltResult<u32> {
    u32::try_from(read_varint_u64(input)?).map_err(|_| MltError)
}

#[inline(never)]
fn read_string<'a>(input: &mut &'a [u8]) -> MltResult<&'a str> {
    let len = read_varint_u32(input)?;
    let bytes = read_bytes(input, len)?;
    str::from_utf8(bytes).map_err(|_| MltError)
}

// ── Public types ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent(u32);

impl Extent {
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum GeometryType {
    Point = 0,
    LineString = 1,
    Polygon = 2,
    MultiPoint = 3,
    MultiLineString = 4,
    MultiPolygon = 5,
}

impl GeometryType {
    fn from_u32(v: u32) -> MltResult<Self> {
        Ok(match v {
            0 => Self::Point,
            1 => Self::LineString,
            2 => Self::Polygon,
            3 => Self::MultiPoint,
            4 => Self::MultiLineString,
            5 => Self::MultiPolygon,
            _ => return Err(MltError),
        })
    }

    const fn is_polygon(self) -> bool {
        matches!(self, Self::Polygon | Self::MultiPolygon)
    }

    const fn is_linestring(self) -> bool {
        matches!(self, Self::LineString | Self::MultiLineString)
    }
}

impl fmt::Display for GeometryType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Point => "Point",
            Self::LineString => "LineString",
            Self::Polygon => "Polygon",
            Self::MultiPoint => "MultiPoint",
            Self::MultiLineString => "MultiLineString",
            Self::MultiPolygon => "MultiPolygon",
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeometryValues {
    vector_types: Vec<GeometryType>,
    geometry_offsets: Option<Vec<u32>>,
    part_offsets: Option<Vec<u32>>,
    ring_offsets: Option<Vec<u32>>,
    index_buffer: Option<Vec<u32>>,
    triangle_offsets: Option<Vec<u32>>,
    vertices: Option<Vec<i32>>,
}

impl GeometryValues {
    #[must_use]
    pub fn feature_count(&self) -> usize {
        self.vector_types.len()
    }

    #[must_use]
    pub fn vector_types(&self) -> &[GeometryType] {
        &self.vector_types
    }

    #[must_use]
    pub fn geometry_offsets(&self) -> Option<&[u32]> {
        self.geometry_offsets.as_deref()
    }

    #[must_use]
    pub fn part_offsets(&self) -> Option<&[u32]> {
        self.part_offsets.as_deref()
    }

    #[must_use]
    pub fn ring_offsets(&self) -> Option<&[u32]> {
        self.ring_offsets.as_deref()
    }

    #[must_use]
    pub fn index_buffer(&self) -> Option<&[u32]> {
        self.index_buffer.as_deref()
    }

    #[must_use]
    pub fn triangle_offsets(&self) -> Option<&[u32]> {
        self.triangle_offsets.as_deref()
    }

    #[must_use]
    pub fn vertices(&self) -> Option<&[i32]> {
        self.vertices.as_deref()
    }

    #[inline(never)]
    pub fn vertex_range(&self, index: usize) -> MltResult<Range<usize>> {
        let mut range = index..index + 1;
        for level in [
            self.geometry_offsets.as_deref(),
            self.part_offsets.as_deref(),
            self.ring_offsets.as_deref(),
        ] {
            if let Some(level) = level {
                let start = *level.get(range.start).ok_or(MltError)? as usize;
                let end = *level.get(range.end).ok_or(MltError)? as usize;
                range = start..end;
            }
        }
        Ok(range)
    }

    #[inline(never)]
    fn rebase_indices_to_layer(&mut self) -> MltResult<()> {
        let Some(mut indices) = self.index_buffer.take() else {
            return Ok(());
        };
        let offsets = self.triangle_offsets.as_deref().unwrap_or(&[0]);
        let mut poly_idx = 0usize;
        for (index, &t) in self.vector_types.iter().enumerate() {
            if !t.is_polygon() {
                continue;
            }
            let start = u32::try_from(self.vertex_range(index)?.start).map_err(|_| MltError)?;
            let from = (*offsets.get(poly_idx).ok_or(MltError)? as usize).saturating_mul(3);
            let to = (*offsets.get(poly_idx + 1).ok_or(MltError)? as usize).saturating_mul(3);
            poly_idx += 1;
            let slice = indices.get_mut(from..to).ok_or(MltError)?;
            for idx in slice {
                *idx = idx.checked_add(start).ok_or(MltError)?;
            }
        }
        if offsets.len() != poly_idx + 1 {
            return Err(MltError);
        }
        self.index_buffer = Some(indices);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BitMask<'a> {
    bytes: Cow<'a, [u8]>,
    len: usize,
}

impl BitMask<'_> {
    #[inline]
    fn get(&self, idx: usize) -> bool {
        idx < self.len && (self.bytes[idx >> 3] >> (idx & 7)) & 1 != 0
    }

    #[inline(never)]
    fn count_ones(&self) -> usize {
        let full = self.len >> 3;
        let rem = self.len & 7;
        let mut ones = 0usize;
        for &b in &self.bytes[..full] {
            ones += b.count_ones() as usize;
        }
        if rem != 0 {
            let mask = (1u8 << rem) - 1;
            ones += (self.bytes[full] & mask).count_ones() as usize;
        }
        ones
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PresentValues<'a, T: Copy> {
    bits: Option<BitMask<'a>>,
    values: Vec<T>,
}

impl<T: Copy> PresentValues<'_, T> {
    #[inline]
    #[must_use]
    pub fn is_present(&self, idx: usize) -> bool {
        match &self.bits {
            None => idx < self.values.len(),
            Some(bits) => bits.get(idx),
        }
    }

    #[inline]
    #[must_use]
    pub fn feature_count(&self) -> usize {
        match &self.bits {
            None => self.values.len(),
            Some(bits) => bits.len,
        }
    }

    #[inline]
    #[must_use]
    pub fn dense_values(&self) -> &[T] {
        &self.values
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedId<'a>(PresentValues<'a, u64>);

impl<'a> Deref for ParsedId<'a> {
    type Target = PresentValues<'a, u64>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedScalar<'a, T: Copy> {
    name: &'a str,
    presence: PresentValues<'a, T>,
}

impl<'a, T: Copy> Deref for ParsedScalar<'a, T> {
    type Target = PresentValues<'a, T>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.presence
    }
}

#[inline]
fn decode_end(end: i32) -> u32 {
    if end >= 0 {
        end.cast_unsigned()
    } else {
        (-i64::from(end) - 1) as u32
    }
}

#[inline(never)]
fn slice_by_end<'a>(data: &'a str, lengths: &[i32], idx: u32) -> Option<&'a str> {
    let idx = idx as usize;
    let end = *lengths.get(idx)?;
    if end < 0 {
        return None;
    }
    let end = decode_end(end) as usize;
    let start = idx
        .checked_sub(1)
        .and_then(|prev| lengths.get(prev).copied())
        .map_or(0, decode_end) as usize;
    data.get(start..end)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedStrings<'a> {
    name: &'a str,
    lengths: Vec<i32>,
    data: Cow<'a, str>,
    codes: Option<Vec<u32>>,
}

impl ParsedStrings<'_> {
    pub const NULL_CODE: u32 = u32::MAX;

    #[must_use]
    pub fn feature_count(&self) -> usize {
        self.codes.as_ref().map_or(self.lengths.len(), Vec::len)
    }

    #[must_use]
    pub fn get(&self, idx: u32) -> Option<&str> {
        let entry = match &self.codes {
            Some(codes) => *codes.get(idx as usize)?,
            None => idx,
        };
        slice_by_end(&self.data, &self.lengths, entry)
    }

    #[must_use]
    pub fn dictionary(&self) -> Option<(impl ExactSizeIterator<Item = &str>, &[u32])> {
        let codes = self.codes.as_deref()?;
        let entries = (0..self.lengths.len()).map(|i| {
            u32::try_from(i)
                .ok()
                .and_then(|i| slice_by_end(&self.data, &self.lengths, i))
                .unwrap_or_default()
        });
        Some((entries, codes))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSharedDictItem<'a> {
    suffix: &'a str,
    codes: Vec<u32>,
}

impl ParsedSharedDictItem<'_> {
    #[must_use]
    pub fn feature_count(&self) -> usize {
        self.codes.len()
    }

    #[must_use]
    pub fn get<'a>(&self, shared_dict: &'a ParsedSharedDict<'_>, i: usize) -> Option<&'a str> {
        let &code = self.codes.get(i)?;
        if code == ParsedStrings::NULL_CODE {
            return None;
        }
        slice_by_end(&shared_dict.data, &shared_dict.lengths, code)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSharedDict<'a> {
    prefix: &'a str,
    data: Cow<'a, str>,
    lengths: Vec<i32>,
    items: Vec<ParsedSharedDictItem<'a>>,
}

impl ParsedSharedDict<'_> {
    #[must_use]
    pub fn items(&self) -> &[ParsedSharedDictItem<'_>] {
        &self.items
    }

    #[must_use]
    pub fn corpus(&self) -> &str {
        &self.data
    }
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ParsedProperty<'a> {
    Bool(ParsedScalar<'a, bool>),
    #[cfg(not(target_family = "wasm"))]
    I8(ParsedScalar<'a, i8>),
    #[cfg(not(target_family = "wasm"))]
    U8(ParsedScalar<'a, u8>),
    I32(ParsedScalar<'a, u32>),
    U32(ParsedScalar<'a, u32>),
    I64(ParsedScalar<'a, u64>),
    U64(ParsedScalar<'a, u64>),
    F32(ParsedScalar<'a, u32>),
    F64(ParsedScalar<'a, u64>),
    Str(ParsedStrings<'a>),
    SharedDict(ParsedSharedDict<'a>),
}

#[derive(Debug, Clone, Copy)]
pub struct PropName<'a>(&'a str, &'a str);

impl PropName<'_> {
    #[must_use]
    pub fn to_owned_name(self) -> String {
        if self.1.is_empty() {
            self.0.to_owned()
        } else {
            let mut s = String::with_capacity(self.0.len() + self.1.len());
            s.push_str(self.0);
            s.push_str(self.1);
            s
        }
    }
}

impl fmt::Display for PropName<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)?;
        f.write_str(self.1)
    }
}

pub struct PropNamesIter<'a, 'b> {
    props: &'a [ParsedProperty<'b>],
    prop_idx: usize,
    item_idx: usize,
}

impl<'a, 'b> Iterator for PropNamesIter<'a, 'b> {
    type Item = PropName<'b>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let prop = self.props.get(self.prop_idx)?;
            let name = match prop {
                ParsedProperty::SharedDict(dict) => {
                    if let Some(item) = dict.items.get(self.item_idx) {
                        self.item_idx += 1;
                        return Some(PropName(dict.prefix, item.suffix));
                    }
                    self.prop_idx += 1;
                    self.item_idx = 0;
                    continue;
                }
                ParsedProperty::Bool(s) => s.name,
                #[cfg(not(target_family = "wasm"))]
                ParsedProperty::I8(s) => s.name,
                #[cfg(not(target_family = "wasm"))]
                ParsedProperty::U8(s) => s.name,
                ParsedProperty::I32(s) | ParsedProperty::U32(s) | ParsedProperty::F32(s) => s.name,
                ParsedProperty::I64(s) | ParsedProperty::U64(s) | ParsedProperty::F64(s) => s.name,
                ParsedProperty::Str(s) => s.name,
            };
            self.prop_idx += 1;
            return Some(PropName(name, ""));
        }
    }
}

pub struct ParsedLayer01<'a> {
    name: &'a str,
    extent: Extent,
    id: Option<ParsedId<'a>>,
    geometry: GeometryValues,
    properties: Vec<ParsedProperty<'a>>,
}

impl<'a> ParsedLayer01<'a> {
    #[must_use]
    pub fn name(&self) -> &'a str {
        self.name
    }

    #[must_use]
    pub fn extent(&self) -> Extent {
        self.extent
    }

    #[must_use]
    pub fn geometry_values(&self) -> &GeometryValues {
        &self.geometry
    }

    pub fn take_geometry(&mut self) -> GeometryValues {
        std::mem::take(&mut self.geometry)
    }

    #[must_use]
    pub fn id(&self) -> Option<&ParsedId<'a>> {
        self.id.as_ref()
    }

    #[must_use]
    pub fn properties(&self) -> &[ParsedProperty<'a>] {
        &self.properties
    }

    #[must_use]
    pub fn iterate_prop_names(&self) -> PropNamesIter<'_, 'a> {
        PropNamesIter {
            props: &self.properties,
            prop_idx: 0,
            item_idx: 0,
        }
    }
}

pub struct Unknown<'a> {
    pub tag: u8,
    pub value: &'a [u8],
}

pub enum Layer<'a> {
    Tag01(Layer01<'a>),
    Unknown(Unknown<'a>),
}

// ── Flat stream wire model ───────────────────────────────────────────────────

const KIND_INT: u8 = 0;
const KIND_BOOL: u8 = 1;
const KIND_FLOAT: u8 = 2;
const KIND_VERTEX: u8 = 3;

const LOG_NONE: u8 = 0;
const LOG_DELTA: u8 = 1;
const LOG_COMPONENTWISE_DELTA: u8 = 2;
const LOG_RLE: u8 = 3;
const LOG_DELTA_RLE: u8 = 4;
const LOG_MORTON_DELTA: u8 = 5;

const PHYS_NONE: u8 = 0;
const PHYS_FASTPFOR256: u8 = 1;
const PHYS_VARINT: u8 = 2;

const CAT_PRESENT: u8 = 0x00;
const CAT_DATA: u8 = 0x10;
const CAT_OFFSET: u8 = 0x20;
const CAT_LENGTH: u8 = 0x30;

const DATA_NONE: u8 = CAT_DATA;
const DATA_SINGLE: u8 = CAT_DATA | 1;
const DATA_SHARED: u8 = CAT_DATA | 2;
const DATA_VERTEX: u8 = CAT_DATA | 3;
const DATA_MORTON: u8 = CAT_DATA | 4;
const DATA_FSST: u8 = CAT_DATA | 5;

const OFFSET_VERTEX: u8 = CAT_OFFSET;
const OFFSET_INDEX: u8 = CAT_OFFSET | 1;
const OFFSET_STRING: u8 = CAT_OFFSET | 2;

const LENGTH_VARBINARY: u8 = CAT_LENGTH;
const LENGTH_GEOMETRIES: u8 = CAT_LENGTH | 1;
const LENGTH_PARTS: u8 = CAT_LENGTH | 2;
const LENGTH_RINGS: u8 = CAT_LENGTH | 3;
const LENGTH_TRIANGLES: u8 = CAT_LENGTH | 4;
const LENGTH_SYMBOL: u8 = CAT_LENGTH | 5;
const LENGTH_DICT: u8 = CAT_LENGTH | 6;

const MODE_U: u8 = 0;
const MODE_I: u8 = 1;
const MODE_F: u8 = 2;

#[derive(Clone, Copy)]
struct RawStream<'a> {
    stream_type: u8,
    kind: u8,
    logical: u8,
    physical: u8,
    num_words: u32,
    arg0: u32,
    arg1: u32,
    data: &'a [u8],
}

struct RawColumn<'a> {
    typ: u8,
    presence: u32,
    streams_start: u32,
    streams_len: u16,
    children_start: u32,
    children_len: u16,
    name: &'a str,
}

struct RawDictChild<'a> {
    name: &'a str,
    presence: u32,
    data: u32,
}

const NO_STREAM: u32 = u32::MAX;

pub struct Layer01<'a> {
    name: &'a str,
    extent: Extent,
    streams: Vec<RawStream<'a>>,
    dict_children: Vec<RawDictChild<'a>>,
    id: Option<(bool, u32, u32)>,
    geometry: (u32, u32, u32),
    columns: Vec<RawColumn<'a>>,
}

// ── Tag01 parser ─────────────────────────────────────────────────────────────

#[inline(never)]
fn push_stream<'a>(
    input: &mut &'a [u8],
    hint: u8,
    is_bool: bool,
    parser: &mut Parser,
    streams: &mut Vec<RawStream<'a>>,
) -> MltResult<u32> {
    const MAX_SUB: [u8; 4] = [15, 5, 3, 6];
    let st_byte = read_u8(input)?;
    let cat = st_byte & 0xF0;
    let sub = st_byte & 0x0F;
    if st_byte >= 0x40 || sub > MAX_SUB[(cat >> 4) as usize] {
        return Err(MltError);
    }
    let kind = match cat {
        CAT_PRESENT => KIND_BOOL,
        CAT_DATA if sub == 3 || sub == 4 => KIND_VERTEX,
        CAT_OFFSET | CAT_LENGTH => KIND_INT,
        _ => hint,
    };

    let enc_byte = read_u8(input)?;
    let physical = enc_byte & 0x03;
    if physical > PHYS_VARINT {
        return Err(MltError);
    }
    let num_words = read_varint_u32(input)?;
    let byte_length = read_varint_u32(input)?;

    let (mut arg0, mut arg1) = (0u32, 0u32);
    let mut budget_words = num_words;
    let enc_hi = enc_byte & 0xFC;
    if enc_hi == 0x84 || (!is_bool && (enc_hi == 0x60 || enc_hi == 0x2C)) {
        arg0 = read_varint_u32(input)?;
        arg1 = read_varint_u32(input)?;
    }
    let logical = match enc_hi {
        0x00 => LOG_NONE,
        0x20 if kind == KIND_INT || kind == KIND_VERTEX => LOG_DELTA,
        0x40 if kind == KIND_VERTEX => LOG_COMPONENTWISE_DELTA,
        code @ (0x60 | 0x2C) => {
            if is_bool {
                arg0 = num_words.div_ceil(8);
                arg1 = byte_length;
            }
            budget_words = arg1;
            if code == 0x60 && (kind == KIND_INT || kind == KIND_BOOL) {
                LOG_RLE
            } else if code == 0x2C && kind == KIND_INT {
                LOG_DELTA_RLE
            } else {
                return Err(MltError);
            }
        }
        0x84 if arg0 <= 16 && kind == KIND_VERTEX => LOG_MORTON_DELTA,
        _ => return Err(MltError),
    };
    parser.budget.consume(budget_words.saturating_mul(8))?;

    if kind == KIND_VERTEX && logical != LOG_MORTON_DELTA && !num_words.is_multiple_of(2) {
        return Err(MltError);
    }

    let data = read_bytes(input, byte_length)?;

    if !is_bool && physical == PHYS_VARINT && (logical == LOG_RLE || logical == LOG_DELTA_RLE) {
        let mut cursor = data;
        let mut sum = 0u32;
        for _ in 0..arg0 {
            let run_len = read_varint_u32(&mut cursor)?;
            sum = sum.checked_add(run_len).ok_or(MltError)?;
        }
        if sum != arg1 {
            return Err(MltError);
        }
    }

    let idx = u32::try_from(streams.len()).map_err(|_| MltError)?;
    streams.push(RawStream {
        stream_type: if cat == CAT_PRESENT { CAT_PRESENT } else { st_byte },
        kind,
        logical,
        physical,
        num_words,
        arg0,
        arg1,
        data,
    });
    Ok(idx)
}

#[inline(never)]
fn push_optional<'a>(
    typ: u8,
    input: &mut &'a [u8],
    parser: &mut Parser,
    streams: &mut Vec<RawStream<'a>>,
) -> MltResult<u32> {
    if typ & 1 != 0 {
        push_stream(input, KIND_BOOL, true, parser, streams)
    } else {
        Ok(NO_STREAM)
    }
}

#[inline(never)]
fn read_col_meta<'a>(input: &mut &'a [u8]) -> MltResult<(u8, &'a str)> {
    let typ = read_u8(input)?;
    if !matches!(typ, 0..=4 | 10..=11 | 16..=30) {
        return Err(MltError);
    }
    let name = if typ > 4 { read_string(input)? } else { "" };
    Ok((typ, name))
}

#[inline(never)]
fn push_streams_n<'a>(
    input: &mut &'a [u8],
    count: u32,
    parser: &mut Parser,
    streams: &mut Vec<RawStream<'a>>,
) -> MltResult<u32> {
    let start = u32::try_from(streams.len()).map_err(|_| MltError)?;
    for _ in 0..count {
        push_stream(input, KIND_INT, false, parser, streams)?;
    }
    Ok(start)
}

#[inline(never)]
fn validate_blob_streams(streams: &[RawStream<'_>], is_dict_str: bool) -> MltResult<()> {
    let ok = match streams.len() {
        2 => {
            matches!(streams[0].stream_type, LENGTH_VARBINARY | LENGTH_DICT)
                && matches!(streams[1].stream_type, DATA_NONE | DATA_SINGLE | DATA_SHARED)
        }
        3 if is_dict_str => {
            matches!(streams[0].stream_type, LENGTH_VARBINARY | LENGTH_DICT)
                && streams[1].stream_type == OFFSET_STRING
                && matches!(streams[2].stream_type, DATA_NONE | DATA_SINGLE | DATA_SHARED)
        }
        4 | 5 => {
            (streams.len() == 4 || (is_dict_str && streams[4].stream_type == OFFSET_STRING))
                && streams[0].stream_type == LENGTH_SYMBOL
                && streams[1].stream_type == DATA_FSST
                && streams[2].stream_type == LENGTH_DICT
                && matches!(streams[3].stream_type, DATA_SINGLE | DATA_SHARED)
        }
        _ => false,
    };
    if ok { Ok(()) } else { Err(MltError) }
}

#[inline(never)]
fn parse_layer01<'a>(input: &'a [u8], parser: &mut Parser) -> MltResult<Layer01<'a>> {
    let mut layer = Layer01 {
        name: "",
        extent: Extent(0),
        streams: Vec::new(),
        dict_children: Vec::new(),
        id: None,
        geometry: (0, 0, 0),
        columns: Vec::new(),
    };
    parse_layer01_into(input, parser, &mut layer)?;
    Ok(layer)
}

#[inline(never)]
fn parse_layer01_into<'a>(mut input: &'a [u8], parser: &mut Parser, layer: &mut Layer01<'a>) -> MltResult<()> {
    layer.name = read_string(&mut input)?;
    let extent = read_varint_u32(&mut input)?;
    let column_count = read_varint_u32(&mut input)?;
    let col_count = column_count as usize;
    if layer.name.is_empty() || extent == 0 || input.len() < col_count {
        return Err(MltError);
    }
    layer.extent = Extent(extent);

    let (mut geometries, mut ids) = (0u32, 0u32);
    for _ in 0..col_count {
        let (typ, name) = read_col_meta(&mut input)?;
        let children_start = u32::try_from(layer.dict_children.len()).map_err(|_| MltError)?;
        let mut children_len = 0u16;
        if typ == 4 {
            geometries += 1;
        } else if typ <= 3 {
            ids += 1;
        } else if typ == 30 {
            let clen = read_varint_u32(&mut input)?;
            if input.len() < clen as usize {
                return Err(MltError);
            }
            children_len = u16::try_from(clen).map_err(|_| MltError)?;
            for _ in 0..clen {
                let (ctyp, cname) = read_col_meta(&mut input)?;
                layer.dict_children.push(RawDictChild {
                    name: cname,
                    presence: u32::from(ctyp),
                    data: 0,
                });
            }
        }
        layer.columns.push(RawColumn {
            typ,
            presence: NO_STREAM,
            streams_start: 0,
            streams_len: 0,
            children_start,
            children_len,
            name,
        });
    }
    if geometries != 1 || ids > 1 {
        return Err(MltError);
    }

    for col in &mut layer.columns {
        let typ = col.typ;
        match typ {
            0..=3 => {
                let presence = push_optional(typ, &mut input, parser, &mut layer.streams)?;
                let value = push_stream(&mut input, KIND_INT, false, parser, &mut layer.streams)?;
                layer.id = Some((typ >= 2, presence, value));
            }
            4 => {
                let sc = read_varint_u32(&mut input)?;
                if sc == 0 || input.len() < sc as usize {
                    return Err(MltError);
                }
                let meta = push_stream(&mut input, KIND_INT, false, parser, &mut layer.streams)?;
                let items_start = push_streams_n(&mut input, sc - 1, parser, &mut layer.streams)?;
                layer.geometry = (meta, items_start, sc - 1);
            }
            10..=11 | 16..=27 => {
                col.presence = push_optional(typ, &mut input, parser, &mut layer.streams)?;
                let (hint, is_bool) = if typ <= 11 {
                    (KIND_BOOL, true)
                } else if typ >= 24 {
                    (KIND_FLOAT, false)
                } else {
                    (KIND_INT, false)
                };
                col.streams_start = push_stream(&mut input, hint, is_bool, parser, &mut layer.streams)?;
                col.streams_len = 1;
            }
            28..=29 => {
                let sc = read_varint_u32(&mut input)?;
                col.presence = push_optional(typ, &mut input, parser, &mut layer.streams)?;
                let n = if col.presence != NO_STREAM {
                    sc.checked_sub(1).ok_or(MltError)?
                } else {
                    sc
                };
                if !(2..=5).contains(&n) {
                    return Err(MltError);
                }
                col.streams_start = push_streams_n(&mut input, n, parser, &mut layer.streams)?;
                validate_blob_streams(&layer.streams[col.streams_start as usize..], true)?;
                col.streams_len = n as u16;
            }
            30 => {
                let sc = read_varint_u32(&mut input)?;
                let start = u32::try_from(layer.streams.len()).map_err(|_| MltError)?;
                let mut dict_n = 0u32;
                while dict_n < sc {
                    push_stream(&mut input, KIND_INT, false, parser, &mut layer.streams)?;
                    dict_n += 1;
                    if layer
                        .streams
                        .last()
                        .is_some_and(|s| matches!(s.stream_type, DATA_SINGLE | DATA_SHARED))
                    {
                        break;
                    }
                    if dict_n >= 5 {
                        return Err(MltError);
                    }
                }
                let clen = u32::from(col.children_len);
                let cstart = col.children_start as usize;
                let mut optional_n = 0u32;
                for child in &mut layer.dict_children[cstart..cstart + clen as usize] {
                    let child_typ = child.presence as u8;
                    let child_sc = read_varint_u32(&mut input)?;
                    child.presence = push_optional(child_typ, &mut input, parser, &mut layer.streams)?;
                    let opt = u32::from(child.presence != NO_STREAM);
                    optional_n += opt;
                    if child_sc.checked_sub(opt).is_some_and(|d| d != 1) {
                        return Err(MltError);
                    }
                    child.data = push_stream(&mut input, KIND_INT, false, parser, &mut layer.streams)?;
                }
                let expected = dict_n + clen + optional_n;
                if sc != expected && sc != expected + 1 {
                    return Err(MltError);
                }
                validate_blob_streams(
                    &layer.streams[start as usize..start as usize + dict_n as usize],
                    false,
                )?;
                col.streams_start = start;
                col.streams_len = dict_n as u16;
            }
            _ => return Err(MltError),
        }
    }

    if !input.is_empty() {
        return Err(MltError);
    }
    Ok(())
}

// ── Inline scalar FastPFor256 + VariableByte decoder ───────────────────────────

#[inline(never)]
fn be_u32(data: &[u8], word_idx: usize) -> MltResult<u32> {
    let off = word_idx.checked_mul(4).ok_or(MltError)?;
    let b = data.get(off..off + 4).ok_or(MltError)?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Unpacks `out.len()` `bits`-wide little-endian bit-packed `u32` values from
/// big-endian `u32` words in `data` starting at `word_pos`, returning the next
/// word index.
#[inline(never)]
fn unpack_bits(data: &[u8], word_pos: usize, out: &mut [u32], bits: u8) -> MltResult<usize> {
    let b = usize::from(bits);
    if b == 0 {
        out.fill(0);
        return Ok(word_pos);
    }
    let words = out.len().checked_mul(b).ok_or(MltError)?.div_ceil(32);
    let end_word = word_pos.checked_add(words).ok_or(MltError)?;
    if end_word.checked_mul(4).is_none_or(|e| e > data.len()) {
        return Err(MltError);
    }
    let mask = if b == 32 { u32::MAX } else { (1u32 << b) - 1 };
    let mut bit_pos = 0usize;
    for dst in out.iter_mut() {
        let w = word_pos + (bit_pos >> 5);
        let shift = bit_pos & 31;
        let mut val = be_u32(data, w)? >> shift;
        if shift + b > 32 {
            val |= be_u32(data, w + 1)? << (32 - shift);
        }
        *dst = val & mask;
        bit_pos += b;
    }
    Ok(end_word)
}

#[inline(never)]
fn read_be_word_le_byte(data: &[u8], pos: &mut usize) -> MltResult<u8> {
    let b = *data.get(*pos ^ 3).ok_or(MltError)?;
    *pos += 1;
    Ok(b)
}

#[inline(never)]
fn decode_fastpfor256(data: &[u8], num_words: u32, dec: &mut Decoder) -> MltResult<Vec<u32>> {
    let n = num_words as usize;
    if n == 0 {
        return if data.is_empty() { Ok(Vec::new()) } else { Err(MltError) };
    }
    if !data.len().is_multiple_of(4) {
        return Err(MltError);
    }
    let total_words = data.len() / 4;
    if n > total_words.saturating_mul(1024) {
        return Err(MltError);
    }
    dec.budget.consume_items(total_words, 4)?;

    let block_n = be_u32(data, 0)? as usize;
    if block_n != (n & !(FASTPFOR_BLOCK_SIZE - 1)) {
        return Err(MltError);
    }

    let mut out = vec![0u32; n];
    let mut exc_buf = Vec::new();
    decode_fastpfor256_body(data, block_n, &mut out, &mut exc_buf)?;
    Ok(out)
}

#[inline(never)]
fn decode_fastpfor256_body(
    data: &[u8],
    block_n: usize,
    out: &mut [u32],
    exc_buf: &mut Vec<u32>,
) -> MltResult<()> {
    let mut in_word = 1usize;
    let mut out_pos = 0usize;

    while out_pos < block_n {
        let this_size = FASTPFOR_PAGE_SIZE.min(block_n - out_pos);
        let where_meta = be_u32(data, in_word)? as usize;
        let mut tmp_in = in_word + 1;
        let mut inexcept = in_word.checked_add(where_meta).ok_or(MltError)?;
        let bytesize = be_u32(data, inexcept)? as usize;
        inexcept += 1;
        let mut byte_pos = inexcept.checked_mul(4).ok_or(MltError)?;
        if byte_pos > data.len() {
            return Err(MltError);
        }
        inexcept = inexcept.checked_add(bytesize.div_ceil(4)).ok_or(MltError)?;
        let bitmap = be_u32(data, inexcept)?;
        inexcept += 1;

        exc_buf.clear();
        let mut exc_range = [(0u32, 0u32); 33];
        for k in 2..=32usize {
            if (bitmap >> (k - 1)) & 1 != 0 {
                let size = be_u32(data, inexcept)? as usize;
                inexcept += 1;
                if size > FASTPFOR_PAGE_SIZE {
                    return Err(MltError);
                }
                let start = exc_buf.len();
                for _ in 0..size {
                    exc_buf.push(0);
                }
                inexcept = unpack_bits(data, inexcept, &mut exc_buf[start..start + size], k as u8)?;
                exc_range[k] = (start as u32, (start + size) as u32);
            }
        }

        for _ in 0..(this_size / FASTPFOR_BLOCK_SIZE) {
            let bits = read_be_word_le_byte(data, &mut byte_pos)?;
            let num_exc = read_be_word_le_byte(data, &mut byte_pos)?;
            if bits > 32 {
                return Err(MltError);
            }
            let block = out.get_mut(out_pos..out_pos + FASTPFOR_BLOCK_SIZE).ok_or(MltError)?;
            tmp_in = unpack_bits(data, tmp_in, block, bits)?;
            if num_exc > 0 {
                let maxbits = read_be_word_le_byte(data, &mut byte_pos)?;
                let index = maxbits.checked_sub(bits).ok_or(MltError)?;
                if maxbits > 32 || index == 0 {
                    return Err(MltError);
                }
                let idx = usize::from(index);
                for _ in 0..num_exc {
                    let pos = usize::from(read_be_word_le_byte(data, &mut byte_pos)?);
                    let exc_val = if idx == 1 {
                        1
                    } else {
                        let (ptr, end) = &mut exc_range[idx];
                        if *ptr >= *end {
                            return Err(MltError);
                        }
                        let val = exc_buf[*ptr as usize];
                        *ptr += 1;
                        val
                    };
                    block[pos] |= exc_val << bits;
                }
            }
            out_pos += FASTPFOR_BLOCK_SIZE;
        }
        in_word = inexcept;
    }

    let mut byte_pos = in_word.checked_mul(4).ok_or(MltError)?;
    if byte_pos > data.len() {
        return Err(MltError);
    }

    while byte_pos < data.len() {
        let mut v = 0u32;
        let mut shift = 0u32;
        loop {
            let Ok(c) = read_be_word_le_byte(data, &mut byte_pos) else {
                break;
            };
            v |= u32::from(c & 0x7F) << shift;
            if c >= 128 || shift >= 28 {
                *out.get_mut(out_pos).ok_or(MltError)? = v;
                out_pos += 1;
                break;
            }
            shift += 7;
        }
    }

    if out_pos != out.len() {
        return Err(MltError);
    }
    Ok(())
}

// ── Stream decoding ──────────────────────────────────────────────────────────

#[inline(never)]
fn zigzag(v: u64, wide: bool) -> u64 {
    if wide {
        (v >> 1) ^ 0u64.wrapping_sub(v & 1)
    } else {
        let x = v as u32;
        u64::from((x >> 1) ^ 0u32.wrapping_sub(x & 1))
    }
}

#[inline(never)]
fn decode_byte_rle(input: &[u8], num_bytes: usize, dec: &mut Decoder) -> MltResult<Vec<u8>> {
    let mut out = dec.alloc(num_bytes)?;
    let mut pos = 0;
    while out.len() < num_bytes && pos < input.len() {
        let control = input[pos];
        pos += 1;
        if control >= 128 {
            let count = usize::from(control ^ 0xFF) + 1;
            let slice = input.get(pos..pos + count).ok_or(MltError)?;
            out.extend_from_slice(slice);
            pos += count;
        } else {
            let count = usize::from(control) + 3;
            let &val = input.get(pos).ok_or(MltError)?;
            pos += 1;
            out.resize(out.len() + count, val);
        }
    }
    dec.adjust_alloc::<u8>(out.len(), num_bytes)?;
    if out.len() != num_bytes {
        return Err(MltError);
    }
    Ok(out)
}

#[inline(never)]
fn decode_bitmask<'a>(stream: &RawStream<'a>, dec: &mut Decoder) -> MltResult<BitMask<'a>> {
    let len = stream.num_words as usize;
    let num_bytes = len.div_ceil(8);
    if stream.kind != KIND_BOOL {
        return Err(MltError);
    }
    let bytes = match stream.logical {
        LOG_RLE => Cow::Owned(decode_byte_rle(stream.data, num_bytes, dec)?),
        LOG_NONE if stream.physical == PHYS_NONE => {
            if stream.data.len() != num_bytes {
                return Err(MltError);
            }
            Cow::Borrowed(stream.data)
        }
        _ => return Err(MltError),
    };
    Ok(BitMask { bytes, len })
}

#[inline(never)]
fn decode_opt_bitmask<'a>(
    presence: u32,
    streams: &[RawStream<'a>],
    dec: &mut Decoder,
) -> MltResult<Option<BitMask<'a>>> {
    if presence == NO_STREAM {
        return Ok(None);
    }
    Ok(Some(decode_bitmask(&streams[presence as usize], dec)?))
}

#[inline(never)]
fn decode_presence_bits<'a>(
    presence: u32,
    streams: &[RawStream<'a>],
    value_len: usize,
    dec: &mut Decoder,
) -> MltResult<Option<BitMask<'a>>> {
    let Some(bits) = decode_opt_bitmask(presence, streams, dec)? else {
        return Ok(None);
    };
    if bits.count_ones() != value_len {
        return Err(MltError);
    }
    Ok(Some(bits))
}

#[inline(never)]
fn decode_ints(stream: &RawStream<'_>, mode: u8, wide: bool, dec: &mut Decoder) -> MltResult<Vec<u64>> {
    let elem_size = if wide { 8 } else { 4 };
    if mode == MODE_F {
        if stream.kind != KIND_FLOAT || stream.logical != LOG_NONE || stream.physical != PHYS_NONE {
            return Err(MltError);
        }
    } else if stream.kind != KIND_INT && !(!wide && mode == MODE_I && stream.kind == KIND_VERTEX) {
        return Err(MltError);
    }

    let n = stream.num_words as usize;
    let mut buf = Vec::new();
    match stream.physical {
        PHYS_NONE => {
            if stream.data.len() != n.checked_mul(elem_size).ok_or(MltError)? {
                return Err(MltError);
            }
            dec.budget.consume_items(n, elem_size)?;
            buf.reserve(n);
            for c in stream.data.chunks_exact(elem_size) {
                let mut v = 0u64;
                for (j, &b) in c.iter().enumerate() {
                    v |= u64::from(b) << (j * 8);
                }
                buf.push(v);
            }
        }
        PHYS_VARINT => {
            dec.budget.consume_items(n, elem_size)?;
            buf.reserve(n);
            let mut cur = stream.data;
            for _ in 0..n {
                let v = read_varint_u64(&mut cur)?;
                if !wide && v > u64::from(u32::MAX) {
                    return Err(MltError);
                }
                buf.push(v);
            }
        }
        PHYS_FASTPFOR256 if !wide => {
            let v32 = decode_fastpfor256(stream.data, stream.num_words, dec)?;
            buf.reserve(v32.len());
            for &v in &v32 {
                buf.push(u64::from(v));
            }
        }
        _ => return Err(MltError),
    }

    if mode == MODE_F {
        return Ok(buf);
    }

    let mut out = if stream.logical == LOG_RLE || stream.logical == LOG_DELTA_RLE {
        let runs = stream.arg0 as usize;
        if buf.len() != runs.checked_mul(2).ok_or(MltError)? {
            return Err(MltError);
        }
        let mut sum = 0u64;
        for &r in &buf[..runs] {
            sum = sum.checked_add(r).ok_or(MltError)?;
        }
        if sum != u64::from(stream.arg1) {
            return Err(MltError);
        }
        dec.budget.consume_items(stream.arg1 as usize, elem_size)?;
        let mut rle = Vec::with_capacity(stream.arg1 as usize);
        for i in 0..runs {
            let v = buf[runs + i];
            for _ in 0..(buf[i] as usize) {
                rle.push(v);
            }
        }
        rle
    } else {
        buf
    };

    let mask = if wide { u64::MAX } else { u64::from(u32::MAX) };

    match stream.logical {
        LOG_NONE | LOG_RLE => {
            if mode == MODE_I {
                dec.budget.consume_items(out.len(), elem_size)?;
                for v in &mut out {
                    *v = zigzag(*v, wide);
                }
            }
            Ok(out)
        }
        LOG_DELTA | LOG_DELTA_RLE | LOG_COMPONENTWISE_DELTA
            if stream.logical != LOG_COMPONENTWISE_DELTA
                || (!wide && mode == MODE_I && out.len().is_multiple_of(2)) =>
        {
            dec.budget.consume_items(out.len(), elem_size)?;
            let lane_mask = usize::from(stream.logical == LOG_COMPONENTWISE_DELTA);
            let mut acc = [0u64; 2];
            for (i, v) in out.iter_mut().enumerate() {
                let s = &mut acc[i & lane_mask];
                *s = s.wrapping_add(zigzag(*v, wide)) & mask;
                *v = *s;
            }
            Ok(out)
        }
        LOG_MORTON_DELTA if !wide && mode == MODE_I => {
            let n = out.len().checked_mul(2).ok_or(MltError)?;
            dec.budget.consume_items(n, 4)?;
            let mut verts = Vec::with_capacity(n);
            let (bits, shift) = (stream.arg0, stream.arg1);
            let mut prev = 0u32;
            for &d in &out {
                prev = prev.wrapping_add(d as u32);
                let (mut x, mut y) = (0u32, 0u32);
                for i in 0..bits {
                    let m = 1u32 << (2 * i);
                    x |= (prev & m) >> i;
                    y |= ((prev >> 1) & m) >> i;
                }
                verts.push(u64::from(x.wrapping_sub(shift)));
                verts.push(u64::from(y.wrapping_sub(shift)));
            }
            Ok(verts)
        }
        _ => Err(MltError),
    }
}

#[inline(never)]
fn narrow_u32(v64: &[u64]) -> Vec<u32> {
    let mut out = Vec::with_capacity(v64.len());
    for &v in v64 {
        out.push(v as u32);
    }
    out
}

#[inline(never)]
fn decode_32(stream: &RawStream<'_>, mode: u8, dec: &mut Decoder) -> MltResult<Vec<u32>> {
    Ok(narrow_u32(&decode_ints(stream, mode, false, dec)?))
}

// ── FSST & string decoding ───────────────────────────────────────────────────

#[inline(never)]
fn decode_fsst(s: &[RawStream<'_>], dec: &mut Decoder) -> MltResult<(String, Vec<u32>)> {
    let sym_data = s[1].data;
    let mut ends = [0u16; 256];
    let count = {
        let sym_lens = decode_32(&s[0], MODE_U, dec)?;
        let count = sym_lens.len().min(usize::from(ESCAPE_MARKER));
        let mut pos = 0usize;
        for (i, &len) in sym_lens.iter().enumerate() {
            let len = len as usize;
            if len > MAX_SYMBOL_LEN || pos.checked_add(len).is_none_or(|e| e > sym_data.len()) {
                return Err(MltError);
            }
            pos += len;
            if i < count {
                ends[i] = pos as u16;
            }
        }
        count
    };

    let corpus = s[3].data;
    let mut out = Vec::with_capacity(corpus.len().saturating_mul(2));
    let mut iter = corpus.iter();
    while let Some(&code) = iter.next() {
        let slice = if code == ESCAPE_MARKER {
            std::slice::from_ref(iter.next().ok_or(MltError)?)
        } else {
            let idx = usize::from(code);
            if idx >= count {
                return Err(MltError);
            }
            let start = if idx == 0 { 0 } else { usize::from(ends[idx - 1]) };
            &sym_data[start..usize::from(ends[idx])]
        };
        out.extend_from_slice(slice);
    }
    dec.budget.consume_items(out.len(), 1)?;
    let value_lengths = decode_32(&s[2], MODE_U, dec)?;
    let text = String::from_utf8(out).map_err(|_| MltError)?;
    Ok((text, value_lengths))
}

#[inline(never)]
fn decode_string_blob<'a>(
    s: &[RawStream<'a>],
    dec: &mut Decoder,
) -> MltResult<(Cow<'a, str>, Vec<u32>, Option<usize>)> {
    match s.len() {
        2 | 3 => {
            let lens = decode_32(&s[0], MODE_U, dec)?;
            let text = str::from_utf8(s[s.len() - 1].data).map_err(|_| MltError)?;
            Ok((Cow::Borrowed(text), lens, (s.len() == 3).then_some(1)))
        }
        4 | 5 => {
            let (text, lens) = decode_fsst(s, dec)?;
            Ok((Cow::Owned(text), lens, (s.len() == 5).then_some(4)))
        }
        _ => Err(MltError),
    }
}

#[inline]
fn checked_end(current: i32, delta: u32) -> MltResult<i32> {
    let delta = i32::try_from(delta).map_err(|_| MltError)?;
    current.checked_add(delta).ok_or(MltError)
}

#[inline(never)]
fn build_cumulative_ends(
    raw_lengths: &[u32],
    validate_utf8: Option<&str>,
    dec: &mut Decoder,
) -> MltResult<Vec<i32>> {
    let mut lengths = dec.alloc(raw_lengths.len())?;
    let mut end = 0i32;
    for &len in raw_lengths {
        let start = end as usize;
        end = checked_end(end, len)?;
        if let Some(data) = validate_utf8
            && data.get(start..end as usize).is_none()
        {
            return Err(MltError);
        }
        lengths.push(end);
    }
    Ok(lengths)
}

#[inline(never)]
fn decode_dict_codes(
    presence: u32,
    offsets_stream: &RawStream<'_>,
    all_streams: &[RawStream<'_>],
    max_exclusive: u32,
    dec: &mut Decoder,
) -> MltResult<Vec<u32>> {
    let dense = decode_32(offsets_stream, MODE_U, dec)?;
    for &idx in &dense {
        if idx >= max_exclusive {
            return Err(MltError);
        }
    }
    let Some(bits) = decode_opt_bitmask(presence, all_streams, dec)? else {
        return Ok(dense);
    };
    let mut out = dec.alloc_u32(bits.len)?;
    let mut pos = 0usize;
    for i in 0..bits.len {
        out.push(if bits.get(i) {
            let idx = *dense.get(pos).ok_or(MltError)?;
            pos += 1;
            idx
        } else {
            ParsedStrings::NULL_CODE
        });
    }
    if pos != dense.len() {
        return Err(MltError);
    }
    Ok(out)
}

#[inline(never)]
fn decode_str_column<'a>(
    name: &'a str,
    presence: u32,
    blob: &[RawStream<'a>],
    all_streams: &[RawStream<'a>],
    dec: &mut Decoder,
) -> MltResult<ParsedStrings<'a>> {
    let (data, raw_lengths, offsets_stream) = decode_string_blob(blob, dec)?;
    let Some(offsets_idx) = offsets_stream else {
        let presence = decode_opt_bitmask(presence, all_streams, dec)?;
        let cap = presence.as_ref().map_or(raw_lengths.len(), |b| b.len);
        let mut absolute = dec.alloc(cap)?;
        let mut end = 0i32;
        let mut pos = 0usize;
        for i in 0..cap {
            if presence.as_ref().is_none_or(|b| b.get(i)) {
                let len = *raw_lengths.get(pos).ok_or(MltError)?;
                pos += 1;
                end = checked_end(end, len)?;
                absolute.push(end);
            } else {
                absolute.push(-end - 1);
            }
        }
        if pos != raw_lengths.len() {
            return Err(MltError);
        }
        return Ok(ParsedStrings {
            name,
            lengths: absolute,
            data,
            codes: None,
        });
    };

    let lengths = build_cumulative_ends(&raw_lengths, Some(&data), dec)?;
    drop(raw_lengths);
    let entries = u32::try_from(lengths.len()).unwrap_or(u32::MAX);
    let codes = decode_dict_codes(presence, &blob[offsets_idx], all_streams, entries, dec)?;
    Ok(ParsedStrings {
        name,
        lengths,
        data,
        codes: Some(codes),
    })
}

#[inline(never)]
fn decode_shared_dict<'a>(
    prefix: &'a str,
    blob: &[RawStream<'a>],
    children: &[RawDictChild<'a>],
    all_streams: &[RawStream<'a>],
    dec: &mut Decoder,
) -> MltResult<ParsedSharedDict<'a>> {
    let (data, dict_lengths, _) = decode_string_blob(blob, dec)?;
    let lengths = build_cumulative_ends(&dict_lengths, None, dec)?;
    drop(dict_lengths);
    let entries = u32::try_from(lengths.len()).unwrap_or(u32::MAX);

    let mut items = Vec::with_capacity(children.len());
    let mut bytes = u32::try_from(data.len()).map_err(|_| MltError)?;
    for child in children {
        let codes = decode_dict_codes(child.presence, &all_streams[child.data as usize], all_streams, entries, dec)?;
        let n = codes.len().checked_mul(8).ok_or(MltError)?;
        bytes = bytes
            .checked_add(u32::try_from(n).map_err(|_| MltError)?)
            .ok_or(MltError)?;
        items.push(ParsedSharedDictItem {
            suffix: child.name,
            codes,
        });
    }

    dec.budget.consume(bytes)?;
    Ok(ParsedSharedDict {
        prefix,
        data,
        lengths,
        items,
    })
}

// ── Geometry decoding ────────────────────────────────────────────────────────

#[inline(never)]
fn push_offsets(
    out: &mut Vec<u32>,
    offset: &mut u32,
    lengths: Option<&[u32]>,
    pos: &mut usize,
    count: usize,
) -> MltResult<()> {
    for _ in 0..count {
        let v = match lengths {
            Some(l) => {
                let x = *l.get(*pos).ok_or(MltError)?;
                *pos += 1;
                x
            }
            None => 1,
        };
        *offset = offset.checked_add(v).ok_or(MltError)?;
        out.push(*offset);
    }
    Ok(())
}

#[inline(never)]
fn alloc_offsets(count: usize, dec: &mut Decoder) -> MltResult<(Vec<u32>, usize)> {
    let alloc_size = count.checked_add(1).ok_or(MltError)?;
    let mut out = dec.alloc_u32(alloc_size)?;
    out.push(0);
    Ok((out, alloc_size))
}

#[inline(never)]
fn decode_offsets(
    types: &[GeometryType],
    root: Option<&[u32]>,
    level1: Option<&[u32]>,
    items: &[RawStream<'_>],
    slot: u32,
    mask: u8,
    dec: &mut Decoder,
) -> MltResult<Vec<u32>> {
    let lengths = decode_slot(items, slot, MODE_U, dec)?;
    let total = match level1.or(root) {
        Some(r) => *r.last().ok_or(MltError)? as usize,
        None => types.len(),
    };
    let (mut out, alloc_size) = alloc_offsets(total, dec)?;
    let (mut offset, mut pos, mut l1_i) = (0u32, 0usize, 0usize);
    let n = root.map_or(types.len(), |r| types.len().min(r.len().saturating_sub(1)));
    for (i, &t) in types[..n].iter().enumerate() {
        let mut count = match root {
            Some(r) => r[i + 1].checked_sub(r[i]).ok_or(MltError)? as usize,
            None => 1,
        };
        let use_len = ((mask >> (t as u8)) & 1) != 0;
        if let Some(l1) = level1 {
            let next_l1 = l1_i.checked_add(count).ok_or(MltError)?;
            if use_len {
                if count > 0 {
                    let base = *l1.get(l1_i).ok_or(MltError)?;
                    let end = *l1.get(next_l1).ok_or(MltError)?;
                    count = end.checked_sub(base).ok_or(MltError)? as usize;
                }
            } else if next_l1 > l1.len() {
                return Err(MltError);
            }
            l1_i = next_l1;
        }
        push_offsets(&mut out, &mut offset, use_len.then_some(&lengths), &mut pos, count)?;
    }
    dec.adjust_alloc::<u32>(out.len(), alloc_size)?;
    Ok(out)
}

#[inline(never)]
fn decode_slot(items: &[RawStream<'_>], slot: u32, mode: u8, dec: &mut Decoder) -> MltResult<Vec<u32>> {
    decode_32(items.get(slot as usize).ok_or(MltError)?, mode, dec)
}

#[inline(never)]
fn decode_vertices(
    items: &[RawStream<'_>],
    v_slot: u32,
    off_slot: u32,
    dec: &mut Decoder,
) -> MltResult<Vec<i32>> {
    let raw = decode_slot(items, v_slot, MODE_I, dec)?;
    if off_slot != NO_STREAM {
        let offsets = decode_slot(items, off_slot, MODE_U, dec)?;
        let count = offsets.len().checked_mul(2).ok_or(MltError)?;
        let mut expanded = dec.alloc(count)?;
        let dict_verts = raw.len() / 2;
        for &idx in &offsets {
            let i = idx as usize;
            if i >= dict_verts {
                return Err(MltError);
            }
            expanded.push(raw[i * 2].cast_signed());
            expanded.push(raw[i * 2 + 1].cast_signed());
        }
        Ok(expanded)
    } else {
        let mut verts = Vec::with_capacity(raw.len());
        for &v in &raw {
            verts.push(v.cast_signed());
        }
        Ok(verts)
    }
}

#[inline(never)]
fn decode_geometry(
    types_stream: &RawStream<'_>,
    items: &[RawStream<'_>],
    dec: &mut Decoder,
) -> MltResult<GeometryValues> {
    let mut values = GeometryValues::default();
    fill_geometry(&mut values, types_stream, items, dec)?;
    Ok(values)
}

#[inline(never)]
fn fill_geometry(
    values: &mut GeometryValues,
    types_stream: &RawStream<'_>,
    items: &[RawStream<'_>],
    dec: &mut Decoder,
) -> MltResult<()> {
    // 0=geom, 1=part, 2=ring, 3=tri, 4=vertex_offsets, 5=index_buffer, 6=vertex
    let mut slots = [NO_STREAM; 7];
    for (idx, stream) in items.iter().enumerate() {
        let slot = match stream.stream_type {
            CAT_PRESENT => continue,
            LENGTH_GEOMETRIES => 0,
            LENGTH_PARTS => 1,
            LENGTH_RINGS => 2,
            LENGTH_TRIANGLES => 3,
            OFFSET_VERTEX => 4,
            OFFSET_INDEX => 5,
            DATA_VERTEX | DATA_MORTON => 6,
            _ => return Err(MltError),
        };
        if slots[slot] != NO_STREAM {
            return Err(MltError);
        }
        slots[slot] = idx as u32;
    }

    if slots[5] != NO_STREAM && slots[1] == NO_STREAM {
        return Err(MltError);
    }

    let raw_types = decode_32(types_stream, MODE_U, dec)?;
    values.vector_types.reserve(raw_types.len());
    for &v in &raw_types {
        values.vector_types.push(GeometryType::from_u32(v)?);
    }

    let has_g = slots[0] != NO_STREAM;
    let has_p = slots[1] != NO_STREAM;
    let has_r = slots[2] != NO_STREAM;
    if has_g {
        values.geometry_offsets = Some(decode_offsets(
            &values.vector_types,
            None,
            None,
            items,
            slots[0],
            0x38,
            dec,
        )?);
    }
    if has_p {
        let mask = match (has_g, has_r) {
            (true, true) => 0x24,
            (true, false) => 0x12,
            (false, true) => 0x3C,
            (false, false) => 0x3E,
        };
        values.part_offsets = Some(decode_offsets(
            &values.vector_types,
            values.geometry_offsets.as_deref(),
            None,
            items,
            slots[1],
            mask,
            dec,
        )?);
        if has_r {
            let p_ref = values.part_offsets.as_deref().unwrap_or(&[]);
            let g_ref = values.geometry_offsets.as_deref();
            let (root, l1, rmask) = if g_ref.is_some() {
                (g_ref, Some(p_ref), 0x36)
            } else {
                let has_lines = values.vector_types.iter().any(|t| t.is_linestring());
                (Some(p_ref), None, 0x24 | if has_lines { 0x12 } else { 0 })
            };
            values.ring_offsets = Some(decode_offsets(
                &values.vector_types,
                root,
                l1,
                items,
                slots[2],
                rmask,
                dec,
            )?);
        }
    }

    if slots[3] != NO_STREAM {
        let lens = decode_slot(items, slots[3], MODE_U, dec)?;
        let (mut offsets, _) = alloc_offsets(lens.len(), dec)?;
        let (mut total, mut pos) = (0u32, 0usize);
        push_offsets(&mut offsets, &mut total, Some(&lens), &mut pos, lens.len())?;
        values.triangle_offsets = Some(offsets);
    }

    if slots[6] != NO_STREAM {
        values.vertices = Some(decode_vertices(items, slots[6], slots[4], dec)?);
    }

    if slots[5] != NO_STREAM {
        values.index_buffer = Some(decode_slot(items, slots[5], MODE_U, dec)?);
    }

    values.rebase_indices_to_layer()
}

// ── Layer decode_all ─────────────────────────────────────────────────────────

impl<'a> Layer01<'a> {
    pub fn decode_all(self, dec: &mut Decoder) -> MltResult<ParsedLayer01<'a>> {
        self.decode_all_ref(dec)
    }

    #[inline(never)]
    fn decode_all_ref(&self, dec: &mut Decoder) -> MltResult<ParsedLayer01<'a>> {
        let id = if let Some((is_long, presence, stream_idx)) = self.id {
            let stream = &self.streams[stream_idx as usize];
            let values = decode_ints(stream, MODE_U, is_long, dec)?;
            if !is_long {
                dec.budget.consume_items(values.len(), 8)?;
            }
            let bits = decode_presence_bits(presence, &self.streams, values.len(), dec)?;
            Some(ParsedId(PresentValues { bits, values }))
        } else {
            None
        };

        let (types_idx, items_start, items_len) = self.geometry;
        let geometry = decode_geometry(
            &self.streams[types_idx as usize],
            &self.streams[items_start as usize..(items_start + items_len) as usize],
            dec,
        )?;

        let mut properties = Vec::with_capacity(self.columns.len());
        for col in &self.columns {
            if col.typ > 4 {
                decode_property(col, &self.streams, &self.dict_children, dec, &mut properties)?;
            }
        }

        Ok(ParsedLayer01 {
            name: self.name,
            extent: self.extent,
            id,
            geometry,
            properties,
        })
    }
}

#[inline(never)]
fn decode_property<'a>(
    col: &RawColumn<'a>,
    streams: &[RawStream<'a>],
    dict_children: &[RawDictChild<'a>],
    dec: &mut Decoder,
    out: &mut Vec<ParsedProperty<'a>>,
) -> MltResult<()> {
    let name = col.name;
    let s0 = col.streams_start as usize;
    let slen = col.streams_len as usize;
    let prop = match col.typ {
        10..=11 => {
            let values = {
                let raw_bits = decode_bitmask(&streams[s0], dec)?;
                let mut values = dec.alloc(raw_bits.len)?;
                for i in 0..raw_bits.len {
                    values.push(raw_bits.get(i));
                }
                values
            };
            let bits = decode_presence_bits(col.presence, streams, values.len(), dec)?;
            ParsedProperty::Bool(ParsedScalar {
                name,
                presence: PresentValues { bits, values },
            })
        }
        16..=27 => {
            let wide = matches!(col.typ, 20..=23 | 26..=27);
            let mode = if col.typ >= 24 {
                MODE_F
            } else if col.typ & 2 == 0 {
                MODE_I
            } else {
                MODE_U
            };
            let v64 = decode_ints(&streams[s0], mode, wide, dec)?;
            let bits = decode_presence_bits(col.presence, streams, v64.len(), dec)?;
            if wide {
                let s = ParsedScalar {
                    name,
                    presence: PresentValues { bits, values: v64 },
                };
                match mode {
                    MODE_I => ParsedProperty::I64(s),
                    MODE_U => ParsedProperty::U64(s),
                    _ => ParsedProperty::F64(s),
                }
            } else {
                let s = ParsedScalar {
                    name,
                    presence: PresentValues {
                        bits,
                        values: narrow_u32(&v64),
                    },
                };
                match mode {
                    MODE_I => ParsedProperty::I32(s),
                    MODE_U => ParsedProperty::U32(s),
                    _ => ParsedProperty::F32(s),
                }
            }
        }
        28..=29 => ParsedProperty::Str(decode_str_column(
            name,
            col.presence,
            &streams[s0..s0 + slen],
            streams,
            dec,
        )?),
        30 => {
            let c0 = col.children_start as usize;
            let clen = col.children_len as usize;
            ParsedProperty::SharedDict(decode_shared_dict(
                name,
                &streams[s0..s0 + slen],
                &dict_children[c0..c0 + clen],
                streams,
                dec,
            )?)
        }
        _ => return Err(MltError),
    };
    out.push(prop);
    Ok(())
}
