//! Interactive elastic gesture steps and release/wall spring construction
//! backed by the unified [`crate::camera::constraints`] domain.

use std::f64::consts::PI;

use mln_style::geo::{LatLng, WrapMode};

use super::Transform;
use super::momentum::{MOMENTUM_BEARING, MOMENTUM_PITCH, MOMENTUM_ZOOM};
use crate::camera::CameraMomentum;
use crate::camera::constraints::{
    AxisDomain, BEARING_EPS, PanSpace, bearing_lock_axis, coast_axis, pitch_axis, zoom_axis,
};
pub(super) use crate::camera::constraints::{AxisSpringPlan, PanSpringPlan, ReleaseSprings};
use crate::geo::ScreenCoordinate;

impl Transform {
    pub(super) fn elastic_zoom_axis(&self, latitude: f64) -> AxisDomain {
        zoom_axis(&self.state, latitude, false)
    }

    pub(super) fn elastic_pitch_axis(&self, zoom: f64, latitude: f64, globe: bool) -> AxisDomain {
        pitch_axis(&self.state, zoom, latitude, globe)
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
        mln_style::math::wrap(self.view().bearing_rad() - mln_style::math::deg2rad(locked_deg), -PI, PI)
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
        let next_offset = bearing_lock_axis(&self.state).step(offset_rad, mln_style::math::deg2rad(bearing_delta_deg));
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

        // 4. Locked-bearing overscroll (in CW bearing radians around locked_bearing).
        if elasticity.bearing.is_enabled()
            && self.bearing_locked
            && !self.has_bearing_return_transition()
            && let Some(locked_deg) = self.state.limits().bearing.locked_bearing()
        {
            let locked_rad = mln_style::math::deg2rad(locked_deg);
            let offset = mln_style::math::wrap(self.view().bearing_rad() - locked_rad, -PI, PI);
            if offset.abs() < elasticity.bearing.max_overscroll_rad() {
                let v_raw = if cancel {
                    0.0
                } else {
                    momentum.and_then(|m| m.bearing.glide.as_ref()).map_or(0.0, |g| g.velocity * PI / 180.0)
                };
                if let Some(mut plan) =
                    bearing_lock_axis(&self.state).spring_from_release(offset, v_raw, elasticity.bearing.spring())
                {
                    plan.rest += locked_rad;
                    plan.phys_min += locked_rad;
                    plan.phys_max += locked_rad;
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
