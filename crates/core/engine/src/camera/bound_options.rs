use mln_style::geo::LatLngBounds;

use crate::camera::camera::AnimationOptions;
use crate::camera::camera_limits::{BearingLimit, CameraElasticity, PitchLimit};
use crate::camera::mode::{ConstrainMode, GlobePanMode};

/// Holds options to limit where a map's camera may rest and how it moves
/// against those limits. All fields are optional; omitted fields keep their
/// current values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoundOptions {
    /// Sets the latitude and longitude bounds to which the camera is
    /// constrained.
    pub bounds: Option<LatLngBounds>,
    /// Sets how the map constrains the camera to the world or `bounds`.
    pub constrain_mode: Option<ConstrainMode>,
    /// Sets the maximum zoom level.
    pub max_zoom: Option<f64>,
    /// Sets the minimum zoom level.
    pub min_zoom: Option<f64>,
    /// Sets the maximum pitch ceiling, in degrees (fixed or zoom-curved).
    pub max_pitch: Option<PitchLimit>,
    /// Sets the minimum pitch, in degrees.
    pub min_pitch: Option<f64>,
    /// Sets the bearing constraint, in degrees.
    pub bearing: Option<BearingLimit>,
    /// Sets how pan, fling, and anchored zoom move the camera on a globe.
    pub globe_pan_mode: Option<GlobePanMode>,
    /// Sets interactive rubber-band and spring-back elasticity (pitch and
    /// bearing overscroll in degrees).
    pub elasticity: Option<CameraElasticity>,
    /// Optional animation used when moving the camera inside newly tightened
    /// limits. `None` (or a zero duration) jumps immediately.
    pub animation: Option<AnimationOptions>,
}
