//! Host-provided tile source types, requests and responses.

use mln_wire::Wire;

use super::GeoBounds;
use crate::types::WireCanonicalTileId;

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct GeometryOptions {
    pub buffer: Option<u32>,
    pub tolerance: Option<f64>,
    pub clip: Option<bool>,
    pub wrap: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum DemEncoding {
    Mapbox,
    Terrarium,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum TileSourceKind {
    Geometry(GeometryOptions),
    Raster,
    RasterDem(DemEncoding),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum TileScheme {
    Xyz,
    Tms,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct TileSource {
    /// Host-chosen identifier, unique on this mailbox until `TileSourceReleased`.
    pub subscription: u64,
    pub name: String,
    pub kind: TileSourceKind,
    pub min_zoom: Option<f64>,
    pub max_zoom: Option<f64>,
    pub tile_size: Option<u32>,
    pub scheme: Option<TileScheme>,
    pub bounds: Option<GeoBounds>,
    pub attribution: Option<String>,
    pub fetches_optional: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum TileNecessity {
    Required,
    Optional,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CrsPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CrsBounds {
    pub min: CrsPoint,
    pub max: CrsPoint,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct SourceTile {
    pub subscription: u64,
    pub source_id: String,
    #[wire(describe = crate::schema::Json)]
    pub options_json: String,
    pub tile_id: WireCanonicalTileId,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct TileFetch {
    pub tile: SourceTile,
    pub necessity: TileNecessity,
    pub projection_name: String,
    pub tile_bounds: CrsBounds,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct TileRelease {
    /// Identifies the original fetch even after that request has been answered.
    pub request: u64,
    pub tile: SourceTile,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct TileError {
    pub message: String,
    pub retrying: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum TileOutcome {
    GeoJson,
    Mvt,
    Mlt,
    EncodedImage,
    Empty,
    Missing,
    Fail(TileError),
    GeoJsonWire,
}

/// GeoJSON, vector and image data travel in the bulk payload.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct TileAnswer {
    pub outcome: TileOutcome,
    pub modified_unix_ms: Option<i64>,
    pub expires_unix_ms: Option<i64>,
}
