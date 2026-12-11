//! Interactive elastic rubber-band overscroll, spring-back on release, and
//! velocity-preserving momentum wall-cushioning for zoom, pitch, and locked
//! bearing limits.

use std::f64::consts::PI;
use std::time::Duration;

use mln_style::geo::{LatLng, WrapMode};
use mln_style::time::Instant;

use super::gesture::GestureSerial;
use super::transition::{FrameFn, LimitSettle, TransitionSpec};
use super::{BEARING, CENTER, PITCH, Transform, ZOOM};
use crate::camera::constants::{MAX_ZOOM, PITCH_MIN};
use crate::camera::{
    AnchoredMomentum, AnimationOptions, CameraMomentum, CameraOptions, Spring, rubber_band, rubber_band_inv,
};
use crate::geo::ScreenCoordinate;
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

/// Anchor preserved for elastic spring-back.
#[derive(Clone, Copy, Debug)]
pub(super) enum ElasticAnchor {
    /// Raw top-left screen anchor (y down) supplied by an interactive gesture.
    Raw(ScreenCoordinate),
    /// Already-conditioned anchor `(point_yup, lat_lng, height)` carried from
    /// a caught spring so lifting without moving does not re-condition the
    /// pivot.
    Resolved { point: ScreenCoordinate, lat_lng: LatLng, height: f64 },
}

/// Interactive rubber-band tracking state for a single axis.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ElasticAxisState {
    /// Virtual raw pull past the resting limit (`> 0` above upper limit,
    /// `< 0` below lower limit, `0.0` inside resting limits).
    pub(super) virtual_pull: f64,
    /// Last gesture anchor on this axis, preserved for spring-back.
    pub(super) anchor: Option<ElasticAnchor>,
}

/// Interactive elastic overscroll state across zoom, pitch, and locked bearing.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ElasticState {
    pub(super) zoom: ElasticAxisState,
    pub(super) pitch: ElasticAxisState,
    pub(super) bearing: ElasticAxisState,
}

impl ElasticState {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Drops any carried `Resolved` anchor once a gesture actually moves the
    /// camera (so stale world locations are not reused after a pan or turn).
    pub(super) fn clear_resolved_anchors(&mut self) {
        for axis in [&mut self.zoom, &mut self.pitch, &mut self.bearing] {
            if matches!(axis.anchor, Some(ElasticAnchor::Resolved { .. })) {
                axis.anchor = None;
            }
        }
    }

    pub(super) fn has_bearing_pull(&self) -> bool {
        self.bearing.virtual_pull != 0.0
    }
}

/// Parameters for one axis of an analytical spring-back transition.
#[derive(Clone, Copy, Debug)]
pub(super) struct AxisSpringPlan {
    /// Resting limit value (zoom level, pitch radians, or bearing degrees).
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
    fn sample(&self, elapsed_secs: f64, finished: bool) -> f64 {
        if finished || self.duration.is_zero() || elapsed_secs >= self.duration.as_secs_f64() {
            return self.rest;
        }
        let (disp, _) = self.spring.sample(self.x0, self.v0, elapsed_secs);
        mln_style::math::clamp_f64(self.rest + disp, self.phys_min, self.phys_max)
    }
}

/// Combined spring-back plan for one or more overscrolled axes.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ElasticSpringPlan {
    pub(super) zoom: Option<AxisSpringPlan>,
    pub(super) pitch: Option<AxisSpringPlan>,
    pub(super) bearing: Option<AxisSpringPlan>,
    pub(super) anchor: Option<ElasticAnchor>,
}

impl ElasticSpringPlan {
    pub(super) fn is_empty(&self) -> bool {
        self.zoom.is_none() && self.pitch.is_none() && self.bearing.is_none()
    }

    pub(super) fn duration(&self) -> Duration {
        let mut d = Duration::ZERO;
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
            zoom: self.zoom.is_some(),
            pitch: self.pitch.is_some(),
            bearing: self.bearing.is_some(),
            ..CameraParts::default()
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
/// Automatically reconstructs `state.virtual_pull` via [`rubber_band_inv`]
/// whenever `current` does not match the stored pull (for example, catching
/// an overscrolled camera mid-spring-back or after a terrain hard cap).
pub(super) fn step_elastic_axis(
    current: f64,
    delta: f64,
    bounds: ElasticAxisBounds,
    state: &mut ElasticAxisState,
) -> f64 {
    let ElasticAxisBounds { rest_min, rest_max, d_low, d_high, resistance } = bounds;
    let rest_min = rest_min.min(rest_max);
    let d_low = d_low.max(0.0);
    let d_high = d_high.max(0.0);
    let c = resistance.clamp(0.0, 1.0);

    // Current displayed overscroll outside [rest_min, rest_max].
    let u0 = if current > rest_max + 1e-12 {
        current - rest_max
    } else if current < rest_min - 1e-12 {
        current - rest_min
    } else {
        0.0
    };

    // Reconstruct the unresisted position (handles mid-bounce catch with zero
    // jump as well as dynamic resting-limit shifts), add `delta`, then apply
    // the wall resistance once.
    let raw_current = if u0 == 0.0 {
        state.virtual_pull = 0.0;
        current
    } else {
        let (wall, d_active) = if u0 > 0.0 { (rest_max, d_high) } else { (rest_min, d_low) };
        if d_active <= 0.0 || c <= 0.0 {
            state.virtual_pull = 0.0;
            wall
        } else {
            let expected = rubber_band(state.virtual_pull, d_active, c);
            if (expected - u0).abs() > 1e-5 {
                state.virtual_pull = rubber_band_inv(u0, d_active, c);
            }
            wall + state.virtual_pull
        }
    };

    let raw_next = raw_current + delta;
    if raw_next > rest_max {
        let pull = raw_next - rest_max;
        if d_high > 0.0 && c > 0.0 {
            state.virtual_pull = pull;
            rest_max + rubber_band(pull, d_high, c)
        } else {
            state.virtual_pull = 0.0;
            rest_max
        }
    } else if raw_next < rest_min {
        let pull = raw_next - rest_min;
        if d_low > 0.0 && c > 0.0 {
            state.virtual_pull = pull;
            rest_min + rubber_band(pull, d_low, c)
        } else {
            state.virtual_pull = 0.0;
            rest_min
        }
    } else {
        state.virtual_pull = 0.0;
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

impl Transform {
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

    /// Maps a raw interactive zoom delta (`scale.log2()`) through zoom
    /// rubber-band elasticity.
    pub(super) fn elastic_step_zoom(&mut self, zoom_delta: f64, anchor: Option<ScreenCoordinate>) -> f64 {
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let current = self.view().zoom();
        let (rest_min, rest_max, _, _, d_low, d_high) = self.elastic_zoom_bounds(lat);
        let resistance = self.state.limits().elasticity.zoom.resistance;
        let next = step_elastic_axis(
            current,
            zoom_delta,
            ElasticAxisBounds { rest_min, rest_max, d_low, d_high, resistance },
            &mut self.elastic.zoom,
        );
        if self.elastic.zoom.virtual_pull == 0.0 {
            self.elastic.zoom.anchor = None;
        } else if zoom_delta != 0.0 || !matches!(self.elastic.zoom.anchor, Some(ElasticAnchor::Resolved { .. })) {
            self.elastic.zoom.anchor = anchor.map(ElasticAnchor::Raw);
        }
        next
    }

    /// Maps a raw interactive pitch delta (degrees) through pitch rubber-band
    /// elasticity evaluated at `resolved_zoom`, returning the target pitch in
    /// degrees.
    pub(super) fn elastic_step_pitch(
        &mut self,
        pitch_delta_deg: f64,
        resolved_zoom: f64,
        anchor: Option<ScreenCoordinate>,
    ) -> f64 {
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let globe = self.is_globe_at_zoom(resolved_zoom);
        let current = self.view().pitch();
        let (rest_min, rest_max, _, _, d_low, d_high) = self.elastic_pitch_bounds(resolved_zoom, lat, globe);
        let resistance = self.state.limits().elasticity.pitch.resistance;
        let next_rad = step_elastic_axis(
            current,
            mln_style::math::deg2rad(pitch_delta_deg),
            ElasticAxisBounds { rest_min, rest_max, d_low, d_high, resistance },
            &mut self.elastic.pitch,
        );
        if self.elastic.pitch.virtual_pull == 0.0 {
            self.elastic.pitch.anchor = None;
        } else if pitch_delta_deg != 0.0 || !matches!(self.elastic.pitch.anchor, Some(ElasticAnchor::Resolved { .. })) {
            self.elastic.pitch.anchor = anchor.map(ElasticAnchor::Raw);
        }
        mln_style::math::rad2deg(next_rad)
    }

    /// Maps a raw interactive bearing delta (degrees) against a locked bearing
    /// through bearing rubber-band elasticity, returning the target bearing in
    /// degrees, or `None` if bearing is outside the elastic band (e.g. still
    /// returning from an unlocked zoom).
    pub(super) fn elastic_step_bearing(
        &mut self,
        bearing_delta_deg: f64,
        locked_deg: f64,
        anchor: Option<ScreenCoordinate>,
    ) -> Option<f64> {
        let cfg = self.state.limits().elasticity.bearing;
        if !cfg.is_enabled() {
            self.elastic.bearing.virtual_pull = 0.0;
            self.elastic.bearing.anchor = None;
            return None;
        }
        let current_deg = -mln_style::math::rad2deg(self.view().angle());
        let offset_rad = mln_style::math::deg2rad(mln_style::math::wrap(current_deg - locked_deg, -180.0, 180.0));
        let max_over_rad = cfg.max_overscroll_rad();
        // If the camera is far from the locked bearing (for instance mid-return
        // after zooming down from an unlocked zoom), leave it to the bearing
        // return ease rather than snapping into the elastic band.
        if offset_rad.abs() >= max_over_rad {
            self.elastic.bearing.virtual_pull = 0.0;
            self.elastic.bearing.anchor = None;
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
            &mut self.elastic.bearing,
        );
        if self.elastic.bearing.virtual_pull == 0.0 {
            self.elastic.bearing.anchor = None;
        } else if bearing_delta_deg != 0.0
            || !matches!(self.elastic.bearing.anchor, Some(ElasticAnchor::Resolved { .. }))
        {
            self.elastic.bearing.anchor = anchor.map(ElasticAnchor::Raw);
        }
        Some(locked_deg + mln_style::math::rad2deg(next_offset_rad))
    }

    /// Re-synchronizes pitch virtual pull after `keep_clear_of_ground` may have
    /// lowered pitch to preserve terrain eye clearance (Envelope 1 hard cap).
    pub(super) fn sync_elastic_pitch_after_terrain(&mut self) {
        if self.elastic.pitch.virtual_pull == 0.0 {
            return;
        }
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let zoom = self.view().zoom();
        let globe = self.view().is_globe();
        let (rest_min, rest_max, _, _, d_low, d_high) = self.elastic_pitch_bounds(zoom, lat, globe);
        let pitch = self.view().pitch();
        let c = self.state.limits().elasticity.pitch.resistance;
        if pitch > rest_max + 1e-12 && d_high > 0.0 && c > 0.0 {
            self.elastic.pitch.virtual_pull = rubber_band_inv(pitch - rest_max, d_high, c);
        } else if pitch < rest_min - 1e-12 && d_low > 0.0 && c > 0.0 {
            self.elastic.pitch.virtual_pull = rubber_band_inv(pitch - rest_min, d_low, c);
        } else {
            self.elastic.pitch.virtual_pull = 0.0;
            self.elastic.pitch.anchor = None;
        }
    }

    /// Inspects the camera on gesture release (`End` / `Cancel`) and builds an
    /// [`ElasticSpringPlan`] for any axis currently overscrolled past its
    /// resting limit.
    ///
    /// For any overscrolled axis, transfers its release velocity (scaled by the
    /// rubber-band slope) from `momentum` into the spring and suppresses
    /// friction glide/snap on that axis so momentum does not fight the spring.
    pub(super) fn elastic_release_plan(
        &mut self,
        mut momentum: Option<&mut CameraMomentum>,
        cancel: bool,
    ) -> ElasticSpringPlan {
        let elasticity = self.state.limits().elasticity;
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let zoom = self.view().zoom();
        let globe = self.view().is_globe();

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
            let zoom_anchor =
                momentum.as_deref().and_then(|m| m.zoom.anchor).map(ElasticAnchor::Raw).or(self.elastic.zoom.anchor);
            if let Some(m) = momentum.as_deref_mut() {
                m.zoom = AnchoredMomentum::default();
            }
            plan.zoom =
                Some(AxisSpringPlan { rest, x0, v0, phys_min: z_phys_min, phys_max: z_phys_max, spring, duration });
            plan.anchor = plan.anchor.or(zoom_anchor);
        }

        // Pitch overscroll (evaluate resting ceiling at landed resting zoom if
        // zoom is also springing back, so both land in a mutually legal pose).
        let rest_zoom = plan.zoom.map_or(zoom, |z| z.rest);
        let rest_globe = self.is_globe_at_zoom(rest_zoom);
        let (p_min, p_max, p_phys_min, p_phys_max, p_d_low, p_d_high) =
            self.elastic_pitch_bounds(rest_zoom, lat, rest_globe);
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
            let pitch_anchor =
                momentum.as_deref().and_then(|m| m.pitch.anchor).map(ElasticAnchor::Raw).or(self.elastic.pitch.anchor);
            if let Some(m) = momentum.as_deref_mut() {
                m.pitch = AnchoredMomentum::default();
            }
            plan.pitch =
                Some(AxisSpringPlan { rest, x0, v0, phys_min: p_phys_min, phys_max: p_phys_max, spring, duration });
            plan.anchor = plan.anchor.or(pitch_anchor);
        }

        // Locked bearing elastic overscroll (only when actively rubber-banded
        // during this gesture, or within the elastic band while locked).
        if self.bearing_locked
            && elasticity.bearing.is_enabled()
            && let Some(locked_deg) = self.state.limits().bearing.locked_bearing()
        {
            let current_deg = -mln_style::math::rad2deg(self.view().angle());
            let offset_deg = mln_style::math::wrap(current_deg - locked_deg, -180.0, 180.0);
            let offset_rad = mln_style::math::deg2rad(offset_deg);
            let max_over_rad = elasticity.bearing.max_overscroll_rad();
            let had_bearing_pull = self.elastic.bearing.virtual_pull != 0.0;
            if offset_rad.abs() > 1e-6 && (had_bearing_pull || offset_rad.abs() < max_over_rad) {
                let v_raw_rad = if cancel {
                    0.0
                } else {
                    momentum
                        .as_deref()
                        .and_then(|m| m.bearing.glide.as_ref())
                        .map_or(0.0, |g| mln_style::math::deg2rad(g.velocity))
                };
                let d_side = max_over_rad;
                let spring = elasticity.bearing.spring();
                let v0_rad = cap_spring_velocity(
                    offset_rad,
                    displayed_release_velocity(v_raw_rad, offset_rad, d_side, elasticity.bearing.resistance),
                    spring,
                    d_side * 0.98,
                );
                let duration = spring.settling_duration(offset_rad, v0_rad, ANGLE_POS_EPS, ANGLE_VEL_EPS);
                let bearing_anchor = momentum
                    .as_deref()
                    .and_then(|m| m.bearing.anchor)
                    .map(ElasticAnchor::Raw)
                    .or(self.elastic.bearing.anchor);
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
        }

        let _ = globe;
        plan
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
                zoom: Some(AxisSpringPlan { rest: wall, x0: 0.0, v0, phys_min, phys_max, spring, duration }),
                pitch: None,
                bearing: None,
                anchor: anchor.map(ElasticAnchor::Raw),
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
                zoom: None,
                pitch: Some(AxisSpringPlan { rest: wall_rad, x0: 0.0, v0, phys_min, phys_max, spring, duration }),
                bearing: None,
                anchor: anchor.map(ElasticAnchor::Raw),
            },
            gesture,
        });
        true
    }

    /// Starts an analytical spring-back transition (`LimitSettle::Elastic`) for
    /// `plan`. When `allow_anchor` is false (e.g. a concurrent pan momentum
    /// owns `CENTER`), the spring omits `anchor` so it does not cancel the pan.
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
        let (raw_anchor, resolved_anchor) = if allow_anchor {
            match plan.anchor {
                Some(ElasticAnchor::Raw(a)) => (Some(a), None),
                Some(ElasticAnchor::Resolved { point, lat_lng, height }) => (None, Some((point, lat_lng, height))),
                None => (None, None),
            }
        } else {
            (None, None)
        };
        let camera = CameraOptions {
            zoom: plan.zoom.map(|z| z.rest),
            pitch: plan.pitch.map(|p| mln_style::math::rad2deg(p.rest)),
            bearing: plan.bearing.map(|b| b.rest),
            anchor: raw_anchor,
            ..CameraOptions::default()
        };
        let frame: FrameFn = Box::new(move |_state, k| {
            let finished = k >= 1.0;
            let elapsed_secs = k * total_secs;
            CameraOptions {
                zoom: plan.zoom.map(|z| z.sample(elapsed_secs, finished)),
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
                        resolved_anchor,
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
            if plan.zoom.is_some() {
                transition.moving_fields |= ZOOM;
            }
            if plan.pitch.is_some() {
                transition.moving_fields |= PITCH;
            }
            if plan.bearing.is_some() {
                transition.moving_fields |= BEARING;
            }
            if camera.anchor.is_some() || resolved_anchor.is_some() {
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
            self.start_elastic_spring(&bounce.plan, now, bounce.gesture, !center_momentum_active);
        }
    }

    /// Whether any running momentum currently owns `CENTER` (pan or an
    /// anchored scalar glide), in which case elastic springs omit `anchor` so
    /// they do not replace the running momentum.
    pub(super) fn has_active_center_momentum(&self) -> bool {
        self.transitions.iter().any(|t| t.momentum.is_some() && t.fields & CENTER != 0)
    }

    /// Whether zoom is currently in an active elastic pull or spring-back.
    #[must_use]
    pub(super) fn is_elastic_zoom_active(&self) -> bool {
        self.elastic.zoom.virtual_pull != 0.0 || self.has_elastic_axis(ZOOM)
    }

    /// Whether pitch is currently in an active elastic pull or spring-back.
    #[must_use]
    pub(super) fn is_elastic_pitch_active(&self) -> bool {
        self.elastic.pitch.virtual_pull != 0.0 || self.has_elastic_axis(PITCH)
    }

    /// Whether locked bearing is currently in an active elastic pull or
    /// spring-back.
    #[must_use]
    pub(super) fn is_elastic_bearing_active(&self) -> bool {
        self.elastic.bearing.virtual_pull != 0.0 || self.has_elastic_axis(BEARING)
    }

    /// Seeds `self.elastic` virtual pulls from the camera's current overscroll
    /// (for example when a new gesture catches a mid-bounce spring on
    /// `GesturePhase::Begin`), so subsequent gesture frames on other axes keep
    /// the caught overscroll without snapping.
    pub(super) fn seed_elastic_from_current_pose(&mut self, anchor: Option<ElasticAnchor>) {
        let elasticity = self.state.limits().elasticity;
        if !elasticity.is_enabled() {
            return;
        }
        let lat = self.view().center(WrapMode::Unwrapped).latitude();
        let zoom = self.view().zoom();
        let globe = self.view().is_globe();

        let (z_min, z_max, _, _, z_d_low, z_d_high) = self.elastic_zoom_bounds(lat);
        if zoom > z_max + 1e-9 && z_d_high > 0.0 && elasticity.zoom.resistance > 0.0 {
            self.elastic.zoom.virtual_pull = rubber_band_inv(zoom - z_max, z_d_high, elasticity.zoom.resistance);
            if anchor.is_some() {
                self.elastic.zoom.anchor = anchor;
            }
        } else if zoom < z_min - 1e-9 && z_d_low > 0.0 && elasticity.zoom.resistance > 0.0 {
            self.elastic.zoom.virtual_pull = rubber_band_inv(zoom - z_min, z_d_low, elasticity.zoom.resistance);
            if anchor.is_some() {
                self.elastic.zoom.anchor = anchor;
            }
        }

        let (p_min, p_max, _, _, p_d_low, p_d_high) = self.elastic_pitch_bounds(zoom, lat, globe);
        let pitch = self.view().pitch();
        if pitch > p_max + 1e-9 && p_d_high > 0.0 && elasticity.pitch.resistance > 0.0 {
            self.elastic.pitch.virtual_pull = rubber_band_inv(pitch - p_max, p_d_high, elasticity.pitch.resistance);
            if anchor.is_some() {
                self.elastic.pitch.anchor = anchor;
            }
        } else if pitch < p_min - 1e-9 && p_d_low > 0.0 && elasticity.pitch.resistance > 0.0 {
            self.elastic.pitch.virtual_pull = rubber_band_inv(pitch - p_min, p_d_low, elasticity.pitch.resistance);
            if anchor.is_some() {
                self.elastic.pitch.anchor = anchor;
            }
        }

        if self.bearing_locked
            && elasticity.bearing.is_enabled()
            && let Some(locked_deg) = self.state.limits().bearing.locked_bearing()
        {
            let current_deg = -mln_style::math::rad2deg(self.view().angle());
            let offset_rad = mln_style::math::deg2rad(mln_style::math::wrap(current_deg - locked_deg, -180.0, 180.0));
            let max_over_rad = elasticity.bearing.max_overscroll_rad();
            if offset_rad.abs() > 1e-6 && offset_rad.abs() < max_over_rad {
                self.elastic.bearing.virtual_pull =
                    rubber_band_inv(offset_rad, max_over_rad, elasticity.bearing.resistance);
                if anchor.is_some() {
                    self.elastic.bearing.anchor = anchor;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;

    use super::*;

    #[test]
    fn step_elastic_axis_is_continuous_invertible_and_catches_mid_bounce() {
        let mut state = ElasticAxisState::default();
        let bounds = ElasticAxisBounds { rest_min: 2.0, rest_max: 22.0, d_low: 0.75, d_high: 0.75, resistance: 0.55 };

        // Pulling past max_zoom resists asymptotically below max_zoom + d_high.
        let z1 = step_elastic_axis(22.0, 0.5, bounds, &mut state);
        assert!(z1 > 22.0 && z1 < 22.75);
        assert_abs_diff_eq!(z1 - 22.0, rubber_band(0.5, bounds.d_high, bounds.resistance), epsilon = 1e-12);

        // Pulling another +0.5 continues monotonically.
        let z2 = step_elastic_axis(z1, 0.5, bounds, &mut state);
        assert!(z2 > z1 && z2 < 22.75);
        assert_abs_diff_eq!(z2 - 22.0, rubber_band(1.0, bounds.d_high, bounds.resistance), epsilon = 1e-12);

        // Pulling back by -1.0 returns cleanly to exact rest_max with zero dead zone.
        let z3 = step_elastic_axis(z2, -1.0, bounds, &mut state);
        assert_abs_diff_eq!(z3, 22.0, epsilon = 1e-12);
        assert_eq!(state.virtual_pull, 0.0);

        // Mid-bounce catch: clear stored pull, grab while displayed at 22.35,
        // apply delta 0.0 -> zero jump!
        let mut caught = ElasticAxisState::default();
        let z_catch = step_elastic_axis(22.35, 0.0, bounds, &mut caught);
        assert_abs_diff_eq!(z_catch, 22.35, epsilon = 1e-9);
        assert!(caught.virtual_pull > 0.0);

        // Pulling further from the caught point increases smoothly without jumping.
        let z_more = step_elastic_axis(z_catch, 0.2, bounds, &mut caught);
        assert!(z_more > 22.35 && z_more < 22.75);
    }

    #[test]
    fn step_elastic_axis_crosses_zero_smoothly_for_locked_bearing() {
        let mut state = ElasticAxisState::default();
        let d = 15.0_f64.to_radians();
        let c = 0.45;
        let bounds = ElasticAxisBounds { rest_min: 0.0, rest_max: 0.0, d_low: d, d_high: d, resistance: c };

        // Twist +10° against lock at 0°.
        let a1 = step_elastic_axis(0.0, 10.0_f64.to_radians(), bounds, &mut state);
        assert!(a1 > 0.0 && a1 < d);

        // Twist -20° back across 0° into negative overscroll.
        let a2 = step_elastic_axis(a1, -20.0_f64.to_radians(), bounds, &mut state);
        assert!(a2 < 0.0 && a2 > -d);
        assert_abs_diff_eq!(a2, rubber_band(-10.0_f64.to_radians(), d, c), epsilon = 1e-12);
    }
}
