//! Camera commands as transitions that own the camera fields they set,
//! and the reports of their ends.

use std::time::Duration;

use glam::DVec3;
use mln_style::constants::{DEFAULT_TRANSITION_EASE, TILE_SIZE_D};
use mln_style::geo::{LatLng, UnwrappedLatLng, WrapMode};
use mln_style::time::Instant;

use super::anchor::sees_plane;
use super::gesture::GestureSerial;
use super::momentum::MomentumState;
use super::terrain::TerrainGround;
use super::{
    ALTITUDE, BEARING, CENTER, CameraCommandId, Command, CommandEnd, FOV, PADDING, PITCH, ROLL, Transform,
    TransformEvent, ZOOM, camera_fields,
};
use crate::camera::transform_state::ElasticAxes;
use crate::camera::{
    AnimationOptions, CameraOptions, CameraPlacement, CameraVelocity, Elevation, TransformState, TransitionEnd,
    TransitionOutcome, VerticalPerspectiveProjection,
};
use crate::geo::{EdgeInsets, ScreenCoordinate};
use crate::log_target;
use crate::map::events::{CameraChange, CameraChangeMode, CameraChangeSource, CameraParts};

/// An absolute path, a rotation of the globe, or velocity-driven motion
/// relative to the current camera. Each owns a set of fields until replaced.
pub(super) enum Motion {
    Path(Box<super::animation::Path>),
    Turn { start: super::CenterAndBearing, end: super::CenterAndBearing, apparent_zoom: f64 },
    Momentum(Box<MomentumState>),
}

impl Motion {
    pub(super) fn momentum(&self) -> Option<&MomentumState> {
        if let Self::Momentum(m) = self { Some(m) } else { None }
    }

    fn sample(&self, state: &TransformState, t: f64) -> Option<Keyframe> {
        match self {
            Self::Momentum(_) => None,
            Self::Path(path) => Some(path.sample(state, t)),
            Self::Turn { start, end, apparent_zoom } => Some({
                let camera = VerticalPerspectiveProjection::interpolate_camera(start, end, t);
                let center = state.constrained_center(&camera.center, state.view().zoom());
                Keyframe {
                    center: UnwrappedLatLng::as_given(center),
                    zoom: TransformState::globe_zoom(*apparent_zoom, center.latitude()),
                    bearing: mln_style::math::deg2rad(camera.bearing),
                    ..Keyframe::of(state.view())
                }
            }),
        }
    }
}

/// How a transition interacts with camera limits on intermediate frames (`t < 1`).
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum LimitSettle {
    /// Normal command or gesture: every limit applies on every frame.
    #[default]
    None,
    /// Animated `set_bounds` tightening: takes exclusive ownership of active
    /// transitions and eases from the previous pose into the tightened limits.
    Limits,
    /// Interactive bearing-lock return ease: relaxes only bearing while
    /// coexisting with interactive zoom or momentum.
    BearingReturn,
    /// Interactive elastic rubber-band step or analytical spring-back: relaxes
    /// owned axes within the physical envelope while preserving spatial bounds.
    Elastic,
}

/// One camera command.
pub(super) struct Transition {
    /// Remaining property ownership; replacement removes fields from this
    /// mask.
    pub(super) fields: u16,
    /// Replacing any coupled field relinquishes all coupled fields together.
    coupled_fields: u16,
    /// Fields claimed implicitly because a zoom change clamped pitch/bearing
    /// or dipped pitch along a flight arc. Relinquished whenever `ZOOM` is
    /// replaced so a later zoom command replaces the whole transition cleanly.
    implicit_zoom_fields: u16,
    /// Whether intermediate frames (`t < 1`) are settling into newly tightened
    /// limits or an interactive bearing return.
    pub(super) settle: LimitSettle,
    /// Properties classified as moving at command start; intersected with
    /// `fields` when reporting movement, so replaced properties no longer
    /// contribute. A momentum adds the fields its settling moves.
    pub(super) moving_fields: u16,
    start: Instant,
    /// A momentum extends it for its settling.
    pub(super) duration: Duration,
    animation: AnimationOptions,
    pub(super) motion: Motion,
    anchor: Option<ScreenCoordinate>,
    anchor_lat_lng: LatLng,
    /// The height in meters of the plane, or on the globe the sphere, the
    /// anchor holds its location on ([`Transform::anchor_height`]).
    anchor_height: f64,
    /// Why the command ends, once something other than time ends it:
    /// `Cancelled`, or `Replaced` when later commands took all its fields.
    /// Set through [`Transition::ended_by`], where cancellation wins.
    stopped: Option<TransitionOutcome>,
    /// What started the command, and the parts of the camera a gesture's
    /// command moves, which the change that ends it reports.
    source: CameraChangeSource,
    pub(super) parts: CameraParts,
    /// The command whose end this transition's end reports, if any.
    pub(super) command: Option<CameraCommandId>,
    /// For a gesture's momentum, the gesture's serial: its end ends the
    /// gesture, unless another one started since.
    pub(super) gesture: Option<GestureSerial>,
}

impl Transition {
    /// A command without coupled fields, anchor, momentum, end to report,
    /// gesture or parts.
    pub(super) fn new(
        fields: u16,
        moving_fields: u16,
        start: Instant,
        duration: Duration,
        animation: &AnimationOptions,
        motion: Motion,
        source: CameraChangeSource,
    ) -> Transition {
        Transition {
            fields,
            coupled_fields: 0,
            implicit_zoom_fields: 0,
            settle: LimitSettle::None,
            moving_fields,
            start,
            duration,
            animation: *animation,
            motion,
            anchor: None,
            anchor_lat_lng: LatLng::default(),
            anchor_height: 0.0,
            stopped: None,
            source,
            parts: CameraParts::default(),
            command: None,
            gesture: None,
        }
    }

    /// Whether a camera command started the transition, not a gesture's
    /// own move or its momentum.
    pub(super) fn is_command(&self) -> bool {
        self.source == CameraChangeSource::Command && self.motion.momentum().is_none()
    }

    /// Where the command leaves the center, as the frame whose camera is
    /// `frame` sees it: the center it heads for, or for an anchored command,
    /// the center that stands on `ground` in its camera at the end with the
    /// anchor's location under the anchor ([`anchored_end`]).
    pub(super) fn end_center(&self, state: &TransformState, frame: &Keyframe, ground: &dyn Elevation) -> LatLng {
        let end = self.motion.sample(state, 1.0).unwrap_or(*frame);
        match self.anchor {
            Some(anchor) => {
                let mut camera = *frame;
                camera.compose(&end, self.fields);
                anchored_end(state, &camera, &anchor, &self.anchor_lat_lng, self.anchor_height, ground)
            }
            None => end.center.wrapped(),
        }
    }

    fn mode(&self) -> CameraChangeMode {
        if self.duration == Duration::ZERO { CameraChangeMode::Immediate } else { CameraChangeMode::Animated }
    }

    /// Records why the command stops: `Cancelled` or `Replaced`. A
    /// cancellation wins over a replacement, as the C API reports
    /// it.
    fn ended_by(&mut self, outcome: TransitionOutcome) {
        if self.stopped != Some(TransitionOutcome::Cancelled) {
            self.stopped = Some(outcome);
        }
    }

    /// How the command ended, with a momentum's leftover speed: why it
    /// stopped, else `Replaced` if later commands took every momentum part,
    /// else `Completed`.
    fn end(&self) -> TransitionEnd {
        let (velocity, momentum_replaced) =
            self.motion.momentum().map_or((CameraVelocity::default(), false), MomentumState::end);
        let outcome = self.stopped.unwrap_or(if momentum_replaced {
            TransitionOutcome::Replaced
        } else {
            TransitionOutcome::Completed
        });
        TransitionEnd { outcome, velocity, generation: 0 }
    }

    /// The elapsed share of the duration at `now`, in [0, 1]; 1 for an
    /// immediate command, or without a clock.
    fn progress(&self, now: Option<Instant>) -> f64 {
        let duration = self.duration;
        match now {
            Some(now) if !duration.is_zero() => mln_style::math::clamp_f64(
                now.saturating_duration_since(self.start).div_duration_f64(duration),
                0.0,
                1.0,
            ),
            _ => 1.0,
        }
    }

    /// The progress at `now` through the command's easing, which its camera
    /// is at: 1 at its end.
    fn eased_progress(&self, now: Option<Instant>) -> f64 {
        let t = self.progress(now);
        if t == 1.0 {
            return t;
        }
        let ease = self.animation.easing.unwrap_or(DEFAULT_TRANSITION_EASE);
        ease.solve(t, 0.001)
    }

    /// How far along its path the command's center is at `now`, as a share
    /// of the path: 0 before it starts, 1 from its end on.
    pub(super) fn share(&self, now: Option<Instant>) -> f64 {
        let k = self.eased_progress(now);
        match &self.motion {
            Motion::Path(path) => path.share(k),
            _ => k,
        }
    }

    /// The time left of the command at `now`: none without a clock.
    pub(super) fn remaining(&self, now: Option<Instant>) -> Duration {
        self.duration.saturating_sub(self.elapsed(now))
    }

    /// The time since the command started, at `now`; zero before it, and
    /// `Duration::MAX` without a clock, which ends every command.
    pub(super) fn elapsed(&self, now: Option<Instant>) -> Duration {
        now.map_or(Duration::MAX, |now| now.saturating_duration_since(self.start))
    }

    /// Whether the command's time has run out at `now`.
    fn has_run_out(&self, now: Option<Instant>) -> bool {
        now.is_none_or(|now| now >= self.start && self.elapsed(Some(now)) >= self.duration)
    }
}

/// A complete sample in camera units. Every property a track owns is
/// composed directly, so unchanged angles retain their exact radians.
#[derive(Clone, Copy)]
pub(super) struct Keyframe {
    pub(super) center: UnwrappedLatLng,
    pub(super) zoom: f64,
    /// Clockwise bearing in radians.
    pub(super) bearing: f64,
    pub(super) pitch: f64,
    pub(super) roll: f64,
    pub(super) fov: f64,
    pub(super) center_altitude: f64,
    pub(super) padding: Option<EdgeInsets>,
}

impl Keyframe {
    pub(super) fn of(view: &crate::camera::View) -> Self {
        Self {
            center: view.center_unwrapped(),
            zoom: view.zoom(),
            bearing: view.bearing_rad(),
            pitch: view.pitch(),
            roll: view.roll(),
            fov: view.fov(),
            center_altitude: view.center_altitude(),
            padding: Some(view.padding()),
        }
    }

    fn compose(&mut self, value: &Self, fields: u16) {
        if fields & CENTER != 0 {
            self.center = value.center;
        }
        if fields & ZOOM != 0 {
            self.zoom = value.zoom;
        }
        if fields & BEARING != 0 {
            self.bearing = value.bearing;
        }
        if fields & PITCH != 0 {
            self.pitch = value.pitch;
        }
        if fields & PADDING != 0 && value.padding.is_some() {
            self.padding = value.padding;
        }
        if fields & ALTITUDE != 0 {
            self.center_altitude = value.center_altitude;
        }
        if fields & ROLL != 0 {
            self.roll = value.roll;
        }
        if fields & FOV != 0 {
            self.fov = value.fov;
        }
    }

    fn placement(&self) -> CameraPlacement {
        CameraPlacement {
            padding: self.padding,
            fov: Some(self.fov),
            bearing: Some(self.bearing),
            roll: Some(self.roll),
            pitch: Some(self.pitch),
            center_altitude: Some(self.center_altitude),
            lat_lng_zoom: Some((self.center, self.zoom)),
        }
    }
}

/// Which limit-relaxation flags apply while placing a composed frame.
#[derive(Clone, Copy)]
struct PlacePolicy {
    settling_limits: bool,
    elastic: ElasticAxes,
    enforce_pitch: bool,
    enforce_bearing: bool,
}

impl PlacePolicy {
    const STRICT: Self =
        Self { settling_limits: false, elastic: ElasticAxes::NONE, enforce_pitch: true, enforce_bearing: true };
}

fn place(state: &mut TransformState, mut sample: CameraPlacement, policy: PlacePolicy) {
    if policy.settling_limits {
        sample.pitch = sample.pitch.map(|p| {
            mln_style::math::clamp_f64(p, crate::camera::constants::PITCH_MIN, crate::camera::constants::PITCH_MAX)
        });
    }
    state.place_camera(sample, policy.elastic, policy.settling_limits);
    if !policy.settling_limits {
        state.clamp_orientation_now(policy.enforce_pitch, policy.enforce_bearing);
    }
}

/// Where an anchored command leaves the center over `ground`, in `camera`,
/// its camera at the end, with `location`, `height` meters up, under
/// `anchor` (y down).
///
/// Moving that camera along the anchor's line of sight keeps `location`
/// under the anchor, so its center stands on a line along that line of
/// sight at whatever altitude it has: the end is where that line meets the
/// ground, or where it meets none, the center at the altitude it has now. A
/// camera that can't hold the anchor turns around its center, as the frames
/// do (see `Transform::hold_anchor`); so does the globe, which has no
/// straight line of sight to slide along.
fn anchored_end(
    state: &TransformState,
    camera: &Keyframe,
    anchor: &ScreenCoordinate,
    location: &LatLng,
    height: f64,
    ground: &dyn Elevation,
) -> LatLng {
    let mut state = state.clone();
    let sample = CameraPlacement { center_altitude: None, ..camera.placement() };
    place(&mut state, sample, PlacePolicy::STRICT);
    if state.view().is_globe() || !sees_plane(state.view(), anchor, height) {
        return state.view().center(WrapMode::Wrapped);
    }
    // The anchor had a location at the start, so it has one here.
    let _ = state.hold_location(location, anchor, height, ElasticAxes::NONE);
    let view = state.view();
    let center = view.center(WrapMode::Unwrapped);
    let on_ground = view.pixel_ray(anchor).and_then(|(near, far)| {
        let world = view.world().project(&center, 1.0 / TILE_SIZE_D);
        let at = DVec3::new(world.x, world.y, view.center_altitude());
        view.ground_along(at - (far - near), at + (far - near), ground)
    });
    view.world().wrap(on_ground.map_or(center, |hit| hit.location(view.world(), WrapMode::Unwrapped)))
}

/// Whether a command's zoom is the current one, give or take the rounding of
/// the globe's latitude adjustment.
fn same_zoom(target: f64, current: f64) -> bool {
    (target - current).abs() <= 1e-9
}

/// A command made of several transitions, which ends once with the
/// outcome that covers them all: cancelled if any was, otherwise closed if
/// any was, otherwise replaced if any was.
pub(super) struct JointEnd {
    command: CameraCommandId,
    remaining: u32,
    outcome: TransitionOutcome,
}

/// Parameters of a new camera transition beyond its target camera, animation
/// options, and motion.
#[derive(Default, Clone, Copy)]
pub(super) struct TransitionSpec {
    pub(super) start: Option<Instant>,
    pub(super) duration: Duration,
    pub(super) flight: bool,
    pub(super) implicit_zoom_fields: u16,
    pub(super) settle: LimitSettle,
}

impl Transform {
    /// Resolves `anchor` (y down) for a move affecting the given axes into a
    /// screen point, its world location, and the plane/sphere height it
    /// holds on.
    ///
    /// On flat maps, pure zoom anchors saturate their ground reach near the
    /// horizon and decay smoothly in the sky ([`Transform::conditioned_zoom_anchor`]),
    /// while bearing and pitch pivots slide smoothly toward the padded view
    /// center ([`Transform::conditioned_flat_pivot_anchor`]). On the globe,
    /// bearing and pitch pivots slide toward the center via
    /// [`VerticalPerspectiveProjection::conditioned_pivot_anchor`].
    pub(super) fn resolve_conditioned_anchor(
        &self,
        anchor: ScreenCoordinate,
        changes_zoom: bool,
        changes_bearing: bool,
        changes_pitch: bool,
    ) -> Option<(ScreenCoordinate, LatLng, f64)> {
        let mut height = self.anchor_height(&anchor, &anchor);
        let mut point = anchor;
        if self.state.view().is_globe() {
            if !changes_zoom && (changes_bearing || changes_pitch) {
                point = VerticalPerspectiveProjection::conditioned_pivot_anchor(
                    self.state.view(),
                    &point,
                    height,
                    changes_pitch,
                )?;
            }
        } else if changes_zoom && !changes_bearing && !changes_pitch {
            (point, height) = self.conditioned_zoom_anchor(&anchor, height)?;
        } else if changes_bearing || changes_pitch {
            if changes_zoom {
                // Combined zoom + pivot in a single transition (e.g. animated
                // ease_to): cap reach first, and if pitching also guard the
                // quadratic pitch sensitivity.
                (point, height) = self.conditioned_zoom_anchor(&anchor, height)?;
                if changes_pitch {
                    point = self.conditioned_flat_pivot_anchor(&point, height, changes_bearing, true)?;
                }
            } else {
                point = self.conditioned_flat_pivot_anchor(&anchor, height, changes_bearing, changes_pitch)?;
            }
        }
        // An anchor past a registered projection's edge holds nothing, and
        // the command turns around the center instead.
        if !self.state.view().has_lat_lng_at(&point, height) {
            return None;
        }
        // An anchor that has no LatLng (NaN or infinite) is logged and
        // ignored.
        match self.state.view().location_at_pixel(&point, height, WrapMode::Unwrapped) {
            Ok(lat_lng) => Some((point, lat_lng, height)),
            Err(e) => {
                tracing::error!(target: log_target::GENERAL, error = %e.message, "Ignoring an anchor that has no location");
                None
            }
        }
    }

    /// Resolves `camera`'s anchor into a screen point, its world location,
    /// and the plane/sphere height it holds on, ignoring anchors overridden by
    /// an explicit center or with no valid location.
    fn resolve_anchor(
        &self,
        camera: &CameraOptions,
        changes_zoom: bool,
        changes_bearing: bool,
        changes_pitch: bool,
    ) -> Option<(ScreenCoordinate, LatLng, f64)> {
        let anchor = if camera.center.is_some() { None } else { camera.anchor }?;
        self.resolve_conditioned_anchor(anchor, changes_zoom, changes_bearing, changes_pitch)
    }

    /// Reads the globe anchor location and zoom before placing a frame so a
    /// zoom change can rotate around that point.
    fn globe_anchor_zoom_start(
        &self,
        anchor: ScreenCoordinate,
        anchor_lat_lng: LatLng,
        height: f64,
    ) -> Option<(LatLng, f64)> {
        if !self.globe_on_screen() {
            return None;
        }
        let location = self.state.view().location_at_pixel(&anchor, height, WrapMode::Unwrapped).unwrap_or_else(|e| {
            tracing::error!(
                target: log_target::GENERAL,
                error = %e.message,
                "Zooming around the anchor's location at the start, as it has none now"
            );
            anchor_lat_lng
        });
        Some((location, self.state.view().zoom()))
    }

    /// Applies an active anchor after placing the camera, zooming around it on
    /// the globe or holding `anchor_lat_lng` under `anchor`.
    fn apply_anchor(
        &mut self,
        anchored: (ScreenCoordinate, LatLng, f64, Option<usize>),
        globe_zoom_around: Option<(LatLng, f64)>,
        before_center: UnwrappedLatLng,
        elastic: ElasticAxes,
    ) {
        let (anchor, anchor_lat_lng, height, index) = anchored;
        match globe_zoom_around {
            Some((location, zoom_before))
                if self.globe_on_screen() && !same_zoom(self.state.view().zoom(), zoom_before) =>
            {
                let zoom_delta = self.state.view().zoom() - zoom_before;
                let free_bearing = self.is_globe_trackball();
                VerticalPerspectiveProjection::zoom_around_point(
                    &mut self.state,
                    &anchor,
                    &location,
                    height,
                    zoom_delta,
                    free_bearing,
                    elastic,
                );
                // A zoom out may give the anchor up for a zoom around the
                // center, so a later frame that keeps the zoom holds what is
                // under the anchor now, not what was at the start.
                if let Some(index) = index
                    && zoom_delta < 0.0
                    && let Ok(now_under) = self.state.view().location_at_pixel(&anchor, height, WrapMode::Unwrapped)
                {
                    self.transitions[index].anchor_lat_lng = now_under;
                }
            }
            _ => self.hold_anchor(&anchor_lat_lng, &anchor, height, before_center, index, elastic),
        }
    }

    /// Applies an immediate (zero-duration) camera command without allocating
    /// a `Transition` or allocated path.
    pub(super) fn apply_immediate(
        &mut self,
        cmd: Command,
        camera: &CameraOptions,
        animation: &AnimationOptions,
        target: &Keyframe,
        settle: LimitSettle,
    ) {
        let mut fields = camera_fields(camera);
        if self.clamped() {
            fields &= !ALTITUDE;
        }
        let changes_zoom = fields & ZOOM != 0 && !same_zoom(target.zoom, self.state.view().zoom());
        let changes_bearing = fields & BEARING != 0 && (target.bearing - self.state.view().bearing_rad()).abs() > 1e-12;
        let changes_pitch = fields & PITCH != 0 && (target.pitch - self.state.view().pitch()).abs() > 1e-12;
        let raw_anchor = if camera.center.is_some() { None } else { camera.anchor };
        // When a single immediate step both zooms and rotates/tilts around an
        // anchor near the horizon, zoom and pivot have different conditioned
        // anchors (zoom saturates reach; pivot slides to center). Detect that
        // up front so we can apply zoom then pivot within one event pair,
        // while keeping the exact zone on the fast single-placement path.
        let (own_anchor, split_pivot) = if let Some(raw) = raw_anchor
            && changes_zoom
            && (changes_bearing || changes_pitch)
        {
            let zoom_anchor = self.resolve_conditioned_anchor(raw, true, false, false);
            let pivot_anchor = self.resolve_conditioned_anchor(raw, false, changes_bearing, changes_pitch);
            if zoom_anchor == pivot_anchor { (zoom_anchor, None) } else { (zoom_anchor, Some(raw)) }
        } else {
            (self.resolve_anchor(camera, changes_zoom, changes_bearing, changes_pitch), None)
        };
        if own_anchor.is_some() || split_pivot.is_some() {
            fields |= CENTER;
        }

        if !self.transitions.is_empty() {
            let finished = self.release_fields(fields);
            self.update_movement_flags();
            self.finish_transitions(finished);
        }

        if fields != 0 {
            self.begin_placement();
        }
        let change = CameraChange { mode: CameraChangeMode::Immediate, source: cmd.source, parts: cmd.parts };
        self.emit(TransformEvent::CameraWillChange(change));

        let anchored = own_anchor.map(|(anchor, lat_lng, height)| (anchor, lat_lng, height, None)).or_else(|| {
            if raw_anchor.is_some() {
                return None;
            }
            self.transitions.iter().enumerate().rev().find_map(|(index, transition)| {
                let anchor = transition.anchor.filter(|_| transition.fields & CENTER != 0)?;
                Some((anchor, transition.anchor_lat_lng, transition.anchor_height, Some(index)))
            })
        });

        let mut frame = Keyframe::of(self.view());
        frame.compose(target, fields);
        let mut lands = false;
        if self.terrain.is_some() {
            self.last_frame = Some(self.now());
            if let Some(TerrainGround { elevation: Some(ground), clamped: true }) = &self.terrain
                && !self.gesture_holds_altitude()
                && cmd.source == CameraChangeSource::Command
            {
                let end = match own_anchor {
                    Some((anchor, location, height)) => {
                        anchored_end(&self.state, &frame, &anchor, &location, height, &**ground)
                    }
                    None => frame.center.wrapped(),
                };
                if let Some(altitude) = ground.ground_at(end) {
                    frame.center_altitude = altitude;
                    lands = true;
                }
            }
        }

        let elastic_settle = settle == LimitSettle::Elastic;
        let interactive = cmd.source != CameraChangeSource::Command;
        let elastic = ElasticAxes {
            zoom: (elastic_settle && self.state.limits().elasticity.zoom.is_enabled() && fields & ZOOM != 0)
                || (interactive && self.is_elastic_zoom_active()),
            pan: (elastic_settle && self.state.limits().elasticity.pan.is_enabled() && camera.center.is_some())
                || (interactive && self.is_elastic_pan_active()),
        };
        let enforce_pitch = !(elastic_settle && (fields & PITCH != 0 || self.is_elastic_pitch_active()));
        let enforce_bearing = !elastic_settle && cmd.source == CameraChangeSource::Command;

        let policy = PlacePolicy { settling_limits: false, elastic, enforce_pitch, enforce_bearing };
        let mut sample = frame.placement();
        if let Some(raw) = split_pivot {
            // Zoom and tilt can have different usable pivots near the horizon.
            let pivot =
                CameraPlacement { bearing: sample.bearing.take(), pitch: sample.pitch.take(), ..Default::default() };
            self.apply_frame(sample, PlacePolicy { enforce_pitch: false, enforce_bearing: false, ..policy }, anchored);
            let anchor = self
                .resolve_conditioned_anchor(raw, false, changes_bearing, changes_pitch)
                .map(|(p, ll, h)| (p, ll, h, None));
            self.apply_frame(pivot, policy, anchor);
        } else {
            self.apply_frame(sample, policy, anchored);
        }
        self.finish_placement(lands);
        self.come_to_rest();

        self.report_end(
            cmd.id,
            animation.transition_id,
            TransitionEnd { outcome: TransitionOutcome::Completed, velocity: CameraVelocity::default(), generation: 0 },
        );
        self.emit(TransformEvent::CameraDidChange(change));
    }

    /// Starts one camera command. `camera` is the command as given: the
    /// fields it sets are the fields it takes over from the running
    /// commands. A flight couples center and zoom; an anchored command
    /// couples center with its fields. Replacing any field of a coupled
    /// group stops the whole group, and a command left with no fields
    /// finishes. Over terrain that clamps the center, the ground decides the
    /// altitude, and a command given one starts as it would without it.
    pub(super) fn start_transition(
        &mut self,
        cmd: Command,
        camera: &CameraOptions,
        animation: &AnimationOptions,
        motion: Motion,
        spec: TransitionSpec,
    ) {
        let TransitionSpec { start, duration, flight, implicit_zoom_fields, settle } = spec;
        let mut fields = camera_fields(camera);
        if self.clamped() {
            fields &= !ALTITUDE;
        }
        let mut coupled_fields = if flight { CENTER | ZOOM } else { 0 };
        fields |= coupled_fields;

        let target = motion.sample(&self.state, 1.0).unwrap_or_else(|| Keyframe::of(self.view()));
        let changes_zoom = !same_zoom(target.zoom, self.view().zoom());
        let changes_bearing = fields & BEARING != 0 && (target.bearing - self.view().bearing_rad()).abs() > 1e-12;
        let changes_pitch = fields & PITCH != 0 && (target.pitch - self.view().pitch()).abs() > 1e-12;
        let (anchor, anchor_lat_lng, anchor_height) =
            match self.resolve_anchor(camera, changes_zoom, changes_bearing, changes_pitch) {
                Some((anchor, lat_lng, height)) => {
                    fields |= CENTER;
                    coupled_fields = fields;
                    (Some(anchor), lat_lng, height)
                }
                None => (None, LatLng::default(), 0.0),
            };

        let panning = flight || anchor.is_some() || camera.center != Some(self.view().center(WrapMode::Unwrapped));
        let scaling = flight || target.zoom != self.view().zoom();
        let rotating = target.bearing != self.view().bearing_rad();
        let moving_fields = (if panning { CENTER } else { 0 })
            | (if scaling { ZOOM } else { 0 })
            | (if rotating { BEARING } else { 0 });

        let start = start.unwrap_or_else(|| self.now());
        let duration = if fields != 0 { duration } else { Duration::ZERO };
        let transition = Transition {
            coupled_fields,
            implicit_zoom_fields,
            settle: if duration > Duration::ZERO || settle == LimitSettle::Elastic {
                settle
            } else {
                LimitSettle::None
            },
            anchor,
            anchor_lat_lng,
            anchor_height,
            command: cmd.id,
            parts: cmd.parts,
            ..Transition::new(fields, moving_fields, start, duration, animation, motion, cmd.source)
        };
        let mode = transition.mode();

        let finished = if transition.settle == LimitSettle::Limits {
            // An animated limit tightening takes exclusive ownership of the
            // camera so stale concurrent transitions can't run outside the new
            // limits alongside it.
            let mut cancelled = std::mem::take(&mut self.transitions);
            for active in &mut cancelled {
                active.ended_by(TransitionOutcome::Cancelled);
            }
            cancelled
        } else {
            self.release_fields(fields)
        };
        self.transitions.push(transition);
        self.update_movement_flags();
        self.finish_transitions(finished);

        self.emit(TransformEvent::CameraWillChange(CameraChange { mode, source: cmd.source, parts: cmd.parts }));

        if duration == Duration::ZERO {
            let index = self.transitions.len() - 1;
            self.begin_placement();
            self.apply_transitions(Some(index), Some(start));
            let transition = self.transitions.remove(index);
            self.update_movement_flags();
            self.finish_transitions(vec![transition]);
        }
    }

    /// Composes the current camera with the camera of each running command
    /// that isn't a momentum, or only of the one at `only`, at `now`, for
    /// the fields it still owns, then applies the result.
    fn apply_transitions(&mut self, only: Option<usize>, now: Option<Instant>) {
        let current = Keyframe::of(self.view());
        let mut camera = current;

        let active = match only {
            Some(index) => &self.transitions[index..=index],
            None => &self.transitions[..],
        };
        for transition in active {
            if let Some(sample) = transition.motion.sample(&self.state, transition.eased_progress(now)) {
                camera.compose(&sample, transition.fields);
            }
        }
        let settling_limits =
            active.iter().any(|transition| transition.settle == LimitSettle::Limits && !transition.has_run_out(now));
        let elastic_step = |field: u16| {
            active.iter().any(|transition| transition.settle == LimitSettle::Elastic && transition.fields & field != 0)
        };
        let elastic = ElasticAxes {
            zoom: elastic_step(ZOOM) || self.is_elastic_zoom_active(),
            pan: active.iter().any(|transition| transition.settle == LimitSettle::Elastic && transition.parts.pan)
                || self.is_elastic_pan_active(),
        };
        let elastic_pitch = elastic_step(PITCH) || self.is_elastic_pitch_active();
        let elastic_bearing = elastic_step(BEARING) || self.is_elastic_bearing_active();
        // When an interactive zoom crosses below a zoom-gated bearing lock,
        // hold the current bearing through placement so `update_bearing_lock`
        // starts the smooth return ease instead of snapping on the crossing
        // frame.
        let interactive_bearing_crossing = !self.bearing_locked
            && matches!(self.state.limits().bearing, crate::camera::BearingLimit::LockedBelow { .. })
            && active.iter().any(|transition| transition.source != CameraChangeSource::Command)
            && !active
                .iter()
                .any(|transition| transition.source == CameraChangeSource::Command && transition.fields & BEARING != 0);
        let settling_bearing = active.iter().any(|transition| {
            transition.settle != LimitSettle::None && transition.fields & BEARING != 0 && !transition.has_run_out(now)
        }) || interactive_bearing_crossing
            || elastic_bearing;
        let enforce_pitch = !settling_limits && !elastic_pitch;
        let enforce_bearing = !settling_limits && !settling_bearing;
        let lands = self.ease_altitude(&mut camera, now);

        // An active anchor also applies to immediate changes of other
        // properties, including anchored scalar momentum when no pan owns
        // CENTER.
        let anchored = self
            .transitions
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, transition)| {
                let anchor = transition.anchor.filter(|_| transition.fields & CENTER != 0)?;
                Some((anchor, transition.anchor_lat_lng, transition.anchor_height, Some(index)))
            })
            .or_else(|| {
                let raw_anchor = self.transitions.iter().rev().find_map(|transition| {
                    (transition.fields & CENTER != 0)
                        .then(|| transition.motion.momentum().and_then(MomentumState::active_scalar_anchor))
                        .flatten()
                })?;
                let changes_zoom = camera.zoom != current.zoom;
                let changes_bearing = camera.bearing != current.bearing;
                let changes_pitch = camera.pitch != current.pitch;
                let (point, lat_lng, height) =
                    self.resolve_conditioned_anchor(raw_anchor, changes_zoom, changes_bearing, changes_pitch)?;
                Some((point, lat_lng, height, None))
            });

        self.apply_frame(
            camera.placement(),
            PlacePolicy { settling_limits, elastic, enforce_pitch, enforce_bearing },
            anchored,
        );
        self.finish_placement(lands);
    }

    /// A release samples relative to the pose reached by the previous axis.
    /// A concurrent spring owns its axis until it lands, including orientation.
    pub(super) fn apply_release_sample(
        &mut self,
        sample: CameraPlacement,
        elastic: ElasticAxes,
        anchor: Option<(ScreenCoordinate, LatLng, f64)>,
    ) {
        self.apply_frame(
            sample,
            PlacePolicy { elastic, settling_limits: false, enforce_pitch: false, enforce_bearing: false },
            anchor.map(|(p, ll, h)| (p, ll, h, None)),
        );
    }

    fn apply_frame(
        &mut self,
        mut sample: CameraPlacement,
        policy: PlacePolicy,
        anchored: Option<(ScreenCoordinate, LatLng, f64, Option<usize>)>,
    ) {
        let before = self.view().center_unwrapped();
        let globe = anchored.and_then(|(a, ll, h, _)| self.globe_anchor_zoom_start(a, ll, h));
        if let Some((center, zoom)) = &mut sample.lat_lng_zoom
            && let Some(projection) = &self.projection_for_zoom
        {
            self.state.project_focus(projection(*zoom), center);
        }
        place(&mut self.state, sample, policy);
        if let Some(anchor) = anchored {
            self.apply_anchor(anchor, globe, before, policy.elastic);
            if !policy.settling_limits {
                self.state.clamp_orientation_now(policy.enforce_pitch, policy.enforce_bearing);
            }
        }
    }

    fn finish_placement(&mut self, lands: bool) {
        if lands {
            self.stand_on_ground();
        }
        // Last, so that the eye stays clear.
        self.keep_clear_of_ground();
    }

    /// Moves the center so that `location`, `height` meters up, is at
    /// `anchor` (y down) again, for the command at `index` (or an immediate
    /// command when `None`). The anchor had a `LatLng` at the start; a frame
    /// that has none logs it, as `frame_edge_insets` does.
    ///
    /// On a Mercator view, a frame whose camera can't hold it there
    /// ([`sees_plane`]), such as one whose pitch carries the anchor above the
    /// horizon, moves around the view's center instead: the center stays
    /// where it was, in `before_center`, and the command gives up its anchor
    /// and the center.
    fn hold_anchor(
        &mut self,
        location: &LatLng,
        anchor: &ScreenCoordinate,
        height: f64,
        before_center: UnwrappedLatLng,
        index: Option<usize>,
        elastic: ElasticAxes,
    ) {
        if !self.view().is_globe() && !sees_plane(self.view(), anchor, height) {
            let zoom = self.view().zoom();
            self.state.set_position(&before_center, zoom, elastic);
            if let Some(index) = index {
                let transition = &mut self.transitions[index];
                transition.anchor = None;
                transition.fields &= !CENTER;
            }
            return;
        }
        let result = self.state.hold_location(location, anchor, height, elastic);
        if let Err(e) = result {
            tracing::error!(target: log_target::GENERAL, error = %e.message, "Can't hold the anchor at its location");
        }
    }

    /// Records the fields the running commands move.
    pub(super) fn update_movement_flags(&mut self) {
        self.moving = self.transitions.iter().fold(0, |moving, t| moving | (t.fields & t.moving_fields));
    }

    /// Ends `finished`: the gestures whose momentum they are, then the
    /// camera on the ground once nothing moves it ([`Self::come_to_rest`]),
    /// and last their ends and changes, which report that move too.
    pub(super) fn finish_transitions(&mut self, finished: Vec<Transition>) {
        self.finish_transitions_with_clamp(finished, true);
    }

    fn finish_transitions_with_clamp(&mut self, finished: Vec<Transition>, clamp_elastic: bool) {
        let interrupted_settle = finished.iter().any(|t| {
            t.stopped.is_some()
                && (matches!(t.settle, LimitSettle::Limits | LimitSettle::BearingReturn)
                    || (clamp_elastic && t.motion.momentum().is_some_and(MomentumState::has_any_spring)))
        });
        if interrupted_settle
            && !self.transitions.iter().any(|t| t.settle != LimitSettle::None)
            && !self.has_elastic_spring()
        {
            self.state.clamp_to_limits();
            self.sync_bearing_lock();
        }
        if clamp_elastic && !self.has_elastic_spring() && !self.gesture.is_active() {
            self.elastic_anchor = None;
        }
        for transition in &finished {
            self.end_gesture_momentum(transition.gesture);
        }
        if !finished.is_empty() {
            self.come_to_rest();
        }
        for transition in finished {
            self.report_end(transition.command, transition.animation.transition_id, transition.end());
            // This notification ends a command, not necessarily all camera
            // motion.
            let change = CameraChange { mode: transition.mode(), source: transition.source, parts: transition.parts };
            self.emit(TransformEvent::CameraDidChange(change));
        }
    }

    /// Whether a limit-tightening animation (`BoundOptions::animation`) is
    /// currently running.
    #[must_use]
    pub(super) fn is_settling_limits(&self) -> bool {
        self.transitions.iter().any(|t| t.settle == LimitSettle::Limits)
    }

    /// Whether a bearing-return ease (`LimitSettle::BearingReturn`) is
    /// currently running.
    #[must_use]
    pub(super) fn has_bearing_return_transition(&self) -> bool {
        self.transitions.iter().any(|t| t.settle == LimitSettle::BearingReturn)
    }

    /// Cancels any running elastic spring-back motions inside momentum
    /// transitions while preserving non-spring glides and snaps.
    pub(super) fn cancel_elastic_transitions(&mut self) {
        self.elastic_anchor = None;
        for transition in &mut self.transitions {
            if let Motion::Momentum(momentum) = &mut transition.motion
                && momentum.has_any_spring()
            {
                momentum.clear_springs();
                transition.fields = momentum.retain(transition.fields);
                if transition.fields == 0 {
                    transition.ended_by(TransitionOutcome::Cancelled);
                }
            }
        }
        let finished: Vec<_> = self.transitions.extract_if(.., |t| t.fields == 0).collect();
        if !finished.is_empty() {
            self.update_movement_flags();
            self.finish_transitions_with_clamp(finished, false);
        }
    }

    /// Whether any camera command is still animating.
    #[must_use]
    pub(crate) fn in_transition(&self) -> bool {
        !self.transitions.is_empty()
    }

    /// Whether a running non-momentum transition currently owns `BEARING` and
    /// ends at `target_bearing` (clockwise radians).
    #[must_use]
    pub(super) fn is_easing_bearing_to(&self, target_bearing: f64) -> bool {
        self.transitions.iter().any(|transition| {
            transition.motion.momentum().is_none()
                && transition.fields & BEARING != 0
                && transition.motion.sample(&self.state, 1.0).is_some_and(|frame| {
                    mln_style::math::wrap(frame.bearing - target_bearing, -std::f64::consts::PI, std::f64::consts::PI)
                        .abs()
                        <= 1e-6
                })
        })
    }

    /// Cancels any in-progress interactive bearing-lock return ease when the
    /// camera zooms back into the unlocked band.
    pub(super) fn cancel_bearing_return(&mut self) {
        let mut finished: Vec<_> =
            self.transitions.extract_if(.., |t| t.settle == LimitSettle::BearingReturn).collect();
        if !finished.is_empty() {
            for transition in &mut finished {
                transition.ended_by(TransitionOutcome::Cancelled);
            }
            self.update_movement_flags();
            self.finish_transitions(finished);
        }
    }

    /// The padding that the camera's running commands head for, or the
    /// current padding.
    #[must_use]
    pub(crate) fn end_padding(&self) -> EdgeInsets {
        self.transitions
            .iter()
            .find(|transition| transition.fields & PADDING != 0)
            .and_then(|transition| transition.motion.sample(&self.state, 1.0)?.padding)
            .unwrap_or_else(|| self.state.view().padding())
    }

    /// The zoom that the camera's running commands head for, or the current
    /// zoom.
    #[must_use]
    pub(super) fn end_zoom(&self) -> f64 {
        self.transitions
            .iter()
            .rev()
            .find(|transition| transition.fields & ZOOM != 0)
            .and_then(|transition| transition.motion.sample(&self.state, 1.0).map(|k| k.zoom))
            .unwrap_or_else(|| self.state.view().zoom())
    }

    /// The center that the camera's running commands head for, or the current
    /// center.
    #[must_use]
    pub(super) fn end_center(&self) -> LatLng {
        self.transitions
            .iter()
            .rev()
            .find(|transition| transition.fields & CENTER != 0)
            .and_then(|transition| transition.motion.sample(&self.state, 1.0).map(|k| k.center.unwrapped()))
            .unwrap_or_else(|| self.state.view().center(WrapMode::Unwrapped))
    }

    /// Whether a command that sets the center stops the running change of
    /// the padding, as an anchored command's center and padding go together.
    #[must_use]
    pub(crate) fn center_stops_padding(&self) -> bool {
        self.transitions.iter().any(|transition| {
            let coupled = transition.coupled_fields & transition.fields;
            coupled & (CENTER | PADDING) == CENTER | PADDING
        })
    }

    /// Moves the camera to where its commands are at `now`, and ends the
    /// ones that have run out; `None`, for a map without a clock, ends them all.
    pub(crate) fn update_transitions(&mut self, now: Option<Instant>) {
        if self.transitions.is_empty() {
            return;
        }

        self.begin_placement();
        let ran_interactive = self.transitions.iter().any(|t| t.source != CameraChangeSource::Command);
        if self.transitions.iter().any(|t| t.motion.momentum().is_none()) {
            self.apply_transitions(None, now);
        }
        for index in 0..self.transitions.len() {
            self.advance_momentum(index, now);
        }
        if self.transitions.iter().any(|t| t.motion.momentum().is_some()) {
            self.keep_clear_of_ground();
        }

        let finished: Vec<_> = self.transitions.extract_if(.., |t| t.has_run_out(now) || t.fields == 0).collect();
        self.update_movement_flags();
        if !self.transitions.is_empty() {
            self.emit(TransformEvent::CameraIsChanging);
        }

        self.finish_transitions(finished);
        self.sync_projection();
        if ran_interactive {
            self.update_bearing_lock_at(now);
        }
    }

    /// Takes `fields` from the running commands, and returns the ones left
    /// with no fields, which the caller finishes.
    pub(super) fn release_fields(&mut self, fields: u16) -> Vec<Transition> {
        for active in &mut self.transitions {
            let mut replaced = fields;
            // Only the fields it still owns are coupled: one that gave up its
            // anchor and its center keeps the rest.
            let coupled = active.coupled_fields & active.fields;
            if coupled & replaced != 0 {
                replaced |= coupled;
            }
            if replaced & ZOOM != 0 {
                replaced |= active.implicit_zoom_fields;
            }
            active.fields &= !replaced;
            if let Motion::Momentum(momentum) = &mut active.motion {
                active.fields = momentum.retain(active.fields);
            }
            if active.fields == 0 {
                active.ended_by(TransitionOutcome::Replaced);
            }
        }
        self.transitions.extract_if(.., |active| active.fields == 0).collect()
    }

    pub(super) fn command(&mut self, start: impl FnOnce(&mut Self, Command)) -> CameraCommandId {
        let id = CameraCommandId(self.next_command);
        self.next_command += 1;
        start(self, Command { id: Some(id), ..Command::default() });
        id
    }

    /// Makes the command being started end once, when `count` of its ends
    /// have been reported.
    pub(super) fn join_ends(&mut self, id: Option<CameraCommandId>, count: u32) {
        if let Some(command) = id.filter(|_| count > 1) {
            self.joint_ends.push(JointEnd { command, remaining: count, outcome: TransitionOutcome::Completed });
        }
    }

    /// Reports an end of `command`, which ends it unless it waits for more
    /// (see [`Self::join_ends`]).
    fn report_end(&mut self, command: Option<CameraCommandId>, transition_id: Option<u64>, mut end: TransitionEnd) {
        let Some(command) = command else { return };
        if let Some(index) = self.joint_ends.iter().position(|joint| joint.command == command) {
            let joint = &mut self.joint_ends[index];
            joint.remaining -= 1;
            joint.outcome = match (joint.outcome, end.outcome) {
                (TransitionOutcome::Cancelled, _) | (_, TransitionOutcome::Cancelled) => TransitionOutcome::Cancelled,
                (TransitionOutcome::Closed, _) | (_, TransitionOutcome::Closed) => TransitionOutcome::Closed,
                (TransitionOutcome::Replaced, _) | (_, TransitionOutcome::Replaced) => TransitionOutcome::Replaced,
                _ => TransitionOutcome::Completed,
            };
            if joint.remaining > 0 {
                return;
            }
            end.outcome = joint.outcome;
            self.joint_ends.swap_remove(index);
        }
        self.emit(TransformEvent::CommandEnded(CommandEnd { command, transition_id, end }));
    }

    /// Ends a command that started no transition: one that failed before it
    /// moved the camera, or a momentum with nothing to move.
    pub(super) fn end_unstarted(
        &mut self,
        id: Option<CameraCommandId>,
        animation: &AnimationOptions,
        outcome: TransitionOutcome,
    ) {
        self.report_end(id, animation.transition_id, TransitionEnd { outcome, ..TransitionEnd::default() });
    }

    pub(crate) fn cancel_transitions(&mut self) {
        self.elastic_anchor = None;
        let mut finished = std::mem::take(&mut self.transitions);
        for transition in &mut finished {
            transition.ended_by(TransitionOutcome::Cancelled);
        }
        self.update_movement_flags();
        self.finish_transitions(finished);
    }

    /// Cancels running transitions when a new interactive gesture starts,
    /// preserving any current elastic overscroll and scalar spring anchor so
    /// the gesture catches the camera mid-bounce without snapping.
    pub(super) fn cancel_transitions_for_gesture_begin(&mut self) {
        if let Some(anchor) = self
            .transitions
            .iter()
            .rev()
            .find_map(|t| t.motion.momentum().and_then(MomentumState::active_scalar_anchor))
        {
            self.elastic_anchor = Some(anchor);
        }
        let mut finished = std::mem::take(&mut self.transitions);
        for transition in &mut finished {
            transition.ended_by(TransitionOutcome::Cancelled);
        }
        self.update_movement_flags();
        self.finish_transitions_with_clamp(finished, false);
    }

    /// Cancels the commands whose [`AnimationOptions::transition_id`] equals
    /// `transition_id`, leaves the others running, and returns whether any
    /// command ended.
    pub(crate) fn cancel_transitions_with_id(&mut self, transition_id: u64) -> bool {
        let mut finished: Vec<_> = self
            .transitions
            .extract_if(.., |transition| transition.animation.transition_id == Some(transition_id))
            .collect();
        if finished.is_empty() {
            return false;
        }
        for transition in &mut finished {
            transition.ended_by(TransitionOutcome::Cancelled);
        }
        self.update_movement_flags();
        self.finish_transitions(finished);
        true
    }

    /// Ends the running commands as closed, without a camera change. A map's
    /// owner calls it before it drops the map, so that it hears every
    /// command's end.
    pub(crate) fn close(&mut self) {
        for transition in std::mem::take(&mut self.transitions) {
            let end = TransitionEnd { outcome: TransitionOutcome::Closed, ..transition.end() };
            self.report_end(transition.command, transition.animation.transition_id, end);
        }
        self.update_movement_flags();
    }
}
