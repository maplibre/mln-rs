//! Geographic and style values used on both sides of the renderer.

use mln_wire::Wire;

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct WireColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct WireVec2 {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct WireLatLng {
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct WireScreenPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Wire)]
#[wire(schema = crate::schema)]
pub struct WireCanonicalTileId {
    pub z: u32,
    pub x: u32,
    pub y: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Wire)]
#[wire(schema = crate::schema)]
pub struct WireTileId {
    pub overscaled_z: u32,
    pub wrap: i32,
    pub canonical_z: u32,
    pub canonical_x: u32,
    pub canonical_y: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum WireFeatureType {
    Unknown,
    Point,
    LineString,
    Polygon,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum WireFeatureId {
    U64(u64),
    I64(i64),
    String(String),
    F64(f64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum WireMapMode {
    #[default]
    Continuous,
    Static,
    Tile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum ExpressionKind {
    Value,
    Number,
    String,
    Boolean,
    Color,
    Object,
    Formatted,
    Image,
    Padding,
    VariableAnchorOffsetCollection,
    Null,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct ExpressionType {
    pub kind: ExpressionKind,
    /// For arrays, kind describes each item and count zero allows any length.
    pub array: bool,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ExpressionCamera {
    pub zoom: f64,
    pub bearing: f64,
    pub pitch: f64,
    pub roll: f64,
    pub field_of_view: f64,
    pub center: WireLatLng,
    pub center_altitude: f64,
    pub viewport_width: f64,
    pub viewport_height: f64,
    pub meters_per_pixel: f64,
    pub is_globe: bool,
}
