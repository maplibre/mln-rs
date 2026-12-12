//! Stateless interactive elastic physics: rubber-band overscroll during active
//! gestures and spring-back / wall-cushion plan construction for
//! [`MomentumState`](super::momentum::MomentumState).
//!
//! All five elastic coordinates (zoom, pitch, locked bearing, and 2D pan on
//! flat or globe projections) share one stateless [`ElasticAxis`] primitive.
//! Because [`rubber_band`] is strictly invertible via [`rubber_band_inv`], each
//! gesture step reconstructs the unresisted position from the live camera pose,
//! adds its delta, and re-applies wall resistance—no shadow pull state is kept.

use std::f64::consts::PI;
use std::time::Duration;

use mln_style::geo::{LatLng, WrapMode};
use mln_style::geometry::Point;

use super::Transform;
use super::momentum::{MOMENTUM_BEARING, MOMENTUM_PITCH, MOMENTUM_ZOOM};
use crate::camera::constants::MAX_ZOOM;
use crate::camera::transform_state::SpatialAxisBounds;
use crate::camera::vertical_perspective_projection::VerticalPerspectiveProjection;
use crate::camera::view::center_offset;
use crate::camera::{CameraMomentum, Spring, TransformState, View, rubber_band, rubber_band_inv, zoom_scale};
use crate::geo::{ScreenCoordinate, world_size};

/// Maximum pitch allowed during interactive elastic overscroll, strictly below
/// `view.rs`'s `89.25°` horizon cap. Its negation is the floor: past a flat
/// map, the camera leans the other way, so the stretch mirrors the one past
/// the maximum.
const MAX_ELASTIC_PITCH: f64 = 88.0 * PI / 180.0;

const ZOOM_EPS: AxisTolerances = AxisTolerances { pos: 1e-3, vel: 1e-2, over: 1e-9, wall: 1e-3 };
const ANGLE_EPS: AxisTolerances =
    AxisTolerances { pos: 0.05 * PI / 180.0, vel: 0.5 * PI / 180.0, over: 1e-9, wall: 1e-3 };
const BEARING_EPS: AxisTolerances =
    AxisTolerances { pos: 0.05 * PI / 180.0, vel: 0.5 * PI / 180.0, over: 1e-6, wall: 1e-3 };
const FLAT_PAN_EPS: AxisTolerances = AxisTolerances { pos: 0.5, vel: 20.0, over: 1e-4, wall: 1.0 };

#[derive(Clone, Copy, Debug)]
struct AxisTolerances {
    /// Settling position threshold (axis units).
    pos: f64,
    /// Settling velocity threshold (axis units/sec).
    vel: f64,
    /// Minimum displacement past resting limits treated as overscroll.
    over: f64,
    /// Proximity to the resting wall required to trigger a wall bounce.
    wall: f64,
}

/// Unified 1D elastic coordinate specification: resting range, physical safety
/// bounds, rubber-band caps/slope, and settling tolerances.
#[derive(Clone, Copy, Debug)]
pub(super) struct ElasticAxis {
    rest_min: f64,
    rest_max: f64,
    phys_min: f64,
    phys_max: f64,
    d_low: f64,
    d_high: f64,
    resistance: f64,
    eps: AxisTolerances,
}

impl ElasticAxis {
    fn new(
        rest_min: f64,
        rest_max: f64,
        phys_min: f64,
        phys_max: f64,
        max_overscroll: f64,
        resistance: f64,
        eps: AxisTolerances,
    ) -> Self {
        let rest_min = rest_min.min(rest_max);
        let d_low = (rest_min - phys_min).max(0.0).min(max_overscroll.max(0.0));
        let d_high = (phys_max - rest_max).max(0.0).min(max_overscroll.max(0.0));
        Self { rest_min, rest_max, phys_min, phys_max, d_low, d_high, resistance: resistance.clamp(0.0, 1.0), eps }
    }

    fn from_spatial(b: SpatialAxisBounds, max_overscroll: f64, resistance: f64, eps: AxisTolerances) -> Self {
        Self::new(b.rest_min, b.rest_max, b.phys_min, b.phys_max, max_overscroll, resistance, eps)
    }

    pub(super) fn clamp_resting(self, value: f64) -> f64 {
        mln_style::math::clamp_f64(value, self.rest_min, self.rest_max)
    }

    pub(super) fn clamp_elastic(self, value: f64) -> f64 {
        mln_style::math::clamp_f64(value, self.rest_min - self.d_low, self.rest_max + self.d_high)
    }

    /// Returns `(rest, displacement, side_cap)` if `value` is outside resting
    /// bounds beyond `eps.over`.
    fn overscroll(self, value: f64) -> Option<(f64, f64, f64)> {
        if value > self.rest_max + self.eps.over {
            Some((self.rest_max, value - self.rest_max, self.d_high))
        } else if value < self.rest_min - self.eps.over {
            Some((self.rest_min, value - self.rest_min, self.d_low))
        } else {
            None
        }
    }

    fn is_overscrolled(self, value: f64) -> bool {
        self.overscroll(value).is_some()
    }

    /// Applies one interactive delta with invertible rubber-band resistance.
    /// Reconstructs the unresisted position from `current` via
    /// [`rubber_band_inv`] so mid-bounce catches and dynamic limit shifts
    /// resume continuously with zero stored pull state.
    pub(super) fn step(self, current: f64, delta: f64) -> f64 {
        let map = |value: f64, tol: f64, f: fn(f64, f64, f64) -> f64| {
            let (wall, d) = if value > self.rest_max + tol {
                (self.rest_max, self.d_high)
            } else if value < self.rest_min - tol {
                (self.rest_min, self.d_low)
            } else {
                return value;
            };
            if d > 0.0 && self.resistance > 0.0 { wall + f(value - wall, d, self.resistance) } else { wall }
        };
        let raw_next = map(current, 1e-12, rubber_band_inv) + delta;
        map(raw_next, 0.0, rubber_band)
    }

    /// Builds a spring-back plan when `current` is overscrolled on release.
    fn spring_from_release(self, current: f64, v_raw: f64, spring: Spring) -> Option<AxisSpringPlan> {
        let (rest, x0, d_side) = self.overscroll(current)?;
        let v0 = cap_spring_velocity(
            x0,
            displayed_release_velocity(v_raw, x0, d_side, self.resistance),
            spring,
            d_side * 0.98,
        );
        let duration = spring.settling_duration(x0, v0, self.eps.pos, self.eps.vel);
        Some(AxisSpringPlan { rest, x0, v0, phys_min: self.phys_min, phys_max: self.phys_max, spring, duration })
    }

    /// Builds a velocity-preserving wall-cushion spring when a momentum step
    /// targeting `raw` hits a resting wall at `current` with velocity `v_in`.
    fn spring_from_wall_hit(self, raw: f64, current: f64, v_in: f64, spring: Spring) -> Option<AxisSpringPlan> {
        if !v_in.is_finite() || v_in.abs() <= self.eps.vel {
            return None;
        }
        let (wall, d_side) =
            if raw > self.rest_max + self.eps.over && current >= self.rest_max - self.eps.wall && v_in > 0.0 {
                (self.rest_max, self.d_high)
            } else if raw < self.rest_min - self.eps.over && current <= self.rest_min + self.eps.wall && v_in < 0.0 {
                (self.rest_min, self.d_low)
            } else {
                return None;
            };
        if d_side <= self.eps.over.max(1e-6) {
            return None;
        }
        let v0 = cap_spring_velocity(0.0, v_in * self.resistance, spring, d_side * 0.9);
        if v0.abs() <= self.eps.vel {
            return None;
        }
        let duration = spring.settling_duration(0.0, v0, self.eps.pos, self.eps.vel);
        if duration.is_zero() {
            return None;
        }
        Some(AxisSpringPlan {
            rest: wall,
            x0: 0.0,
            v0,
            phys_min: self.phys_min,
            phys_max: self.phys_max,
            spring,
            duration,
        })
    }
}

/// Parameters for one axis of an analytical spring-back motion.
#[derive(Clone, Copy, Debug)]
pub(super) struct AxisSpringPlan {
    pub(super) rest: f64,
    pub(super) x0: f64,
    pub(super) v0: f64,
    pub(super) phys_min: f64,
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

    pub(super) fn sample(&self, elapsed_secs: f64, finished: bool) -> f64 {
        if finished || self.duration.is_zero() || elapsed_secs >= self.duration.as_secs_f64() {
            return self.rest;
        }
        let (disp, _) = self.spring.sample(self.x0, self.v0, elapsed_secs);
        mln_style::math::clamp_f64(self.rest + disp, self.phys_min, self.phys_max)
    }
}

/// Smooth velocity-continuous coast on a non-overscrolled orthogonal pan axis
/// using a critically damped spring (`x0 = -v0 / ω₀`), which produces monotonic
/// exponential deceleration with zero overshoot and cushions corner hits when
/// bounded.
fn coast_axis(cur: f64, v0: f64, axis: Option<ElasticAxis>, spring: Spring, eps: AxisTolerances) -> AxisSpringPlan {
    if !v0.is_finite() || v0.abs() <= eps.vel {
        return AxisSpringPlan::fixed(cur);
    }
    let coast_spring = Spring { response: spring.response, damping_ratio: 1.0 };
    let w0 = coast_spring.angular_frequency();
    if w0 <= 0.0 {
        return AxisSpringPlan::fixed(cur);
    }
    let natural_rest = cur + v0 / w0;
    let (rest, v_eff, phys_min, phys_max) = match axis {
        Some(a) => {
            let clamped = if natural_rest > a.rest_max {
                Some((a.rest_max, a.d_high * 0.9, 1.0))
            } else if natural_rest < a.rest_min {
                Some((a.rest_min, a.d_low * 0.9, -1.0))
            } else {
                None
            };
            let (rest, v) = match clamped {
                Some((wall, d_side, dir)) => {
                    let v = if d_side > 0.0 {
                        cap_spring_velocity(0.0, v0, coast_spring, d_side)
                    } else {
                        let max_speed = ((wall - cur) * dir).max(0.0) * w0;
                        v0.clamp(-max_speed, max_speed)
                    };
                    (wall, v)
                }
                None => (natural_rest, v0),
            };
            (rest, v, a.phys_min, a.phys_max)
        }
        None => (natural_rest, v0, f64::NEG_INFINITY, f64::INFINITY),
    };
    let x0 = cur - rest;
    let duration = coast_spring.settling_duration(x0, v_eff, eps.pos, eps.vel);
    AxisSpringPlan { rest, x0, v0: v_eff, phys_min, phys_max, spring: coast_spring, duration }
}

/// Uniform 2D coordinate space for pan elasticity: world pixels `(x, y)` on
/// flat/registered projections or `(lon, lat)` degrees on the globe.
#[derive(Clone, Copy, Debug)]
enum PanSpace {
    Flat { scale: f64 },
    Globe { zoom: f64, lat: f64, lon_dpp: f64, lat_dpp: f64 },
}

impl PanSpace {
    fn for_pose(zoom: f64, lat: f64, globe: bool) -> Self {
        if globe {
            let radius_px = VerticalPerspectiveProjection::globe_radius_pixels(world_size(zoom_scale(zoom)), lat);
            let lat_dpp = if !radius_px.is_finite() || radius_px <= 1e-6 { 0.0 } else { (180.0 / PI) / radius_px };
            let lon_dpp = lat_dpp / mln_style::math::deg2rad(lat).cos().max(0.05);
            Self::Globe { zoom, lat, lon_dpp, lat_dpp }
        } else {
            Self::Flat { scale: zoom_scale(zoom) }
        }
    }

    fn coords(self, state: &TransformState, center: &LatLng) -> Option<(f64, f64)> {
        match self {
            Self::Flat { scale } => center_offset(state.view().world(), center, scale),
            Self::Globe { .. } => Some((center.longitude(), center.latitude())),
        }
    }

    fn unproject(self, state: &TransformState, u: f64, v: f64) -> LatLng {
        match self {
            Self::Flat { scale } => {
                state.view().world().unproject_from_center(&Point::new(-u, -v), scale, WrapMode::Unwrapped)
            }
            Self::Globe { .. } => LatLng::saturating(v, u, WrapMode::Unwrapped),
        }
    }

    fn eps(self) -> (AxisTolerances, AxisTolerances) {
        match self {
            Self::Flat { .. } => (FLAT_PAN_EPS, FLAT_PAN_EPS),
            Self::Globe { lon_dpp, lat_dpp, .. } => {
                let tol = |dpp: f64| AxisTolerances {
                    pos: (FLAT_PAN_EPS.pos * dpp).max(1e-6),
                    vel: (FLAT_PAN_EPS.vel * dpp).max(1e-5),
                    over: 1e-6,
                    wall: 1e-3,
                };
                (tol(lon_dpp), tol(lat_dpp))
            }
        }
    }

    /// Converts screen-space pan velocity (logical px/s) into `(vu, vv)` in
    /// this space's coordinate units.
    fn velocity(self, view: &View, v_screen: ScreenCoordinate) -> (f64, f64) {
        let theta = view.angle() + view.north_orientation_angle() - view.roll();
        let (sin, cos) = theta.sin_cos();
        let vx_world = v_screen.x * cos + v_screen.y * sin;
        let vy_world = -v_screen.x * sin + v_screen.y * cos;
        match self {
            Self::Flat { scale } => {
                let ratio = scale / view.scale().max(1e-9);
                (vx_world * ratio, vy_world * ratio)
            }
            Self::Globe { lon_dpp, lat_dpp, .. } => (-vx_world * lon_dpp, vy_world * lat_dpp),
        }
    }

    fn axes(self, state: &TransformState) -> (Option<ElasticAxis>, Option<ElasticAxis>) {
        let cfg = state.limits().elasticity.pan;
        let (u_eps, v_eps) = self.eps();
        match self {
            Self::Flat { scale } => {
                let max_over = if cfg.is_enabled() { cfg.max_overscroll } else { 0.0 };
                let (xb, yb) = state.flat_center_bounds_at_scale(scale);
                (
                    xb.map(|b| ElasticAxis::from_spatial(b, max_over, cfg.resistance, u_eps)),
                    yb.map(|b| ElasticAxis::from_spatial(b, max_over, cfg.resistance, v_eps)),
                )
            }
            Self::Globe { zoom, lat, lon_dpp, lat_dpp } => {
                let (lon_over, lat_over) = if cfg.is_enabled() {
                    (cfg.max_overscroll * lon_dpp, cfg.max_overscroll * lat_dpp)
                } else {
                    (0.0, 0.0)
                };
                let (lb, bb) = state.globe_center_bounds_at(zoom, lat);
                (
                    lb.map(|b| ElasticAxis::from_spatial(b, lon_over, cfg.resistance, u_eps)),
                    bb.map(|b| ElasticAxis::from_spatial(b, lat_over, cfg.resistance, v_eps)),
                )
            }
        }
    }
}

/// 2D pan/bounds spring-back plan in a [`PanSpace`]. Moves only the center.
#[derive(Clone, Copy, Debug)]
pub(super) struct PanSpringPlan {
    space: PanSpace,
    u: AxisSpringPlan,
    v: AxisSpringPlan,
}

impl PanSpringPlan {
    pub(super) fn duration(&self) -> Duration {
        self.u.duration.max(self.v.duration)
    }

    pub(super) fn sample(&self, state: &TransformState, elapsed_secs: f64, finished: bool) -> LatLng {
        self.space.unproject(state, self.u.sample(elapsed_secs, finished), self.v.sample(elapsed_secs, finished))
    }

    pub(super) fn rest_center(&self, state: &TransformState) -> LatLng {
        self.sample(state, 0.0, true)
    }
}

/// Spring-back plans built on gesture release for any overscrolled axes.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ReleaseSprings {
    pub(super) pan: Option<PanSpringPlan>,
    pub(super) zoom: Option<AxisSpringPlan>,
    /// Bearing angle in radians around the locked angle.
    pub(super) bearing: Option<AxisSpringPlan>,
    /// Pitch angle in radians.
    pub(super) pitch: Option<AxisSpringPlan>,
}

impl ReleaseSprings {
    pub(super) fn is_empty(&self) -> bool {
        self.pan.is_none() && self.zoom.is_none() && self.bearing.is_none() && self.pitch.is_none()
    }

    pub(super) fn scalar(&self, part: usize) -> Option<AxisSpringPlan> {
        match part {
            MOMENTUM_ZOOM => self.zoom,
            MOMENTUM_BEARING => self.bearing,
            _ => self.pitch,
        }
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

impl Transform {
    pub(super) fn elastic_zoom_axis(&self, latitude: f64) -> ElasticAxis {
        let cfg = self.state.limits().elasticity.zoom;
        let rest_max = self.state.limits().max_zoom;
        let rest_min = self.state.resting_min_zoom_at_latitude(latitude).min(rest_max);
        let phys_min = self.state.physical_min_zoom_at_latitude(latitude).min(rest_min);
        let phys_max = MAX_ZOOM.max(rest_max);
        let max_over = if cfg.is_enabled() { cfg.max_overscroll } else { 0.0 };
        ElasticAxis::new(rest_min, rest_max, phys_min, phys_max, max_over, cfg.resistance, ZOOM_EPS)
    }

    pub(super) fn elastic_pitch_axis(&self, zoom: f64, latitude: f64, globe: bool) -> ElasticAxis {
        let cfg = self.state.limits().elasticity.pitch;
        let rest_max = self.state.max_pitch_at(zoom, latitude, globe);
        let rest_min = self.state.limits().min_pitch.min(rest_max);
        let phys_min = (-MAX_ELASTIC_PITCH).min(rest_min);
        let phys_max = MAX_ELASTIC_PITCH.max(rest_max);
        let max_over = if cfg.is_enabled() { cfg.max_overscroll_rad() } else { 0.0 };
        ElasticAxis::new(rest_min, rest_max, phys_min, phys_max, max_over, cfg.resistance, ANGLE_EPS)
    }

    fn elastic_bearing_axis(&self) -> ElasticAxis {
        let cfg = self.state.limits().elasticity.bearing;
        let d = if cfg.is_enabled() { cfg.max_overscroll_rad() } else { 0.0 };
        ElasticAxis::new(0.0, 0.0, -d, d, d, cfg.resistance, BEARING_EPS)
    }

    #[must_use]
    pub(super) fn has_pan_overscroll(&self) -> bool {
        if !self.state.limits().elasticity.pan.is_enabled() {
            return false;
        }
        let center = self.view().center(WrapMode::Unwrapped);
        let space = PanSpace::for_pose(self.view().zoom(), center.latitude(), self.view().is_globe());
        let Some((u, v)) = space.coords(&self.state, &center) else {
            return false;
        };
        let (ua, va) = space.axes(&self.state);
        ua.is_some_and(|a| a.is_overscrolled(u)) || va.is_some_and(|a| a.is_overscrolled(v))
    }

    #[must_use]
    pub(super) fn has_zoom_overscroll(&self) -> bool {
        self.state.limits().elasticity.zoom.is_enabled()
            && self
                .elastic_zoom_axis(self.view().center(WrapMode::Unwrapped).latitude())
                .is_overscrolled(self.view().zoom())
    }

    #[must_use]
    pub(super) fn has_pitch_overscroll(&self) -> bool {
        self.state.limits().elasticity.pitch.is_enabled()
            && self
                .elastic_pitch_axis(
                    self.view().zoom(),
                    self.view().center(WrapMode::Unwrapped).latitude(),
                    self.view().is_globe(),
                )
                .is_overscrolled(self.view().pitch())
    }

    #[must_use]
    pub(super) fn has_bearing_overscroll(&self) -> bool {
        let cfg = self.state.limits().elasticity.bearing;
        if !self.bearing_locked || !cfg.is_enabled() || self.has_bearing_return_transition() {
            return false;
        }
        let Some(locked_deg) = self.state.limits().bearing.locked_bearing() else {
            return false;
        };
        let offset_rad = self.locked_bearing_offset_rad(locked_deg);
        offset_rad.abs() > BEARING_EPS.over && offset_rad.abs() < cfg.max_overscroll_rad()
    }

    fn locked_bearing_offset_rad(&self, locked_deg: f64) -> f64 {
        let current_deg = -mln_style::math::rad2deg(self.view().angle());
        mln_style::math::deg2rad(mln_style::math::wrap(current_deg - locked_deg, -180.0, 180.0))
    }

    /// Maps an unresisted pan destination `raw_center` through 2D rubber-band
    /// elasticity on either flat/registered projections or the globe.
    pub(super) fn elastic_step_pan(&self, raw_center: LatLng) -> LatLng {
        let cfg = self.state.limits().elasticity.pan;
        if !cfg.is_enabled() {
            return if self.view().is_globe() {
                self.state.constrained_center(&raw_center, self.view().zoom())
            } else {
                raw_center
            };
        }
        let cur = self.view().center(WrapMode::Unwrapped);
        let globe = self.view().is_globe();
        let space = PanSpace::for_pose(self.view().zoom(), cur.latitude(), globe);
        let (Some((cu, cv)), Some((ru, rv))) =
            (space.coords(&self.state, &cur), space.coords(&self.state, &raw_center))
        else {
            return raw_center;
        };
        let du = if globe { mln_style::math::wrap(ru - cu, -180.0, 180.0) } else { ru - cu };
        let dv = rv - cv;
        let (ua, va) = space.axes(&self.state);
        let next_u = ua.map_or(cu + du, |a| a.step(cu, du));
        let next_v = va.map_or(cv + dv, |a| a.step(cv, dv));
        space.unproject(&self.state, next_u, next_v)
    }

    pub(super) fn elastic_step_zoom(&self, zoom_delta: f64) -> f64 {
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        self.elastic_zoom_axis(lat).step(self.view().zoom(), zoom_delta)
    }

    pub(super) fn elastic_step_pitch(&self, pitch_delta_deg: f64, resolved_zoom: f64) -> f64 {
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let globe = self.is_globe_at_zoom(resolved_zoom);
        let next_rad = self
            .elastic_pitch_axis(resolved_zoom, lat, globe)
            .step(self.view().pitch(), mln_style::math::deg2rad(pitch_delta_deg));
        mln_style::math::rad2deg(next_rad)
    }

    pub(super) fn elastic_step_bearing(&self, bearing_delta_deg: f64, locked_deg: f64) -> Option<f64> {
        let cfg = self.state.limits().elasticity.bearing;
        if !cfg.is_enabled() {
            return None;
        }
        let offset_rad = self.locked_bearing_offset_rad(locked_deg);
        // If outside the elastic band (e.g. mid-return from an unlocked zoom),
        // leave it to the bearing-return ease rather than snapping into the band.
        if offset_rad.abs() >= cfg.max_overscroll_rad() {
            return None;
        }
        let next_offset = self.elastic_bearing_axis().step(offset_rad, mln_style::math::deg2rad(bearing_delta_deg));
        Some(locked_deg + mln_style::math::rad2deg(next_offset))
    }

    /// Inspects the live camera on gesture release (`End` / `Cancel`) and
    /// builds spring-back plans for all overscrolled axes.
    pub(super) fn elastic_release_springs(&self, momentum: Option<&CameraMomentum>, cancel: bool) -> ReleaseSprings {
        let elasticity = self.state.limits().elasticity;
        let cur_center = self.view().center(WrapMode::Unwrapped);
        let zoom = self.view().zoom();
        let mut springs = ReleaseSprings::default();

        // 1. Zoom overscroll.
        if elasticity.zoom.is_enabled() {
            let v_raw =
                if cancel { 0.0 } else { momentum.and_then(|m| m.zoom.glide.as_ref()).map_or(0.0, |g| g.velocity) };
            springs.zoom = self.elastic_zoom_axis(cur_center.latitude()).spring_from_release(
                zoom,
                v_raw,
                elasticity.zoom.spring(),
            );
        }

        // 2. 2D pan/bounds overscroll (at `rest_zoom` for a mutually legal rest).
        let rest_zoom = springs.zoom.map_or(zoom, |z| z.rest);
        let rest_globe = self.is_globe_at_zoom(rest_zoom);
        if elasticity.pan.is_enabled() {
            let space = PanSpace::for_pose(rest_zoom, cur_center.latitude(), rest_globe);
            if let Some((cu, cv)) = space.coords(&self.state, &cur_center) {
                let (ua, va) = space.axes(&self.state);
                let (u_eps, v_eps) = space.eps();
                let v_screen = if cancel {
                    ScreenCoordinate::new(0.0, 0.0)
                } else {
                    momentum.and_then(|m| m.pan.as_ref()).map_or(ScreenCoordinate::new(0.0, 0.0), |g| g.velocity)
                };
                let (vu, vv) = space.velocity(self.view(), v_screen);
                let pan_spring = elasticity.pan.spring();
                let u_plan = ua.and_then(|a| a.spring_from_release(cu, vu, pan_spring));
                let v_plan = va.and_then(|a| a.spring_from_release(cv, vv, pan_spring));
                if u_plan.is_some() || v_plan.is_some() {
                    let u = u_plan.unwrap_or_else(|| coast_axis(cu, vu, ua, pan_spring, u_eps));
                    let v = v_plan.unwrap_or_else(|| coast_axis(cv, vv, va, pan_spring, v_eps));
                    springs.pan = Some(PanSpringPlan { space, u, v });
                }
            }
        }

        // 3. Pitch overscroll (at landed resting zoom and latitude).
        let rest_lat = springs.pan.map_or(cur_center.latitude(), |p| p.rest_center(&self.state).latitude());
        if elasticity.pitch.is_enabled() {
            let v_raw = if cancel {
                0.0
            } else {
                momentum.and_then(|m| m.pitch.glide.as_ref()).map_or(0.0, |g| g.velocity * PI / 180.0)
            };
            springs.pitch = self.elastic_pitch_axis(rest_zoom, rest_lat, rest_globe).spring_from_release(
                self.view().pitch(),
                v_raw,
                elasticity.pitch.spring(),
            );
        }

        // 4. Locked-bearing overscroll (in angle radians around locked_angle).
        if elasticity.bearing.is_enabled()
            && self.bearing_locked
            && !self.has_bearing_return_transition()
            && let Some(locked_deg) = self.state.limits().bearing.locked_bearing()
        {
            let locked_angle = mln_style::math::deg2rad(-locked_deg);
            let offset = mln_style::math::wrap(self.view().angle() - locked_angle, -PI, PI);
            if offset.abs() < elasticity.bearing.max_overscroll_rad() {
                let v_raw = if cancel {
                    0.0
                } else {
                    momentum.and_then(|m| m.bearing.glide.as_ref()).map_or(0.0, |g| -g.velocity * PI / 180.0)
                };
                if let Some(mut plan) =
                    self.elastic_bearing_axis().spring_from_release(offset, v_raw, elasticity.bearing.spring())
                {
                    plan.rest += locked_angle;
                    plan.phys_min += locked_angle;
                    plan.phys_max += locked_angle;
                    springs.bearing = Some(plan);
                }
            }
        }

        springs
    }

    /// Builds a velocity-preserving 2D pan wall-cushion spring if a momentum
    /// step targeting `raw_center` hit a resting spatial bound (flat or globe).
    pub(super) fn pan_wall_spring(
        &self,
        raw_center: &LatLng,
        velocity_screen: ScreenCoordinate,
    ) -> Option<PanSpringPlan> {
        let cfg = self.state.limits().elasticity.pan;
        if !cfg.is_enabled() {
            return None;
        }
        let globe = self.view().is_globe();
        let cur = self.view().center(WrapMode::Unwrapped);
        let zoom = self.view().zoom();
        let raw_checked = if globe { self.state.bounds_copy(raw_center).unwrapped() } else { *raw_center };
        let space = PanSpace::for_pose(zoom, cur.latitude(), globe);
        let (cu, cv) = space.coords(&self.state, &cur)?;
        let (ru, rv) = space.coords(&self.state, &raw_checked)?;
        let (ua, va) = space.axes(&self.state);
        let (vu, vv) = space.velocity(self.view(), velocity_screen);
        let spring = cfg.spring();
        let u_wall = ua.and_then(|a| a.spring_from_wall_hit(ru, cu, vu, spring));
        let v_wall = va.and_then(|a| a.spring_from_wall_hit(rv, cv, vv, spring));
        if u_wall.is_none() && v_wall.is_none() {
            return None;
        }
        let (u_eps, v_eps) = space.eps();
        let u = u_wall.unwrap_or_else(|| coast_axis(cu, vu, ua, spring, u_eps));
        let v = v_wall.unwrap_or_else(|| coast_axis(cv, vv, va, spring, v_eps));
        Some(PanSpringPlan { space, u, v })
    }

    /// Builds a zoom wall-cushion spring if a momentum glide targeting
    /// `raw_zoom` hit a resting zoom limit.
    pub(super) fn zoom_wall_spring(&self, raw_zoom: f64, velocity: f64) -> Option<AxisSpringPlan> {
        let cfg = self.state.limits().elasticity.zoom;
        if !cfg.is_enabled() {
            return None;
        }
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        self.elastic_zoom_axis(lat).spring_from_wall_hit(raw_zoom, self.view().zoom(), velocity, cfg.spring())
    }

    /// Builds a pitch wall-cushion spring if a momentum glide targeting
    /// `raw_pitch_rad` hit a resting pitch limit.
    pub(super) fn pitch_wall_spring(&self, raw_pitch_rad: f64, velocity_deg: f64) -> Option<AxisSpringPlan> {
        let cfg = self.state.limits().elasticity.pitch;
        if !cfg.is_enabled() {
            return None;
        }
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        self.elastic_pitch_axis(self.view().zoom(), lat, self.view().is_globe()).spring_from_wall_hit(
            raw_pitch_rad,
            self.view().pitch(),
            mln_style::math::deg2rad(velocity_deg),
            cfg.spring(),
        )
    }

    #[must_use]
    pub(super) fn is_elastic_pan_active(&self) -> bool {
        self.has_elastic_pan_spring() || (self.gesture.is_active() && self.has_pan_overscroll())
    }

    #[must_use]
    pub(super) fn is_elastic_zoom_active(&self) -> bool {
        self.has_elastic_scalar_spring(MOMENTUM_ZOOM) || (self.gesture.is_active() && self.has_zoom_overscroll())
    }

    #[must_use]
    pub(super) fn is_elastic_pitch_active(&self) -> bool {
        self.has_elastic_scalar_spring(MOMENTUM_PITCH) || (self.gesture.is_active() && self.has_pitch_overscroll())
    }

    #[must_use]
    pub(super) fn is_elastic_bearing_active(&self) -> bool {
        self.has_elastic_scalar_spring(MOMENTUM_BEARING) || (self.gesture.is_active() && self.has_bearing_overscroll())
    }

    #[must_use]
    pub(super) fn has_any_elastic_active(&self) -> bool {
        self.is_elastic_pan_active()
            || self.is_elastic_zoom_active()
            || self.is_elastic_pitch_active()
            || self.is_elastic_bearing_active()
    }
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;

    use super::*;

    #[test]
    fn elastic_axis_step_is_continuous_invertible_and_catches_mid_bounce() {
        let axis = ElasticAxis::new(2.0, 22.0, 0.0, 25.5, 0.75, 0.55, ZOOM_EPS);

        let z1 = axis.step(22.0, 0.5);
        assert!(z1 > 22.0 && z1 < 22.75);
        assert_abs_diff_eq!(z1 - 22.0, rubber_band(0.5, axis.d_high, axis.resistance), epsilon = 1e-12);

        let z2 = axis.step(z1, 0.5);
        assert!(z2 > z1 && z2 < 22.75);
        assert_abs_diff_eq!(z2 - 22.0, rubber_band(1.0, axis.d_high, axis.resistance), epsilon = 1e-12);

        let z3 = axis.step(z2, -1.0);
        assert_abs_diff_eq!(z3, 22.0, epsilon = 1e-12);

        let z_catch = axis.step(22.35, 0.0);
        assert_abs_diff_eq!(z_catch, 22.35, epsilon = 1e-9);
        let z_more = axis.step(z_catch, 0.2);
        assert!(z_more > z_catch && z_more < 22.75);
    }

    #[test]
    fn elastic_axis_step_crosses_zero_smoothly_for_locked_bearing() {
        let d = 15.0_f64.to_radians();
        let axis = ElasticAxis::new(0.0, 0.0, -d, d, d, 0.45, BEARING_EPS);

        let pos = axis.step(0.0, 20.0_f64.to_radians());
        assert!(pos > 0.0 && pos < d);
        let neg = axis.step(pos, -40.0_f64.to_radians());
        assert!(neg < 0.0 && neg > -d);
        assert_abs_diff_eq!(neg, -rubber_band(20.0_f64.to_radians(), d, axis.resistance), epsilon = 1e-12);
    }
}
