use constants::TILE_SIZE_D;
use glam::{DQuat, DVec3};
use mln_style::constants;
use mln_style::crs::{WorldBox, WorldMapping};
use mln_style::error::Error;
use mln_style::geo::{LatLng, LatLngBounds, WrapMode};
use mln_style::geometry::Point;
use mln_style::size::Size;

use crate::camera::camera::{CameraOptions, FreeCameraOptions};
use crate::camera::camera_limits::CameraLimits;
use crate::camera::camera_pose::CameraPose;
use crate::camera::camera_projection::CameraProjection;
use crate::camera::ground::GroundHit;
use crate::camera::map_view::ViewProjection;
use crate::camera::mode::ConstrainMode;
use crate::camera::vertical_perspective_projection::VerticalPerspectiveProjection;
use crate::camera::view::{
    NorthOrientation, View, ViewParams, center_offset, max_mercator_horizon_angle, scale_zoom, zoom_scale,
};
use crate::geo::{EdgeInsets, ScreenCoordinate, world_size};

/// Where a non-Mercator world keeps the center: `bounds` as a box in its world
/// square, or the projection's valid world box without bounds (or for bounds
/// that the projection has no place for).
fn center_world_box(world: &WorldMapping, bounds: Option<&LatLngBounds>) -> WorldBox {
    let valid = world.valid_world_box();
    let Some(bounds) = bounds else {
        return valid;
    };
    if world.is_mercator() {
        return valid;
    }
    let world_box = world.lng_lat_box_to_world_box(bounds);
    let WorldBox { min, max } = world_box;
    if [min.x, min.y, max.x, max.y].iter().all(|edge| edge.is_finite()) { world_box } else { valid }
}

/// Camera properties applied together in one [`TransformState::place_camera`]
/// rebuild.
#[derive(Clone, Copy, Default)]
pub(crate) struct CameraPlacement {
    pub(crate) padding: Option<EdgeInsets>,
    pub(crate) fov: Option<f64>,
    pub(crate) angle: Option<f64>,
    pub(crate) roll: Option<f64>,
    pub(crate) pitch: Option<f64>,
    pub(crate) center_altitude: Option<f64>,
    pub(crate) lat_lng_zoom: Option<(LatLng, f64)>,
}

/// A map's camera with the limits that constrain it: the [`View`] it shows
/// now, and the bounds, zoom, pitch and field of view it may move within.
///
/// Maximum latitude (degrees) allowed during interactive elastic Mercator pan
/// overscroll, strictly below the ±90° pole singularity so `center_offset` and
/// `unproject_from_center` stay finite and invertible.
pub(crate) const MAX_ELASTIC_MERCATOR_LAT: f64 = 89.5;

/// Maximum latitude (degrees) allowed during interactive elastic globe pole
/// overscroll when resting `max_latitude` is below 90°.
pub(crate) const MAX_ELASTIC_GLOBE_LAT: f64 = 89.9;

/// Resting and physical limits for a single 1D spatial coordinate axis (world
/// pixels on flat projections, or degrees on the globe).
#[derive(Clone, Copy, Debug)]
pub(crate) struct SpatialAxisBounds {
    pub(crate) rest_min: f64,
    pub(crate) rest_max: f64,
    pub(crate) phys_min: f64,
    pub(crate) phys_max: f64,
}

impl SpatialAxisBounds {
    fn new(rest_min: f64, rest_max: f64, phys_min: f64, phys_max: f64) -> Self {
        Self { rest_min, rest_max, phys_min, phys_max }
    }
}

/// Setters ignore numbers that aren't finite.
#[derive(Clone, Debug, PartialEq)]
pub struct TransformState {
    view: View,
    limits: CameraLimits,
    /// Where a world that doesn't wrap keeps the center, in its world square:
    /// the bounds' box, or the whole square.
    center_world_box: WorldBox,
    /// Temporarily relaxes zoom clamping in `lat_lng_zoom_params` from resting
    /// limits to the physical zoom envelope during interactive elastic
    /// gestures and spring-back frames.
    elastic_zoom: bool,
    /// Temporarily relaxes positional pan/bounds clamping in
    /// `lat_lng_zoom_params` and `move_lat_lng_at` from resting bounds to the
    /// physical envelope during interactive elastic pan gestures and
    /// spring-back frames.
    elastic_pan: bool,
}

impl Default for TransformState {
    fn default() -> Self {
        TransformState::new(ConstrainMode::HeightOnly)
    }
}

impl TransformState {
    #[must_use]
    pub(crate) fn new(constrain_mode: ConstrainMode) -> Self {
        TransformState {
            view: View::new(ViewParams::new()),
            limits: CameraLimits { constrain_mode, ..CameraLimits::default() },
            center_world_box: WorldBox::FULL,
            elastic_zoom: false,
            elastic_pan: false,
        }
    }

    /// A state that shows `params` within `limits`, as they are.
    pub(crate) fn from_parts(params: ViewParams, limits: &CameraLimits) -> Self {
        let center_world_box = center_world_box(params.projection.world(), limits.bounds.as_ref());
        let mut state = TransformState {
            view: View::new(params),
            limits: *limits,
            center_world_box,
            elastic_zoom: false,
            elastic_pan: false,
        };
        state.update(|_| ());
        state
    }

    /// The view the camera shows now.
    #[must_use]
    pub fn view(&self) -> &View {
        &self.view
    }

    /// Changes the view's parameters with `change`, and remakes the view if
    /// they changed.
    fn update(&mut self, change: impl FnOnce(&mut ViewParams)) {
        let mut params = self.view.params().clone();
        change(&mut params);
        params.center_wrap = if params.projection.globe_transition() > 0.0 && self.limits.bounds.is_none() {
            WrapMode::Wrapped
        } else {
            WrapMode::Unwrapped
        };
        if params != *self.view.params() {
            self.view = View::new(params);
        }
    }

    // MARK: - Projection

    /// Sets what the view draws in: a built-in projection, as the style
    /// evaluates it at the zoom, or a registered projection. The center and
    /// orientation keep their values as far as the new projection's limits
    /// allow.
    pub fn set_projection(&mut self, projection: ViewProjection) {
        if projection == self.view.params().projection {
            return;
        }
        let previous_transition = self.view.projection_transition();
        let world_changed = projection.world() != self.view.world();
        // The center to keep through a change of world, found in the old one.
        let center = self.view.center(WrapMode::Unwrapped);
        let zoom = self.view.zoom();
        self.update(|p| p.projection = projection);
        if world_changed {
            self.center_world_box = center_world_box(self.view.world(), self.limits.bounds.as_ref());
        }
        // The globe allows lower zooms, latitudes past Mercator's, a center on
        // another world copy, and higher apparent zoom away from the equator,
        // so Mercator's positional and orientation limits apply again on exit.
        let leaves_globe = self.view.projection_transition() == 0.0 && previous_transition > 0.0;
        if self.view.size().is_empty() {
            return;
        }
        if world_changed {
            self.set_lat_lng_zoom(&center, zoom);
        } else if leaves_globe {
            let wrap_mode = if self.limits.bounds.is_none() { WrapMode::Wrapped } else { WrapMode::Unwrapped };
            let center = self.view.center(wrap_mode);
            self.set_lat_lng_zoom(&center, zoom);
        }
        if world_changed || leaves_globe {
            let landed = self.view.center(WrapMode::Unwrapped);
            let landed_zoom = self.view.zoom();
            let globe = self.view.is_globe();
            let pitch = mln_style::math::clamp_f64(
                self.view.pitch(),
                self.limits.min_pitch,
                self.max_pitch_at(landed_zoom, landed.latitude(), globe),
            );
            self.set_pitch(pitch);
            if let Some(locked) = self.locked_angle_at(landed_zoom, landed.latitude(), globe) {
                self.set_angle(locked);
            }
        }
    }

    /// Updates the projection field right before a camera placement rebuilds
    /// the pose, without eagerly re-clamping the previous pose first.
    pub(crate) fn set_projection_raw(&mut self, projection: ViewProjection) {
        if projection == self.view.params().projection {
            return;
        }
        let world_changed = projection.world() != self.view.world();
        self.update(|p| p.projection = projection);
        if world_changed {
            self.center_world_box = center_world_box(self.view.world(), self.limits.bounds.as_ref());
        }
    }

    // MARK: - Free camera

    fn update_state_from_camera(&mut self, camera: &CameraPose) {
        let position = camera.position;
        let DVec3 { x: dx, y: dy, z: dz } = camera.forward();

        let (new_roll, mut new_pitch, mut new_bearing) = camera.orientation_angles();
        new_pitch = mln_style::math::clamp_f64(new_pitch, self.limits.min_pitch, self.limits.max_pitch.max());

        // The zoom from the camera's altitude, and how far along its line of
        // sight the ground is.
        let center_distance = self.view.camera_to_center_distance();
        let zoom;
        let travel;
        if dz < -1.0e-9 && position.z > 1.0e-9 && new_pitch <= max_mercator_horizon_angle() {
            zoom = (center_distance / (position.z / new_pitch.cos() * TILE_SIZE_D)).log2();
            travel = -position.z / dz;
        } else {
            zoom = 14.0;
            let new_scale = mln_style::math::clamp_f64(2.0f64.powf(zoom), self.min_scale(), self.max_scale());
            travel = center_distance / new_scale / TILE_SIZE_D;
        }

        let world_point = Point::new(position.x + dx * travel, position.y + dy * travel);
        let Ok(center) = self.view.world().lat_lng_from_world(&world_point) else {
            return;
        };
        let zoom = f64::min(zoom, self.limits.max_zoom);
        self.set_lat_lng_zoom(&center, zoom);

        let landed_center = self.view.center(WrapMode::Unwrapped);
        let landed_zoom = self.view.zoom();
        let globe = self.view.is_globe();
        new_pitch = mln_style::math::clamp_f64(
            new_pitch,
            self.limits.min_pitch,
            self.max_pitch_at(landed_zoom, landed_center.latitude(), globe),
        );
        if let Some(locked) = self.locked_angle_at(landed_zoom, landed_center.latitude(), globe) {
            new_bearing = locked;
        }

        // The meters of the center, where the limits put it.
        let world_z = position.z + dz * travel;
        let alt_m = world_z * self.view.world().height_meters_per_world_unit(&landed_center);
        self.set_center_altitude(alt_m);
        self.set_angle(new_bearing);
        self.set_pitch(new_pitch);
        self.set_roll(new_roll);
    }

    /// `position` with its altitude clamped to the zoom range, or `None` for
    /// a position that isn't a number.
    fn constrained_camera_position(&self, position: DVec3) -> Option<DVec3> {
        if position.is_nan() {
            return None;
        }
        let max_world_size = world_size(2.0f64.powf(self.limits.max_zoom));
        let min_world_size = world_size(2.0f64.powf(self.min_zoom()));
        let dist_to_center = self.view.camera_to_center_distance();
        Some(DVec3::new(
            position.x,
            position.y,
            mln_style::math::clamp_f64(position.z, dist_to_center / max_world_size, dist_to_center / min_world_size),
        ))
    }

    /// `orientation` without the twist that a map's camera can't take, or
    /// `None` for an orientation that isn't a rotation or that looks along
    /// its up direction.
    fn constrained_camera_orientation(orientation: DQuat) -> Option<DQuat> {
        if orientation.is_nan() || orientation.length() == 0.0 {
            return None;
        }
        let unit_quat = orientation.normalize();
        CameraPose::orientation_from_frame(unit_quat * DVec3::NEG_Z, unit_quat * DVec3::NEG_Y)
    }

    pub(crate) fn set_free_camera_options(&mut self, options: &FreeCameraOptions) {
        if !self.is_valid() {
            return;
        }

        let mut camera = self.view.camera_pose();
        let mut changed = false;
        if let Some(orientation) = options.orientation
            && orientation != camera.orientation
            && let Some(orientation) = Self::constrained_camera_orientation(orientation)
        {
            camera.orientation = orientation;
            changed = true;
        }

        if let Some(position) = options.position
            && position != camera.position
            && let Some(position) = self.constrained_camera_position(position)
        {
            camera.position = position;
            changed = true;
        }

        if changed {
            self.update_state_from_camera(&camera);
        }
    }

    // MARK: - Dimensions

    pub fn set_size(&mut self, size: Size) {
        self.update(|p| p.size = size);
    }

    pub(crate) fn set_frustum_offset(&mut self, frustum_offset: &EdgeInsets) {
        self.update(|p| p.frustum_offset = *frustum_offset);
    }

    pub(crate) fn set_north_orientation(&mut self, orientation: NorthOrientation) {
        self.update(|p| p.north_orientation = orientation);
    }

    #[must_use]
    pub(crate) fn constrain_mode(&self) -> ConstrainMode {
        self.limits.constrain_mode
    }

    pub(crate) fn set_center_clamped_to_ground(&mut self, clamped: bool) {
        self.update(|p| p.center_clamped_to_ground = clamped);
    }

    #[cfg(test)]
    pub(crate) fn set_padding(&mut self, padding: &EdgeInsets) {
        self.update(|p| p.padding = *padding);
    }

    // MARK: - Camera options

    /// The camera, with `padding` in place of its own if given.
    #[must_use]
    pub(crate) fn camera_options(&self, padding: Option<EdgeInsets>) -> CameraOptions {
        let mut camera = self.view.camera();
        if let Some(padding) = padding {
            camera.padding = padding;
        }
        CameraOptions::from(camera)
    }

    // MARK: - Zoom

    /// Lowest zoom allowed with the map centered at this latitude: the globe
    /// lets the zoom fall below `min_zoom()` toward the poles by the
    /// anchored-zoom adjustment, so the planet keeps its size on screen.
    #[must_use]
    pub(crate) fn min_zoom_at_latitude(&self, latitude: f64) -> f64 {
        self.min_zoom_at_latitude_with(latitude, self.view.is_globe())
    }

    /// [`min_zoom_at_latitude`](Self::min_zoom_at_latitude) for a
    /// camera on the globe or not, whatever the current projection.
    #[must_use]
    pub(crate) fn min_zoom_at_latitude_with(&self, latitude: f64, globe: bool) -> f64 {
        if !globe {
            return self.min_zoom();
        }
        // The globe's constraint never raises the scale, whichever projection
        // the map is in now.
        scale_zoom(self.min_scale()) + VerticalPerspectiveProjection::zoom_adjustment(0.0, latitude)
    }

    /// The center `constrain` would settle on for this one at this zoom: on
    /// the globe the zoom decides how close to a pole the center can be.
    #[must_use]
    pub(crate) fn constrained_center(&self, lat_lng: &LatLng, zoom: f64) -> LatLng {
        if self.constrain_mode() == ConstrainMode::None || !self.view.is_globe() {
            return *lat_lng;
        }
        let max_latitude = VerticalPerspectiveProjection::max_latitude(
            &self.view,
            mln_style::math::clamp_f64(zoom, self.min_zoom_at_latitude(lat_lng.latitude()), self.limits.max_zoom),
        );
        LatLng::saturating(
            mln_style::math::clamp_f64(lat_lng.latitude(), -max_latitude, max_latitude),
            lat_lng.longitude(),
            WrapMode::Unwrapped,
        )
    }

    // MARK: - Limits

    /// The zoom against which dynamic pitch and bearing limits are evaluated:
    /// equator-normalized zoom on the globe, and the camera zoom on flat and
    /// registered projections.
    #[must_use]
    pub(crate) fn apparent_zoom_for(zoom: f64, latitude: f64, globe: bool) -> f64 {
        if globe { zoom + VerticalPerspectiveProjection::zoom_adjustment(latitude, 0.0) } else { zoom }
    }

    /// The camera's current apparent zoom.
    #[must_use]
    pub(crate) fn apparent_zoom(&self) -> f64 {
        Self::apparent_zoom_for(
            self.view.zoom(),
            self.view.center(WrapMode::Unwrapped).latitude(),
            self.view.is_globe(),
        )
    }

    /// Resting maximum pitch (in radians) at `(zoom, latitude, globe)`.
    #[must_use]
    pub(crate) fn max_pitch_at(&self, zoom: f64, latitude: f64, globe: bool) -> f64 {
        self.limits.max_pitch_at(Self::apparent_zoom_for(zoom, latitude, globe))
    }

    /// Resting maximum pitch (in radians) at the camera's current state.
    #[must_use]
    pub(crate) fn max_pitch_now(&self) -> f64 {
        self.limits.max_pitch_at(self.apparent_zoom())
    }

    /// Locked bearing in degrees at `(zoom, latitude, globe)`, or `None` when
    /// bearing is unconstrained there.
    #[must_use]
    pub(crate) fn locked_bearing_at(&self, zoom: f64, latitude: f64, globe: bool) -> Option<f64> {
        self.limits.bearing.locked_bearing_at(Self::apparent_zoom_for(zoom, latitude, globe))
    }

    /// Locked bearing as a transform angle (`-bearing` in radians) at
    /// `(zoom, latitude, globe)`, or `None` when bearing is unconstrained.
    #[must_use]
    pub(crate) fn locked_angle_at(&self, zoom: f64, latitude: f64, globe: bool) -> Option<f64> {
        self.limits.bearing.locked_angle_at(Self::apparent_zoom_for(zoom, latitude, globe))
    }

    /// Whether the bearing limit locks the bearing at the camera's current
    /// apparent zoom.
    #[must_use]
    pub(crate) fn is_bearing_locked_now(&self) -> bool {
        self.limits.bearing.locked_bearing_at(self.apparent_zoom()).is_some()
    }

    /// The limits the camera moves within.
    #[must_use]
    pub fn limits(&self) -> &CameraLimits {
        &self.limits
    }

    /// Validates and stores `limits` without moving the camera. Callers that
    /// jump or animate the camera inside newly tightened limits use this so
    /// the move runs once.
    pub(crate) fn set_limits_deferred(&mut self, limits: &CameraLimits) -> Result<(bool, bool), Error> {
        let limits = limits.validated()?;
        // The view can't zoom out past the zoom at which the world fills it
        // under the new constrain mode.
        let least_scale = self
            .constrain_with_mode(limits.constrain_mode, zoom_scale(limits.min_zoom), self.view.x(), self.view.y())
            .0;
        if zoom_scale(limits.max_zoom) < least_scale {
            return Err(Error::invalid_argument("the maximum zoom must be at least the least zoom the view allows"));
        }
        let bounds_changed = limits.bounds != self.limits.bounds;
        let constrain_changed = limits.constrain_mode != self.limits.constrain_mode;
        self.limits = limits;
        if bounds_changed {
            self.center_world_box = center_world_box(self.view.world(), self.limits.bounds.as_ref());
            self.update(|_| ());
        }
        Ok((bounds_changed, constrain_changed))
    }

    /// Clamps pitch (when `enforce_pitch`) and bearing (when `enforce_bearing`)
    /// against the limits at the current landed pose.
    pub(crate) fn clamp_orientation_now(&mut self, enforce_pitch: bool, enforce_bearing: bool) {
        if enforce_pitch {
            let clamped_pitch =
                mln_style::math::clamp_f64(self.view.pitch(), self.limits.min_pitch, self.max_pitch_now());
            if (clamped_pitch - self.view.pitch()).abs() > 1e-12 {
                self.set_pitch(clamped_pitch);
            }
        }
        if enforce_bearing
            && let Some(locked) = self.locked_angle_at(
                self.view.zoom(),
                self.view.center(WrapMode::Unwrapped).latitude(),
                self.view.is_globe(),
            )
            && mln_style::math::wrap(self.view.angle() - locked, -std::f64::consts::PI, std::f64::consts::PI).abs()
                > 1e-12
        {
            self.set_angle(locked);
        }
    }

    /// Clamps the camera's current pose strictly inside `self.limits` using
    /// the same positional, zoom, pitch, and bearing constraints as placement.
    /// Returns whether the view changed.
    pub(crate) fn clamp_to_limits(&mut self) -> bool {
        let before = self.view.params().clone();
        let mut center = self.view.center(WrapMode::Unwrapped);
        let mut zoom = self.view.zoom();
        let mut camera = CameraOptions { center: Some(center), ..CameraOptions::default() };
        self.constrain_camera_and_zoom_to_bounds(&mut camera, &mut zoom);
        if let Some(bounded) = camera.center {
            center = bounded;
        }
        self.set_lat_lng_zoom(&center, zoom);
        self.clamp_orientation_now(true, true);
        *self.view.params() != before
    }

    /// Sets the limits the camera moves within, clamped to what any map
    /// allows (see `CameraLimits::validated`), and moves the center into
    /// new bounds. `Err`, changing nothing, for limits that leave the camera
    /// nowhere to go.
    #[expect(
        clippy::large_types_passed_by_value,
        reason = "CameraLimits is Copy and part of the public TransformState API"
    )]
    pub fn set_limits(&mut self, limits: CameraLimits) -> Result<(), Error> {
        let (bounds_changed, constrain_changed) = self.set_limits_deferred(&limits)?;
        if bounds_changed {
            let lat_lng = self.view.center(WrapMode::Unwrapped);
            let zoom = self.view.zoom();
            self.set_lat_lng_zoom(&lat_lng, zoom);
            self.update(|_| ());
        } else if constrain_changed {
            self.constrain_position(self.view.scale());
        }
        Ok(())
    }

    fn min_scale(&self) -> f64 {
        zoom_scale(self.limits.min_zoom)
    }

    fn max_scale(&self) -> f64 {
        zoom_scale(self.limits.max_zoom)
    }

    /// The lowest zoom the constrain mode allows: the minimum zoom, raised
    /// so that the view shows no area off the world.
    #[must_use]
    pub fn min_zoom(&self) -> f64 {
        scale_zoom(self.constrained_min_scale())
    }

    fn constrained_min_scale(&self) -> f64 {
        self.constrain(self.min_scale(), self.view.x(), self.view.y()).0
    }

    /// The physical minimum zoom at `latitude` that satisfies Envelope 1
    /// invariants (`MapView::validate`, world height under `constrain_mode`,
    /// and `ConstrainMode::Screen` bounds).
    #[must_use]
    pub(crate) fn physical_min_zoom_at_latitude(&self, latitude: f64) -> f64 {
        let base = if self.view.is_globe() {
            crate::camera::constants::MIN_ZOOM + VerticalPerspectiveProjection::zoom_adjustment(0.0, latitude)
        } else {
            scale_zoom(self.constrain(zoom_scale(crate::camera::constants::MIN_ZOOM), self.view.x(), self.view.y()).0)
        };
        if self.limits.elasticity.pan.is_enabled() {
            base
        } else {
            match self.min_zoom_for_screen_bounds() {
                Some(bounds_min) => base.max(bounds_min.min(self.limits.max_zoom)),
                None => base,
            }
        }
    }

    /// The resting minimum zoom at `latitude` (accounting for globe latitude
    /// compensation, `constrain_mode`, and `ConstrainMode::Screen` bounds).
    #[must_use]
    pub(crate) fn resting_min_zoom_at_latitude(&self, latitude: f64) -> f64 {
        let base = if self.view.is_globe() { self.min_zoom_at_latitude(latitude) } else { self.min_zoom() };
        match self.min_zoom_for_screen_bounds() {
            Some(bounds_min) => base.max(bounds_min.min(self.limits.max_zoom)),
            None => base,
        }
    }

    /// Runs `f` with zoom and/or pan clamping relaxed to their physical
    /// envelopes, then restores the previous settings.
    pub(crate) fn with_elastic<R>(&mut self, zoom: bool, pan: bool, f: impl FnOnce(&mut Self) -> R) -> R {
        let prev_zoom = std::mem::replace(&mut self.elastic_zoom, zoom);
        let prev_pan = std::mem::replace(&mut self.elastic_pan, pan);
        let result = f(self);
        self.elastic_zoom = prev_zoom;
        self.elastic_pan = prev_pan;
        result
    }

    /// Resting and physical 2D center bounds `(x_bounds, y_bounds)` in world
    /// pixels (`ViewParams::x`, `ViewParams::y`) at `scale` for flat Mercator
    /// and registered projections.
    ///
    /// `None` means the axis is unbounded (e.g. horizontal wrapping under
    /// `HeightOnly` without geographic `bounds`).
    #[must_use]
    pub(crate) fn flat_center_bounds_at_scale(
        &self,
        scale: f64,
    ) -> (Option<SpatialAxisBounds>, Option<SpatialAxisBounds>) {
        let world = self.view.world();
        let ws = world_size(scale);
        let size = self.view.size();
        let width = f64::from(size.width);
        let height = f64::from(size.height);
        let mode = self.constrain_mode();

        // Registered (non-Mercator) projections: physical domain is
        // `valid_world_box`, resting box is `center_world_box ∩ valid_world_box`
        // (or inset by half the viewport under `ConstrainMode::Screen`).
        if !world.is_mercator() {
            if mode == ConstrainMode::None {
                return (None, None);
            }
            let valid = world.valid_world_box();
            let phys_min_y = (0.5 - valid.max.y) * ws;
            let phys_max_y = (0.5 - valid.min.y) * ws;
            let (phys_min_x, phys_max_x) = if world.wraps() {
                (f64::NEG_INFINITY, f64::INFINITY)
            } else {
                ((0.5 - valid.max.x) * ws, (0.5 - valid.min.x) * ws)
            };
            if mode == ConstrainMode::Screen
                && let Some(bounds) = self.limits.bounds
            {
                let (ne, sw) = self.bounds_corners(&bounds, scale);
                let half_ws = 0.5 * ws;
                let (rest_min_x, rest_max_x) = if ne.x - sw.x >= width {
                    (half_ws - (ne.x - 0.5 * width), half_ws - (sw.x + 0.5 * width))
                } else {
                    let mid = half_ws - f64::midpoint(sw.x, ne.x);
                    (mid, mid)
                };
                let (rest_min_y, rest_max_y) = if sw.y - ne.y >= height {
                    (half_ws - (sw.y - 0.5 * height), half_ws - (ne.y + 0.5 * height))
                } else {
                    let mid = half_ws - f64::midpoint(ne.y, sw.y);
                    (mid, mid)
                };
                return (
                    Some(SpatialAxisBounds::new(
                        rest_min_x.min(rest_max_x).clamp(phys_min_x, phys_max_x),
                        rest_min_x.max(rest_max_x).clamp(phys_min_x, phys_max_x),
                        phys_min_x,
                        phys_max_x,
                    )),
                    Some(SpatialAxisBounds::new(
                        rest_min_y.min(rest_max_y).clamp(phys_min_y, phys_max_y),
                        rest_min_y.max(rest_max_y).clamp(phys_min_y, phys_max_y),
                        phys_min_y,
                        phys_max_y,
                    )),
                );
            }
            let WorldBox { min, max } = self.center_world_box;
            let rest_min_y = (0.5 - max.y.min(valid.max.y)) * ws;
            let rest_max_y = (0.5 - min.y.max(valid.min.y)) * ws;
            let y_bounds = Some(SpatialAxisBounds::new(
                rest_min_y.min(rest_max_y),
                rest_min_y.max(rest_max_y),
                phys_min_y,
                phys_max_y,
            ));
            let x_bounds = if world.wraps() && self.limits.bounds.is_none() {
                None
            } else {
                let rest_min_x = (0.5 - max.x.min(valid.max.x)) * ws;
                let rest_max_x = (0.5 - min.x.max(valid.min.x)) * ws;
                Some(SpatialAxisBounds::new(
                    rest_min_x.min(rest_max_x),
                    rest_min_x.max(rest_max_x),
                    phys_min_x,
                    phys_max_x,
                ))
            };
            return (x_bounds, y_bounds);
        }

        // Flat Mercator physical Y envelope (strictly below ±90° pole).
        let phys_max_y =
            center_offset(world, &LatLng::saturating(MAX_ELASTIC_MERCATOR_LAT, 0.0, WrapMode::Unwrapped), scale)
                .map_or(ws * 0.5, |(_, y)| y.abs());
        let phys_min_y = -phys_max_y;

        // `ConstrainMode::Screen` with geographic bounds: center stays inside
        // the inset bounds box (or at its midpoint when narrower than the screen).
        if mode == ConstrainMode::Screen
            && let Some(bounds) = self.limits.bounds
        {
            let (ne, sw) = self.bounds_corners(&bounds, scale);
            let half_ws = 0.5 * ws;
            let (rest_min_x, rest_max_x) = if ne.x - sw.x >= width {
                (half_ws - (ne.x - 0.5 * width), half_ws - (sw.x + 0.5 * width))
            } else {
                let mid = half_ws - f64::midpoint(sw.x, ne.x);
                (mid, mid)
            };
            let (rest_min_y, rest_max_y) = if sw.y - ne.y >= height {
                (half_ws - (sw.y - 0.5 * height), half_ws - (ne.y + 0.5 * height))
            } else {
                let mid = half_ws - f64::midpoint(ne.y, sw.y);
                (mid, mid)
            };
            return (
                Some(SpatialAxisBounds::new(
                    rest_min_x.min(rest_max_x),
                    rest_min_x.max(rest_max_x),
                    f64::NEG_INFINITY,
                    f64::INFINITY,
                )),
                Some(SpatialAxisBounds::new(
                    rest_min_y.clamp(phys_min_y, phys_max_y),
                    rest_max_y.clamp(phys_min_y, phys_max_y),
                    phys_min_y,
                    phys_max_y,
                )),
            );
        }

        // Start from geographic bounds (if any), then clamp into the world-edge
        // window imposed by `HeightOnly` / `WidthAndHeight` (matching the order
        // `bounds.constrain` → `constrain_with_mode` in `lat_lng_zoom_params`).
        let (mut x_range, mut y_range) = match self.limits.bounds {
            Some(bounds) => {
                let sw = center_offset(world, &bounds.southwest(), scale);
                let ne = center_offset(world, &bounds.northeast(), scale);
                match (sw, ne) {
                    (Some((sw_x, sw_y)), Some((ne_x, ne_y))) => {
                        (Some((ne_x.min(sw_x), ne_x.max(sw_x))), Some((sw_y.min(ne_y), sw_y.max(ne_y))))
                    }
                    _ => (None, None),
                }
            }
            None => (None, None),
        };

        if matches!(mode, ConstrainMode::HeightOnly | ConstrainMode::WidthAndHeight) {
            let eff_h = if self.rotated_north() { width } else { height };
            let max_y = ((ws - eff_h) / 2.0).max(0.0);
            y_range = Some(match y_range {
                Some((lo, hi)) => (lo.clamp(-max_y, max_y), hi.clamp(-max_y, max_y)),
                None => (-max_y, max_y),
            });
            if mode == ConstrainMode::WidthAndHeight {
                let eff_w = if self.rotated_north() { height } else { width };
                let max_x = ((ws - eff_w) / 2.0).max(0.0);
                x_range = Some(match x_range {
                    Some((lo, hi)) => (lo.clamp(-max_x, max_x), hi.clamp(-max_x, max_x)),
                    None => (-max_x, max_x),
                });
            }
        }

        let x_bounds =
            x_range.map(|(lo, hi)| SpatialAxisBounds::new(lo.min(hi), lo.max(hi), f64::NEG_INFINITY, f64::INFINITY));
        let y_bounds = y_range.map(|(lo, hi)| {
            let lo = lo.min(hi).clamp(phys_min_y, phys_max_y);
            let hi = lo.max(hi.clamp(phys_min_y, phys_max_y));
            SpatialAxisBounds::new(lo, hi, phys_min_y, phys_max_y)
        });
        (x_bounds, y_bounds)
    }

    /// Resting and physical 2D center bounds `(lon_bounds, lat_bounds)` in
    /// degrees on the globe at `(zoom, latitude)`.
    #[must_use]
    pub(crate) fn globe_center_bounds_at(
        &self,
        zoom: f64,
        latitude: f64,
    ) -> (Option<SpatialAxisBounds>, Option<SpatialAxisBounds>) {
        let mode = self.constrain_mode();
        let pole_max = if mode == ConstrainMode::None {
            None
        } else {
            Some(VerticalPerspectiveProjection::max_latitude(
                &self.view,
                mln_style::math::clamp_f64(zoom, self.min_zoom_at_latitude(latitude), self.limits.max_zoom),
            ))
        };
        let phys_max_lat = pole_max.unwrap_or(MAX_ELASTIC_GLOBE_LAT).max(MAX_ELASTIC_GLOBE_LAT);

        let lon_bounds = self.limits.bounds.map(|b| {
            SpatialAxisBounds::new(b.west().min(b.east()), b.west().max(b.east()), f64::NEG_INFINITY, f64::INFINITY)
        });

        let lat_range = match (self.limits.bounds, pole_max) {
            (Some(b), Some(max_lat)) => Some((b.south().clamp(-max_lat, max_lat), b.north().clamp(-max_lat, max_lat))),
            (Some(b), None) => Some((b.south(), b.north())),
            (None, Some(max_lat)) => Some((-max_lat, max_lat)),
            (None, None) => None,
        };
        let lat_bounds = lat_range.map(|(lo, hi)| {
            let lo = lo.min(hi).clamp(-phys_max_lat, phys_max_lat);
            let hi = lo.max(hi.clamp(-phys_max_lat, phys_max_lat));
            SpatialAxisBounds::new(lo, hi, -phys_max_lat, phys_max_lat)
        });
        (lon_bounds, lat_bounds)
    }

    // MARK: - Rotation

    /// Sets the map's rotation, in radians counterclockwise: the negated
    /// bearing.
    pub fn set_angle(&mut self, angle: f64) {
        if angle.is_finite() {
            self.update(|p| p.angle = angle);
        }
    }

    #[cfg(test)]
    pub(crate) fn set_fov(&mut self, fov: f64) {
        if fov.is_finite() {
            self.update(|p| p.fov = fov);
        }
    }

    pub(crate) fn set_roll(&mut self, roll: f64) {
        if roll.is_finite() {
            self.update(|p| p.roll = roll);
        }
    }

    pub fn set_pitch(&mut self, pitch: f64) {
        if pitch.is_finite() {
            self.update(|p| p.pitch = pitch);
        }
    }

    pub fn set_camera_projection(&mut self, projection: CameraProjection) {
        if projection.is_finite() {
            self.update(|p| p.camera_projection = projection);
        }
    }

    // MARK: - Validity

    /// Whether the view shows anything and its scale is within the zoom
    /// range. Toward the poles the globe goes below the minimum scale;
    /// `set_lat_lng_zoom` holds it to the floor there.
    #[must_use]
    pub(crate) fn is_valid(&self) -> bool {
        let scale = self.view.scale();
        self.view.is_valid()
            && (if self.view.is_globe() { scale > 0.0 } else { scale >= self.min_scale() })
            && scale <= self.max_scale()
    }

    // MARK: - Constraints

    fn rotated_north(&self) -> bool {
        matches!(self.view.north_orientation(), NorthOrientation::Leftwards | NorthOrientation::Rightwards)
    }

    /// In [`ConstrainMode::Screen`], the scale and center that keep the
    /// lat/lng bounds on the screen at `scale`: the center only if it had to
    /// move. Other modes return `scale` unchanged and no center.
    #[must_use]
    pub(crate) fn constrain_screen(&self, scale: f64) -> (f64, Option<LatLng>) {
        if self.constrain_mode() != ConstrainMode::Screen {
            return (scale, None);
        }
        let mut zoom = scale_zoom(scale);
        let mut options = CameraOptions::default();
        self.constrain_camera_and_zoom_to_bounds(&mut options, &mut zoom);
        (zoom_scale(zoom), options.center)
    }

    /// The `(scale, x, y)` nearest the given ones that the constrain mode
    /// allows.
    #[must_use]
    pub(crate) fn constrain(&self, scale: f64, x: f64, y: f64) -> (f64, f64, f64) {
        self.constrain_with_mode(self.constrain_mode(), scale, x, y)
    }

    #[must_use]
    fn constrain_with_mode(
        &self,
        constrain_mode: ConstrainMode,
        mut scale: f64,
        mut x: f64,
        mut y: f64,
    ) -> (f64, f64, f64) {
        if constrain_mode == ConstrainMode::None || constrain_mode == ConstrainMode::Screen {
            return (scale, x, y);
        }

        // A registered projection keeps the center inside its valid world box
        // (and any user bounds there) and leaves zoom to the minimum zoom: the
        // tile matrix set's square can be much larger than the area of interest
        // or narrower than the view. When the projection wraps horizontally,
        // x stays free to pan across world copies unless user bounds restrict it.
        if !self.view.world().is_mercator() {
            let world = self.view.world();
            let world_size = world_size(scale);
            let valid = world.valid_world_box();
            let WorldBox { min, max } = self.center_world_box;
            let x = if world.wraps() && self.limits.bounds.is_none() {
                x
            } else {
                mln_style::math::clamp_f64(
                    x,
                    (0.5 - max.x.min(valid.max.x)) * world_size,
                    (0.5 - min.x.max(valid.min.x)) * world_size,
                )
            };
            let y = mln_style::math::clamp_f64(
                y,
                (0.5 - max.y.min(valid.max.y)) * world_size,
                (0.5 - min.y.max(valid.min.y)) * world_size,
            );
            return (scale, x, y);
        }

        // The globe has no off-world area: the center goes past the Mercator
        // range toward a pole as far as the zoom allows.
        if self.view.is_globe() {
            let max_latitude = VerticalPerspectiveProjection::max_latitude(&self.view, scale_zoom(scale));
            let at_max = LatLng::saturating(max_latitude, 0.0, WrapMode::Unwrapped);
            let max_y = center_offset(self.view.world(), &at_max, scale).map_or(f64::INFINITY, |(_, max_y)| max_y);
            y = mln_style::math::clamp_f64(y, -max_y, max_y);
            return (scale, x, y);
        }

        let size = self.view.size();
        let width = f64::from(size.width);
        let height = f64::from(size.height);

        // Constrain scale to avoid zooming out far enough to show off-world
        // areas on the Y axis.
        let ratio_y = (if self.rotated_north() { width } else { height }) / TILE_SIZE_D;
        scale = mln_style::math::fmax(scale, ratio_y);

        // Constrain min/max pan to avoid showing off-world areas on the Y axis.
        let max_y = (scale * TILE_SIZE_D - (if self.rotated_north() { width } else { height })) / 2.0;
        y = f64::max(-max_y, f64::min(y, max_y));

        if constrain_mode == ConstrainMode::WidthAndHeight {
            // Constrain min/max pan to avoid showing off-world areas on the X axis.
            let max_x = (scale * TILE_SIZE_D - (if self.rotated_north() { height } else { width })) / 2.0;
            x = f64::max(-max_x, f64::min(x, max_x));
        }
        (scale, x, y)
    }

    /// Moves the camera to the position nearest its own at `scale` that the
    /// constrain mode allows.
    pub(crate) fn constrain_position(&mut self, scale: f64) {
        let (scale, x, y) = self.constrain(scale, self.view.x(), self.view.y());
        if scale.is_finite() && x.is_finite() && y.is_finite() {
            self.update(|p| {
                p.scale = scale;
                p.x = x;
                p.y = y;
            });
        }
    }

    pub(crate) fn constrain_camera_and_zoom_to_bounds(
        &self,
        requested_camera: &mut CameraOptions,
        requested_zoom: &mut f64,
    ) {
        let Some(bounds) = self.limits.bounds else {
            return;
        };
        if self.constrain_mode() != ConstrainMode::Screen {
            return;
        }

        if let Some(center) = &mut requested_camera.center {
            *center = self.bounds_copy(center);
        }
        let view = &self.view;
        let current_center = view.center(WrapMode::Unwrapped);
        let center_lat_lng = requested_camera.center.unwrap_or(current_center);

        let mut anchor_offset = Point::new(0.0, 0.0);
        let requested_scale = zoom_scale(*requested_zoom);

        // The transition will move the camera so that the anchor's location
        // stays under it: the requested center is tested from where that
        // leaves it.
        if let Some(mut anchor) = requested_camera.anchor {
            anchor.y = f64::from(view.size().height) - anchor.y;
            // The location under the anchor at the requested scale.
            let mut state = self.clone();
            state.set_lat_lng_zoom(&current_center, scale_zoom(requested_scale));
            // An anchor with no location is ignored, as the transition
            // ignores it.
            if let (Ok(anchor_lat_lng), Ok(screen_lat_lng)) = (
                view.screen_coordinate_to_lat_lng(&anchor, WrapMode::Unwrapped),
                state.view.screen_coordinate_to_lat_lng(&anchor, WrapMode::Unwrapped),
            ) {
                let lat_lng_coord = view.world().project(&anchor_lat_lng, requested_scale);
                let anchor_coord = view.world().project(&screen_lat_lng, requested_scale);
                anchor_offset = Point::new(lat_lng_coord.x - anchor_coord.x, lat_lng_coord.y - anchor_coord.y);
            }
        }

        let (ne_bounds, sw_bounds) = self.bounds_corners(&bounds, requested_scale);
        let center = view.world().project(&center_lat_lng, requested_scale);
        let current_center = view.world().project(&current_center, requested_scale);

        let min_y = ne_bounds.y;
        let max_y = sw_bounds.y;
        let min_x = sw_bounds.x;
        let max_x = ne_bounds.x;

        let start_x = center.x;
        let start_y = center.y;

        let mut result_x = start_x;
        let mut result_y = start_y;

        let screen_width = view.size().width;
        let screen_height = view.size().height;

        let h2 = f64::from(screen_height) / 2.0;
        if start_y - h2 + anchor_offset.y < min_y {
            result_y = min_y + h2;
        }
        if start_y + anchor_offset.y + h2 > max_y {
            result_y = max_y - h2;
        }

        let w2 = f64::from(screen_width) / 2.0;
        if start_x + anchor_offset.x - w2 < min_x {
            result_x = min_x + w2;
        }
        if start_x + anchor_offset.x + w2 > max_x {
            result_x = max_x - w2;
        }

        let mut scale_y = 0.0;
        if max_y - min_y < f64::from(screen_height) {
            scale_y = f64::from(screen_height) / (max_y - min_y);
            result_y = f64::midpoint(max_y, min_y);
        }

        let mut scale_x = 0.0;
        if max_x - min_x < f64::from(screen_width) {
            scale_x = f64::from(screen_width) / (max_x - min_x);
            result_x = f64::midpoint(max_x, min_x);
        }

        let max_scale = if scale_x > scale_y { scale_x } else { scale_y };

        // Max scale will be 1 when the screen is exactly the same size as the
        // max bounds in either the X or Y direction. To avoid numerical
        // instabilities we add small amount to the check to make sure we
        // don't try to scale when we don't actually need it.
        if max_scale > 1.000_001 {
            let raised = *requested_zoom + scale_zoom(max_scale);
            *requested_zoom = raised.min(self.limits.max_zoom.max(*requested_zoom));

            if scale_y > scale_x {
                // If we scaled the y direction we want the resulting x
                // position to be the same as the current x position.
                result_x = current_center.x;
            } else {
                // If we scaled the x direction we want the resulting y
                // position to be the same as the current y position.
                result_y = current_center.y;
            }

            // Since we changed the scale, we might display something outside
            // the bounds. When checking we need to take into consideration
            // that we just changed the scale, since the resultX and minX were
            // calculated with the requested scale, and not the scale we just
            // calculated to make sure we stay inside the bounds.
            if result_x * max_scale - w2 <= min_x * max_scale {
                result_x = min_x * max_scale + w2;
                result_x /= max_scale;
            } else if result_x * max_scale + w2 >= max_x * max_scale {
                result_x = max_x * max_scale - w2;
                result_x /= max_scale;
            }

            if result_y * max_scale - h2 <= min_y * max_scale {
                result_y = min_y * max_scale + h2;
                result_y /= max_scale;
            } else if result_y * max_scale + h2 >= max_y * max_scale {
                result_y = max_y * max_scale - h2;
                result_y /= max_scale;
            }
        }

        if result_x != start_x || result_y != start_y {
            // If we made changes just drop any anchor point
            requested_camera.anchor = None;
            // The clamped point is inside the bounds, so it has a LatLng.
            requested_camera.center =
                view.world().unproject(&Point::new(result_x, result_y), requested_scale, WrapMode::Unwrapped).ok();
        }
    }

    /// The copy of `lat_lng` nearest the bounds, in a world that wraps:
    /// centers can arrive wrapped while bounds across the antimeridian reach
    /// past 180 degrees. In a world that doesn't wrap, a longitude a turn
    /// away is another place, and `lat_lng` stays as it is.
    #[must_use]
    pub(crate) fn bounds_copy(&self, lat_lng: &LatLng) -> LatLng {
        match &self.limits.bounds {
            Some(bounds) if self.view.world().wraps() => bounds.nearest_copy(lat_lng),
            _ => *lat_lng,
        }
    }

    /// The bounds' north-east and south-west corners in pixels at `scale`. A
    /// registered projection takes the corners of their box in its valid world
    /// rectangle: corners alone miss most of a box whose edges curve.
    fn bounds_corners(&self, bounds: &LatLngBounds, scale: f64) -> (Point<f64>, Point<f64>) {
        let world = self.view.world();
        if world.is_mercator() {
            return (world.project(&bounds.northeast(), scale), world.project(&bounds.southwest(), scale));
        }
        let world_size = world_size(scale);
        let valid = world.valid_world_box();
        let WorldBox { min, max } = self.center_world_box;
        (
            Point::new(max.x.min(valid.max.x) * world_size, min.y.max(valid.min.y) * world_size),
            Point::new(min.x.max(valid.min.x) * world_size, max.y.min(valid.max.y) * world_size),
        )
    }

    /// The lowest zoom `ConstrainMode::Screen` allows: the one at which the
    /// lat/lng bounds fill the screen, which
    /// [`constrain_camera_and_zoom_to_bounds`](Self::constrain_camera_and_zoom_to_bounds)
    /// raises lower zooms to. `None` in the other modes or without bounds.
    #[must_use]
    pub(crate) fn min_zoom_for_screen_bounds(&self) -> Option<f64> {
        let bounds = self.limits.bounds?;
        if self.constrain_mode() != ConstrainMode::Screen {
            return None;
        }
        // The bounds' extent on screen grows with the scale alone, so they
        // fill the screen at the same zoom wherever the center is.
        let (ne, sw) = self.bounds_corners(&bounds, 1.0);
        let size = self.view.size();
        let scale_x = f64::from(size.width) / (ne.x - sw.x);
        let scale_y = f64::from(size.height) / (sw.y - ne.y);
        Some(scale_zoom(f64::max(scale_x, scale_y)))
    }

    // MARK: - Moving the camera

    /// Recenter the map so that the given coordinate is located at the given
    /// point on screen.
    /// Fails with [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for a
    /// NaN or infinite anchor.
    #[cfg(test)]
    pub(crate) fn move_lat_lng(&mut self, lat_lng: &LatLng, anchor: &ScreenCoordinate) -> Result<(), Error> {
        self.move_lat_lng_at(lat_lng, anchor, 0.0)
    }

    /// Recenters the map so that `lat_lng`, `height` meters above sea level,
    /// is at `anchor`, a point measured from the bottom edge (y up): the
    /// center moves across the ground, with the zoom, the angles and the
    /// center's altitude kept. At height 0 it is
    /// [`move_lat_lng`](Self::move_lat_lng). The globe turns to hold
    /// `lat_lng` on the sphere `height` meters above sea level, keeping the
    /// planet's size on the screen. Fails as `move_lat_lng` does.
    pub(crate) fn move_lat_lng_at(
        &mut self,
        lat_lng: &LatLng,
        anchor: &ScreenCoordinate,
        height: f64,
    ) -> Result<(), Error> {
        let view = &self.view;
        if view.is_globe() {
            if let Some(center) =
                VerticalPerspectiveProjection::center_for_location_at_point(view, lat_lng, anchor, height)
            {
                let target = if self.elastic_pan { center } else { self.constrained_center(&center, view.zoom()) };
                let zoom = view.zoom()
                    + VerticalPerspectiveProjection::zoom_adjustment(
                        view.center(WrapMode::Unwrapped).latitude(),
                        target.latitude(),
                    );
                self.set_lat_lng_zoom(&target, zoom);
            }
            return Ok(());
        }
        let center = self.center_for_lat_lng_at(lat_lng, anchor, height)?;
        // Wrapped, as an ease leaves it, unless bounds (or elastic
        // WidthAndHeight overscroll) keep it in their range.
        let target = if self.limits.bounds.is_none()
            && !(self.elastic_pan && self.constrain_mode() == ConstrainMode::WidthAndHeight)
        {
            self.view.world().wrap(center)
        } else {
            center
        };
        let zoom = self.view.zoom();
        self.set_lat_lng_zoom(&target, zoom);
        Ok(())
    }

    /// The center, unwrapped and before the limits constrain it, that puts
    /// `lat_lng`, `height` meters above sea level, at `anchor` (y up) on a
    /// Mercator view: the current center moved across the ground by as far
    /// as `lat_lng` is from the location the line of sight through `anchor`
    /// meets at that height. On the
    /// globe it is the center that holds `lat_lng` on the sphere at that
    /// height, or fails where none does; before the globe has a size, its
    /// points are Mercator's, as
    /// [`crate::camera::View::screen_coordinate_to_lat_lng_at`] reads them. Fails as
    /// [`move_lat_lng_at`](Self::move_lat_lng_at) does.
    pub(crate) fn center_for_lat_lng_at(
        &self,
        lat_lng: &LatLng,
        anchor: &ScreenCoordinate,
        height: f64,
    ) -> Result<LatLng, Error> {
        let view = &self.view;
        if view.is_globe() && !view.size().is_empty() {
            return VerticalPerspectiveProjection::center_for_location_at_point(view, lat_lng, anchor, height)
                .ok_or_else(|| Error::invalid_argument("no center holds the location at the point"));
        }
        let scale = view.scale();
        let world = view.world();
        let center_coord = world.project(&view.center(WrapMode::Unwrapped), scale);
        let lat_lng_coord = world.project(lat_lng, scale);
        let anchor_coord =
            world.project(&view.screen_coordinate_to_lat_lng_at(anchor, height, WrapMode::Unwrapped)?, scale);
        world.unproject(
            &Point::new(
                center_coord.x + lat_lng_coord.x - anchor_coord.x,
                center_coord.y + lat_lng_coord.y - anchor_coord.y,
            ),
            scale,
            WrapMode::Unwrapped,
        )
    }

    fn lat_lng_zoom_params(&self, lat_lng: &LatLng, zoom: f64) -> Option<(f64, f64, f64)> {
        if !zoom.is_finite() {
            return None;
        }
        let globe = self.view.is_globe();
        if !self.view.world().is_mercator() {
            // `constrain` keeps the center inside the valid world box (and any
            // user bounds there); wrapping projections keep x unwrapped when
            // unbounded.
            let (min_scale, max_scale) = if self.elastic_zoom {
                (
                    zoom_scale(self.physical_min_zoom_at_latitude(lat_lng.latitude())),
                    zoom_scale(crate::camera::constants::MAX_ZOOM),
                )
            } else {
                (self.constrained_min_scale(), self.max_scale())
            };
            let scale = mln_style::math::clamp_f64(zoom_scale(zoom), min_scale, max_scale);
            let target = match &self.limits.bounds {
                Some(bounds) if self.view.world().wraps() && !self.elastic_pan => bounds.constrain(lat_lng),
                _ => *lat_lng,
            };
            let (x, y) = center_offset(self.view.world(), &target, scale)?;
            if self.elastic_pan {
                let ws = world_size(scale);
                let valid = self.view.world().valid_world_box();
                let x = if self.view.world().wraps() {
                    x
                } else {
                    mln_style::math::clamp_f64(x, (0.5 - valid.max.x) * ws, (0.5 - valid.min.x) * ws)
                };
                let y = mln_style::math::clamp_f64(y, (0.5 - valid.max.y) * ws, (0.5 - valid.min.y) * ws);
                return Some((scale, x, y));
            }
            return Some(self.constrain(scale, x, y));
        }
        let mut constrained = if self.elastic_pan {
            let max_lat = if globe {
                VerticalPerspectiveProjection::max_latitude(&self.view, zoom).max(MAX_ELASTIC_GLOBE_LAT)
            } else {
                MAX_ELASTIC_MERCATOR_LAT
            };
            LatLng::saturating(
                mln_style::math::clamp_f64(lat_lng.latitude(), -max_lat, max_lat),
                lat_lng.longitude(),
                WrapMode::Unwrapped,
            )
        } else {
            self.limits.bounds.map_or(*lat_lng, |bounds| bounds.constrain(lat_lng))
        };
        // The globe's tile cover picks each tile's wrap from the center, so a
        // center that jumped a whole world at the antimeridian would re-key
        // every tile; keep it on the copy nearest the current one.
        if globe && self.limits.bounds.is_none() {
            let current = self.view.center(WrapMode::Unwrapped).longitude();
            if current.is_finite() {
                let turns = ((current - constrained.longitude()) / constants::DEGREES_MAX).round();
                constrained = LatLng::saturating(
                    constrained.latitude(),
                    constrained.longitude() + turns * constants::DEGREES_MAX,
                    WrapMode::Unwrapped,
                );
            }
        }

        let (min_scale, max_scale) = if self.elastic_zoom {
            (
                zoom_scale(self.physical_min_zoom_at_latitude(constrained.latitude())),
                zoom_scale(crate::camera::constants::MAX_ZOOM),
            )
        } else {
            let min_scale = if globe {
                zoom_scale(self.min_zoom_at_latitude(constrained.latitude()))
            } else {
                self.constrained_min_scale()
            };
            (min_scale, self.max_scale())
        };
        let new_scale = mln_style::math::clamp_f64(zoom_scale(zoom), min_scale, max_scale);
        // A far unwrapped longitude can overflow the point.
        let (x, y) = center_offset(self.view.world(), &constrained, new_scale)?;
        if self.elastic_pan { Some((new_scale, x, y)) } else { Some(self.constrain(new_scale, x, y)) }
    }

    pub fn set_lat_lng_zoom(&mut self, lat_lng: &LatLng, zoom: f64) {
        if let Some((scale, x, y)) = self.lat_lng_zoom_params(lat_lng, zoom) {
            self.update(|p| {
                p.scale = scale;
                p.x = x;
                p.y = y;
            });
        }
    }

    /// Applies `placement` in one view rebuild instead of recomputing view
    /// matrices after each property.
    pub(crate) fn place_camera(&mut self, placement: CameraPlacement) {
        let position = placement.lat_lng_zoom.and_then(|(lat_lng, zoom)| self.lat_lng_zoom_params(&lat_lng, zoom));
        self.apply_camera_placement(placement, position);
    }

    /// Applies `placement` clamped only to physical engine bounds (preserving
    /// the latitude-adjusted globe zoom floor), for intermediate frames of an
    /// animated limit tightening (`BoundOptions::animation`).
    pub(crate) fn place_camera_settling(&mut self, placement: CameraPlacement) {
        let position = placement.lat_lng_zoom.and_then(|(lat_lng, zoom)| {
            if !zoom.is_finite() {
                return None;
            }
            let min_zoom = if self.view.is_globe() {
                crate::camera::constants::MIN_ZOOM
                    + VerticalPerspectiveProjection::zoom_adjustment(0.0, lat_lng.latitude())
            } else {
                crate::camera::constants::MIN_ZOOM
            };
            let scale = zoom_scale(mln_style::math::clamp_f64(zoom, min_zoom, crate::camera::constants::MAX_ZOOM));
            let (x, y) = center_offset(self.view.world(), &lat_lng, scale)?;
            Some((scale, x, y))
        });
        self.apply_camera_placement(placement, position);
    }

    fn apply_camera_placement(&mut self, placement: CameraPlacement, position: Option<(f64, f64, f64)>) {
        self.update(|p| {
            if let Some(padding) = placement.padding {
                p.padding = padding;
            }
            if let Some(fov) = placement.fov.filter(|value| value.is_finite()) {
                p.fov = fov;
            }
            if let Some(angle) = placement.angle.filter(|value| value.is_finite()) {
                p.angle = angle;
            }
            if let Some(roll) = placement.roll.filter(|value| value.is_finite()) {
                p.roll = roll;
            }
            if let Some(pitch) = placement.pitch.filter(|value| value.is_finite()) {
                p.pitch = pitch;
            }
            if let Some(alt_m) = placement.center_altitude.filter(|value| value.is_finite()) {
                p.center_altitude = alt_m;
            }
            if let Some((scale, x, y)) = position {
                p.scale = scale;
                p.x = x;
                p.y = y;
            }
        });
    }

    /// Sets the center's altitude, in meters, which then holds through
    /// changes of the zoom and the center.
    pub(crate) fn set_center_altitude(&mut self, alt_m: f64) {
        if !alt_m.is_finite() {
            return;
        }
        self.update(|p| p.center_altitude = alt_m);
    }

    /// Sets the lowest ground near the center while terrain draws, in
    /// meters, exaggerated, or `None` without terrain. With it, the view's
    /// near and far planes fit raised and sunken ground; without it, they
    /// fit the flat map. A height that isn't finite changes nothing.
    pub(crate) fn set_terrain_min_elevation(&mut self, min_elevation: Option<f64>) {
        if min_elevation.is_some_and(|min| !min.is_finite()) {
            return;
        }
        self.update(|p| p.terrain_min_elevation = min_elevation);
    }

    /// Raises the eye by `lift` meters straight up, still looking at the
    /// center at its altitude: keeps the center, its altitude, the bearing
    /// and the roll, and solves the pitch and the zoom that put the eye there,
    /// looking from the raised eye to the center, within the limits. Heights
    /// convert to pixels at the center's latitude. On the globe it solves in
    /// the plane of the center's vertical, which the eye is near wherever it
    /// can come near the ground. Returns whether the view changed; while the
    /// view shows nothing, it doesn't.
    pub(crate) fn raise_eye(&mut self, lift: f64) -> bool {
        let view = &self.view;
        if !lift.is_finite() || !view.is_valid() {
            return false;
        }
        // The eye's offset from the center, in pixels at the zoom: across
        // the ground, and up.
        let distance = view.camera_to_center_distance();
        let across = view.pitch().sin() * distance;
        let up = view.pitch().cos() * distance + lift / Self::height_meters_per_pixel(view);
        let raised = across.hypot(up);
        if raised == 0.0 {
            return false;
        }
        let zoom = view.zoom() + (distance / raised).log2();
        let center = view.center(WrapMode::Unwrapped);
        let raw_pitch = across.atan2(up);
        let before = view.params().clone();
        self.set_lat_lng_zoom(&center, zoom);
        let landed = self.view.center(WrapMode::Unwrapped);
        let landed_zoom = self.view.zoom();
        let globe = self.view.is_globe();
        let pitch = mln_style::math::clamp_f64(
            raw_pitch,
            self.limits.min_pitch,
            self.max_pitch_at(landed_zoom, landed.latitude(), globe),
        );
        self.set_pitch(pitch);
        if let Some(locked) = self.locked_angle_at(landed_zoom, landed.latitude(), globe)
            && mln_style::math::wrap(self.view.angle() - locked, -std::f64::consts::PI, std::f64::consts::PI).abs()
                > 1e-6
        {
            self.set_angle(locked);
        }
        *self.view.params() != before
    }

    /// Moves the center along the view onto `hit`, the ground its line of
    /// sight meets, with the eye, the pitch and the bearing kept: the center
    /// stands as far along the view as `hit` is from the eye, at the height
    /// the view reaches there, and the zoom follows from that distance.
    /// Distances across
    /// the ground convert to meters at `hit`'s latitude, so where the
    /// center's latitude was another, the center lands off `hit` by that
    /// share of the distance between the latitudes' scales.
    ///
    /// On the globe the center moves along the line from the eye through
    /// the center at its altitude, as far as `hit`, raised along its
    /// vertical, is from the eye along it; it stands that far above the
    /// sea-level sphere, and the zoom puts the eye that far from it. The
    /// pitch and the bearing are
    /// kept, which turns the eye about the new center by the angle between
    /// the centers' verticals: under a meter where the camera is low enough
    /// to meet terrain.
    ///
    /// Returns whether it moved the center there. It leaves the state as it
    /// is while the view shows nothing, where `hit` isn't in front of the
    /// eye, and where the limits would move the zoom or the center: the zoom
    /// range, the bounds, and in [`ConstrainMode::Screen`] the bounds the
    /// screen must stay within.
    pub(crate) fn recenter_on(&mut self, hit: &GroundHit) -> bool {
        let view = &self.view;
        if !view.is_valid() {
            return false;
        }
        let recentered =
            if view.is_globe() { Self::recentered_on_sphere(view, hit) } else { self.recentered_on_plane(hit) };
        let Some((center, altitude, zoom)) = recentered else { return false };

        let mut moved = self.clone();
        moved.set_center_altitude(altitude);
        moved.set_lat_lng_zoom(&center, zoom);
        // The limits clamp what they refuse, and the screen's bounds move it.
        let landed = moved.view.center(WrapMode::Unwrapped);
        let mut on_screen = CameraOptions { center: Some(landed), ..CameraOptions::default() };
        let mut screen_zoom = moved.view.zoom();
        moved.constrain_camera_and_zoom_to_bounds(&mut on_screen, &mut screen_zoom);
        let refused = (moved.view.zoom() - zoom).abs() > 1e-9
            || (landed.latitude() - center.latitude()).abs() > 1e-9
            || (landed.longitude() - center.longitude()).abs() > 1e-9
            || on_screen.center != Some(landed)
            || screen_zoom != moved.view.zoom()
            || moved.view.pitch() > moved.max_pitch_now() + 1e-9
            || moved.locked_angle_at(moved.view.zoom(), landed.latitude(), moved.view.is_globe()).is_some_and(
                |locked| {
                    mln_style::math::wrap(moved.view.angle() - locked, -std::f64::consts::PI, std::f64::consts::PI)
                        .abs()
                        > 1e-6
                },
            );
        if refused {
            return false;
        }
        *self = moved;
        true
    }

    /// The center, its altitude and the zoom of [`Self::recenter_on`] on a
    /// flat view, Mercator or a registered projection, before the limits.
    fn recentered_on_plane(&self, hit: &GroundHit) -> Option<(LatLng, f64, f64)> {
        let view = &self.view;
        let mapping = view.world();
        let eye = view.eye_position();
        let forward = view.camera_pose().forward();
        // Meters per world unit at zoom 0 at `hit`, at the scale of heights.
        let meters = mapping.height_meters_per_world_unit(&hit.location(mapping, WrapMode::Unwrapped));
        let to_hit = DVec3::new((hit.world.x - eye.x) * meters, (hit.world.y - eye.y) * meters, hit.height - eye.z);
        let distance = to_hit.dot(forward);
        if !(distance.is_finite() && distance > 0.0) {
            return None;
        }
        let world = Point::new(eye.x + forward.x * distance / meters, eye.y + forward.y * distance / meters);
        let center = mapping.unproject(&world, 1.0 / TILE_SIZE_D, WrapMode::Unwrapped).ok()?;
        // Wrapped, as move_lat_lng leaves it, unless bounds keep it in their
        // range.
        let center = if self.limits.bounds.is_none() { mapping.wrap(center) } else { center };
        let zoom = scale_zoom(view.camera_to_center_distance() * meters / distance / TILE_SIZE_D);
        Some((center, eye.z + forward.z * distance, zoom))
    }

    /// The center, its altitude and the zoom of [`Self::recenter_on`] on the
    /// globe, before the limits, in unit-sphere space. The center keeps the
    /// world copy nearest the current one, as the globe's moves do.
    fn recentered_on_sphere(view: &View, hit: &GroundHit) -> Option<(LatLng, f64, f64)> {
        let radius = |height: f64| 1.0 + height / VerticalPerspectiveProjection::GLOBE_RADIUS_METERS;
        let eye = view.globe_camera_position();
        let center = VerticalPerspectiveProjection::surface_vector(&view.center(WrapMode::Unwrapped))
            * radius(view.center_altitude());
        let forward = (center - eye).normalize();
        let target = VerticalPerspectiveProjection::surface_vector(&hit.location(view.world(), WrapMode::Unwrapped))
            * radius(hit.height);
        let distance = (target - eye).dot(forward);
        if !(distance.is_finite() && distance > 0.0) {
            return None;
        }
        let point = eye + forward * distance;
        let length = point.length();
        let location = VerticalPerspectiveProjection::surface_vector_to_lat_lng(point / length)?;
        let location = view.lat_lng_near_center(&location);
        let radius_at_zoom_0 = VerticalPerspectiveProjection::globe_radius_pixels(world_size(1.0), location.latitude());
        let zoom = scale_zoom(view.camera_to_center_distance() / distance / radius_at_zoom_0);
        Some((location, (length - 1.0) * VerticalPerspectiveProjection::GLOBE_RADIUS_METERS, zoom))
    }

    /// Meters per pixel at the zoom of a height at the center: on Mercator
    /// the view's, and on the globe those of its sphere, which it raises
    /// heights on.
    fn height_meters_per_pixel(view: &View) -> f64 {
        if view.is_globe() {
            let latitude = view.center(WrapMode::Unwrapped).latitude();
            VerticalPerspectiveProjection::GLOBE_RADIUS_METERS
                / VerticalPerspectiveProjection::globe_radius_pixels(world_size(view.scale()), latitude)
        } else {
            view.meters_per_pixel()
        }
    }
}

#[cfg(test)]
#[path = "transform_state_test.rs"]
mod transform_state_test;
