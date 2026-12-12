//! Post-gesture motion: friction/curve glides, elastic spring-back and
//! wall-cushioning, and target snaps unified inside one [`MomentumState`].

use std::f64::consts::PI;
use std::time::Duration;

use mln_style::constants::DEFAULT_TRANSITION_EASE;
use mln_style::geo::{LatLng, UnwrappedLatLng, WrapMode};
use mln_style::time::Instant;
use mln_style::unitbezier::UnitBezier;

use super::anchor::sees_plane;
use super::elastic::{AxisSpringPlan, PanSpringPlan, ReleaseSprings};
use super::gesture::GestureSerial;
use super::transition::Transition;
use super::{BEARING, CENTER, PITCH, Transform, TransformEvent, ZOOM, flip_y, nanos_from_secs};
use crate::camera::transform_state::ElasticAxes;
use crate::camera::vertical_perspective_projection::GlobeTurn;
use crate::camera::{
    AnchoredMomentum, AnimationOptions, CameraMomentum, CameraOptions, CameraVelocity, MomentumDecay,
    MomentumDecayModel, MomentumEasing, MomentumGlide, MomentumSnap, TransformState, TransitionOutcome,
    VerticalPerspectiveProjection,
};
use crate::geo::{ScreenCoordinate, world_size};
use crate::log_target;
use crate::map::events::{CameraChange, CameraChangeMode, CameraChangeSource, CameraParts};

/// How far one part of a momentum moves, over how long, and along which
/// curve.
#[derive(Clone, Copy, Default)]
pub(super) struct GlidePlan {
    pub(super) distance: f64,
    pub(super) duration: Duration,
    /// For friction, the decay rate per second.
    rate: f64,
    /// For a planned glide, the curve it follows.
    pub(super) easing: Option<MomentumEasing>,
}

impl GlidePlan {
    /// Plans a release at `speed` by `decay`, or returns nothing when it
    /// doesn't move. A decay out of range doesn't move either.
    pub(super) fn plan(speed: f64, decay: &MomentumDecay) -> Option<GlidePlan> {
        if decay.validate().is_err() || speed.is_nan() || speed <= 0.0 || speed < decay.min_speed {
            return None;
        }
        let speed = speed.min(decay.max_speed);
        match decay.model {
            MomentumDecayModel::Friction { half_life, stop_speed } => {
                let rate = std::f64::consts::LN_2 / half_life.as_secs_f64();
                let speed = speed.min(stop_speed + rate * decay.max_distance);
                if speed <= stop_speed {
                    return None;
                }
                GlidePlan::new((speed - stop_speed) / rate, (speed / stop_speed).ln() / rate, rate, None)
            }
            MomentumDecayModel::Curve { reference_speed, duration, exponent, easing } => {
                // The curve starts at the release speed: its starting slope
                // times the average speed, distance / duration.
                let slope = easing.y1 / easing.x1;
                let seconds = |speed: f64| duration.as_secs_f64() * (speed / reference_speed).powf(exponent);
                let distance = |speed: f64| speed * seconds(speed) / slope;
                // The distance grows as speed^(1 + exponent).
                let speed = if distance(speed) > decay.max_distance {
                    speed * (decay.max_distance / distance(speed)).powf(1.0 / (1.0 + exponent))
                } else {
                    speed
                };
                GlidePlan::new(distance(speed), seconds(speed), 0.0, Some(easing))
            }
        }
    }

    /// A glide too short or too long for the clock doesn't move.
    fn new(distance: f64, seconds: f64, rate: f64, easing: Option<MomentumEasing>) -> Option<GlidePlan> {
        if !distance.is_finite() || distance <= 0.0 {
            return None;
        }
        let duration = nanos_from_secs(seconds).filter(|duration| !duration.is_zero())?;
        Some(GlidePlan { distance, duration, rate, easing })
    }

    /// A scalar part's plan and its signed distance.
    fn scalar(glide: &MomentumGlide<f64>) -> Option<(GlidePlan, f64)> {
        let plan = GlidePlan::plan(glide.velocity.abs(), &glide.decay)?;
        Some((plan, plan.distance.copysign(glide.velocity)))
    }

    /// The pan's plan and its offset on screen.
    fn pan(glide: &MomentumGlide<ScreenCoordinate>) -> Option<(GlidePlan, ScreenCoordinate)> {
        let velocity = glide.velocity;
        let speed = velocity.x.hypot(velocity.y);
        let plan = GlidePlan::plan(speed, &glide.decay)?;
        let scale = plan.distance / speed;
        Some((plan, ScreenCoordinate::new(velocity.x * scale, velocity.y * scale)))
    }

    /// The share of the distance covered after `elapsed`, from 0 to 1.
    fn progress(&self, elapsed: Duration) -> f64 {
        if elapsed >= self.duration {
            return 1.0;
        }
        if elapsed.is_zero() {
            return 0.0;
        }
        let t = elapsed.as_secs_f64();
        let total = self.duration.as_secs_f64();
        match self.easing {
            None => (-self.rate * t).exp_m1() / (-self.rate * total).exp_m1(),
            Some(easing) => bezier(&easing).solve(t / total, 1e-6),
        }
    }

    /// The share of the distance covered per second after `elapsed`.
    pub(super) fn speed(&self, elapsed: Duration) -> f64 {
        if elapsed >= self.duration {
            return 0.0;
        }
        let t = elapsed.as_secs_f64();
        let total = self.duration.as_secs_f64();
        let Some(easing) = self.easing else {
            return self.rate * (-self.rate * t).exp() / -(-self.rate * total).exp_m1();
        };
        // The slope dy/dx of the curve, from its derivatives in its own
        // parameter, which starts just past 0 where both can be 0.
        let ease = bezier(&easing);
        let p = f64::max(ease.solve_curve_x(t / total, 1e-6), 1e-6);
        let cy = 3.0 * easing.y1;
        let by = 3.0 * (easing.y2 - easing.y1) - cy;
        let ay = 1.0 - cy - by;
        let dy = (3.0 * ay * p + 2.0 * by) * p + cy;
        let dx = ease.sample_curve_derivative_x(p);
        if dx > 0.0 { dy / dx / total } else { 0.0 }
    }
}

fn bezier(easing: &MomentumEasing) -> UnitBezier {
    UnitBezier::new(easing.x1, easing.y1, easing.x2, easing.y2)
}

// The scalar parts of a momentum, in `MomentumState::scalars`.
pub(super) const MOMENTUM_ZOOM: usize = 0;
pub(super) const MOMENTUM_BEARING: usize = 1;
pub(super) const MOMENTUM_PITCH: usize = 2;

/// The zoom, bearing or pitch part of `momentum`, by its index in
/// `MomentumState::scalars`.
fn scalar_momentum(momentum: &CameraMomentum, part: usize) -> &AnchoredMomentum {
    match part {
        MOMENTUM_ZOOM => &momentum.zoom,
        MOMENTUM_BEARING => &momentum.bearing,
        _ => &momentum.pitch,
    }
}

/// A pan glide on the globe with the bearing free: the turn of the drag it
/// carries on, and the planet's radius on screen in pixels at release.
#[derive(Clone, Copy)]
struct GlideTurn {
    turn: GlobeTurn,
    radius: f64,
}

/// Active motion of the 2D pan part inside [`MomentumState`].
#[derive(Clone, Copy, Default)]
enum PanMotion {
    #[default]
    Idle,
    Glide {
        glide: GlidePlan,
        applied: f64,
        total: ScreenCoordinate,
        turn: Option<GlideTurn>,
    },
    Spring {
        plan: PanSpringPlan,
        start: Duration,
    },
}

#[derive(Clone, Copy, Default)]
struct PanPart {
    fields: u16,
    motion: PanMotion,
}

impl PanPart {
    fn active(&self) -> bool {
        !matches!(self.motion, PanMotion::Idle)
    }

    fn is_spring(&self) -> bool {
        matches!(self.motion, PanMotion::Spring { .. })
    }
}

/// Mutually exclusive active phase of a scalar part (zoom, bearing, or pitch)
/// inside [`MomentumState`].
#[derive(Clone, Copy, Default)]
enum ScalarMotion {
    #[default]
    Idle,
    Glide {
        glide: GlidePlan,
        total: f64,
        applied: f64,
    },
    Spring {
        plan: AxisSpringPlan,
        start: Duration,
    },
    Snap {
        delta: f64,
        start: Duration,
        applied: f64,
    },
}

#[derive(Clone, Copy, Default)]
struct ScalarPart {
    fields: u16,
    motion: ScalarMotion,
    anchor: Option<ScreenCoordinate>,
    /// Where the part may settle once its glide stops.
    snap: Option<MomentumSnap>,
    snap_pending: bool,
}

impl ScalarPart {
    fn active(&self) -> bool {
        !matches!(self.motion, ScalarMotion::Idle) || self.snap_pending
    }

    fn is_spring(&self) -> bool {
        matches!(self.motion, ScalarMotion::Spring { .. })
    }
}

/// Unified post-gesture physics state: glides, elastic springs (both release
/// spring-back and mid-glide wall bounces), and target snaps.
pub(super) struct MomentumState {
    pan: PanPart,
    scalars: [ScalarPart; 3],
    /// Whether another command took a field that a moving part needed.
    replaced: bool,
    /// When the last frame applied the momentum, from its start.
    elapsed: Duration,
}

impl MomentumState {
    pub(super) fn has_pan_spring(&self) -> bool {
        self.pan.is_spring()
    }

    pub(super) fn has_scalar_spring(&self, part: usize) -> bool {
        self.scalars[part].is_spring()
    }

    pub(super) fn has_any_spring(&self) -> bool {
        self.has_pan_spring() || self.scalars.iter().any(ScalarPart::is_spring)
    }

    /// Stops any elastic springs inside this momentum while leaving non-spring
    /// glides and snaps intact.
    pub(super) fn clear_springs(&mut self) {
        if self.pan.is_spring() {
            self.pan.motion = PanMotion::Idle;
        }
        for part in &mut self.scalars {
            if part.is_spring() {
                part.motion = ScalarMotion::Idle;
            }
        }
    }

    /// The raw screen anchor of an active scalar part when no pan is running,
    /// preserved across a mid-bounce catch (`Begin` -> `End`).
    pub(super) fn active_scalar_anchor(&self) -> Option<ScreenCoordinate> {
        if self.pan.active() {
            return None;
        }
        self.scalars.iter().find_map(|part| part.active().then_some(part.anchor).flatten())
    }

    /// Stops the parts that lost a field they need, and returns the fields
    /// that the rest still need.
    pub(super) fn retain(&mut self, owned: u16) -> u16 {
        let mut needed = 0;
        let mut replaced = false;
        if self.pan.active() {
            if self.pan.fields & owned == self.pan.fields {
                needed |= self.pan.fields;
            } else {
                replaced = true;
                self.pan.motion = PanMotion::Idle;
            }
        }
        for part in &mut self.scalars {
            if !part.active() {
                continue;
            }
            if part.fields & owned != part.fields {
                replaced |= !matches!(part.motion, ScalarMotion::Idle);
                part.motion = ScalarMotion::Idle;
                part.snap_pending = false;
                continue;
            }
            needed |= part.fields;
        }
        self.replaced |= replaced;
        needed
    }

    /// The speed of the gliding parts still moving, as of the last frame, and
    /// whether another command stopped a part early by taking a field it
    /// needed.
    pub(super) fn end(&self) -> (CameraVelocity, bool) {
        let mut velocity = CameraVelocity::default();
        if let PanMotion::Glide { glide, total, .. } = self.pan.motion {
            let share = glide.speed(self.elapsed);
            velocity.pan = ScreenCoordinate::new(total.x * share, total.y * share);
        }
        let speed = |i: usize| match self.scalars[i].motion {
            ScalarMotion::Glide { glide, total, .. } => total * glide.speed(self.elapsed),
            _ => 0.0,
        };
        velocity.zoom = speed(MOMENTUM_ZOOM);
        velocity.bearing = speed(MOMENTUM_BEARING);
        velocity.pitch = speed(MOMENTUM_PITCH);
        (velocity, self.replaced)
    }
}

/// The change that `snap` makes to `value`, or zero when it stays. A
/// circular value, the bearing, has its targets within one turn from the
/// offset, and takes the shorter way around to the nearest.
fn snap_delta(value: f64, snap: &MomentumSnap, circular: bool) -> f64 {
    if snap.spacing.is_nan() || snap.spacing <= 0.0 {
        return 0.0;
    }
    let delta = if circular {
        let turn = value - snap.offset - 360.0 * ((value - snap.offset) / 360.0).floor();
        let below = (turn / snap.spacing).floor() * snap.spacing;
        let above = f64::min(below + snap.spacing, 360.0);
        if turn - below <= above - turn { below - turn } else { above - turn }
    } else {
        // `f64::round` rounds halfway away from zero.
        snap.offset + ((value - snap.offset) / snap.spacing).round() * snap.spacing - value
    };
    if delta.abs() <= snap.tolerance { delta } else { 0.0 }
}

/// The value that a part of a momentum moves, for its snap.
fn momentum_value(state: &TransformState, part: usize) -> f64 {
    match part {
        MOMENTUM_ZOOM => state.view().zoom(),
        MOMENTUM_BEARING => -mln_style::math::rad2deg(state.view().angle()),
        _ => mln_style::math::rad2deg(state.view().pitch()),
    }
}

/// Outcome of a single pan glide step.
enum PanStep {
    Moved,
    Stopped,
    Bounced(PanSpringPlan),
}

/// Outcome of a single scalar glide step.
enum ScalarStep {
    Moved,
    Stopped,
    Bounced(AxisSpringPlan),
}

impl Transform {
    /// Whether any running momentum has an active elastic pan spring.
    #[must_use]
    pub(super) fn has_elastic_pan_spring(&self) -> bool {
        self.transitions.iter().any(|t| t.momentum.as_ref().is_some_and(MomentumState::has_pan_spring))
    }

    /// Whether any running momentum has an active elastic spring on scalar
    /// `part`.
    #[must_use]
    pub(super) fn has_elastic_scalar_spring(&self, part: usize) -> bool {
        self.transitions.iter().any(|t| t.momentum.as_ref().is_some_and(|m| m.has_scalar_spring(part)))
    }

    /// Whether any running momentum has an active elastic spring on any axis.
    #[must_use]
    pub(super) fn has_elastic_spring(&self) -> bool {
        self.transitions.iter().any(|t| t.momentum.as_ref().is_some_and(MomentumState::has_any_spring))
    }

    /// Continues a gesture with momentum. The momentum replaces the running
    /// animations of the fields that it moves, as a camera command does.
    #[cfg(test)]
    pub(crate) fn start_momentum(
        &mut self,
        options: &CameraMomentum,
        animation: &AnimationOptions,
    ) -> super::CameraCommandId {
        self.command(|transform| {
            transform.with_source(CameraChangeSource::Momentum, |transform| {
                transform.start_momentum_now(options, &ReleaseSprings::default(), animation, None);
            });
        })
    }

    /// Starts unified post-gesture motion (glides, elastic release springs,
    /// and target snaps); `gesture` is the serial of the gesture it continues,
    /// which ends with it.
    pub(super) fn start_momentum_now(
        &mut self,
        options: &CameraMomentum,
        springs: &ReleaseSprings,
        animation: &AnimationOptions,
        gesture: Option<GestureSerial>,
    ) {
        let momentum_change = |mode: CameraChangeMode, parts: CameraParts| CameraChange {
            mode,
            source: CameraChangeSource::Momentum,
            parts,
        };
        let mut momentum = MomentumState {
            pan: PanPart::default(),
            scalars: [ScalarPart::default(); 3],
            replaced: false,
            elapsed: Duration::ZERO,
        };
        let mut moving = 0;
        let mut settling = 0;
        let mut moving_parts = CameraParts::default();
        let mut settling_parts = CameraParts::default();
        let mut motion = Duration::ZERO;

        // 1. Pan: elastic release spring supersedes any pan glide.
        let mut immediate_pan: Option<LatLng> = None;
        if let Some(plan) = springs.pan {
            let dur = plan.duration();
            if dur.is_zero() {
                immediate_pan = Some(plan.rest_center(&self.state));
                settling |= CENTER;
                settling_parts.pan = true;
            } else {
                momentum.pan = PanPart { fields: CENTER, motion: PanMotion::Spring { plan, start: Duration::ZERO } };
                moving |= CENTER;
                moving_parts.pan = true;
                motion = dur;
            }
        } else if let Some((glide, total)) = options.pan.as_ref().and_then(GlidePlan::pan) {
            // A turn carries the bearing along.
            let turn = self.glide_turn(options.pan_anchor, &total);
            let fields = if turn.is_some() { CENTER | BEARING } else { CENTER };
            momentum.pan = PanPart { fields, motion: PanMotion::Glide { glide, applied: 0.0, total, turn } };
            moving |= fields;
            moving_parts.pan = true;
            motion = glide.duration;
        }

        // 2. Scalars (zoom, bearing, pitch): each axis enters Spring, Glide,
        // or Snap independently. When pan is active, scalars do not claim
        // `CENTER` via an anchor.
        let mut instant = true;
        let mut immediate_scalars: [Option<(f64, Option<ScreenCoordinate>)>; 3] = [None; 3];
        for (i, field) in [ZOOM, BEARING, PITCH].into_iter().enumerate() {
            let AnchoredMomentum { glide, anchor, snap } = *scalar_momentum(options, i);
            let camera_part = CameraParts {
                zoom: i == MOMENTUM_ZOOM,
                bearing: i == MOMENTUM_BEARING,
                pitch: i == MOMENTUM_PITCH,
                ..CameraParts::default()
            };
            if let Some(plan) = springs.scalar(i) {
                let effective_anchor = if momentum.pan.is_spring() { None } else { anchor.or(self.elastic_anchor) };
                let fields = field | if effective_anchor.is_some() { CENTER } else { 0 };
                if plan.duration.is_zero() {
                    immediate_scalars[i] = Some((plan.rest, effective_anchor));
                    settling |= fields;
                    settling_parts = settling_parts | camera_part;
                } else {
                    momentum.scalars[i] = ScalarPart {
                        fields,
                        motion: ScalarMotion::Spring { plan, start: Duration::ZERO },
                        anchor: effective_anchor,
                        snap: None,
                        snap_pending: false,
                    };
                    moving |= fields;
                    moving_parts = moving_parts | camera_part;
                    motion = motion.max(plan.duration);
                }
                continue;
            }
            let effective_anchor = if momentum.pan.is_spring() { None } else { anchor };
            let fields = field | if effective_anchor.is_some() { CENTER } else { 0 };
            let part = &mut momentum.scalars[i];
            part.fields = fields;
            part.anchor = effective_anchor;
            if let Some((glide, total)) = glide.as_ref().and_then(GlidePlan::scalar) {
                part.motion = ScalarMotion::Glide { glide, total, applied: 0.0 };
                moving |= fields;
                moving_parts = moving_parts | camera_part;
                motion = motion.max(glide.duration);
            }
            // Without motion, a part settles only if it is near a target now.
            part.snap = snap;
            part.snap_pending = snap.is_some_and(|snap| {
                !matches!(part.motion, ScalarMotion::Idle)
                    || snap_delta(momentum_value(&self.state, i), &snap, i == MOMENTUM_BEARING) != 0.0
            });
            if part.snap_pending {
                settling |= fields;
                settling_parts = settling_parts | camera_part;
                if snap.is_some_and(|snap| snap.duration != Duration::ZERO) {
                    instant = false;
                }
            }
        }

        let apply_immediate_springs = |transform: &mut Self, momentum: &MomentumState| {
            if let Some(center) = immediate_pan {
                let prev_lat = transform.view().center(WrapMode::Unwrapped).latitude();
                let zoom_spring = momentum.has_scalar_spring(MOMENTUM_ZOOM) || transform.is_elastic_zoom_active();
                let zoom = if transform.view().is_globe() && !zoom_spring {
                    transform.view().zoom()
                        + VerticalPerspectiveProjection::zoom_adjustment(prev_lat, center.latitude())
                } else {
                    transform.view().zoom()
                };
                transform.set_momentum_lat_lng_zoom(center, zoom, ElasticAxes { zoom: zoom_spring, pan: false });
            }
            for (i, settled) in immediate_scalars.into_iter().enumerate() {
                if let Some((rest, anchor)) = settled {
                    transform.apply_scalar_spring_value(i, rest, anchor, momentum, true);
                }
            }
        };

        let start = self.now();

        // A momentum that doesn't move ends at once, without a camera change,
        // and instant snaps / sub-epsilon springs without motion settle at once.
        if moving == 0 && (settling == 0 || instant) {
            if settling != 0 {
                let finished = self.release_fields(settling);
                self.update_movement_flags();
                self.finish_transitions(finished);
                self.emit(TransformEvent::CameraWillChange(momentum_change(
                    CameraChangeMode::Immediate,
                    settling_parts,
                )));
                apply_immediate_springs(self, &momentum);
                for i in 0..momentum.scalars.len() {
                    let part = &mut momentum.scalars[i];
                    let Some(snap) = part.snap.filter(|_| part.snap_pending) else { continue };
                    part.snap_pending = false;
                    let delta = snap_delta(momentum_value(&self.state, i), &snap, i == MOMENTUM_BEARING);
                    self.step_scalar_snap(i, delta, part.anchor, &momentum);
                }
                self.keep_clear_of_ground();
            }
            self.end_gesture_momentum(gesture);
            // The end of the gesture can bring the camera onto the ground.
            let rests = self.come_to_rest();
            // Coming to rest moves no part.
            if settling == 0 && rests {
                self.emit(TransformEvent::CameraWillChange(momentum_change(
                    CameraChangeMode::Immediate,
                    CameraParts::default(),
                )));
            }
            self.end_unstarted(animation, TransitionOutcome::Completed);
            if settling != 0 || rests {
                self.emit(TransformEvent::CameraDidChange(momentum_change(
                    CameraChangeMode::Immediate,
                    settling_parts,
                )));
            }
            return;
        }

        let fields = moving | settling;
        let parts = moving_parts | settling_parts;
        let finished = self.release_fields(fields);
        apply_immediate_springs(self, &momentum);
        let active_fields = momentum.retain(fields);
        let mut transition = Transition::new(
            active_fields,
            moving,
            start,
            motion,
            animation,
            Box::new(|_, _| CameraOptions::default()),
            CameraChangeSource::Momentum,
        );
        transition.parts = parts;
        transition.momentum = Some(momentum);
        transition.gesture = gesture;
        transition.command = self.reporting();
        self.transitions.push(transition);
        self.update_movement_flags();
        self.finish_transitions(finished);
        self.emit(TransformEvent::CameraWillChange(momentum_change(CameraChangeMode::Animated, parts)));
    }

    /// Runs `start` with the commands it starts attributed to `source`.
    pub(super) fn with_source<R>(&mut self, source: CameraChangeSource, start: impl FnOnce(&mut Self) -> R) -> R {
        let previous = std::mem::replace(&mut self.source, source);
        let result = start(self);
        self.source = previous;
        result
    }

    /// Steps a scalar part during a snap (no wall-cushioning).
    fn step_scalar_snap(
        &mut self,
        part: usize,
        amount: f64,
        anchor: Option<ScreenCoordinate>,
        momentum: &MomentumState,
    ) -> bool {
        let elastic = self.momentum_elastic_axes(momentum);
        match part {
            MOMENTUM_ZOOM => matches!(self.step_zoom(amount, 0.0, anchor, elastic, momentum), ScalarStep::Moved),
            MOMENTUM_BEARING => {
                self.step_bearing(amount, anchor, elastic, momentum);
                true
            }
            _ => matches!(self.step_pitch(amount, 0.0, anchor, elastic, momentum), ScalarStep::Moved),
        }
    }

    /// Steps a gliding scalar part, returning a velocity-preserving elastic
    /// wall-cushion spring if a zoom or pitch glide hits a resting limit.
    fn step_scalar_glide(
        &mut self,
        part: usize,
        amount: f64,
        velocity: f64,
        anchor: Option<ScreenCoordinate>,
        momentum: &MomentumState,
    ) -> ScalarStep {
        let elastic = self.momentum_elastic_axes(momentum);
        match part {
            MOMENTUM_ZOOM => self.step_zoom(amount, velocity, anchor, elastic, momentum),
            MOMENTUM_BEARING => {
                self.step_bearing(amount, anchor, elastic, momentum);
                ScalarStep::Moved
            }
            _ => self.step_pitch(amount, velocity, anchor, elastic, momentum),
        }
    }

    /// Active elastic axes combining the advancing `momentum` (whose transition
    /// slot is temporarily empty) with any other running transitions.
    fn momentum_elastic_axes(&self, momentum: &MomentumState) -> ElasticAxes {
        ElasticAxes {
            zoom: momentum.has_scalar_spring(MOMENTUM_ZOOM) || self.is_elastic_zoom_active(),
            pan: momentum.has_pan_spring() || self.is_elastic_pan_active(),
        }
    }

    /// Moves the camera as the momentum at `index` says at `now`, if it is
    /// one.
    pub(super) fn advance_momentum(&mut self, index: usize, now: Option<Instant>) {
        let transition = &mut self.transitions[index];
        let Some(mut momentum) = transition.momentum.take() else { return };
        let elapsed = transition.elapsed(now);
        let (mut duration, mut moving_fields) = (transition.duration, transition.moving_fields);
        momentum.elapsed = elapsed;

        // 1. Advance pan (glide or elastic spring).
        match momentum.pan.motion {
            PanMotion::Idle => {}
            PanMotion::Glide { glide, applied, total, turn } => {
                let speed = glide.speed(elapsed);
                let pan_velocity = ScreenCoordinate::new(total.x * speed, total.y * speed);
                let progress = glide.progress(elapsed);
                let fraction = progress - applied;
                let done = progress >= 1.0;
                if let PanMotion::Glide { applied: a, .. } = &mut momentum.pan.motion {
                    *a = progress;
                }
                if fraction != 0.0 {
                    let elastic_zoom = momentum.has_scalar_spring(MOMENTUM_ZOOM) || self.is_elastic_zoom_active();
                    let step = match turn {
                        Some(turn) if self.globe_on_screen() => {
                            self.step_glide_turn(&turn, glide.distance * fraction, pan_velocity, elastic_zoom)
                        }
                        _ => self.step_pan(
                            ScreenCoordinate::new(total.x * fraction, total.y * fraction),
                            pan_velocity,
                            elastic_zoom,
                        ),
                    };
                    match step {
                        PanStep::Moved => {
                            self.clamp_momentum_limits(&momentum);
                            if done {
                                momentum.pan.motion = PanMotion::Idle;
                            }
                        }
                        PanStep::Stopped => {
                            momentum.pan.motion = PanMotion::Idle;
                        }
                        PanStep::Bounced(plan) => {
                            momentum.pan.fields = CENTER;
                            momentum.pan.motion = PanMotion::Spring { plan, start: elapsed };
                            duration = duration.max(elapsed.saturating_add(plan.duration()));
                            moving_fields |= CENTER;
                            // Pan spring now owns `CENTER`; drop scalar anchors
                            // so concurrent scalar glides/snaps do not fight it.
                            for s in &mut momentum.scalars {
                                s.anchor = None;
                                s.fields &= !CENTER;
                            }
                            self.clamp_momentum_limits(&momentum);
                        }
                    }
                } else if done {
                    momentum.pan.motion = PanMotion::Idle;
                }
            }
            PanMotion::Spring { plan, start } => {
                let t = elapsed.saturating_sub(start).as_secs_f64();
                let finished = now.is_none() || t >= plan.duration().as_secs_f64();
                let prev_lat = self.view().center(WrapMode::Unwrapped).latitude();
                let center = plan.sample(&self.state, t, finished);
                let zoom_spring = momentum.has_scalar_spring(MOMENTUM_ZOOM) || self.is_elastic_zoom_active();
                let zoom = if self.view().is_globe() && !zoom_spring {
                    self.view().zoom() + VerticalPerspectiveProjection::zoom_adjustment(prev_lat, center.latitude())
                } else {
                    self.view().zoom()
                };
                // Keep pan bounds relaxed until both pan and any simultaneous
                // zoom spring reach their mutually legal resting pose.
                let elastic = ElasticAxes { zoom: zoom_spring, pan: !finished || zoom_spring };
                self.set_momentum_lat_lng_zoom(center, zoom, elastic);
                if finished {
                    momentum.pan.motion = PanMotion::Idle;
                }
                self.clamp_momentum_limits(&momentum);
            }
        }

        // 2. Advance scalars (zoom, bearing, pitch): each part is in Idle,
        // Glide, Spring, or Snap.
        for i in 0..momentum.scalars.len() {
            let anchor = if momentum.pan.is_spring() { None } else { momentum.scalars[i].anchor };
            match momentum.scalars[i].motion {
                ScalarMotion::Idle => {}
                ScalarMotion::Glide { glide, total, applied } => {
                    let velocity = total * glide.speed(elapsed);
                    let progress = glide.progress(elapsed);
                    let fraction = progress - applied;
                    let done = progress >= 1.0;
                    if let ScalarMotion::Glide { applied: a, .. } = &mut momentum.scalars[i].motion {
                        *a = progress;
                    }
                    if fraction != 0.0 {
                        match self.step_scalar_glide(i, total * fraction, velocity, anchor, &momentum) {
                            ScalarStep::Moved => {
                                if done {
                                    momentum.scalars[i].motion = ScalarMotion::Idle;
                                }
                            }
                            ScalarStep::Stopped => {
                                momentum.scalars[i].motion = ScalarMotion::Idle;
                            }
                            ScalarStep::Bounced(plan) => {
                                momentum.scalars[i].motion = ScalarMotion::Spring { plan, start: elapsed };
                                momentum.scalars[i].snap_pending = false;
                                duration = duration.max(elapsed.saturating_add(plan.duration));
                                moving_fields |= momentum.scalars[i].fields;
                            }
                        }
                    } else if done {
                        momentum.scalars[i].motion = ScalarMotion::Idle;
                    }
                }
                ScalarMotion::Spring { plan, start } => {
                    let t = elapsed.saturating_sub(start).as_secs_f64();
                    let finished = now.is_none() || t >= plan.duration.as_secs_f64();
                    let value = plan.sample(t, finished);
                    if finished {
                        momentum.scalars[i].motion = ScalarMotion::Idle;
                    }
                    self.apply_scalar_spring_value(i, value, anchor, &momentum, finished);
                }
                ScalarMotion::Snap { delta, start, applied } => {
                    if let Some(MomentumSnap { duration: snap_dur, .. }) = momentum.scalars[i].snap {
                        // Without a clock, the snap ends with its command.
                        let t = if snap_dur.is_zero() || now.is_none() {
                            1.0
                        } else {
                            mln_style::math::clamp_f64(
                                elapsed.saturating_sub(start).div_duration_f64(snap_dur),
                                0.0,
                                1.0,
                            )
                        };
                        let eased = if t >= 1.0 { 1.0 } else { DEFAULT_TRANSITION_EASE.solve(t, 0.001) };
                        let fraction = eased - applied;
                        if let ScalarMotion::Snap { applied: a, .. } = &mut momentum.scalars[i].motion {
                            *a = eased;
                        }
                        let moved = fraction == 0.0 || self.step_scalar_snap(i, delta * fraction, anchor, &momentum);
                        if t >= 1.0 || !moved {
                            momentum.scalars[i].motion = ScalarMotion::Idle;
                        }
                    } else {
                        momentum.scalars[i].motion = ScalarMotion::Idle;
                    }
                }
            }

            // A part settles once its glide stops, which can be before its
            // planned end when bounds, limits, or commands stopped it.
            if momentum.scalars[i].snap_pending
                && matches!(momentum.scalars[i].motion, ScalarMotion::Idle)
                && let Some(snap) = momentum.scalars[i].snap
            {
                momentum.scalars[i].snap_pending = false;
                let delta = snap_delta(momentum_value(&self.state, i), &snap, i == MOMENTUM_BEARING);
                if delta != 0.0 {
                    if snap.duration.is_zero() || now.is_none() {
                        self.step_scalar_snap(i, delta, anchor, &momentum);
                    } else {
                        momentum.scalars[i].motion = ScalarMotion::Snap { delta, start: elapsed, applied: 0.0 };
                        duration = duration.max(elapsed.saturating_add(snap.duration));
                        moving_fields |= momentum.scalars[i].fields;
                    }
                }
            }
        }

        // Parts that ran to their end give up their fields.
        let transition = &mut self.transitions[index];
        transition.duration = duration;
        transition.moving_fields = moving_fields;
        transition.fields = momentum.retain(transition.fields);
        transition.momentum = Some(momentum);
    }

    /// Places `(center, zoom)` under `elastic`, enforcing `ConstrainMode::Screen`
    /// bounds once neither pan nor coupled zoom elasticity is relaxing them.
    fn set_momentum_lat_lng_zoom(&mut self, mut center: LatLng, mut zoom: f64, elastic: ElasticAxes) {
        if !self.state.relaxes_screen_bounds(elastic) {
            let mut bounded = CameraOptions { center: Some(center), ..Default::default() };
            self.state.constrain_camera_and_zoom_to_bounds(&mut bounded, &mut zoom);
            if let Some(bounded_center) = bounded.center {
                center = bounded_center;
            }
        }
        self.state.with_elastic(elastic, |state| state.set_lat_lng_zoom(&UnwrappedLatLng::as_given(center), zoom));
    }

    /// Places one sampled scalar spring value (`zoom`, `angle` rad, or `pitch`
    /// rad) onto `self.state`, holding `anchor` if present.
    fn apply_scalar_spring_value(
        &mut self,
        part: usize,
        value: f64,
        anchor_screen: Option<ScreenCoordinate>,
        momentum: &MomentumState,
        finished: bool,
    ) {
        let mut elastic = self.momentum_elastic_axes(momentum);
        if part == MOMENTUM_ZOOM {
            elastic.zoom = !finished;
        }
        let anchor = self.momentum_anchor(anchor_screen, part);
        match part {
            MOMENTUM_ZOOM => {
                let before = self.state.view().zoom();
                let center = self.view().center(WrapMode::Unwrapped);
                self.set_momentum_lat_lng_zoom(center, value, elastic);
                match anchor {
                    Some((point, lat_lng, height)) if self.globe_on_screen() && self.state.view().zoom() != before => {
                        let zoom_delta = self.state.view().zoom() - before;
                        let free_bearing = self.is_globe_trackball();
                        self.state.with_elastic(elastic, |state| {
                            VerticalPerspectiveProjection::zoom_around_point(
                                state,
                                &point,
                                &lat_lng,
                                height,
                                zoom_delta,
                                free_bearing,
                            );
                        });
                    }
                    _ => self.hold_momentum_anchor(anchor, elastic),
                }
            }
            MOMENTUM_BEARING => {
                self.state.set_angle(mln_style::math::wrap(value, -PI, PI));
                self.hold_momentum_anchor(anchor, elastic);
            }
            _ => {
                self.state.set_pitch(value);
                self.hold_momentum_anchor(anchor, elastic);
            }
        }
        self.clamp_momentum_limits(momentum);
    }

    /// The anchor `anchor` (from the top left) as a state point, from the
    /// bottom left, with the `LatLng` under it on the plane it holds it on
    /// and that plane's height, conditioned for `part`
    /// ([`Self::resolve_conditioned_anchor`]); `None` without one, when
    /// conditioning slides it to the view center, or for an anchor with no
    /// location.
    fn momentum_anchor(
        &self,
        anchor: Option<ScreenCoordinate>,
        part: usize,
    ) -> Option<(ScreenCoordinate, LatLng, f64)> {
        self.resolve_conditioned_anchor(
            anchor?,
            part == MOMENTUM_ZOOM,
            part == MOMENTUM_BEARING,
            part == MOMENTUM_PITCH,
        )
    }

    /// Moves the center so that `lat_lng`, on the plane at the height the
    /// anchor holds it on, is at `point` again; on a Mercator view, where the
    /// camera can hold it there (see `Transform::hold_anchor`), and the step
    /// moves around the view's center elsewhere.
    fn hold_momentum_anchor(&mut self, anchor: Option<(ScreenCoordinate, LatLng, f64)>, elastic: ElasticAxes) {
        let Some((point, lat_lng, height)) = anchor else { return };
        if !self.view().is_globe() && !sees_plane(self.view(), &point, height) {
            return;
        }
        let result = self.state.with_elastic(elastic, |state| state.move_lat_lng_at(&lat_lng, &point, height));
        if let Err(e) = result {
            tracing::error!(target: log_target::GENERAL, error = %e.message, "Can't hold the momentum anchor at its location");
        }
    }

    // Momentum glide steps, applied to the state as it stands. Each returns
    // whether it moved, stopped at a wall, or cushioned into an elastic spring.

    fn step_pan(&mut self, offset: ScreenCoordinate, velocity: ScreenCoordinate, elastic_zoom: bool) -> PanStep {
        // Each step moves the content no farther than a drag moves it in one
        // event, so the travel on screen stays even at high pitch. A frame
        // that would need more steps than a frame can afford takes longer
        // ones.
        const MAX_STEP: f64 = 16.0;
        const MAX_STEPS: f64 = 100.0;
        let distance = offset.x.hypot(offset.y);
        if distance.is_nan() || distance <= 0.0 {
            return PanStep::Moved;
        }
        let before = self.view().center(WrapMode::Unwrapped);
        let steps = f64::min((distance / MAX_STEP).ceil(), MAX_STEPS);
        let step = ScreenCoordinate::new(offset.x / steps, offset.y / steps);
        let bounded = self.state.limits().bounds.is_some();
        for _ in 0..steps as u32 {
            if self.globe_on_screen() {
                if let Some(plan) = self.step_globe_pan(&step, velocity, elastic_zoom) {
                    return PanStep::Bounced(plan);
                }
                continue;
            }
            let size = self.state.view().size();
            let center = self.state.view().padding().center_in(size);
            let point = ScreenCoordinate::new(center.x - step.x, center.y - step.y);
            // A step that has no LatLng is logged and stops. The map moves on
            // the plane at the center's altitude.
            let unwrapped = match self.center_panning_on_plane(&point, &center, self.view().center_altitude()) {
                Ok(lat_lng) => lat_lng,
                Err(e) => {
                    tracing::error!(target: log_target::GENERAL, error = %e.message, "Stopping a momentum step that has no location");
                    break;
                }
            };
            let mut camera = CameraOptions {
                center: Some(if bounded { unwrapped } else { self.view().world().wrap(unwrapped) }),
                ..Default::default()
            };
            let mut zoom = self.state.view().zoom();
            self.state.constrain_camera_and_zoom_to_bounds(&mut camera, &mut zoom);
            let elastic = ElasticAxes { zoom: elastic_zoom, pan: false };
            self.state.with_elastic(elastic, |state| {
                state.set_lat_lng_zoom(&UnwrappedLatLng::as_given(camera.center.unwrap_or(unwrapped)), zoom);
            });
            if let Some(plan) = self.pan_wall_spring(&unwrapped, velocity) {
                return PanStep::Bounced(plan);
            }
        }
        if self.view().center(WrapMode::Unwrapped) == before { PanStep::Stopped } else { PanStep::Moved }
    }

    /// The turn a pan glide of `total` pixels takes on the globe with the
    /// bearing free: the turn of a drag at `anchor` in the glide's direction
    /// ([`VerticalPerspectiveProjection::drag_turn`]), on the sphere at the
    /// height of the ground under it. `None` elsewhere, where the glide pans
    /// step by step.
    fn glide_turn(&self, anchor: Option<ScreenCoordinate>, total: &ScreenCoordinate) -> Option<GlideTurn> {
        let view = self.view();
        let length = total.x.hypot(total.y);
        if !self.globe_on_screen() || !self.is_globe_trackball() || length.is_nan() || length <= 0.0 {
            return None;
        }
        let height = anchor.map_or(view.center_altitude(), |anchor| self.anchor_height(&anchor, &anchor));
        let turn = VerticalPerspectiveProjection::drag_turn(
            view,
            anchor.map(|anchor| flip_y(view, &anchor)).as_ref(),
            &ScreenCoordinate::new(total.x / length, -total.y / length),
            height,
        )?;
        Some(GlideTurn { turn, radius: self.globe_radius_pixels() })
    }

    /// The planet's radius on screen, in pixels.
    fn globe_radius_pixels(&self) -> f64 {
        VerticalPerspectiveProjection::globe_radius_pixels(
            world_size(self.view().scale()),
            self.view().center(WrapMode::Unwrapped).latitude(),
        )
    }

    /// Turns the planet by `turn` for `pixels` of a pan glide. A zoom
    /// alongside changes the planet's size on screen, and the turn's rate
    /// with it, so the surface keeps its speed on screen.
    fn step_glide_turn(
        &mut self,
        turn: &GlideTurn,
        pixels: f64,
        velocity: ScreenCoordinate,
        elastic_zoom: bool,
    ) -> PanStep {
        let angle = pixels * turn.turn.radians_per_pixel * turn.radius / self.globe_radius_pixels();
        if !angle.is_finite() {
            return PanStep::Stopped;
        }
        let before = (self.view().center(WrapMode::Unwrapped), self.view().angle());
        let camera = VerticalPerspectiveProjection::turn_camera(self.state.view(), &turn.turn, angle);
        self.set_globe_center_and_bearing(&camera.center, Some(camera.bearing), elastic_zoom);
        if let Some(plan) = self.pan_wall_spring(&camera.center, velocity) {
            return PanStep::Bounced(plan);
        }
        if (self.view().center(WrapMode::Unwrapped), self.view().angle()) == before {
            PanStep::Stopped
        } else {
            PanStep::Moved
        }
    }

    /// One pan step on the globe, as a drag around the view center
    /// ([`Self::move_by_with_anchor`] without an anchor) makes it: the
    /// planet turns, on the sphere at the center's altitude, the bearing too
    /// when it is free. Returns a wall-cushion plan if a bound was hit.
    fn step_globe_pan(
        &mut self,
        step: &ScreenCoordinate,
        velocity: ScreenCoordinate,
        elastic_zoom: bool,
    ) -> Option<PanSpringPlan> {
        let view = self.state.view();
        let size = view.size();
        let view_center = view.padding().center_in(size);
        let grab = ScreenCoordinate::new(view_center.x, f64::from(size.height) - view_center.y);
        let pan_delta = ScreenCoordinate::new(step.x, -step.y);
        let height = view.center_altitude();
        let (center, bearing) = if self.is_globe_trackball() {
            let drag = VerticalPerspectiveProjection::drag_camera(view, &grab, &pan_delta, height);
            (drag.center, Some(drag.bearing))
        } else {
            (VerticalPerspectiveProjection::drag_center(view, &grab, &pan_delta, height), None)
        };
        self.set_globe_center_and_bearing(&center, bearing, elastic_zoom);
        self.pan_wall_spring(&center, velocity)
    }

    /// Moves the globe's center to `center`, as far as the limits let it, and
    /// turns the bearing to `bearing` if one is given; the zoom keeps the
    /// planet's size as the latitude changes.
    fn set_globe_center_and_bearing(&mut self, center: &LatLng, bearing: Option<f64>, elastic_zoom: bool) {
        let center = self.state.constrained_center(center, self.view().zoom());
        let zoom = self.view().zoom()
            + VerticalPerspectiveProjection::zoom_adjustment(
                self.view().center(WrapMode::Wrapped).latitude(),
                center.latitude(),
            );
        if let Some(bearing) = bearing {
            self.state.set_angle(mln_style::math::deg2rad(-bearing));
        }
        self.state.with_elastic(ElasticAxes { zoom: elastic_zoom, pan: false }, |state| {
            state.set_lat_lng_zoom(&UnwrappedLatLng::as_given(center), zoom);
        });
    }

    fn step_zoom(
        &mut self,
        zoom: f64,
        velocity: f64,
        anchor_screen: Option<ScreenCoordinate>,
        elastic: ElasticAxes,
        momentum: &MomentumState,
    ) -> ScalarStep {
        let before = self.state.view().zoom();
        let anchor = self.momentum_anchor(anchor_screen, MOMENTUM_ZOOM);
        let center = self.view().center_unwrapped();
        let rest_max = self.state.limits().max_zoom;
        let raw = before + zoom;
        let mut target = mln_style::math::clamp_f64(raw, self.state.min_zoom_at_latitude(center.latitude()), rest_max);
        let mut camera = CameraOptions { center: Some(center.unwrapped()), ..Default::default() };
        if !elastic.pan {
            self.state.constrain_camera_and_zoom_to_bounds(&mut camera, &mut target);
        } else if let Some(min_screen_zoom) = self.state.min_zoom_for_screen_bounds() {
            target = target.max(min_screen_zoom.min(rest_max));
        }
        let step_elastic = ElasticAxes { zoom: false, pan: elastic.pan };
        self.state.with_elastic(step_elastic, |state| {
            state.set_lat_lng_zoom(&camera.center.map_or(center, UnwrappedLatLng::as_given), target);
        });
        match anchor {
            // On the globe the zoom around the anchor is the globe's, as in
            // apply_transitions.
            Some((point, lat_lng, height)) if self.globe_on_screen() && self.state.view().zoom() != before => {
                let zoom_delta = self.state.view().zoom() - before;
                let free_bearing = self.is_globe_trackball();
                self.state.with_elastic(step_elastic, |state| {
                    VerticalPerspectiveProjection::zoom_around_point(
                        state,
                        &point,
                        &lat_lng,
                        height,
                        zoom_delta,
                        free_bearing,
                    );
                });
            }
            _ => self.hold_momentum_anchor(anchor, step_elastic),
        }
        self.clamp_momentum_limits(momentum);
        if let Some(plan) = self.zoom_wall_spring(raw, velocity) {
            return ScalarStep::Bounced(plan);
        }
        if self.state.view().zoom() == before { ScalarStep::Stopped } else { ScalarStep::Moved }
    }

    fn clamp_momentum_limits(&mut self, momentum: &MomentumState) {
        let pitch_elastic = momentum.has_scalar_spring(MOMENTUM_PITCH) || self.is_elastic_pitch_active();
        let bearing_elastic = momentum.has_scalar_spring(MOMENTUM_BEARING) || self.is_elastic_bearing_active();
        if let Some(projection_for_zoom) = &self.projection_for_zoom {
            let next = projection_for_zoom(self.state.view().zoom());
            if next != self.state.view().params().projection {
                // Use `set_projection` so globe exit or world changes
                // reconstrain the geographic center, while preserving bearing
                // for the smooth interactive return ease or elastic bearing
                // spring, and preserving elastic pitch if active.
                let angle = self.state.view().angle();
                let pitch = self.state.view().pitch();
                self.state.set_projection(next);
                if pitch_elastic {
                    self.state.set_pitch(pitch);
                }
                if bearing_elastic
                    || (matches!(self.state.limits().bearing, crate::camera::BearingLimit::LockedBelow { .. })
                        && !self.bearing_locked)
                {
                    self.state.set_angle(angle);
                }
            }
        }
        if !pitch_elastic {
            let max_pitch = self.state.max_pitch_now();
            if self.state.view().pitch() > max_pitch {
                self.state.set_pitch(max_pitch);
            }
        }
        // Latch lock state now (without mutating `self.transitions` during
        // `advance_momentum`); `update_transitions` starts any return ease
        // once all momentum states have been written back.
        self.latch_bearing_lock();
    }

    fn step_bearing(
        &mut self,
        bearing: f64,
        anchor: Option<ScreenCoordinate>,
        elastic: ElasticAxes,
        momentum: &MomentumState,
    ) {
        if self.bearing_locked {
            return;
        }
        let anchor = self.momentum_anchor(anchor, MOMENTUM_BEARING);
        self.state.set_angle(mln_style::math::wrap(
            self.state.view().angle() - mln_style::math::deg2rad(bearing),
            -PI,
            PI,
        ));
        self.hold_momentum_anchor(anchor, elastic);
        self.clamp_momentum_limits(momentum);
    }

    fn step_pitch(
        &mut self,
        pitch: f64,
        velocity_deg: f64,
        anchor_screen: Option<ScreenCoordinate>,
        elastic: ElasticAxes,
        momentum: &MomentumState,
    ) -> ScalarStep {
        let anchor = self.momentum_anchor(anchor_screen, MOMENTUM_PITCH);
        let before = self.state.view().pitch();
        let min_pitch = self.state.limits().min_pitch;
        let max_pitch = self.state.max_pitch_now();
        let raw = before + mln_style::math::deg2rad(pitch);
        self.state.set_pitch(mln_style::math::clamp_f64(raw, min_pitch, max_pitch));
        if self.state.view().pitch() != before {
            self.hold_momentum_anchor(anchor, elastic);
            self.clamp_momentum_limits(momentum);
        }
        if let Some(plan) = self.pitch_wall_spring(raw, velocity_deg) {
            return ScalarStep::Bounced(plan);
        }
        if self.state.view().pitch() == before { ScalarStep::Stopped } else { ScalarStep::Moved }
    }
}
