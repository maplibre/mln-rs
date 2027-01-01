//! Coordinate conversions operate on the latest published view unless the
//! caller supplies a captured view. Positions and insets use logical pixels.

use mln_wire::Wire;

use super::LogicalExtent;
use crate::types::{WireLatLng, WireScreenPoint};

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct EdgeInsets {
    pub top: f64,
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct Focus {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct Camera {
    pub center: WireLatLng,
    pub center_altitude: f64,
    pub focus: Focus,
    pub zoom: f64,
    pub bearing: f64,
    pub pitch: f64,
    pub roll: f64,
    pub field_of_view: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum ViewNorth {
    Up,
    Right,
    Down,
    Left,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum CameraProjection {
    Perspective,
    Oblique(WireScreenPoint),
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct Viewport {
    pub padding: EdgeInsets,
    pub north_orientation: ViewNorth,
    pub frustum_offset: EdgeInsets,
    pub center_clamped_to_ground: bool,
    pub camera_projection: CameraProjection,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ProjectionDefinition {
    pub from: String,
    pub to: String,
    pub transition: f64,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct MapView {
    pub camera: Camera,
    pub extent: LogicalExtent,
    pub viewport: Viewport,
    pub projection: ProjectionDefinition,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct WorldPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ProjectedPoint {
    pub point: WireScreenPoint,
    pub camera_distance: f64,
    pub occluded: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ProjectCoordinates {
    pub view: Option<MapView>,
    pub coordinates: Vec<WireLatLng>,
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct UnprojectPixels {
    pub view: Option<MapView>,
    pub points: Vec<WireScreenPoint>,
    pub wrapped: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct UnprojectWorld {
    pub view: Option<MapView>,
    pub points: Vec<WorldPoint>,
    pub wrapped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum TrueNorth {
    Unavailable,
    Angle(f64),
    NorthPole,
    SouthPole,
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct LocationQuery {
    pub view: Option<MapView>,
    pub coordinate: Option<WireLatLng>,
    pub occluded: bool,
    pub terrain_elevation: bool,
    pub meters_per_pixel: bool,
    pub north_direction: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct LocationInfo {
    pub is_geographic: bool,
    pub occluded: Option<bool>,
    pub elevation_meters: Option<f64>,
    pub meters_per_pixel: Option<f64>,
    pub north_direction: Option<TrueNorth>,
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct HeadingQuery {
    pub view: Option<MapView>,
    pub coordinate: Option<WireLatLng>,
    pub heading_degrees: f64,
}
