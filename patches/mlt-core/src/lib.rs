#![doc = include_str!("../README.md")]
extern crate core;

#[cfg(target_family = "wasm")]
mod wasm_decoder;

#[cfg(target_family = "wasm")]
pub use geo_types;
#[cfg(target_family = "wasm")]
pub use wasm_decoder::*;

/// Validates stream metadata in constructors (crate-internal).
#[cfg(all(not(target_family = "wasm"), feature = "decoding"))]
macro_rules! validate_stream {
    ($stream:expr, $expected:pat $(,)?) => {
        if !matches!($stream.meta.stream_type, $expected) {
            return Err($crate::MltError::UnexpectedStreamType2(
                $stream.meta.stream_type,
                stringify!($expected),
                stringify!($stream),
            ));
        }
    };
}

/// Invokes `$m!` with every data type a property or m-value column can hold.
///
/// This is the one place the set of kinds is written down. The value enums spell
/// their variants out, so a kind missing here fails to compile rather than
/// silently dropping out of the mappings.
#[cfg(not(target_family = "wasm"))]
macro_rules! with_kinds {
    ($m:ident) => {
        $m! {
            scalar { Bool, I8, U8, I32, U32, I64, U64, F32, F64 }
            string { Str }
        }
    };
}

#[cfg(not(target_family = "wasm"))]
pub use compact_str;
#[cfg(not(target_family = "wasm"))]
pub use fast_mvt;
#[cfg(not(target_family = "wasm"))]
pub use geo_types;

#[cfg(not(target_family = "wasm"))]
pub(crate) mod codecs;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod convert;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod decoder;
#[cfg(all(not(target_family = "wasm"), feature = "decoding"))]
pub mod dump;
#[cfg(all(not(target_family = "wasm"), feature = "simple-encoding"))]
pub mod encoder;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod errors;
#[cfg(all(not(target_family = "wasm"), feature = "simple-encoding"))]
pub(crate) mod layer_writer;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod tile;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod utils;

#[cfg(all(not(target_family = "wasm"), feature = "decoding"))]
pub(crate) use errors::MltRefResult;

#[cfg(not(target_family = "wasm"))]
pub use crate::convert::{InferredKind, geojson, mvt};
#[cfg(all(not(target_family = "wasm"), feature = "decoding"))]
pub use crate::decoder::{
    ColNames, ColumnRef, Decoder, FeatureRef, Layer01FeatureIter, LendingIterator, Parser,
    PropName, PropNamesIter,
};
#[cfg(not(target_family = "wasm"))]
pub use crate::decoder::{
    GeometryLayout, GeometryType, GeometryValues, Layer, Layer01, ParsedId, ParsedLayer,
    ParsedLayer01, ParsedProperty, ParsedScalar, ParsedSharedDict, ParsedSharedDictItem,
    ParsedStrings, Unknown,
};
// Crate-internal re-exports: allow internal modules to use `crate::Lazy` etc.
// without exposing these implementation details to external users.
#[cfg(all(
    not(target_family = "wasm"),
    not(feature = "decoding"),
    any(feature = "decoding", feature = "simple-encoding")
))]
pub(crate) use crate::decoder::Decoder;
#[cfg(all(not(target_family = "wasm"), feature = "decoding"))]
pub(crate) use crate::decoder::RawPresence;
#[cfg(all(not(target_family = "wasm"), feature = "decoding"))]
pub(crate) use crate::decoder::RawSharedDictItem;
#[cfg(all(not(target_family = "wasm"), feature = "full-encoding"))]
pub(crate) use crate::decoder::{ColumnType, DictionaryType, LengthType, OffsetType, StreamType};
#[cfg(not(target_family = "wasm"))]
pub(crate) use crate::decoder::{DictRange, RawSharedDict};
#[cfg(all(not(target_family = "wasm"), feature = "unstable-v2"))]
pub use crate::decoder::{
    Layer02, MValueColumn, MValueSpans, MValues, Nested, ParsedInterior, ParsedLayer02, ParsedLeaf,
    ParsedList, ParsedMValue, ParsedMap, ParsedNested, ParsedNode, ParsedStruct, RawInterior,
    RawLeaf, RawList, RawMValue, RawMap, RawNested, RawNode, RawStruct,
};
#[cfg(not(target_family = "wasm"))]
pub use crate::errors::{MltError, MltResult};
#[cfg(all(not(target_family = "wasm"), feature = "simple-encoding"))]
pub use crate::layer_writer::{FeatureWriter, LayerWriter};
#[cfg(not(target_family = "wasm"))]
pub use crate::tile::{
    ColumnRole, Extent, PropKind, PropValue, PropValueRef, PropertyKey, TileFeature,
    TileFeatureBuilder, TileLayer, TileLayerBuilder, stored_ring_len,
};
#[cfg(all(not(target_family = "wasm"), feature = "unstable-v2"))]
pub use crate::tile::{
    HeightMode, MValue, MValueKey, MValueScope, NestedKey, NestedKind, NestedValue, ZAxis, ZStep,
};
#[cfg(not(target_family = "wasm"))]
pub(crate) use crate::utils::analyze::{Analyze, StatType};
#[cfg(all(not(target_family = "wasm"), feature = "decoding"))]
pub(crate) use crate::utils::lazy_state::Decode;
#[cfg(not(target_family = "wasm"))]
pub(crate) use crate::utils::lazy_state::{DecodeState, Lazy, LazyParsed, Parsed};
#[cfg(not(target_family = "wasm"))]
pub use crate::utils::{PresenceOptIter, PresentValues};

/// Wire-level encoding metadata - for tile analysis and tooling.
///
/// These types describe the physical and logical encoding of streams inside an
/// MLT tile. Normal tile consumers (parse -> iterate features) do not need this
/// module; it is intended for tools that inspect or report encoding statistics.
#[cfg(not(target_family = "wasm"))]
pub mod wire {
    pub use crate::decoder::stream::model::{
        Alp, BoolLogical, DictionaryType, FastPForKind, FloatLogical, IntEncoding, IntLogical,
        LengthType, LogicalEncoding, LogicalTechnique, Morton, OffsetType, PhysicalEncoding,
        RleLayout, RleMeta, StreamMeta, StreamType, ValueKind, VertexLogical,
    };
    pub use crate::decoder::{
        ColumnDecl, ColumnStorage, ColumnType, DictLayout, LayerBytes, StringLayout,
    };
    #[cfg(feature = "unstable-v2")]
    pub use crate::decoder::{GeoLayout, LayerLayout};
    pub use crate::utils::analyze::{Analyze, StatType};
}

#[cfg(all(
    not(target_family = "wasm"),
    any(
        all(test, feature = "decoding", feature = "full-encoding"),
        feature = "__private"
    )
))]
pub use crate::utils::test_helpers;

/// Private re-exports for benchmarks and integration tests. Not part of the public API.
#[cfg(all(
    not(target_family = "wasm"),
    any(
        all(test, feature = "decoding", feature = "full-encoding"),
        feature = "__private"
    )
))]
#[doc(hidden)]
pub mod __private {
    pub use crate::codecs::*;
    pub use crate::convert::*;
    pub use crate::decoder::stream::model::FastPForKind;
    pub use crate::decoder::*;
    pub use crate::errors::*;
    pub use crate::test_helpers::*;
    pub use crate::tile::*;
    pub use crate::utils::analyze::*;
    pub use crate::utils::lazy_state::*;
    pub use crate::utils::*;
}

#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub mod wasm_decoder;
