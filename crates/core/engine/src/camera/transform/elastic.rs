//! Interactive elastic rubber-band overscroll, spring-back on release, and
//! velocity-preserving momentum wall-cushioning for pan/bounds, zoom, pitch,
//! and locked bearing limits.
//!
//! Overscroll is derived directly from the live camera pose relative to
//! resting limits rather than mirrored in shadow pull state: because
//! [`rubber_band`] is strictly invertible via [`rubber_band_inv`], each gesture
//! step reconstructs the unresisted position from the live pose, adds its
//! delta, and re-applies wall resistance. Only the raw screen anchor is
//! remembered across catch/cancel transitions.

use std::f64::consts::PI;
use std::time::Duration;

use mln_style::geo::{LatLng, WrapMode};
use mln_style::geometry::Point;
use mln_style::time::Instant;

use super::gesture::GestureSerial;
use super::transition::{FrameFn, LimitSettle, TransitionSpec};
use super::{BEARING, CENTER, PITCH, Transform, ZOOM};
use crate::camera::constants::{MAX_ZOOM, PITCH_MIN};
use crate::camera::vertical_perspective_projection::VerticalPerspectiveProjection;
use crate::camera::view::center_offset;
use crate::camera::{
    AnchoredMomentum, AnimationOptions, CameraMomentum, CameraOptions, Spring, TransformState, rubber_band,
    rubber_band_inv, zoom_scale,
};
use crate::geo::{ScreenCoordinate, world_size};
use crate::map::events::{CameraChangeSource, CameraParts};

/// Maximum pitch allowed during interactive elastic overscroll, strictly below
/// `view.rs`'s `89.25°` horizon cap.
pub(crate) const MAX_ELASTIC_PITCH: f64 = 88.0 * PI / 180.0;

/// Settling thresholds for elastic zoom springs (zoom levels and zoom/sec).
const ZOOM_POS_EPS: f64 = 1e-3;
const ZOOM_VEL_EPS: f64 = 1e-2;

/// Settling thresholds for elastic angular springs (radians and rad/sec).
const ANGLE_POS_EPS: f64 = 0.05 * PI / 180.0;
const ANGLE_VEL_EPS: f64 = 0.5 * PI / 180.0;

/// Settling thresholds for elastic 2D pan springs (logical pixels and px/sec).
const PAN_POS_EPS: f64 = 0.5;
const PAN_VEL_EPS: f64 = 20.0;

/// Parameters for one axis of an analytical spring-back transition.
#[derive(Clone, Copy, Debug)]
pub(super) struct AxisSpringPlan {
    /// Resting limit value (zoom level, pitch radians, bearing degrees, world
    /// pixels, or globe degrees).
    pub(super) rest: f64,
    /// Initial displacement from `rest` in the same units as `rest`.
    pub(super) x0: f64,
    /// Initial velocity in units/sec.
    pub(super) v0: f64,
    /// Physical lower safety bound in the same units as `rest`.
    pub(super) phys_min: f64,
    /// Physical upper safety bound in the same units as `rest`.
    pub(super) phys_max: f64,
    pub(super) spring: Spring,
    pub(super) duration: Duration,
}

impl AxisSpringPlan {
    fn fixed(value: f64) -> Self {
        Self {
            rest: value,
            x0: 0.0,
            v0: 0.0,
            phys_min: f64::NEG_INFINITY,
            phys_max: f64::INFINITY,
            spring: Spring::DEFAULT,
            duration: Duration::ZERO,
        }
    }

    fn sample(&self, elapsed_secs: f64, finished: bool) -> f64 {
        if finished || self.duration.is_zero() || elapsed_secs >= self.duration.as_secs_f64() {
            return self.rest;
        }
        let (disp, _) = self.spring.sample(self.x0, self.v0, elapsed_secs);
        mln_style::math::clamp_f64(self.rest + disp, self.phys_min, self.phys_max)
    }
}

/// 2D pan/bounds spring-back plan on either a flat/registered projection (world
/// pixels at `rest_scale`) or the globe (unwrapped longitude and latitude in
/// degrees).
#[derive(Clone, Copy, Debug)]
pub(super) enum PanSpringPlan {
    Flat {
        rest_scale: f64,
        x: AxisSpringPlan,
        y: AxisSpringPlan,
    },
    Globe {
        lon: AxisSpringPlan,
        lat: AxisSpringPlan,
        /// Optional `(base_lat, base_zoom)` used to keep apparent globe size
        /// constant while latitude springs back when zoom is not independently
        /// springing.
        apparent_zoom: Option<(f64, f64)>,
    },
}

impl PanSpringPlan {
    fn duration(&self) -> Duration {
        match self {
            Self::Flat { x, y, .. } => x.duration.max(y.duration),
            Self::Globe { lon, lat, .. } => lon.duration.max(lat.duration),
        }
    }

    fn sample(&self, state: &TransformState, elapsed_secs: f64, finished: bool) -> (LatLng, Option<f64>) {
        match *self {
            Self::Flat { rest_scale, x, y } => {
                let sx = x.sample(elapsed_secs, finished);
                let sy = y.sample(elapsed_secs, finished);
                let center =
                    state.view().world().unproject_from_center(&Point::new(-sx, -sy), rest_scale, WrapMode::Unwrapped);
                (center, None)
            }
            Self::Globe { lon, lat, apparent_zoom } => {
                let s_lon = lon.sample(elapsed_secs, finished);
                let s_lat = lat.sample(elapsed_secs, finished);
                let center = LatLng::saturating(s_lat, s_lon, WrapMode::Unwrapped);
                let zoom = apparent_zoom.map(|(base_lat, base_zoom)| {
                    let adjusted = base_zoom + VerticalPerspectiveProjection::zoom_adjustment(base_lat, s_lat);
                    let min_z = state.resting_min_zoom_at_latitude(s_lat);
                    let max_z = state.limits().max_zoom;
                    mln_style::math::clamp_f64(adjusted, min_z, max_z)
                });
                (center, zoom)
            }
        }
    }

    fn rest_pose(&self, state: &TransformState) -> (LatLng, Option<f64>) {
        self.sample(state, 0.0, true)
    }
}

/// Combined spring-back plan for one or more overscrolled axes.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ElasticSpringPlan {
    pub(super) pan: Option<PanSpringPlan>,
    pub(super) zoom: Option<AxisSpringPlan>,
    pub(super) pitch: Option<AxisSpringPlan>,
    pub(super) bearing: Option<AxisSpringPlan>,
    pub(super) anchor: Option<ScreenCoordinate>,
}

impl ElasticSpringPlan {
    pub(super) fn is_empty(&self) -> bool {
        self.pan.is_none() && self.zoom.is_none() && self.pitch.is_none() && self.bearing.is_none()
    }

    pub(super) fn duration(&self) -> Duration {
        let mut d = Duration::ZERO;
        if let Some(pan) = &self.pan {
            d = d.max(pan.duration());
        }
        if let Some(z) = &self.zoom {
            d = d.max(z.duration);
        }
        if let Some(p) = &self.pitch {
            d = d.max(p.duration);
        }
        if let Some(b) = &self.bearing {
            d = d.max(b.duration);
        }
        d
    }

    pub(super) fn parts(&self) -> CameraParts {
        CameraParts {
            pan: self.pan.is_some(),
            zoom: self.zoom.is_some(),
            pitch: self.pitch.is_some(),
            bearing: self.bearing.is_some(),
        }
    }
}

/// A momentum wall-hit spring queued during `advance_momentum` and started
/// cleanly once momentum write-back completes in `update_transitions`.
#[derive(Clone, Copy, Debug)]
pub(super) struct PendingWallBounce {
    pub(super) plan: ElasticSpringPlan,
    pub(super) gesture: Option<GestureSerial>,
}

/// Resting range, asymmetric overscroll caps, and initial slope for a 1D
/// elastic axis.
#[derive(Clone, Copy, Debug)]
pub(super) struct ElasticAxisBounds {
    pub(super) rest_min: f64,
    pub(super) rest_max: f64,
    pub(super) d_low: f64,
    pub(super) d_high: f64,
    pub(super) resistance: f64,
}

/// Applies one interactive delta to a 1D axis with invertible rubber-band
/// resistance past `[rest_min, rest_max]`, bounded asymptotically by
/// `d_low` below `rest_min` and `d_high` above `rest_max`.
///
/// Reconstructs the unresisted position from `current` via [`rubber_band_inv`],
/// so mid-bounce catches, terrain caps, and dynamic resting-limit shifts
/// resume continuously with zero stored pull state.
pub(super) fn step_elastic_axis(current: f64, delta: f64, bounds: ElasticAxisBounds) -> f64 {
    let ElasticAxisBounds { rest_min, rest_max, d_low, d_high, resistance } = bounds;
    let rest_min = rest_min.min(rest_max);
    let d_low = d_low.max(0.0);
    let d_high = d_high.max(0.0);
    let c = resistance.clamp(0.0, 1.0);

    let raw_current = if current > rest_max + 1e-12 {
        if d_high > 0.0 && c > 0.0 { rest_max + rubber_band_inv(current - rest_max, d_high, c) } else { rest_max }
    } else if current < rest_min - 1e-12 {
        if d_low > 0.0 && c > 0.0 { rest_min + rubber_band_inv(current - rest_min, d_low, c) } else { rest_min }
    } else {
        current
    };

    let raw_next = raw_current + delta;
    if raw_next > rest_max {
        if d_high > 0.0 && c > 0.0 { rest_max + rubber_band(raw_next - rest_max, d_high, c) } else { rest_max }
    } else if raw_next < rest_min {
        if d_low > 0.0 && c > 0.0 { rest_min + rubber_band(raw_next - rest_min, d_low, c) } else { rest_min }
    } else {
        raw_next
    }
}

/// Caps spring entry velocity `v0` so that the spring excursion starting from
/// `(x0, v0)` stays inside `max_excursion` on the overscroll side.
fn cap_spring_velocity(x0: f64, v0: f64, spring: Spring, max_excursion: f64) -> f64 {
    if !v0.is_finite() || v0 == 0.0 || max_excursion <= 0.0 {
        return 0.0;
    }
    if x0 == 0.0 {
        let peak = spring.peak_excursion_from_velocity(v0);
        if peak > max_excursion && peak > 0.0 { v0 * (max_excursion / peak) } else { v0 }
    } else if x0.signum() == v0.signum() {
        // Released while still moving outward into overscroll: cap outward
        // velocity so the extra travel fits in the remaining margin.
        let remaining = (max_excursion - x0.abs()).max(0.0);
        if remaining <= 0.0 {
            return 0.0;
        }
        let extra = spring.peak_excursion_from_velocity(v0);
        if extra > remaining && extra > 0.0 { v0 * (remaining / extra) } else { v0 }
    } else {
        v0
    }
}

/// Scales raw finger release velocity `v_raw` by the rubber-band derivative
/// `c * (1 - |u0| / d)^2` at current overscroll `u0`.
fn displayed_release_velocity(v_raw: f64, u0: f64, d: f64, resistance: f64) -> f64 {
    if !v_raw.is_finite() || v_raw == 0.0 || d <= 0.0 || resistance <= 0.0 {
        return 0.0;
    }
    let ratio = (1.0 - (u0.abs() / d)).clamp(0.0, 1.0);
    v_raw * resistance.min(1.0) * ratio * ratio
}

/// Converts a screen-space pan velocity (logical px/s, x right, y down) into
/// world-pixel center velocity (`ViewParams::x` increases west, `ViewParams::y`
/// increases north) given the view's CCW rotation `angle` (radians).
fn screen_velocity_to_world_px(angle: f64, velocity: ScreenCoordinate) -> (f64, f64) {
    let (sin, cos) = angle.sin_cos();
    let vx_world = velocity.x * cos + velocity.y * sin;
    let vy_world = -velocity.x * sin + velocity.y * cos;
    (vx_world, vy_world)
}

/// Degrees of latitude per logical screen pixel on the globe at `(zoom, latitude)`.
fn globe_degrees_per_pixel(zoom: f64, latitude: f64) -> f64 {
    let radius_px = VerticalPerspectiveProjection::globe_radius_pixels(world_size(zoom_scale(zoom)), latitude);
    if !radius_px.is_finite() || radius_px <= 1e-6 { 0.0 } else { (180.0 / PI) / radius_px }
}

/// Degrees of longitude per logical screen pixel on the globe at `(zoom, latitude)`.
fn globe_lon_degrees_per_pixel(zoom: f64, latitude: f64) -> f64 {
    let lat_deg_per_px = globe_degrees_per_pixel(zoom, latitude);
    lat_deg_per_px / mln_style::math::deg2rad(latitude).cos().max(0.05)
}

/// Resting bounds, physical bounds, and effective overscroll caps for one 1D
/// spatial pan axis.
#[derive(Clone, Copy, Debug)]
pub(super) struct ElasticPanRange {
    rest_min: f64,
    rest_max: f64,
    phys_min: f64,
    phys_max: f64,
    d_low: f64,
    d_high: f64,
}

impl ElasticPanRange {
    fn from_spatial(b: crate::camera::transform_state::SpatialAxisBounds, max_over: f64) -> Self {
        let d_low = (b.rest_min - b.phys_min).max(0.0).min(max_over);
        let d_high = (b.phys_max - b.rest_max).max(0.0).min(max_over);
        Self { rest_min: b.rest_min, rest_max: b.rest_max, phys_min: b.phys_min, phys_max: b.phys_max, d_low, d_high }
    }
}

/// Builds a smooth velocity-continuous coast on a non-overscrolled orthogonal
/// axis during a 2D pan spring or wall bounce. Uses a critically damped spring
/// with `x0 = -v0 / ω₀`, producing monotonic exponential deceleration
/// `pos(t) = cur + (v0 / ω₀)(1 - e^{-ω₀ t})` with exact C¹ velocity continuity
/// and zero overshoot. If the axis is bounded and the coast would cross a
/// resting wall, clamps `rest` to the wall and caps velocity within the elastic
/// margin so corner hits cushion smoothly.
fn coast_axis_plan(
    cur: f64,
    v0: f64,
    bounds: Option<ElasticPanRange>,
    spring: Spring,
    pos_eps: f64,
    vel_eps: f64,
) -> AxisSpringPlan {
    if !v0.is_finite() || v0.abs() <= vel_eps {
        return AxisSpringPlan::fixed(cur);
    }
    let coast_spring = Spring { response: spring.response, damping_ratio: 1.0 };
    let w0 = coast_spring.angular_frequency();
    if w0 <= 0.0 {
        return AxisSpringPlan::fixed(cur);
    }
    let natural_rest = cur + v0 / w0;
    let (rest, v_eff, phys_min, phys_max) = match bounds {
        Some(b) => {
            if natural_rest > b.rest_max {
                let d_side = b.d_high * 0.9;
                let clamped_v = if d_side > 0.0 {
                    cap_spring_velocity(0.0, v0, coast_spring, d_side)
                } else {
                    v0.min((b.rest_max - cur).max(0.0) * w0)
                };
                (b.rest_max, clamped_v, b.phys_min, b.phys_max)
            } else if natural_rest < b.rest_min {
                let d_side = b.d_low * 0.9;
                let clamped_v = if d_side > 0.0 {
                    cap_spring_velocity(0.0, v0, coast_spring, d_side)
                } else {
                    v0.max(-((cur - b.rest_min).max(0.0) * w0))
                };
                (b.rest_min, clamped_v, b.phys_min, b.phys_max)
            } else {
                (natural_rest, v0, b.phys_min, b.phys_max)
            }
        }
        None => (natural_rest, v0, f64::NEG_INFINITY, f64::INFINITY),
    };
    let x0 = cur - rest;
    let duration = coast_spring.settling_duration(x0, v_eff, pos_eps, vel_eps);
    AxisSpringPlan { rest, x0, v0: v_eff, phys_min, phys_max, spring: coast_spring, duration }
}

impl Transform {
    /// Resting and physical 2D pan bounds `(x_bounds, y_bounds)` in world
    /// pixels at `scale`.
    pub(super) fn elastic_pan_bounds_flat(&self, scale: f64) -> (Option<ElasticPanRange>, Option<ElasticPanRange>) {
        let cfg = self.state.limits().elasticity.pan;
        let max_over = if cfg.is_enabled() { cfg.max_overscroll } else { 0.0 };
        let (x_raw, y_raw) = self.state.flat_center_bounds_at_scale(scale);
        (
            x_raw.map(|b| ElasticPanRange::from_spatial(b, max_over)),
            y_raw.map(|b| ElasticPanRange::from_spatial(b, max_over)),
        )
    }

    /// Resting and physical 2D center bounds `(lon_bounds, lat_bounds)` in
    /// degrees on the globe at `(zoom, latitude)`.
    pub(super) fn elastic_pan_bounds_globe(
        &self,
        zoom: f64,
        latitude: f64,
    ) -> (Option<ElasticPanRange>, Option<ElasticPanRange>) {
        let cfg = self.state.limits().elasticity.pan;
        let lat_max_over =
            if cfg.is_enabled() { cfg.max_overscroll * globe_degrees_per_pixel(zoom, latitude) } else { 0.0 };
        let lon_max_over =
            if cfg.is_enabled() { cfg.max_overscroll * globe_lon_degrees_per_pixel(zoom, latitude) } else { 0.0 };
        let (lon_raw, lat_raw) = self.state.globe_center_bounds_at(zoom, latitude);
        (
            lon_raw.map(|b| ElasticPanRange::from_spatial(b, lon_max_over)),
            lat_raw.map(|b| ElasticPanRange::from_spatial(b, lat_max_over)),
        )
    }

    /// Whether the camera center is currently outside its resting 2D pan/bounds
    /// box with pan elasticity enabled.
    #[must_use]
    pub(super) fn has_pan_overscroll(&self) -> bool {
        if !self.state.limits().elasticity.pan.is_enabled() {
            return false;
        }
        if self.view().is_globe() {
            let center = self.view().center(WrapMode::Unwrapped);
            let (lon_bounds, lat_bounds) = self.elastic_pan_bounds_globe(self.view().zoom(), center.latitude());
            let lon_over = lon_bounds
                .is_some_and(|b| center.longitude() < b.rest_min - 1e-6 || center.longitude() > b.rest_max + 1e-6);
            let lat_over = lat_bounds
                .is_some_and(|b| center.latitude() < b.rest_min - 1e-6 || center.latitude() > b.rest_max + 1e-6);
            return lon_over || lat_over;
        }
        let scale = self.view().scale();
        let (x_bounds, y_bounds) = self.elastic_pan_bounds_flat(scale);
        let x = self.view().x();
        let y = self.view().y();
        let x_over = x_bounds.is_some_and(|b| x < b.rest_min - 1e-4 || x > b.rest_max + 1e-4);
        let y_over = y_bounds.is_some_and(|b| y < b.rest_min - 1e-4 || y > b.rest_max + 1e-4);
        x_over || y_over
    }

    /// Maps an unresisted flat-map pan destination `raw_center` through 2D
    /// rubber-band elasticity on any constrained world-pixel axes.
    pub(super) fn elastic_step_pan_flat(&self, raw_center: LatLng) -> LatLng {
        let cfg = self.state.limits().elasticity.pan;
        if !cfg.is_enabled() {
            return raw_center;
        }
        let scale = self.view().scale();
        let world = self.view().world();
        let Some((raw_x, raw_y)) = center_offset(world, &raw_center, scale) else {
            return raw_center;
        };
        let cur_x = self.view().x();
        let cur_y = self.view().y();
        let dx = raw_x - cur_x;
        let dy = raw_y - cur_y;
        let (x_bounds, y_bounds) = self.elastic_pan_bounds_flat(scale);
        let next_x = match x_bounds {
            Some(b) => step_elastic_axis(
                cur_x,
                dx,
                ElasticAxisBounds {
                    rest_min: b.rest_min,
                    rest_max: b.rest_max,
                    d_low: b.d_low,
                    d_high: b.d_high,
                    resistance: cfg.resistance,
                },
            ),
            None => raw_x,
        };
        let next_y = match y_bounds {
            Some(b) => step_elastic_axis(
                cur_y,
                dy,
                ElasticAxisBounds {
                    rest_min: b.rest_min,
                    rest_max: b.rest_max,
                    d_low: b.d_low,
                    d_high: b.d_high,
                    resistance: cfg.resistance,
                },
            ),
            None => raw_y,
        };
        world.unproject_from_center(&Point::new(-next_x, -next_y), scale, WrapMode::Unwrapped)
    }

    /// Maps an unresisted globe pan destination `raw_center` through 2D
    /// rubber-band elasticity on longitude bounds and latitude (bounds / poles).
    pub(super) fn elastic_step_pan_globe(&self, raw_center: LatLng, zoom: f64) -> LatLng {
        let cfg = self.state.limits().elasticity.pan;
        if !cfg.is_enabled() {
            return self.state.constrained_center(&raw_center, zoom);
        }
        let cur = self.view().center(WrapMode::Unwrapped);
        let d_lon = mln_style::math::wrap(raw_center.longitude() - cur.longitude(), -180.0, 180.0);
        let d_lat = raw_center.latitude() - cur.latitude();
        let (lon_bounds, lat_bounds) = self.elastic_pan_bounds_globe(zoom, cur.latitude());
        let next_lon = match lon_bounds {
            Some(b) => step_elastic_axis(
                cur.longitude(),
                d_lon,
                ElasticAxisBounds {
                    rest_min: b.rest_min,
                    rest_max: b.rest_max,
                    d_low: b.d_low,
                    d_high: b.d_high,
                    resistance: cfg.resistance,
                },
            ),
            None => cur.longitude() + d_lon,
        };
        let next_lat = match lat_bounds {
            Some(b) => step_elastic_axis(
                cur.latitude(),
                d_lat,
                ElasticAxisBounds {
                    rest_min: b.rest_min,
                    rest_max: b.rest_max,
                    d_low: b.d_low,
                    d_high: b.d_high,
                    resistance: cfg.resistance,
                },
            ),
            None => raw_center.latitude(),
        };
        LatLng::saturating(next_lat, next_lon, WrapMode::Unwrapped)
    }

    /// Resting and physical zoom bounds plus effective elastic overscroll caps
    /// `(rest_min, rest_max, phys_min, phys_max, d_low, d_high)`.
    pub(super) fn elastic_zoom_bounds(&self, latitude: f64) -> (f64, f64, f64, f64, f64, f64) {
        let cfg = self.state.limits().elasticity.zoom;
        let rest_max = self.state.limits().max_zoom;
        let rest_min = self.state.resting_min_zoom_at_latitude(latitude).min(rest_max);
        let phys_min = self.state.physical_min_zoom_at_latitude(latitude).min(rest_min);
        let phys_max = MAX_ZOOM.max(rest_max);
        let d_low = if cfg.is_enabled() { (rest_min - phys_min).max(0.0).min(cfg.max_overscroll) } else { 0.0 };
        let d_high = if cfg.is_enabled() { (phys_max - rest_max).max(0.0).min(cfg.max_overscroll) } else { 0.0 };
        (rest_min, rest_max, phys_min, phys_max, d_low, d_high)
    }

    /// Resting and physical pitch bounds (radians) plus effective elastic caps
    /// `(rest_min, rest_max, phys_min, phys_max, d_low, d_high)`.
    pub(super) fn elastic_pitch_bounds(&self, zoom: f64, latitude: f64, globe: bool) -> (f64, f64, f64, f64, f64, f64) {
        let cfg = self.state.limits().elasticity.pitch;
        let max_over_rad = cfg.max_overscroll_rad();
        let rest_max = self.state.max_pitch_at(zoom, latitude, globe);
        let rest_min = self.state.limits().min_pitch.min(rest_max);
        let phys_min = PITCH_MIN.min(rest_min);
        let phys_max = MAX_ELASTIC_PITCH.max(rest_max);
        let d_low = if cfg.is_enabled() { (rest_min - phys_min).max(0.0).min(max_over_rad) } else { 0.0 };
        let d_high = if cfg.is_enabled() { (phys_max - rest_max).max(0.0).min(max_over_rad) } else { 0.0 };
        (rest_min, rest_max, phys_min, phys_max, d_low, d_high)
    }

    /// Whether zoom is currently outside its resting range with zoom elasticity
    /// enabled.
    #[must_use]
    pub(super) fn has_zoom_overscroll(&self) -> bool {
        if !self.state.limits().elasticity.zoom.is_enabled() {
            return false;
        }
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let zoom = self.view().zoom();
        let (rest_min, rest_max, ..) = self.elastic_zoom_bounds(lat);
        zoom > rest_max + 1e-9 || zoom < rest_min - 1e-9
    }

    /// Whether pitch is currently outside its resting range with pitch
    /// elasticity enabled.
    #[must_use]
    pub(super) fn has_pitch_overscroll(&self) -> bool {
        if !self.state.limits().elasticity.pitch.is_enabled() {
            return false;
        }
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let zoom = self.view().zoom();
        let globe = self.view().is_globe();
        let (rest_min, rest_max, ..) = self.elastic_pitch_bounds(zoom, lat, globe);
        let pitch = self.view().pitch();
        pitch > rest_max + 1e-9 || pitch < rest_min - 1e-9
    }

    /// Whether locked bearing is currently inside its elastic overscroll band
    /// (and not being driven by a bearing-return ease).
    #[must_use]
    pub(super) fn has_bearing_overscroll(&self) -> bool {
        let cfg = self.state.limits().elasticity.bearing;
        if !self.bearing_locked || !cfg.is_enabled() || self.has_bearing_return_transition() {
            return false;
        }
        let Some(locked_deg) = self.state.limits().bearing.locked_bearing() else {
            return false;
        };
        let current_deg = -mln_style::math::rad2deg(self.view().angle());
        let offset_rad = mln_style::math::deg2rad(mln_style::math::wrap(current_deg - locked_deg, -180.0, 180.0));
        let max_over_rad = cfg.max_overscroll_rad();
        offset_rad.abs() > 1e-6 && offset_rad.abs() < max_over_rad
    }

    /// Maps a raw interactive zoom delta (`scale.log2()`) through zoom
    /// rubber-band elasticity.
    pub(super) fn elastic_step_zoom(&self, zoom_delta: f64) -> f64 {
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let (rest_min, rest_max, _, _, d_low, d_high) = self.elastic_zoom_bounds(lat);
        let resistance = self.state.limits().elasticity.zoom.resistance;
        step_elastic_axis(
            self.view().zoom(),
            zoom_delta,
            ElasticAxisBounds { rest_min, rest_max, d_low, d_high, resistance },
        )
    }

    /// Maps a raw interactive pitch delta (degrees) through pitch rubber-band
    /// elasticity evaluated at `resolved_zoom`, returning the target pitch in
    /// degrees.
    pub(super) fn elastic_step_pitch(&self, pitch_delta_deg: f64, resolved_zoom: f64) -> f64 {
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let globe = self.is_globe_at_zoom(resolved_zoom);
        let (rest_min, rest_max, _, _, d_low, d_high) = self.elastic_pitch_bounds(resolved_zoom, lat, globe);
        let resistance = self.state.limits().elasticity.pitch.resistance;
        let next_rad = step_elastic_axis(
            self.view().pitch(),
            mln_style::math::deg2rad(pitch_delta_deg),
            ElasticAxisBounds { rest_min, rest_max, d_low, d_high, resistance },
        );
        mln_style::math::rad2deg(next_rad)
    }

    /// Maps a raw interactive bearing delta (degrees) against a locked bearing
    /// through bearing rubber-band elasticity, returning the target bearing in
    /// degrees, or `None` if bearing is outside the elastic band (e.g. still
    /// returning from an unlocked zoom).
    pub(super) fn elastic_step_bearing(&self, bearing_delta_deg: f64, locked_deg: f64) -> Option<f64> {
        let cfg = self.state.limits().elasticity.bearing;
        if !cfg.is_enabled() {
            return None;
        }
        let current_deg = -mln_style::math::rad2deg(self.view().angle());
        let offset_rad = mln_style::math::deg2rad(mln_style::math::wrap(current_deg - locked_deg, -180.0, 180.0));
        let max_over_rad = cfg.max_overscroll_rad();
        // If the camera is far from the locked bearing (for instance mid-return
        // after zooming down from an unlocked zoom), leave it to the bearing
        // return ease rather than snapping into the elastic band.
        if offset_rad.abs() >= max_over_rad {
            return None;
        }
        let next_offset_rad = step_elastic_axis(
            offset_rad,
            mln_style::math::deg2rad(bearing_delta_deg),
            ElasticAxisBounds {
                rest_min: 0.0,
                rest_max: 0.0,
                d_low: max_over_rad,
                d_high: max_over_rad,
                resistance: cfg.resistance,
            },
        );
        Some(locked_deg + mln_style::math::rad2deg(next_offset_rad))
    }

    /// Inspects the camera on gesture release (`End` / `Cancel`) and builds an
    /// [`ElasticSpringPlan`] for any axis currently overscrolled past its
    /// resting limit.
    ///
    /// For any overscrolled axis, transfers its release velocity (scaled by the
    /// rubber-band slope) from `momentum` into the spring and suppresses
    /// friction glide/snap on that axis so momentum does not fight the spring.
    pub(super) fn elastic_release_plan(
        &self,
        mut momentum: Option<&mut CameraMomentum>,
        cancel: bool,
    ) -> ElasticSpringPlan {
        let elasticity = self.state.limits().elasticity;
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let zoom = self.view().zoom();

        let mut plan = ElasticSpringPlan::default();

        // Zoom overscroll
        let (z_min, z_max, z_phys_min, z_phys_max, z_d_low, z_d_high) = self.elastic_zoom_bounds(lat);
        let z_over = if zoom > z_max + 1e-9 {
            Some((z_max, zoom - z_max, z_d_high))
        } else if zoom < z_min - 1e-9 {
            Some((z_min, zoom - z_min, z_d_low))
        } else {
            None
        };
        if let Some((rest, x0, d_side)) = z_over {
            let v_raw = if cancel {
                0.0
            } else {
                momentum.as_deref().and_then(|m| m.zoom.glide.as_ref()).map_or(0.0, |g| g.velocity)
            };
            let spring = elasticity.zoom.spring();
            let v0 = cap_spring_velocity(
                x0,
                displayed_release_velocity(v_raw, x0, d_side, elasticity.zoom.resistance),
                spring,
                d_side * 0.98,
            );
            let duration = spring.settling_duration(x0, v0, ZOOM_POS_EPS, ZOOM_VEL_EPS);
            let zoom_anchor = momentum.as_deref().and_then(|m| m.zoom.anchor).or(self.elastic_anchor);
            if let Some(m) = momentum.as_deref_mut() {
                m.zoom = AnchoredMomentum::default();
            }
            plan.zoom =
                Some(AxisSpringPlan { rest, x0, v0, phys_min: z_phys_min, phys_max: z_phys_max, spring, duration });
            plan.anchor = plan.anchor.or(zoom_anchor);
        }

        // Pan/bounds overscroll (evaluated at `rest_zoom` so simultaneous zoom
        // and pan springs land in a mutually legal resting pose).
        let rest_zoom = plan.zoom.map_or(zoom, |z| z.rest);
        let rest_globe = self.is_globe_at_zoom(rest_zoom);
        if elasticity.pan.is_enabled() {
            let pan_cfg = elasticity.pan;
            let pan_spring = pan_cfg.spring();
            let v_screen = if cancel {
                ScreenCoordinate::new(0.0, 0.0)
            } else {
                momentum.as_deref().and_then(|m| m.pan.as_ref()).map_or(ScreenCoordinate::new(0.0, 0.0), |g| g.velocity)
            };
            let (vx_world, vy_world) = screen_velocity_to_world_px(self.view().angle(), v_screen);
            if rest_globe {
                let cur = self.view().center(WrapMode::Unwrapped);
                let (lon_bounds, lat_bounds) = self.elastic_pan_bounds_globe(rest_zoom, cur.latitude());
                let lon_deg_per_px = globe_lon_degrees_per_pixel(rest_zoom, cur.latitude());
                let lat_deg_per_px = globe_degrees_per_pixel(rest_zoom, cur.latitude());
                let lon_pos_eps = (PAN_POS_EPS * lon_deg_per_px).max(1e-6);
                let lon_vel_eps = (PAN_VEL_EPS * lon_deg_per_px).max(1e-5);
                let lat_pos_eps = (PAN_POS_EPS * lat_deg_per_px).max(1e-6);
                let lat_vel_eps = (PAN_VEL_EPS * lat_deg_per_px).max(1e-5);

                let lon_over = lon_bounds.and_then(|b| {
                    if cur.longitude() > b.rest_max + 1e-6 {
                        Some((b.rest_max, cur.longitude() - b.rest_max, b.phys_min, b.phys_max, b.d_high))
                    } else if cur.longitude() < b.rest_min - 1e-6 {
                        Some((b.rest_min, cur.longitude() - b.rest_min, b.phys_min, b.phys_max, b.d_low))
                    } else {
                        None
                    }
                });
                let lat_over = lat_bounds.and_then(|b| {
                    if cur.latitude() > b.rest_max + 1e-6 {
                        Some((b.rest_max, cur.latitude() - b.rest_max, b.phys_min, b.phys_max, b.d_high))
                    } else if cur.latitude() < b.rest_min - 1e-6 {
                        Some((b.rest_min, cur.latitude() - b.rest_min, b.phys_min, b.phys_max, b.d_low))
                    } else {
                        None
                    }
                });
                if lon_over.is_some() || lat_over.is_some() {
                    let v_lon_raw = -vx_world * lon_deg_per_px;
                    let v_lat_raw = vy_world * lat_deg_per_px;
                    let lon = match lon_over {
                        Some((rest, x0, phys_min, phys_max, d_side)) => {
                            let v0 = cap_spring_velocity(
                                x0,
                                displayed_release_velocity(v_lon_raw, x0, d_side, pan_cfg.resistance),
                                pan_spring,
                                d_side * 0.98,
                            );
                            let duration = pan_spring.settling_duration(x0, v0, lon_pos_eps, lon_vel_eps);
                            AxisSpringPlan { rest, x0, v0, phys_min, phys_max, spring: pan_spring, duration }
                        }
                        None => coast_axis_plan(
                            cur.longitude(),
                            v_lon_raw,
                            lon_bounds,
                            pan_spring,
                            lon_pos_eps,
                            lon_vel_eps,
                        ),
                    };
                    let lat = match lat_over {
                        Some((rest, x0, phys_min, phys_max, d_side)) => {
                            let v0 = cap_spring_velocity(
                                x0,
                                displayed_release_velocity(v_lat_raw, x0, d_side, pan_cfg.resistance),
                                pan_spring,
                                d_side * 0.98,
                            );
                            let duration = pan_spring.settling_duration(x0, v0, lat_pos_eps, lat_vel_eps);
                            AxisSpringPlan { rest, x0, v0, phys_min, phys_max, spring: pan_spring, duration }
                        }
                        None => {
                            coast_axis_plan(cur.latitude(), v_lat_raw, lat_bounds, pan_spring, lat_pos_eps, lat_vel_eps)
                        }
                    };
                    if let Some(m) = momentum.as_deref_mut() {
                        m.pan = None;
                    }
                    let apparent_zoom = if plan.zoom.is_none() { Some((cur.latitude(), zoom)) } else { None };
                    plan.pan = Some(PanSpringPlan::Globe { lon, lat, apparent_zoom });
                }
            } else {
                let rest_scale = zoom_scale(rest_zoom);
                let cur_center = self.view().center(WrapMode::Unwrapped);
                if let Some((cur_x, cur_y)) = center_offset(self.view().world(), &cur_center, rest_scale) {
                    let (x_bounds, y_bounds) = self.elastic_pan_bounds_flat(rest_scale);
                    let x_over = x_bounds.and_then(|b| {
                        if cur_x > b.rest_max + 1e-4 {
                            Some((b.rest_max, cur_x - b.rest_max, b.phys_min, b.phys_max, b.d_high))
                        } else if cur_x < b.rest_min - 1e-4 {
                            Some((b.rest_min, cur_x - b.rest_min, b.phys_min, b.phys_max, b.d_low))
                        } else {
                            None
                        }
                    });
                    let y_over = y_bounds.and_then(|b| {
                        if cur_y > b.rest_max + 1e-4 {
                            Some((b.rest_max, cur_y - b.rest_max, b.phys_min, b.phys_max, b.d_high))
                        } else if cur_y < b.rest_min - 1e-4 {
                            Some((b.rest_min, cur_y - b.rest_min, b.phys_min, b.phys_max, b.d_low))
                        } else {
                            None
                        }
                    });
                    if x_over.is_some() || y_over.is_some() {
                        let scale_ratio = rest_scale / self.view().scale().max(1e-9);
                        let vx_rest = vx_world * scale_ratio;
                        let vy_rest = vy_world * scale_ratio;
                        let x = match x_over {
                            Some((rest, x0, phys_min, phys_max, d_side)) => {
                                let v0 = cap_spring_velocity(
                                    x0,
                                    displayed_release_velocity(vx_rest, x0, d_side, pan_cfg.resistance),
                                    pan_spring,
                                    d_side * 0.98,
                                );
                                let duration = pan_spring.settling_duration(x0, v0, PAN_POS_EPS, PAN_VEL_EPS);
                                AxisSpringPlan { rest, x0, v0, phys_min, phys_max, spring: pan_spring, duration }
                            }
                            None => coast_axis_plan(cur_x, vx_rest, x_bounds, pan_spring, PAN_POS_EPS, PAN_VEL_EPS),
                        };
                        let y = match y_over {
                            Some((rest, x0, phys_min, phys_max, d_side)) => {
                                let v0 = cap_spring_velocity(
                                    x0,
                                    displayed_release_velocity(vy_rest, x0, d_side, pan_cfg.resistance),
                                    pan_spring,
                                    d_side * 0.98,
                                );
                                let duration = pan_spring.settling_duration(x0, v0, PAN_POS_EPS, PAN_VEL_EPS);
                                AxisSpringPlan { rest, x0, v0, phys_min, phys_max, spring: pan_spring, duration }
                            }
                            None => coast_axis_plan(cur_y, vy_rest, y_bounds, pan_spring, PAN_POS_EPS, PAN_VEL_EPS),
                        };
                        if let Some(m) = momentum.as_deref_mut() {
                            m.pan = None;
                        }
                        plan.pan = Some(PanSpringPlan::Flat { rest_scale, x, y });
                    }
                }
            }
        }

        // Pitch overscroll (evaluate resting ceiling at landed resting zoom and
        // latitude so all axes land in a mutually legal pose).
        let rest_lat = plan.pan.map_or(lat, |p| p.rest_pose(&self.state).0.latitude());
        let (p_min, p_max, p_phys_min, p_phys_max, p_d_low, p_d_high) =
            self.elastic_pitch_bounds(rest_zoom, rest_lat, rest_globe);
        let pitch = self.view().pitch();
        let p_over = if pitch > p_max + 1e-9 {
            Some((p_max, pitch - p_max, p_d_high))
        } else if pitch < p_min - 1e-9 {
            Some((p_min, pitch - p_min, p_d_low))
        } else {
            None
        };
        if let Some((rest, x0, d_side)) = p_over {
            let v_raw_rad = if cancel {
                0.0
            } else {
                momentum
                    .as_deref()
                    .and_then(|m| m.pitch.glide.as_ref())
                    .map_or(0.0, |g| mln_style::math::deg2rad(g.velocity))
            };
            let spring = elasticity.pitch.spring();
            let v0 = cap_spring_velocity(
                x0,
                displayed_release_velocity(v_raw_rad, x0, d_side, elasticity.pitch.resistance),
                spring,
                d_side * 0.98,
            );
            let duration = spring.settling_duration(x0, v0, ANGLE_POS_EPS, ANGLE_VEL_EPS);
            let pitch_anchor = momentum.as_deref().and_then(|m| m.pitch.anchor).or(self.elastic_anchor);
            if let Some(m) = momentum.as_deref_mut() {
                m.pitch = AnchoredMomentum::default();
            }
            plan.pitch =
                Some(AxisSpringPlan { rest, x0, v0, phys_min: p_phys_min, phys_max: p_phys_max, spring, duration });
            plan.anchor = plan.anchor.or(pitch_anchor);
        }

        // Locked bearing elastic overscroll.
        if self.has_bearing_overscroll()
            && let Some(locked_deg) = self.state.limits().bearing.locked_bearing()
        {
            let current_deg = -mln_style::math::rad2deg(self.view().angle());
            let offset_deg = mln_style::math::wrap(current_deg - locked_deg, -180.0, 180.0);
            let offset_rad = mln_style::math::deg2rad(offset_deg);
            let d_side = elasticity.bearing.max_overscroll_rad();
            let v_raw_rad = if cancel {
                0.0
            } else {
                momentum
                    .as_deref()
                    .and_then(|m| m.bearing.glide.as_ref())
                    .map_or(0.0, |g| mln_style::math::deg2rad(g.velocity))
            };
            let spring = elasticity.bearing.spring();
            let v0_rad = cap_spring_velocity(
                offset_rad,
                displayed_release_velocity(v_raw_rad, offset_rad, d_side, elasticity.bearing.resistance),
                spring,
                d_side * 0.98,
            );
            let duration = spring.settling_duration(offset_rad, v0_rad, ANGLE_POS_EPS, ANGLE_VEL_EPS);
            let bearing_anchor = momentum.as_deref().and_then(|m| m.bearing.anchor).or(self.elastic_anchor);
            if let Some(m) = momentum {
                m.bearing = AnchoredMomentum::default();
            }
            plan.bearing = Some(AxisSpringPlan {
                rest: locked_deg,
                x0: offset_deg,
                v0: mln_style::math::rad2deg(v0_rad),
                phys_min: locked_deg - mln_style::math::rad2deg(d_side),
                phys_max: locked_deg + mln_style::math::rad2deg(d_side),
                spring,
                duration,
            });
            plan.anchor = plan.anchor.or(bearing_anchor);
        }

        plan
    }

    /// Queues a velocity-preserving 2D pan wall-cushion spring when flat pan
    /// momentum hits a resting edge (`HeightOnly`, `WidthAndHeight`, `Screen`,
    /// geographic `bounds`, or registered projection domain). Returns `true` if
    /// a bounce was queued.
    pub(super) fn queue_flat_pan_wall_bounce(
        &mut self,
        hit_x: bool,
        hit_y: bool,
        velocity_screen: ScreenCoordinate,
        gesture: Option<GestureSerial>,
    ) -> bool {
        let cfg = self.state.limits().elasticity.pan;
        if !cfg.is_enabled() || (!hit_x && !hit_y) {
            return false;
        }
        let (vx_world, vy_world) = screen_velocity_to_world_px(self.view().angle(), velocity_screen);
        if !vx_world.is_finite() || !vy_world.is_finite() {
            return false;
        }
        let scale = self.view().scale();
        let (x_bounds, y_bounds) = self.elastic_pan_bounds_flat(scale);
        let cur_x = self.view().x();
        let cur_y = self.view().y();
        let spring = cfg.spring();

        let wall_plan =
            |hit: bool, cur: f64, v_world: f64, bounds: Option<ElasticPanRange>| -> Option<AxisSpringPlan> {
                if !hit || v_world.abs() <= PAN_VEL_EPS {
                    return None;
                }
                let b = bounds?;
                let (wall, d_side) = if v_world > 0.0 && cur >= b.rest_max - 1.0 {
                    (b.rest_max, b.d_high)
                } else if v_world < 0.0 && cur <= b.rest_min + 1.0 {
                    (b.rest_min, b.d_low)
                } else {
                    return None;
                };
                if d_side <= 1e-4 {
                    return None;
                }
                let v0 = cap_spring_velocity(0.0, v_world * cfg.resistance, spring, d_side * 0.9);
                if v0.abs() <= PAN_VEL_EPS {
                    return None;
                }
                let duration = spring.settling_duration(0.0, v0, PAN_POS_EPS, PAN_VEL_EPS);
                if duration.is_zero() {
                    return None;
                }
                Some(AxisSpringPlan {
                    rest: wall,
                    x0: 0.0,
                    v0,
                    phys_min: b.phys_min,
                    phys_max: b.phys_max,
                    spring,
                    duration,
                })
            };

        let x_wall = wall_plan(hit_x, cur_x, vx_world, x_bounds);
        let y_wall = wall_plan(hit_y, cur_y, vy_world, y_bounds);
        if x_wall.is_none() && y_wall.is_none() {
            return false;
        }
        let x = x_wall.unwrap_or_else(|| coast_axis_plan(cur_x, vx_world, x_bounds, spring, PAN_POS_EPS, PAN_VEL_EPS));
        let y = y_wall.unwrap_or_else(|| coast_axis_plan(cur_y, vy_world, y_bounds, spring, PAN_POS_EPS, PAN_VEL_EPS));
        self.pending_wall_bounces.push(PendingWallBounce {
            plan: ElasticSpringPlan {
                pan: Some(PanSpringPlan::Flat { rest_scale: scale, x, y }),
                zoom: None,
                pitch: None,
                bearing: None,
                anchor: None,
            },
            gesture,
        });
        true
    }

    /// Queues a velocity-preserving 2D pan wall-cushion spring when globe pan
    /// momentum hits a pole limit or geographic bound. Returns `true` if a
    /// bounce was queued.
    pub(super) fn queue_globe_pan_wall_bounce(
        &mut self,
        hit_lon: bool,
        hit_lat: bool,
        velocity_screen: ScreenCoordinate,
        gesture: Option<GestureSerial>,
    ) -> bool {
        let cfg = self.state.limits().elasticity.pan;
        if !cfg.is_enabled() || (!hit_lon && !hit_lat) {
            return false;
        }
        let (vx_world, vy_world) = screen_velocity_to_world_px(self.view().angle(), velocity_screen);
        if !vx_world.is_finite() || !vy_world.is_finite() {
            return false;
        }
        let cur = self.view().center(WrapMode::Unwrapped);
        let zoom = self.view().zoom();
        let (lon_bounds, lat_bounds) = self.elastic_pan_bounds_globe(zoom, cur.latitude());
        let lon_deg_per_px = globe_lon_degrees_per_pixel(zoom, cur.latitude());
        let lat_deg_per_px = globe_degrees_per_pixel(zoom, cur.latitude());
        let v_lon = -vx_world * lon_deg_per_px;
        let v_lat = vy_world * lat_deg_per_px;
        let lon_pos_eps = (PAN_POS_EPS * lon_deg_per_px).max(1e-6);
        let lon_vel_eps = (PAN_VEL_EPS * lon_deg_per_px).max(1e-5);
        let lat_pos_eps = (PAN_POS_EPS * lat_deg_per_px).max(1e-6);
        let lat_vel_eps = (PAN_VEL_EPS * lat_deg_per_px).max(1e-5);
        let spring = cfg.spring();

        let wall_plan = |hit: bool,
                         cur_val: f64,
                         v_deg: f64,
                         bounds: Option<ElasticPanRange>,
                         pos_eps: f64,
                         vel_eps: f64|
         -> Option<AxisSpringPlan> {
            if !hit || v_deg.abs() <= vel_eps {
                return None;
            }
            let b = bounds?;
            let (wall, d_side) = if v_deg > 0.0 && cur_val >= b.rest_max - 1e-3 {
                (b.rest_max, b.d_high)
            } else if v_deg < 0.0 && cur_val <= b.rest_min + 1e-3 {
                (b.rest_min, b.d_low)
            } else {
                return None;
            };
            if d_side <= 1e-5 {
                return None;
            }
            let v0 = cap_spring_velocity(0.0, v_deg * cfg.resistance, spring, d_side * 0.9);
            if v0.abs() <= vel_eps {
                return None;
            }
            let duration = spring.settling_duration(0.0, v0, pos_eps, vel_eps);
            if duration.is_zero() {
                return None;
            }
            Some(AxisSpringPlan {
                rest: wall,
                x0: 0.0,
                v0,
                phys_min: b.phys_min,
                phys_max: b.phys_max,
                spring,
                duration,
            })
        };

        let lon_wall = wall_plan(hit_lon, cur.longitude(), v_lon, lon_bounds, lon_pos_eps, lon_vel_eps);
        let lat_wall = wall_plan(hit_lat, cur.latitude(), v_lat, lat_bounds, lat_pos_eps, lat_vel_eps);
        if lon_wall.is_none() && lat_wall.is_none() {
            return false;
        }
        let lon = lon_wall
            .unwrap_or_else(|| coast_axis_plan(cur.longitude(), v_lon, lon_bounds, spring, lon_pos_eps, lon_vel_eps));
        let lat = lat_wall
            .unwrap_or_else(|| coast_axis_plan(cur.latitude(), v_lat, lat_bounds, spring, lat_pos_eps, lat_vel_eps));
        self.pending_wall_bounces.push(PendingWallBounce {
            plan: ElasticSpringPlan {
                pan: Some(PanSpringPlan::Globe { lon, lat, apparent_zoom: Some((cur.latitude(), zoom)) }),
                zoom: None,
                pitch: None,
                bearing: None,
                anchor: None,
            },
            gesture,
        });
        true
    }

    /// Queues a velocity-preserving zoom wall-cushion spring when a zoom
    /// momentum glide hits a resting zoom limit. Returns `true` if a bounce was
    /// queued.
    pub(super) fn queue_zoom_wall_bounce(
        &mut self,
        wall: f64,
        velocity: f64,
        anchor: Option<ScreenCoordinate>,
        gesture: Option<GestureSerial>,
    ) -> bool {
        let cfg = self.state.limits().elasticity.zoom;
        if !cfg.is_enabled() || !velocity.is_finite() || velocity.abs() <= ZOOM_VEL_EPS {
            return false;
        }
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let (_, _, phys_min, phys_max, d_low, d_high) = self.elastic_zoom_bounds(lat);
        let d_side = if velocity > 0.0 { d_high } else { d_low };
        if d_side <= 1e-6 {
            return false;
        }
        let spring = cfg.spring();
        let v0 = cap_spring_velocity(0.0, velocity * cfg.resistance, spring, d_side * 0.9);
        if v0.abs() <= ZOOM_VEL_EPS {
            return false;
        }
        let duration = spring.settling_duration(0.0, v0, ZOOM_POS_EPS, ZOOM_VEL_EPS);
        if duration.is_zero() {
            return false;
        }
        self.pending_wall_bounces.push(PendingWallBounce {
            plan: ElasticSpringPlan {
                pan: None,
                zoom: Some(AxisSpringPlan { rest: wall, x0: 0.0, v0, phys_min, phys_max, spring, duration }),
                pitch: None,
                bearing: None,
                anchor,
            },
            gesture,
        });
        true
    }

    /// Queues a velocity-preserving pitch wall-cushion spring when a pitch
    /// momentum glide hits a resting pitch limit. Returns `true` if a bounce
    /// was queued.
    pub(super) fn queue_pitch_wall_bounce(
        &mut self,
        wall_rad: f64,
        velocity_deg: f64,
        anchor: Option<ScreenCoordinate>,
        gesture: Option<GestureSerial>,
    ) -> bool {
        let cfg = self.state.limits().elasticity.pitch;
        let velocity_rad = mln_style::math::deg2rad(velocity_deg);
        if !cfg.is_enabled() || !velocity_rad.is_finite() || velocity_rad.abs() <= ANGLE_VEL_EPS {
            return false;
        }
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let zoom = self.view().zoom();
        let globe = self.view().is_globe();
        let (_, _, phys_min, phys_max, d_low, d_high) = self.elastic_pitch_bounds(zoom, lat, globe);
        let d_side = if velocity_rad > 0.0 { d_high } else { d_low };
        if d_side <= 1e-6 {
            return false;
        }
        let spring = cfg.spring();
        let v0 = cap_spring_velocity(0.0, velocity_rad * cfg.resistance, spring, d_side * 0.9);
        if v0.abs() <= ANGLE_VEL_EPS {
            return false;
        }
        let duration = spring.settling_duration(0.0, v0, ANGLE_POS_EPS, ANGLE_VEL_EPS);
        if duration.is_zero() {
            return false;
        }
        self.pending_wall_bounces.push(PendingWallBounce {
            plan: ElasticSpringPlan {
                pan: None,
                zoom: None,
                pitch: Some(AxisSpringPlan { rest: wall_rad, x0: 0.0, v0, phys_min, phys_max, spring, duration }),
                bearing: None,
                anchor,
            },
            gesture,
        });
        true
    }

    /// Starts an analytical spring-back transition (`LimitSettle::Elastic`) for
    /// `plan`. When `allow_anchor` is false (e.g. a concurrent momentum owns
    /// `CENTER`) or `plan.pan` drives `CENTER` directly, the spring omits
    /// `anchor`.
    pub(super) fn start_elastic_spring(
        &mut self,
        plan: &ElasticSpringPlan,
        start: Option<Instant>,
        gesture: Option<GestureSerial>,
        allow_anchor: bool,
    ) {
        if plan.is_empty() {
            return;
        }
        let plan = *plan;
        let duration = plan.duration();
        let total_secs = duration.as_secs_f64();
        let parts = plan.parts();
        let anchor = if allow_anchor && plan.pan.is_none() { plan.anchor } else { None };
        // Remember the raw screen anchor while this spring runs so catching
        // mid-bounce and lifting without moving re-resolves the exact same
        // pivot (including for momentum wall bounces).
        if anchor.is_some() {
            self.elastic_anchor = anchor;
        } else if plan.pan.is_some() {
            self.elastic_anchor = None;
        }
        let (rest_center, rest_pan_zoom) = match plan.pan {
            Some(pan) => {
                let (c, z) = pan.rest_pose(&self.state);
                (Some(c), z)
            }
            None => (None, None),
        };
        let camera = CameraOptions {
            center: rest_center,
            zoom: plan.zoom.map(|z| z.rest).or(rest_pan_zoom),
            pitch: plan.pitch.map(|p| mln_style::math::rad2deg(p.rest)),
            bearing: plan.bearing.map(|b| b.rest),
            anchor,
            ..CameraOptions::default()
        };
        let frame: FrameFn = Box::new(move |state, k| {
            let finished = k >= 1.0;
            let elapsed_secs = k * total_secs;
            let (center, pan_zoom) = match plan.pan {
                Some(pan) => {
                    let (c, z) = pan.sample(state, elapsed_secs, finished);
                    (Some(c), z)
                }
                None => (None, None),
            };
            CameraOptions {
                center,
                zoom: plan.zoom.map(|z| z.sample(elapsed_secs, finished)).or(pan_zoom),
                pitch: plan.pitch.map(|p| mln_style::math::rad2deg(p.sample(elapsed_secs, finished))),
                bearing: plan.bearing.map(|b| b.sample(elapsed_secs, finished)),
                ..CameraOptions::default()
            }
        });
        let prev_silent = self.silent;
        self.silent = true;
        self.with_source(CameraChangeSource::Momentum, |transform| {
            transform.with_parts(parts, |transform| {
                transform.start_transition(
                    &camera,
                    &AnimationOptions { duration: Some(duration), ..AnimationOptions::default() },
                    frame,
                    TransitionSpec {
                        start,
                        duration,
                        settle: LimitSettle::Elastic,
                        gesture,
                        ..TransitionSpec::default()
                    },
                );
            });
        });
        self.silent = prev_silent;
        if let Some(transition) = self.transitions.last_mut()
            && transition.settle == LimitSettle::Elastic
            && transition.gesture == gesture
        {
            if plan.pan.is_some() {
                transition.moving_fields |= CENTER;
                if matches!(plan.pan, Some(PanSpringPlan::Globe { apparent_zoom: Some(_), .. })) {
                    transition.moving_fields |= ZOOM;
                }
            }
            if plan.zoom.is_some() {
                transition.moving_fields |= ZOOM;
            }
            if plan.pitch.is_some() {
                transition.moving_fields |= PITCH;
            }
            if plan.bearing.is_some() {
                transition.moving_fields |= BEARING;
            }
            if camera.anchor.is_some() {
                transition.moving_fields |= CENTER;
            }
        }
        self.update_movement_flags();
    }

    /// Launches any momentum wall-cushion springs queued during
    /// `advance_momentum`, after momentum state has been written back.
    /// Simultaneous hits from the same gesture are merged into one spring plan
    /// so anchored axes do not steal `CENTER` from each other.
    pub(super) fn flush_pending_wall_bounces(&mut self, now: Option<Instant>) {
        if self.pending_wall_bounces.is_empty() {
            return;
        }
        let bounces = std::mem::take(&mut self.pending_wall_bounces);
        let mut combined: Vec<PendingWallBounce> = Vec::with_capacity(bounces.len());
        for bounce in bounces {
            if let Some(existing) = combined.iter_mut().find(|c| c.gesture == bounce.gesture) {
                if bounce.plan.pan.is_some() {
                    existing.plan.pan = bounce.plan.pan;
                }
                if bounce.plan.zoom.is_some() {
                    existing.plan.zoom = bounce.plan.zoom;
                }
                if bounce.plan.pitch.is_some() {
                    existing.plan.pitch = bounce.plan.pitch;
                }
                if bounce.plan.bearing.is_some() {
                    existing.plan.bearing = bounce.plan.bearing;
                }
                if existing.plan.anchor.is_none() {
                    existing.plan.anchor = bounce.plan.anchor;
                }
            } else {
                combined.push(bounce);
            }
        }
        let center_momentum_active = self.has_active_center_momentum();
        for bounce in combined {
            let allow_anchor = !center_momentum_active && bounce.plan.pan.is_none();
            self.start_elastic_spring(&bounce.plan, now, bounce.gesture, allow_anchor);
        }
    }

    /// Whether any running momentum currently owns `CENTER` (pan or an
    /// anchored scalar glide), in which case elastic springs omit `anchor` so
    /// they do not replace the running momentum.
    pub(super) fn has_active_center_momentum(&self) -> bool {
        self.transitions.iter().any(|t| t.momentum.is_some() && t.fields & CENTER != 0)
    }

    /// Whether pan/bounds is currently in an active elastic pull or
    /// spring-back.
    #[must_use]
    pub(super) fn is_elastic_pan_active(&self) -> bool {
        self.has_elastic_pan_transition() || (self.gesture.is_active() && self.has_pan_overscroll())
    }

    /// Whether zoom is currently in an active elastic pull or spring-back.
    #[must_use]
    pub(super) fn is_elastic_zoom_active(&self) -> bool {
        self.has_elastic_axis(ZOOM) || (self.gesture.is_active() && self.has_zoom_overscroll())
    }

    /// Whether pitch is currently in an active elastic pull or spring-back.
    #[must_use]
    pub(super) fn is_elastic_pitch_active(&self) -> bool {
        self.has_elastic_axis(PITCH) || (self.gesture.is_active() && self.has_pitch_overscroll())
    }

    /// Whether locked bearing is currently in an active elastic pull or
    /// spring-back.
    #[must_use]
    pub(super) fn is_elastic_bearing_active(&self) -> bool {
        self.has_elastic_axis(BEARING) || (self.gesture.is_active() && self.has_bearing_overscroll())
    }
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;

    use super::*;

    #[test]
    fn step_elastic_axis_is_continuous_invertible_and_catches_mid_bounce() {
        let bounds = ElasticAxisBounds { rest_min: 2.0, rest_max: 22.0, d_low: 0.75, d_high: 0.75, resistance: 0.55 };

        // Pulling past max_zoom resists asymptotically below max_zoom + d_high.
        let z1 = step_elastic_axis(22.0, 0.5, bounds);
        assert!(z1 > 22.0 && z1 < 22.75);
        assert_abs_diff_eq!(z1 - 22.0, rubber_band(0.5, bounds.d_high, bounds.resistance), epsilon = 1e-12);

        // Pulling another +0.5 continues monotonically.
        let z2 = step_elastic_axis(z1, 0.5, bounds);
        assert!(z2 > z1 && z2 < 22.75);
        assert_abs_diff_eq!(z2 - 22.0, rubber_band(1.0, bounds.d_high, bounds.resistance), epsilon = 1e-12);

        // Pulling back by -1.0 returns cleanly to exact rest_max with zero dead zone.
        let z3 = step_elastic_axis(z2, -1.0, bounds);
        assert_abs_diff_eq!(z3, 22.0, epsilon = 1e-12);

        // Mid-bounce catch at 22.35 with delta 0.0 -> zero jump, and pulling
        // further continues smoothly.
        let z_catch = step_elastic_axis(22.35, 0.0, bounds);
        assert_abs_diff_eq!(z_catch, 22.35, epsilon = 1e-9);
        let z_more = step_elastic_axis(z_catch, 0.2, bounds);
        assert!(z_more > 22.35 && z_more < 22.75);
    }

    #[test]
    fn step_elastic_axis_crosses_zero_smoothly_for_locked_bearing() {
        let d = 15.0_f64.to_radians();
        let c = 0.45;
        let bounds = ElasticAxisBounds { rest_min: 0.0, rest_max: 0.0, d_low: d, d_high: d, resistance: c };

        // Twist +10° against lock at 0°.
        let a1 = step_elastic_axis(0.0, 10.0_f64.to_radians(), bounds);
        assert!(a1 > 0.0 && a1 < d);

        // Twist -20° back across 0° into negative overscroll.
        let a2 = step_elastic_axis(a1, -20.0_f64.to_radians(), bounds);
        assert!(a2 < 0.0 && a2 > -d);
        assert_abs_diff_eq!(a2, rubber_band(-10.0_f64.to_radians(), d, c), epsilon = 1e-12);
    }
}
