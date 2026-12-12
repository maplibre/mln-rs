//! Animated camera commands: easing and flying to a camera.

use std::f64::consts::PI;
use std::time::Duration;

use mln_style::geo::{UnwrappedLatLng, WrapMode};
use mln_style::interpolate::interpolate;

use super::transition::{AlongFn, FrameFn, ImmediateTarget, LimitSettle, TransitionSpec};
use super::{
    BEARING, CameraCommandId, PITCH, Transform, frame_edge_insets, frame_unproject, nanos_from_secs, normalize_angle,
};
use crate::camera::{
    AnimationOptions, CameraOptions, TransformState, TransitionOutcome, VerticalPerspectiveProjection,
};
use crate::geo::{EdgeInsets, world_size};
use crate::map::events::CameraChangeSource;

/// An animation frame's padding, `t` of the way from `start` to `end`; `None`
/// when it has none (see [`frame_edge_insets`]). Insets that don't change are
/// kept as they are, so that infinite insets don't log on every frame.
fn interpolate_edge_insets(start: &EdgeInsets, end: &EdgeInsets, t: f64) -> Option<EdgeInsets> {
    if start == end {
        return Some(*end);
    }
    frame_edge_insets(
        interpolate(&start.top, &end.top, t),
        interpolate(&start.left, &end.left, t),
        interpolate(&start.bottom, &end.bottom, t),
        interpolate(&start.right, &end.right, t),
    )
}

impl Transform {
    /// Change any combination of center, zoom, bearing, pitch and padding,
    /// with a smooth animation between old and new values. Omitted options
    /// keep their current animations and timing.
    pub(crate) fn ease_to(&mut self, camera: &CameraOptions, animation: &AnimationOptions) -> CameraCommandId {
        self.command(|transform| transform.ease(camera, animation))
    }

    /// Eases the camera from its current pose into newly tightened limits
    /// (`BoundOptions::animation`), without snapping intermediate frames to
    /// the new limits until arrival.
    pub(crate) fn ease_to_limits(&mut self, camera: &CameraOptions, animation: &AnimationOptions) -> CameraCommandId {
        self.command(|transform| transform.ease_with(camera, animation, LimitSettle::Limits, None))
    }

    /// Smoothly eases bearing back to `target_bearing` degrees after an
    /// interactive zoom crosses below a bearing-lock threshold.
    pub(super) fn ease_bearing_return(
        &mut self,
        target_bearing: f64,
        duration: Duration,
        start: Option<mln_style::time::Instant>,
    ) {
        self.ease_with(
            &CameraOptions { bearing: Some(target_bearing), ..CameraOptions::default() },
            &AnimationOptions {
                duration: Some(duration),
                easing: Some(mln_style::unitbezier::UnitBezier::new(0.42, 0.0, 0.58, 1.0)),
                ..AnimationOptions::default()
            },
            LimitSettle::BearingReturn,
            start,
        );
    }

    pub(super) fn ease(&mut self, input_camera: &CameraOptions, animation: &AnimationOptions) {
        self.ease_with(input_camera, animation, LimitSettle::None, None);
    }

    pub(super) fn ease_with(
        &mut self,
        input_camera: &CameraOptions,
        animation: &AnimationOptions,
        settle: LimitSettle,
        start: Option<mln_style::time::Instant>,
    ) {
        if self.source == CameraChangeSource::Command && settle == LimitSettle::None {
            self.cancel_elastic_transitions();
        }
        let mut camera = *input_camera;
        let globe = self.state.view().is_globe();

        let duration = animation.duration.unwrap_or(Duration::ZERO);
        if settle == LimitSettle::None
            && !globe
            && self.state.limits().bounds.is_none()
            && !self.is_gesture_in_progress()
            && duration != Duration::ZERO
            && animation.easing.is_none()
        {
            // A plain timed ease flies without the zoom-out. The flight's
            // ground speed rises and falls along its path even at a constant
            // zoom, so an ease given an easing interpolates instead, and
            // moves as that easing says.
            self.fly_to(&camera, animation, true);
            return;
        }

        let elastic = settle == LimitSettle::Elastic;
        let interactive = self.source != CameraChangeSource::Command;
        let elastic_axes = crate::camera::transform_state::ElasticAxes {
            zoom: (elastic && self.state.limits().elasticity.zoom.is_enabled())
                || (interactive && self.is_elastic_zoom_active()),
            pan: (elastic && self.state.limits().elasticity.pan.is_enabled() && camera.center.is_some())
                || (interactive && self.is_elastic_pan_active()),
        };

        let mut zoom = self.resolve_target_zoom(&camera);
        if !self.state.relaxes_screen_bounds(elastic_axes) {
            self.state.constrain_camera_and_zoom_to_bounds(&mut camera, &mut zoom);
        } else if !elastic_axes.zoom
            && let Some(min_screen_zoom) = self.state.min_zoom_for_screen_bounds()
        {
            zoom = zoom.max(min_screen_zoom.min(self.state.limits().max_zoom));
        }

        let padding = camera.padding.unwrap_or(self.state.view().padding());
        let mut start_lat_lng = self.view().center_unwrapped();
        let unwrapped_lat_lng = camera.center.unwrap_or(start_lat_lng.unwrapped());
        // On the globe the ease heads for the center the zoom it was given
        // allows, or else the zoom it starts from; its last
        // frame is bounded by the zoom it ends on.
        let lat_lng_end = UnwrappedLatLng::as_given(if elastic_axes.pan {
            if self.state.limits().bounds.is_none()
                && self.state.constrain_mode() != crate::camera::ConstrainMode::WidthAndHeight
                && !globe
            {
                self.view().world().wrap(unwrapped_lat_lng)
            } else {
                unwrapped_lat_lng
            }
        } else {
            self.state.constrained_center(
                &if self.state.limits().bounds.is_none() {
                    self.view().world().wrap(unwrapped_lat_lng)
                } else {
                    // The ease heads for the copy the bounds keep, not one a
                    // world away that every frame would clamp to an edge.
                    self.state.bounds_copy(&unwrapped_lat_lng).unwrapped()
                },
                if camera.zoom.is_some() { zoom } else { self.view().zoom() },
            )
        });

        let mut bearing = match camera.bearing {
            Some(b) => mln_style::math::deg2rad(-b),
            None => self.view().angle(),
        };
        let mut pitch = match camera.pitch {
            Some(p) => mln_style::math::deg2rad(p),
            None => self.view().pitch(),
        };
        let mut fov = match camera.fov {
            Some(f) => mln_style::math::deg2rad(f),
            None => self.view().fov(),
        };
        let center_alt = camera.center_altitude.unwrap_or(self.state.view().center_altitude());
        let roll = match camera.roll {
            Some(r) => mln_style::math::deg2rad(r),
            None => self.view().roll(),
        };

        if zoom.is_nan() || bearing.is_nan() || pitch.is_nan() || roll.is_nan() || fov.is_nan() {
            self.end_unstarted(animation, TransitionOutcome::Cancelled);
            return;
        }

        // Constrain camera options.
        // The target is drawn in the projection the style gives at its zoom,
        // which the animation may cross into.
        let target_globe = match &self.projection_for_zoom {
            Some(projection_for_zoom) => projection_for_zoom(zoom).globe_transition() > 0.0,
            None => globe,
        };
        zoom = if elastic_axes.zoom {
            let phys_min = if target_globe {
                crate::camera::constants::MIN_ZOOM
                    + VerticalPerspectiveProjection::zoom_adjustment(0.0, lat_lng_end.latitude())
            } else {
                self.state.physical_min_zoom_at_latitude(lat_lng_end.latitude())
            };
            mln_style::math::clamp_f64(zoom, phys_min, crate::camera::constants::MAX_ZOOM)
        } else {
            mln_style::math::clamp_f64(
                zoom,
                self.state.min_zoom_at_latitude_with(lat_lng_end.latitude(), target_globe),
                self.state.limits().max_zoom,
            )
        };
        let is_immediate = duration == Duration::ZERO;
        let owns_zoom = camera.zoom.is_some() || is_immediate || (globe && camera.center.is_some());
        let limit_zoom = if owns_zoom { zoom } else { self.end_zoom() };
        let limit_center =
            if camera.center.is_some() || is_immediate { lat_lng_end.unwrapped() } else { self.end_center() };
        let limit_lat = self.state.limits().bounds.map_or(limit_center, |b| b.constrain(&limit_center)).latitude();
        let limit_globe = match &self.projection_for_zoom {
            Some(projection_for_zoom) => projection_for_zoom(limit_zoom).globe_transition() > 0.0,
            None => globe,
        };
        let raw_pitch = pitch;
        let target_max_pitch = self.state.max_pitch_at(limit_zoom, limit_lat, limit_globe);
        if elastic && (camera.pitch.is_some() || self.is_elastic_pitch_active()) {
            pitch = self.elastic_pitch_axis(limit_zoom, limit_lat, limit_globe).clamp_elastic(pitch);
        } else {
            pitch = mln_style::math::clamp_f64(pitch, self.state.limits().min_pitch, target_max_pitch);
        }
        let pitch_clamped = !elastic
            && settle != LimitSettle::BearingReturn
            && (pitch - raw_pitch).abs() > 1e-12
            && (camera.pitch.is_some() || owns_zoom || camera.center.is_some() || !self.is_settling_limits());

        let locked_bearing = self.state.locked_bearing_at(limit_zoom, limit_lat, limit_globe);
        let mut bearing_clamped = false;
        if !elastic
            && let Some(locked_deg) = locked_bearing
            && (self.source == CameraChangeSource::Command || camera.bearing.is_some())
            && (camera.bearing.is_some() || owns_zoom || camera.center.is_some() || !self.is_settling_limits())
        {
            let target_angle = mln_style::math::deg2rad(-locked_deg);
            if mln_style::math::wrap(bearing - target_angle, -PI, PI).abs() > 1e-12 {
                bearing = target_angle;
                bearing_clamped = true;
            }
        }
        if self.source == CameraChangeSource::Command {
            self.bearing_locked = locked_bearing.is_some();
        }
        fov = mln_style::math::clamp_f64(fov, crate::camera::MIN_FIELD_OF_VIEW, crate::camera::MAX_FIELD_OF_VIEW);

        let moves_around_anchor = camera.anchor.is_some() && camera.center.is_none();
        // On the globe the zoom keeps the planet's size as the center's
        // latitude changes, and a zoom moves the center when it bounds it
        // closer to the equator, so an ease that moves the center sets both
        // (an anchored one gets its center from the anchor).
        let moves_center = input_camera.center.is_some() || lat_lng_end.wrapped() != start_lat_lng.wrapped();
        let mut fields = if globe && moves_around_anchor {
            CameraOptions { zoom: Some(zoom), ..*input_camera }
        } else if globe && moves_center {
            CameraOptions { center: Some(lat_lng_end.unwrapped()), zoom: Some(zoom), ..*input_camera }
        } else {
            *input_camera
        };
        let mut implicit_zoom_fields = 0;
        if pitch_clamped {
            fields.pitch = Some(mln_style::math::rad2deg(pitch));
            if input_camera.pitch.is_none() {
                implicit_zoom_fields |= PITCH;
            }
        }
        if bearing_clamped {
            fields.bearing = Some(-mln_style::math::rad2deg(bearing));
            if input_camera.bearing.is_none() {
                implicit_zoom_fields |= BEARING;
            }
        }

        // Zero-duration jumps skip path interpolation, boxed FrameFn, and
        // Transition allocation unless other transitions are also running over
        // terrain (which shares multi-transition altitude pacing and gesture
        // altitude-hold rules).
        if duration == Duration::ZERO && (self.transitions.is_empty() || self.terrain.is_none()) {
            let (target_center, target_zoom) = if globe && moves_around_anchor {
                let normalized_zoom =
                    zoom + VerticalPerspectiveProjection::zoom_adjustment(lat_lng_end.latitude(), 0.0);
                let adjusted =
                    normalized_zoom + VerticalPerspectiveProjection::zoom_adjustment(0.0, start_lat_lng.latitude());
                (start_lat_lng, adjusted)
            } else {
                (lat_lng_end, zoom)
            };
            let target_padding = if input_camera.padding.is_some() {
                interpolate_edge_insets(&self.state.view().padding(), &padding, 1.0)
            } else {
                Some(padding)
            };
            let target = ImmediateTarget {
                center: target_center,
                zoom: target_zoom,
                angle: mln_style::math::wrap(bearing, -PI, PI),
                pitch,
                roll,
                fov,
                center_altitude: center_alt,
                padding: target_padding,
            };
            self.apply_immediate(&fields, animation, &target, settle);
            return;
        }

        if self.state.limits().bounds.is_none() && self.view().world().wraps() {
            if self.is_gesture_in_progress() {
                // If gesture in progress, we transfer the wrap rounds from the
                // end longitude into start, so the "scroll effect" of rounding
                // the world is the same while assuring the end longitude
                // remains wrapped.
                let wrap = unwrapped_lat_lng.longitude() - lat_lng_end.longitude();
                start_lat_lng = UnwrappedLatLng::saturating(start_lat_lng.latitude(), start_lat_lng.longitude() - wrap);
            } else {
                // Find the shortest path otherwise.
                start_lat_lng.unwrap_for_shortest_path(&lat_lng_end);
            }
        }
        let start_center_alt = self.state.view().center_altitude();

        let start_scale = self.state.view().scale();
        let world = self.state.view().world().clone();
        let start_point = world.project(&start_lat_lng.unwrapped(), start_scale);
        let end_point = world.project(&lat_lng_end.unwrapped(), start_scale);

        // Minimize rotation by taking the shorter path around the circle.
        bearing = normalize_angle(bearing, self.state.view().angle());

        let start_zoom = self.state.view().zoom();
        let start_bearing = normalize_angle(self.state.view().angle(), bearing);
        let start_pitch = self.state.view().pitch();
        let start_roll = self.state.view().roll();
        let start_fov = self.state.view().fov();
        let start_edge_insets = self.state.view().padding();

        // On the globe the zoom is eased in equator terms so the planet holds
        // its size as the latitude changes, and the center's longitude is
        // paced at 1 / cos(latitude), since a degree of longitude spans that
        // much less of the planet there, sped up ahead of a zoom in.
        let normalized_start_zoom = if globe {
            start_zoom + VerticalPerspectiveProjection::zoom_adjustment(start_lat_lng.latitude(), 0.0)
        } else {
            start_zoom
        };
        let normalized_zoom = if globe {
            zoom + VerticalPerspectiveProjection::zoom_adjustment(lat_lng_end.latitude(), 0.0)
        } else {
            zoom
        };
        let final_scale = crate::camera::zoom_scale(normalized_zoom - normalized_start_zoom);
        let base = if normalized_zoom > normalized_start_zoom {
            f64::min(2.0, final_scale)
        } else {
            f64::max(0.5, final_scale)
        };
        let delta_latitude = if globe {
            VerticalPerspectiveProjection::difference_of_angles_degrees(
                start_lat_lng.latitude(),
                lat_lng_end.latitude(),
            )
        } else {
            0.0
        };
        let delta_longitude = if globe {
            VerticalPerspectiveProjection::difference_of_angles_degrees(
                start_lat_lng.longitude(),
                lat_lng_end.longitude(),
            )
        } else {
            0.0
        };

        let frame: FrameFn = Box::new(move |state: &TransformState, t: f64| {
            let (frame_lat_lng, frame_zoom) = if globe {
                // An anchor moves the center a frame at a time (see
                // apply_transitions), so it stays, and the zoom follows its
                // latitude to keep the planet's size.
                let mut frame_lat_lng = if moves_around_anchor {
                    state.view().center(WrapMode::Unwrapped)
                } else {
                    lat_lng_end.unwrapped()
                };
                let mut frame_zoom = zoom;
                if moves_around_anchor {
                    frame_zoom = interpolate(&normalized_start_zoom, &normalized_zoom, t)
                        + VerticalPerspectiveProjection::zoom_adjustment(0.0, frame_lat_lng.latitude());
                } else if t < 1.0 {
                    let factor = t * base.powf(1.0 - t);
                    frame_lat_lng = VerticalPerspectiveProjection::interpolate_lat_lng(
                        &start_lat_lng.unwrapped(),
                        delta_latitude,
                        delta_longitude,
                        factor,
                    )
                    .wrapped();
                    frame_zoom = if zoom == start_zoom {
                        start_zoom
                    } else {
                        interpolate(&normalized_start_zoom, &normalized_zoom, t)
                            + VerticalPerspectiveProjection::zoom_adjustment(0.0, frame_lat_lng.latitude())
                    };
                }
                (Some(frame_lat_lng), frame_zoom)
            } else if t == 1.0 {
                (Some(lat_lng_end.unwrapped()), zoom)
            } else {
                let frame_point = interpolate(&start_point, &end_point, t);
                let frame_lat_lng = frame_unproject(&world, &frame_point, start_scale, WrapMode::Unwrapped);
                (frame_lat_lng, interpolate(&start_zoom, &zoom, t))
            };
            CameraOptions {
                center: frame_lat_lng,
                zoom: Some(frame_zoom),
                center_altitude: Some(interpolate(&start_center_alt, &center_alt, t)),
                bearing: Some(-mln_style::math::rad2deg(mln_style::math::wrap(
                    interpolate(&start_bearing, &bearing, t),
                    -PI,
                    PI,
                ))),
                padding: interpolate_edge_insets(&start_edge_insets, &padding, t),
                pitch: Some(mln_style::math::rad2deg(interpolate(&start_pitch, &pitch, t))),
                roll: Some(mln_style::math::rad2deg(interpolate(&start_roll, &roll, t))),
                fov: Some(mln_style::math::rad2deg(interpolate(&start_fov, &fov, t))),
                ..Default::default()
            }
        });

        self.start_transition(
            &fields,
            animation,
            frame,
            TransitionSpec { start, duration, implicit_zoom_fields, settle, ..TransitionSpec::default() },
        );
    }

    /// This method implements an “optimal path” animation, as detailed in:
    ///
    /// Van Wijk, Jarke J.; Nuij, Wim A. A. “Smooth and efficient zooming and
    /// panning.” INFOVIS ’03. pp. 15–22.
    /// <https://www.win.tue.nl/~vanwijk/zoompan.pdf#page=5>.
    ///
    /// Where applicable, local variable documentation begins with the
    /// associated variable or function in van Wijk (2003).
    pub(crate) fn fly_to(
        &mut self,
        camera: &CameraOptions,
        animation: &AnimationOptions,
        linear_zoom_interpolation: bool,
    ) -> CameraCommandId {
        self.command(|transform| transform.fly(camera, animation, linear_zoom_interpolation))
    }

    pub(super) fn fly(
        &mut self,
        input_camera: &CameraOptions,
        animation: &AnimationOptions,
        linear_zoom_interpolation: bool,
    ) {
        if self.source == CameraChangeSource::Command {
            self.cancel_elastic_transitions();
        }
        let mut camera = *input_camera;
        let globe = self.state.view().is_globe();

        let mut zoom = self.resolve_target_zoom(&camera);
        self.state.constrain_camera_and_zoom_to_bounds(&mut camera, &mut zoom);

        let padding = camera.padding.unwrap_or(self.state.view().padding());
        // As in `ease_to`, the globe's flight heads for the center the zoom it
        // was given, or else starts from, allows.
        let lat_lng_end = self.state.constrained_center(
            &self.view().world().wrap(camera.center.unwrap_or(self.view().center(WrapMode::Unwrapped))),
            if camera.zoom.is_some() { zoom } else { self.view().zoom() },
        );
        let center_alt = camera.center_altitude.unwrap_or(self.state.view().center_altitude());
        let mut bearing = match camera.bearing {
            Some(b) => mln_style::math::deg2rad(-b),
            None => self.view().angle(),
        };
        let mut pitch = match camera.pitch {
            Some(p) => mln_style::math::deg2rad(p),
            None => self.view().pitch(),
        };
        let roll = match camera.roll {
            Some(r) => mln_style::math::deg2rad(r),
            None => self.view().roll(),
        };
        let mut fov = match camera.fov {
            Some(f) => mln_style::math::deg2rad(f),
            None => self.view().fov(),
        };

        if zoom.is_nan()
            || bearing.is_nan()
            || pitch.is_nan()
            || roll.is_nan()
            || fov.is_nan()
            || self.state.view().size().is_empty()
        {
            self.end_unstarted(animation, TransitionOutcome::Cancelled);
            return;
        }

        // Determine endpoints: in a world that doesn't wrap, the flight never
        // goes around it the other way.
        let world = self.state.view().world().clone();
        let mut start_lat_lng = self.view().center(WrapMode::Unwrapped);
        if world.wraps() {
            start_lat_lng = start_lat_lng.wrapped();
            start_lat_lng.unwrap_for_shortest_path(&lat_lng_end);
        }
        let start_center_alt = self.state.view().center_altitude();

        let start_point = world.project(&start_lat_lng, self.state.view().scale());
        let end_point = world.project(&lat_lng_end, self.state.view().scale());

        // Constrain camera options.
        // The target is drawn in the projection the style gives at its zoom,
        // which the animation may cross into.
        let target_globe = match &self.projection_for_zoom {
            Some(projection_for_zoom) => projection_for_zoom(zoom).globe_transition() > 0.0,
            None => globe,
        };
        zoom = mln_style::math::clamp_f64(
            zoom,
            self.state.min_zoom_at_latitude_with(lat_lng_end.latitude(), target_globe),
            self.state.limits().max_zoom,
        );
        let is_immediate = animation.duration == Some(Duration::ZERO);
        let owns_zoom =
            camera.zoom.is_some() || is_immediate || !linear_zoom_interpolation || (globe && camera.center.is_some());
        let limit_zoom = if owns_zoom { zoom } else { self.end_zoom() };
        let limit_center = if camera.center.is_some() || is_immediate { lat_lng_end } else { self.end_center() };
        let limit_lat = self.state.limits().bounds.map_or(limit_center, |b| b.constrain(&limit_center)).latitude();
        let limit_globe = match &self.projection_for_zoom {
            Some(projection_for_zoom) => projection_for_zoom(limit_zoom).globe_transition() > 0.0,
            None => globe,
        };
        let raw_pitch = pitch;
        let target_max_pitch = self.state.max_pitch_at(limit_zoom, limit_lat, limit_globe);
        pitch = mln_style::math::clamp_f64(pitch, self.state.limits().min_pitch, target_max_pitch);
        let pitch_clamped = (pitch - raw_pitch).abs() > 1e-12
            && (camera.pitch.is_some() || owns_zoom || camera.center.is_some() || !self.is_settling_limits());

        let locked_bearing = self.state.locked_bearing_at(limit_zoom, limit_lat, limit_globe);
        let mut bearing_clamped = false;
        if let Some(locked_deg) = locked_bearing
            && (self.source == CameraChangeSource::Command || camera.bearing.is_some())
            && (camera.bearing.is_some() || owns_zoom || camera.center.is_some() || !self.is_settling_limits())
        {
            let target_angle = mln_style::math::deg2rad(-locked_deg);
            if mln_style::math::wrap(bearing - target_angle, -PI, PI).abs() > 1e-12 {
                bearing = target_angle;
                bearing_clamped = true;
            }
        }
        if self.source == CameraChangeSource::Command {
            self.bearing_locked = locked_bearing.is_some();
        }
        fov = mln_style::math::clamp_f64(fov, crate::camera::MIN_FIELD_OF_VIEW, crate::camera::MAX_FIELD_OF_VIEW);

        // Minimize rotation by taking the shorter path around the circle.
        bearing = normalize_angle(bearing, self.state.view().angle());
        let start_zoom = crate::camera::scale_zoom(self.state.view().scale());
        let start_bearing = normalize_angle(self.state.view().angle(), bearing);
        let start_pitch = self.state.view().pitch();
        let start_roll = self.state.view().roll();
        let start_fov = self.state.view().fov();

        // w₀: Initial visible span, measured in pixels at the initial scale.
        // Known henceforth as a <i>screenful</i>.
        let size = self.state.view().size();
        let w0 = f64::max(
            f64::from(size.width) - padding.left - padding.right,
            f64::from(size.height) - padding.top - padding.bottom,
        );
        // The globe counts zoom in equator terms and distance along the
        // surface, so the arc is the same at any latitude.
        let normalized_start_zoom = if globe {
            start_zoom + VerticalPerspectiveProjection::zoom_adjustment(start_lat_lng.latitude(), 0.0)
        } else {
            start_zoom
        };
        let normalized_zoom = if globe {
            zoom + VerticalPerspectiveProjection::zoom_adjustment(lat_lng_end.latitude(), 0.0)
        } else {
            zoom
        };
        // w₁: Final visible span, measured in pixels with respect to the
        // initial scale.
        let w1 = w0 / crate::camera::zoom_scale(normalized_zoom - normalized_start_zoom);
        // Length of the flight path as projected onto the ground plane,
        // measured in pixels from the world image origin at the initial scale.
        let u1 = if globe {
            VerticalPerspectiveProjection::surface_distance_pixels(
                world_size(self.state.view().scale()),
                start_lat_lng.latitude(),
                &start_lat_lng,
                &lat_lng_end,
            )
        } else {
            (end_point.x - start_point.x).hypot(end_point.y - start_point.y)
        };

        // ρ: The relative amount of zooming that takes place along the flight
        // path. A high value maximizes zooming for an exaggerated animation,
        // while a low value minimizes zooming for something closer to
        // `ease_to`.
        //
        // 1.42 is the average value selected by participants in the user
        // study in van Wijk (2003). A value of 6<sup>¼</sup> would be
        // equivalent to the root mean squared average velocity,
        // V<sub>RMS</sub>. A value of 1 produces a circular motion.
        let mut rho = 1.42;
        if globe {
            // The arc may not dip below the map's or the flight's
            // minimum zoom, and that only ever lowers ρ.
            let floor_zoom = f64::max(animation.min_zoom.unwrap_or(self.state.min_zoom()), self.state.min_zoom());
            let normalized_floor_zoom = f64::min(
                f64::min(
                    floor_zoom + VerticalPerspectiveProjection::zoom_adjustment(lat_lng_end.latitude(), 0.0),
                    normalized_start_zoom,
                ),
                normalized_zoom,
            );
            let min_zoom = mln_style::math::clamp_f64(
                normalized_floor_zoom + VerticalPerspectiveProjection::zoom_adjustment(0.0, lat_lng_end.latitude()),
                self.state.min_zoom_at_latitude(lat_lng_end.latitude()),
                self.state.limits().max_zoom,
            );
            let w_max = w0
                / crate::camera::zoom_scale(
                    min_zoom + VerticalPerspectiveProjection::zoom_adjustment(lat_lng_end.latitude(), 0.0)
                        - normalized_start_zoom,
                );
            if u1 != 0.0 {
                rho = f64::min(rho, (w_max / u1 * 2.0).sqrt());
            }
        } else if animation.min_zoom.is_some() || linear_zoom_interpolation {
            let mut min_zoom = mln_style::math::fmin(
                animation.min_zoom.unwrap_or(start_zoom),
                mln_style::math::fmin(start_zoom, zoom),
            );
            min_zoom = mln_style::math::clamp_f64(
                min_zoom,
                self.state.min_zoom_at_latitude(lat_lng_end.latitude()),
                self.state.limits().max_zoom,
            );
            // w<sub>m</sub>: Maximum visible span, measured in pixels with
            // respect to the initial scale.
            let w_max = w0 / crate::camera::zoom_scale(min_zoom - start_zoom);
            rho = if u1 == 0.0 { 1.0 } else { (w_max / u1 * 2.0).sqrt() };
        }
        // ρ²
        let rho2 = rho * rho;

        // rᵢ: Returns the zoom-out factor at one end of the animation.
        //
        // @param i 0 for the ascent or 1 for the descent.
        let r = |i: f64| -> f64 {
            // bᵢ
            let b = (w1 * w1 - w0 * w0 + if i == 0.0 { 1.0 } else { -1.0 } * rho2 * rho2 * u1 * u1)
                / (2.0 * if i == 0.0 { w0 } else { w1 } * rho2 * u1);
            ((b * b + 1.0).sqrt() - b).ln()
        };

        // r₀: Zoom-out factor during ascent.
        let r0 = if u1 == 0.0 { f64::INFINITY } else { r(0.0) }; // Silence division by 0 on sanitize bot.
        let r1 = if u1 == 0.0 { f64::INFINITY } else { r(1.0) };

        // When u₀ = u₁, the optimal path doesn’t require both ascent and
        // descent.
        let is_close = u1.abs() < 0.000_001 || !r0.is_finite() || !r1.is_finite();

        // w(s): Returns the visible span on the ground, measured in pixels
        // with respect to the initial scale.
        //
        // Assumes an angular field of view of 2 arctan ½ ≈ 53°.
        let w = move |s: f64| -> f64 {
            if is_close {
                ((if w1 < w0 { -1.0 } else { 1.0 }) * rho * s).exp()
            } else {
                r0.cosh() / (r0 + rho * s).cosh()
            }
        };
        // u(s): Returns the distance along the flight path as projected onto
        // the ground plane, measured in pixels from the world image origin at
        // the initial scale.
        let u = move |s: f64| -> f64 {
            if is_close { 0.0 } else { w0 * (r0.cosh() * (r0 + rho * s).tanh() - r0.sinh()) / rho2 / u1 }
        };
        // S: Total length of the flight path, measured in ρ-screenfuls.
        let total_s = if is_close { (w1 / w0).ln().abs() / rho } else { (r1 - r0) / rho };
        // Where the center stays, the share of the time stands in.
        let along: Option<AlongFn> = if is_close { None } else { Some(Box::new(move |k| u(k * total_s))) };

        let duration = if let Some(duration) = animation.duration {
            duration
        } else {
            // V: Average velocity, measured in ρ-screenfuls per second.
            let mut velocity = 1.2;
            if let Some(v) = animation.velocity {
                velocity = v / rho;
            }
            // A duration that a `Duration` can't hold jumps, as one past
            // max_duration does, rather than saturating to a flight that
            // never ends.
            nanos_from_secs(total_s / velocity).unwrap_or_default()
        };
        let duration = match animation.max_duration {
            Some(max) if !linear_zoom_interpolation && duration > max => Duration::ZERO,
            _ => duration,
        };
        let start_scale = self.state.view().scale();
        let start_edge_insets = self.state.view().padding();
        let delta_latitude = if globe {
            VerticalPerspectiveProjection::difference_of_angles_degrees(
                start_lat_lng.latitude(),
                lat_lng_end.latitude(),
            )
        } else {
            0.0
        };
        let delta_longitude = if globe {
            VerticalPerspectiveProjection::difference_of_angles_degrees(
                start_lat_lng.longitude(),
                lat_lng_end.longitude(),
            )
        } else {
            0.0
        };

        // Minimum apparent zoom reached along the flight arc.
        let has_arc_apex = !linear_zoom_interpolation && !is_close && r0 < 0.0 && r1 > 0.0;
        let apex_apparent = if has_arc_apex {
            normalized_start_zoom + crate::camera::scale_zoom(1.0 / r0.cosh())
        } else {
            normalized_start_zoom.min(normalized_zoom)
        };

        // When a flight's zoom-out apex dips below a zoom-gated bearing lock,
        // solve the two crossings of `min_zoom` on the van Wijk curve in closed
        // form so bearing eases smoothly into the locked angle on ascent, holds
        // it across the apex, and eases back out on descent with continuous
        // branches (no wrap cuts). Flights staying above `min_zoom` don't blend.
        let apex_lock = match self.state.limits().bearing {
            crate::camera::BearingLimit::LockedBelow { min_zoom, bearing: locked_deg }
                if has_arc_apex && total_s > 0.0 =>
            {
                let locked_angle = mln_style::math::deg2rad(-locked_deg);
                let has_rotation = mln_style::math::wrap(start_bearing - locked_angle, -PI, PI).abs() > 1e-6
                    || mln_style::math::wrap(bearing - locked_angle, -PI, PI).abs() > 1e-6;
                (has_rotation && apex_apparent < min_zoom).then(|| {
                    let c = (r0.cosh() / crate::camera::zoom_scale(normalized_start_zoom - min_zoom)).max(1.0);
                    let d = c.acosh();
                    let k_enter = ((-r0 - d) / (rho * total_s)).clamp(0.0, 1.0);
                    let k_exit = ((-r0 + d) / (rho * total_s)).clamp(0.0, 1.0);
                    (
                        k_enter,
                        k_exit,
                        locked_angle,
                        normalize_angle(locked_angle, start_bearing),
                        normalize_angle(locked_angle, bearing),
                    )
                })
            }
            _ => None,
        };
        let flight_dips_bearing = apex_lock.is_some();
        let frame: FrameFn = Box::new(move |_: &TransformState, k: f64| {
            // s: The distance traveled along the flight path, measured in
            // ρ-screenfuls.
            let s = k * total_s;
            let us = if k == 1.0 { 1.0 } else { u(s) };

            let (frame_lat_lng, frame_zoom) = if globe {
                let mut frame_lat_lng = lat_lng_end;
                let mut frame_zoom = zoom;
                if k < 1.0 {
                    frame_lat_lng = VerticalPerspectiveProjection::interpolate_lat_lng(
                        &start_lat_lng,
                        delta_latitude,
                        delta_longitude,
                        us,
                    )
                    .wrapped();
                    let frame_normalized_zoom = if linear_zoom_interpolation {
                        interpolate(&normalized_start_zoom, &normalized_zoom, k)
                    } else {
                        normalized_start_zoom + crate::camera::scale_zoom(1.0 / w(s))
                    };
                    frame_zoom = frame_normalized_zoom
                        + VerticalPerspectiveProjection::zoom_adjustment(0.0, frame_lat_lng.latitude());
                    if frame_zoom.is_nan() {
                        frame_zoom = zoom;
                    }
                }
                (Some(frame_lat_lng), frame_zoom)
            } else {
                // Calculate the current point and zoom level along the flight
                // path.
                let frame_point = interpolate(&start_point, &end_point, us);
                let mut frame_zoom = if linear_zoom_interpolation {
                    interpolate(&start_zoom, &zoom, k)
                } else {
                    start_zoom + crate::camera::scale_zoom(1.0 / w(s))
                };

                // Zoom can be NaN if size is empty.
                if frame_zoom.is_nan() {
                    frame_zoom = zoom;
                }

                // Convert to geographic coordinates and set the new viewpoint.
                (frame_unproject(&world, &frame_point, start_scale, WrapMode::Unwrapped), frame_zoom)
            };
            let frame_angle = match apex_lock {
                Some((k_enter, k_exit, locked_angle, start_locked, end_locked)) => {
                    if k < k_enter && k_enter > 1e-9 {
                        interpolate(&start_bearing, &start_locked, k / k_enter)
                    } else if k > k_exit && 1.0 - k_exit > 1e-9 {
                        interpolate(&end_locked, &bearing, (k - k_exit) / (1.0 - k_exit))
                    } else {
                        locked_angle
                    }
                }
                None => interpolate(&start_bearing, &bearing, k),
            };
            CameraOptions {
                center: frame_lat_lng,
                zoom: Some(frame_zoom),
                center_altitude: Some(interpolate(&start_center_alt, &center_alt, us)),
                bearing: Some(-mln_style::math::rad2deg(mln_style::math::wrap(frame_angle, -PI, PI))),
                padding: interpolate_edge_insets(&start_edge_insets, &padding, k),
                pitch: Some(mln_style::math::rad2deg(interpolate(&start_pitch, &pitch, k))),
                roll: Some(mln_style::math::rad2deg(interpolate(&start_roll, &roll, k))),
                fov: Some(mln_style::math::rad2deg(interpolate(&start_fov, &fov, k))),
                ..Default::default()
            }
        });

        let mut fields = *input_camera;
        // When a curved pitch limit or zoom-gated bearing limit dips along the
        // flight's zoom-out arc, owning `PITCH` / `BEARING` keeps the camera
        // within limits at the apex and restores orientation smoothly on
        // descent.
        let flight_dips_pitch = !linear_zoom_interpolation
            && f64::max(start_pitch, pitch) > self.state.limits().max_pitch_at(apex_apparent) + 1e-6;
        let mut implicit_zoom_fields = 0;
        if pitch_clamped || flight_dips_pitch {
            fields.pitch = Some(mln_style::math::rad2deg(pitch));
            if input_camera.pitch.is_none() {
                implicit_zoom_fields |= PITCH;
            }
        }
        if bearing_clamped || flight_dips_bearing {
            fields.bearing = Some(-mln_style::math::rad2deg(bearing));
            if input_camera.bearing.is_none() {
                implicit_zoom_fields |= BEARING;
            }
        }
        self.start_transition(
            &fields,
            animation,
            frame,
            TransitionSpec {
                along,
                duration,
                flight: !linear_zoom_interpolation,
                implicit_zoom_fields,
                ..TransitionSpec::default()
            },
        );
    }
}
