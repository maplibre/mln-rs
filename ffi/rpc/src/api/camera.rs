//! Camera angles are degrees, altitude is in meters and screen coordinates
//! are logical pixels. Omitted camera fields retain their current values.

use mln_wire::Wire;

use super::GeoBounds;
use super::view::{Camera, EdgeInsets, Focus};
use crate::types::{WireLatLng, WireScreenPoint};

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraOptions {
    pub center: Option<WireLatLng>,
    pub center_altitude: Option<f64>,
    pub focus: Option<Focus>,
    pub anchor: Option<WireScreenPoint>,
    pub zoom: Option<f64>,
    pub bearing: Option<f64>,
    pub pitch: Option<f64>,
    pub roll: Option<f64>,
    pub field_of_view: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraState {
    pub generation: u64,
    pub camera: Camera,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum CameraMode {
    #[default]
    Jump,
    Ease,
    Fly,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct UnitBezier {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct Animation {
    pub duration_ms: Option<f64>,
    pub max_duration_ms: Option<f64>,
    /// Flight speed in screens per second when duration is omitted.
    pub velocity: Option<f64>,
    pub min_zoom: Option<f64>,
    pub easing: Option<UnitBezier>,
    /// Multiple transitions may share a cancellation ID.
    pub transition_id: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraUpdate {
    pub mode: CameraMode,
    pub camera: CameraOptions,
    pub animation: Animation,
    /// Requests a separate transition end notice carrying this token.
    pub end_token: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraDelta {
    pub offset: Option<WireScreenPoint>,
    pub scale: Option<f64>,
    pub bearing: Option<f64>,
    pub pitch: Option<f64>,
    pub anchor: Option<WireScreenPoint>,
    pub animation: Animation,
    pub end_token: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum FitArea {
    Bounds(GeoBounds),
    Coordinates(Vec<WireLatLng>),
    GeometryJson(super::JsonInput),
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraFit {
    pub area: FitArea,
    pub margin: Option<EdgeInsets>,
    pub focus: Option<Focus>,
    pub center: Option<WireLatLng>,
    pub bearing: Option<f64>,
    pub pitch: Option<f64>,
    pub max_zoom: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct FitCamera {
    pub fit: CameraFit,
    pub mode: CameraMode,
    pub animation: Animation,
    pub end_token: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct Position {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct Quaternion {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct FreeCameraOptions {
    pub position: Option<Position>,
    pub orientation: Option<Quaternion>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum TransitionOutcome {
    Completed,
    Cancelled,
    Replaced,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct TransitionEnd {
    pub map: super::MapHandle,
    pub token: u64,
    pub outcome: TransitionOutcome,
    pub generation: u64,
}
