//! Map settings are an atomic patch. Snapshots report the full published state.

use mln_wire::Wire;

use super::GeoBounds;
use super::camera::{Animation, Position, Quaternion, UnitBezier};
use super::view::{CameraProjection, EdgeInsets, MapView, TrueNorth, ViewNorth};
use crate::types::WireColor;

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum PaddingKeep {
    Center,
    Picture,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum ConstrainMode {
    None,
    HeightOnly,
    WidthAndHeight,
    Screen,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum GlobePanMode {
    Turntable,
    Trackball,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum CameraBounds {
    Unbounded,
    Bounded(GeoBounds),
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct PitchCurve {
    pub low_zoom: f64,
    pub high_zoom: f64,
    pub low_pitch: f64,
    pub high_pitch: f64,
    pub curve: UnitBezier,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum PitchLimit {
    Fixed(f64),
    Curve(PitchCurve),
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct BearingLock {
    pub min_zoom: f64,
    pub bearing: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum BearingLimit {
    Free,
    Locked(f64),
    LockedBelow(BearingLock),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct AxisElasticity {
    pub max_overscroll: f64,
    pub resistance: f64,
    pub response_ms: u64,
    pub damping_ratio: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct AxisDetent {
    pub spacing: f64,
    pub offset: f64,
    pub width: f64,
    pub strength: f64,
    pub snap_tolerance: f64,
    pub snap_duration_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct AxisNotch {
    pub spacing: f64,
    pub offset: f64,
    pub kind: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct Friction {
    pub half_life_ms: f64,
    pub stop_speed: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct MomentumCurve {
    pub reference_speed: f64,
    pub duration_ms: f64,
    pub duration_exponent: f64,
    pub easing: UnitBezier,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum MomentumModel {
    Friction(Friction),
    Curve(MomentumCurve),
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct AxisMomentum {
    pub model: MomentumModel,
    pub min_speed: f64,
    pub max_speed: f64,
    pub max_distance: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraElasticity {
    pub zoom: AxisElasticity,
    pub pitch: AxisElasticity,
    pub bearing: AxisElasticity,
    pub pan: AxisElasticity,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraDetents {
    pub zoom: AxisDetent,
    pub bearing: AxisDetent,
    pub pitch: AxisDetent,
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraNotches {
    pub zoom: Vec<AxisNotch>,
    pub bearing: Vec<AxisNotch>,
    pub pitch: Vec<AxisNotch>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraMomentum {
    pub pan: Option<AxisMomentum>,
    pub zoom: Option<AxisMomentum>,
    pub bearing: Option<AxisMomentum>,
    pub pitch: Option<AxisMomentum>,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct TileSettings {
    pub prefetch_zoom_delta: u32,
    pub lod_zoom_tolerance: f64,
    pub lod_zoom_shift: f64,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraSettings {
    pub bounds: CameraBounds,
    pub constrain_mode: ConstrainMode,
    pub min_zoom: f64,
    pub max_zoom: f64,
    pub min_pitch: f64,
    pub max_pitch: PitchLimit,
    pub bearing_limit: BearingLimit,
    pub globe_pan_mode: GlobePanMode,
    pub elasticity: CameraElasticity,
    pub detents: CameraDetents,
    pub notches: CameraNotches,
    pub momentum: CameraMomentum,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct FreeCamera {
    pub position: Position,
    pub orientation: Quaternion,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct TransitionSettings {
    pub easing: UnitBezier,
    pub enable_placement_transitions: bool,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct MapSnapshot {
    pub generation: u64,
    pub fully_loaded: bool,
    pub gesture_in_progress: bool,
    pub transition_in_progress: bool,
    pub event_mask: u64,
    pub latest_render_update_generation: u64,
    pub tile: TileSettings,
    pub camera_settings: CameraSettings,
    pub free_camera: FreeCamera,
    pub view: MapView,
    pub globe_rendering: bool,
    pub transitions: TransitionSettings,
    pub north_direction: TrueNorth,
    pub clear_color: WireColor,
    pub antialiasing_sample_count: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct MapSettings {
    pub padding: Option<EdgeInsets>,
    pub padding_keep: Option<PaddingKeep>,
    pub north_orientation: Option<ViewNorth>,
    pub frustum_offset: Option<EdgeInsets>,
    pub center_clamped_to_ground: Option<bool>,
    pub camera_projection: Option<CameraProjection>,
    pub prefetch_zoom_delta: Option<u32>,
    pub lod_zoom_tolerance: Option<f64>,
    pub lod_zoom_shift: Option<f64>,
    pub bounds: Option<CameraBounds>,
    pub constrain_mode: Option<ConstrainMode>,
    pub min_zoom: Option<f64>,
    pub max_zoom: Option<f64>,
    pub min_pitch: Option<f64>,
    pub max_pitch: Option<PitchLimit>,
    pub bearing_limit: Option<BearingLimit>,
    pub globe_pan_mode: Option<GlobePanMode>,
    pub elasticity: Option<CameraElasticity>,
    pub detents: Option<CameraDetents>,
    pub notches: Option<CameraNotches>,
    pub momentum: Option<CameraMomentum>,
    pub bounds_animation: Option<Animation>,
    pub event_mask: Option<u64>,
    pub transition_easing: Option<UnitBezier>,
    pub enable_placement_transitions: Option<bool>,
    pub clear_color: Option<WireColor>,
    pub antialiasing_sample_count: Option<u32>,
}
