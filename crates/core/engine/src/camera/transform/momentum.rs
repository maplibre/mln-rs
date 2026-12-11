//! Momentum: the glide and settling that carry on a release's speed.

use std::f64::consts::PI;
use std::time::Duration;

use mln_style::constants::DEFAULT_TRANSITION_EASE;
use mln_style::geo::{LatLng, WrapMode};
use mln_style::time::Instant;
use mln_style::unitbezier::UnitBezier;

use super::anchor::sees_plane;
use super::gesture::GestureSerial;
use super::transition::Transition;
use super::{BEARING, CENTER, PITCH, Transform, TransformEvent, ZOOM, flip_y, nanos_from_secs};
use crate::camera::vertical_perspective_projection::GlobeTurn;
use crate::camera::view::center_offset;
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

/// One part of a running momentum.
#[derive(Clone, Copy, Default)]
struct MomentumPart {
    /// The fields that this part needs to keep moving or to settle.
    fields: u16,
    glide: GlidePlan,
    /// The share of the distance already applied.
    applied: f64,
    moving: bool,
    /// Where the part may settle once it stops moving.
    snap: Option<MomentumSnap>,
    snap_pending: bool,
    /// The change that the settling makes, while it runs, when it started,
    /// and its eased share applied.
    snap_delta: Option<f64>,
    snap_start: Duration,
    snap_applied: f64,
}

impl MomentumPart {
    fn active(&self) -> bool {
        self.moving || self.snap_pending || self.snap_delta.is_some()
    }
}

// The scalar parts of a momentum, in `MomentumState::scalars`.
const MOMENTUM_ZOOM: usize = 0;

const MOMENTUM_BEARING: usize = 1;

const MOMENTUM_PITCH: usize = 2;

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

/// A momentum under way.
pub(super) struct MomentumState {
    options: CameraMomentum,
    /// The pan's distance, with its direction.
    pan_total: ScreenCoordinate,
    pan: MomentumPart,
    /// The turn the pan glides with on the globe with the bearing free.
    pan_turn: Option<GlideTurn>,
    /// The zoom, bearing and pitch parts, and each one's signed distance.
    scalars: [MomentumPart; 3],
    scalar_totals: [f64; 3],
    /// Whether another command took a field that a moving part needed.
    replaced: bool,
    /// When the last frame applied the momentum, from its start.
    elapsed: Duration,
}

impl MomentumState {
    fn anchor(&self, part: usize) -> Option<ScreenCoordinate> {
        scalar_momentum(&self.options, part).anchor
    }

    /// The anchor of an active scalar glide/snap when no pan is running, so
    /// concurrent non-momentum transitions (e.g. an elastic pitch spring)
    /// pivot around the same anchor instead of drifting the ground under it.
    pub(super) fn active_scalar_anchor(&self) -> Option<ScreenCoordinate> {
        if self.pan.active() {
            return None;
        }
        self.scalars.iter().enumerate().find_map(|(i, part)| part.active().then(|| self.anchor(i)).flatten())
    }

    /// Stops the parts that lost a field they need, and returns the fields
    /// that the rest still need.
    pub(super) fn retain(&mut self, owned: u16) -> u16 {
        let mut needed = 0;
        let mut replaced = false;
        for part in std::iter::once(&mut self.pan).chain(self.scalars.iter_mut()) {
            if !part.active() {
                continue;
            }
            if part.fields & owned != part.fields {
                replaced |= part.moving || part.snap_delta.is_some();
                part.moving = false;
                part.snap_pending = false;
                part.snap_delta = None;
                continue;
            }
            needed |= part.fields;
        }
        self.replaced |= replaced;
        needed
    }

    /// The speed of the parts still moving, as of the last frame, which left
    /// the camera where it stands, and whether another command stopped a
    /// part early by taking a field it needed.
    pub(super) fn end(&self) -> (CameraVelocity, bool) {
        let mut velocity = CameraVelocity::default();
        if self.pan.moving {
            let share = self.pan.glide.speed(self.elapsed);
            velocity.pan = ScreenCoordinate::new(self.pan_total.x * share, self.pan_total.y * share);
        }
        let speed = |i: usize| {
            let part = &self.scalars[i];
            if part.moving { self.scalar_totals[i] * part.glide.speed(self.elapsed) } else { 0.0 }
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

/// Outcome of a single momentum glide step (pan or scalar).
#[derive(Clone, Copy, PartialEq, Eq)]
enum MomentumStep {
    Moved,
    Stopped,
    Bounced,
}

impl Transform {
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
                transform.start_momentum_now(options, animation, None);
            });
        })
    }

    /// Starts a momentum; `gesture` is the serial of the gesture it
    /// continues, which ends with it.
    pub(super) fn start_momentum_now(
        &mut self,
        options: &CameraMomentum,
        animation: &AnimationOptions,
        gesture: Option<GestureSerial>,
    ) {
        let momentum_change = |mode: CameraChangeMode, parts: CameraParts| CameraChange {
            mode,
            source: CameraChangeSource::Momentum,
            parts,
        };
        let mut momentum = MomentumState {
            options: *options,
            pan_total: ScreenCoordinate::new(0.0, 0.0),
            pan: MomentumPart::default(),
            pan_turn: None,
            scalars: [MomentumPart::default(); 3],
            scalar_totals: [0.0; 3],
            replaced: false,
            elapsed: Duration::ZERO,
        };
        let mut moving = 0;
        let mut settling = 0;
        // The camera's parts that glide, and those that snap.
        let mut moving_parts = CameraParts::default();
        let mut settling_parts = CameraParts::default();
        let mut motion = Duration::ZERO;
        if let Some((glide, total)) = options.pan.as_ref().and_then(GlidePlan::pan) {
            // A turn carries the bearing along.
            momentum.pan_turn = self.glide_turn(options.pan_anchor, &total);
            let fields = if momentum.pan_turn.is_some() { CENTER | BEARING } else { CENTER };
            momentum.pan = MomentumPart { fields, glide, moving: true, ..Default::default() };
            moving |= fields;
            moving_parts.pan = true;
            motion = glide.duration;
            momentum.pan_total = total;
        }
        let mut instant = true;
        for (i, field) in [ZOOM, BEARING, PITCH].into_iter().enumerate() {
            let AnchoredMomentum { glide, anchor, snap } = *scalar_momentum(options, i);
            let part = &mut momentum.scalars[i];
            let camera_part = CameraParts {
                zoom: i == MOMENTUM_ZOOM,
                bearing: i == MOMENTUM_BEARING,
                pitch: i == MOMENTUM_PITCH,
                ..CameraParts::default()
            };
            part.fields = field | if anchor.is_some() { CENTER } else { 0 };
            if let Some((glide, total)) = glide.as_ref().and_then(GlidePlan::scalar) {
                part.glide = glide;
                part.moving = true;
                moving |= part.fields;
                moving_parts = moving_parts | camera_part;
                motion = motion.max(glide.duration);
                momentum.scalar_totals[i] = total;
            }
            // Without motion, a part settles only if it is near a target now.
            part.snap = snap;
            part.snap_pending = snap.is_some_and(|snap| {
                part.moving || snap_delta(momentum_value(&self.state, i), &snap, i == MOMENTUM_BEARING) != 0.0
            });
            if part.snap_pending {
                settling |= part.fields;
                settling_parts = settling_parts | camera_part;
                if snap.is_some_and(|snap| snap.duration != Duration::ZERO) {
                    instant = false;
                }
            }
        }

        let start = self.now();

        // A momentum that doesn't move ends at once, without a camera change,
        // and instant snaps without motion settle at once.
        if moving == 0 && (settling == 0 || instant) {
            if settling != 0 {
                let finished = self.release_fields(settling);
                self.update_movement_flags();
                self.finish_transitions(finished);
                self.emit(TransformEvent::CameraWillChange(momentum_change(
                    CameraChangeMode::Immediate,
                    settling_parts,
                )));
                for i in 0..momentum.scalars.len() {
                    let part = &mut momentum.scalars[i];
                    let Some(snap) = part.snap.filter(|_| part.snap_pending) else { continue };
                    part.snap_pending = false;
                    let delta = snap_delta(momentum_value(&self.state, i), &snap, i == MOMENTUM_BEARING);
                    self.step_scalar(i, delta, momentum.anchor(i));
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
        let mut transition = Transition::new(
            fields,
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
        let finished = self.release_fields(fields);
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

    /// Steps the zoom, bearing or pitch part of a momentum (for snaps, where
    /// wall-cushioning does not apply).
    fn step_scalar(&mut self, part: usize, amount: f64, anchor: Option<ScreenCoordinate>) -> bool {
        match self.step_scalar_glide(part, amount, 0.0, anchor, None) {
            MomentumStep::Moved => true,
            MomentumStep::Stopped | MomentumStep::Bounced => false,
        }
    }

    /// Steps a gliding scalar part, queuing a velocity-preserving elastic wall
    /// cushion if a zoom or pitch glide hits a resting limit with elasticity
    /// enabled.
    fn step_scalar_glide(
        &mut self,
        part: usize,
        amount: f64,
        velocity: f64,
        anchor: Option<ScreenCoordinate>,
        gesture: Option<GestureSerial>,
    ) -> MomentumStep {
        match part {
            MOMENTUM_ZOOM => self.step_zoom(amount, velocity, anchor, gesture),
            MOMENTUM_BEARING => {
                self.step_bearing(amount, anchor);
                MomentumStep::Moved
            }
            _ => self.step_pitch(amount, velocity, anchor, gesture),
        }
    }

    /// Moves the camera as the momentum at `index` says at `now`, if it is
    /// one.
    pub(super) fn advance_momentum(&mut self, index: usize, now: Option<Instant>) {
        let transition = &mut self.transitions[index];
        let Some(mut momentum) = transition.momentum.take() else { return };
        let elapsed = transition.elapsed(now);
        let gesture = transition.gesture;
        let (mut duration, mut moving_fields) = (transition.duration, transition.moving_fields);
        momentum.elapsed = elapsed;

        let advance = |part: &mut MomentumPart| -> f64 {
            if !part.moving {
                return 0.0;
            }
            let progress = part.glide.progress(elapsed);
            let fraction = progress - part.applied;
            part.applied = progress;
            if progress >= 1.0 {
                part.moving = false;
            }
            fraction
        };
        // A part that bounds or limits hold in place stops (or cushions into a
        // wall bounce when pan elasticity is enabled).
        let pan_velocity = if momentum.pan.moving {
            let speed = momentum.pan.glide.speed(elapsed);
            ScreenCoordinate::new(momentum.pan_total.x * speed, momentum.pan_total.y * speed)
        } else {
            ScreenCoordinate::new(0.0, 0.0)
        };
        let fraction = advance(&mut momentum.pan);
        if fraction != 0.0 {
            let total = momentum.pan_total;
            let step = match momentum.pan_turn {
                Some(turn) if self.globe_on_screen() => {
                    self.step_glide_turn(&turn, momentum.pan.glide.distance * fraction, pan_velocity, gesture)
                }
                _ => {
                    self.step_pan(ScreenCoordinate::new(total.x * fraction, total.y * fraction), pan_velocity, gesture)
                }
            };
            match step {
                MomentumStep::Moved => {
                    // Panning toward the equator on the globe can lower
                    // apparent zoom when `max_zoom` caps compensation; enforce
                    // dynamic limits immediately before any bearing momentum
                    // step.
                    self.clamp_momentum_limits();
                }
                MomentumStep::Stopped => {
                    momentum.pan.moving = false;
                }
                MomentumStep::Bounced => {
                    self.clamp_momentum_limits();
                    momentum.pan.moving = false;
                }
            }
        }
        for i in 0..momentum.scalars.len() {
            let anchor = momentum.anchor(i);
            let total = momentum.scalar_totals[i];
            let part = &mut momentum.scalars[i];
            let velocity = if part.moving { total * part.glide.speed(elapsed) } else { 0.0 };
            let fraction = advance(part);
            if fraction != 0.0 {
                match self.step_scalar_glide(i, total * fraction, velocity, anchor, gesture) {
                    MomentumStep::Moved => {}
                    MomentumStep::Stopped => part.moving = false,
                    MomentumStep::Bounced => {
                        part.moving = false;
                        part.snap_pending = false;
                        part.snap_delta = None;
                    }
                }
            }
            // The part settles once it stops moving, which can be before its
            // planned end when bounds, limits, or commands stopped it.
            if part.snap_pending
                && !part.moving
                && let Some(snap) = part.snap
            {
                part.snap_pending = false;
                let delta = snap_delta(momentum_value(&self.state, i), &snap, i == MOMENTUM_BEARING);
                if delta != 0.0 {
                    part.snap_delta = Some(delta);
                    part.snap_start = elapsed;
                    duration = duration.max(elapsed.saturating_add(snap.duration));
                    moving_fields |= part.fields;
                }
            }
            if let Some(delta) = part.snap_delta
                && let Some(MomentumSnap { duration, .. }) = part.snap
            {
                // Without a clock, the snap ends with its command.
                let t = if duration.is_zero() || now.is_none() {
                    1.0
                } else {
                    mln_style::math::clamp_f64(
                        elapsed.saturating_sub(part.snap_start).div_duration_f64(duration),
                        0.0,
                        1.0,
                    )
                };
                let eased = if t >= 1.0 { 1.0 } else { DEFAULT_TRANSITION_EASE.solve(t, 0.001) };
                let fraction = eased - part.snap_applied;
                part.snap_applied = eased;
                let moved = fraction == 0.0 || self.step_scalar(i, delta * fraction, anchor);
                if t >= 1.0 || !moved {
                    part.snap_delta = None;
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
    fn hold_momentum_anchor(&mut self, anchor: Option<(ScreenCoordinate, LatLng, f64)>) {
        let Some((point, lat_lng, height)) = anchor else { return };
        if !self.view().is_globe() && !sees_plane(self.view(), &point, height) {
            return;
        }
        let elastic_zoom = self.is_elastic_zoom_active();
        let elastic_pan = self.is_elastic_pan_active();
        let result =
            self.state.with_elastic(elastic_zoom, elastic_pan, |state| state.move_lat_lng_at(&lat_lng, &point, height));
        if let Err(e) = result {
            tracing::error!(target: log_target::GENERAL, error = %e.message, "Can't hold the momentum anchor at its location");
        }
    }

    // Momentum steps, applied to the state as it stands. Each returns whether
    // it moved, stopped at a wall, or cushioned into an elastic wall bounce.

    fn step_pan(
        &mut self,
        offset: ScreenCoordinate,
        velocity: ScreenCoordinate,
        gesture: Option<GestureSerial>,
    ) -> MomentumStep {
        // Each step moves the content no farther than a drag moves it in one
        // event, so the travel on screen stays even at high pitch. A frame
        // that would need more steps than a frame can afford takes longer
        // ones.
        const MAX_STEP: f64 = 16.0;
        const MAX_STEPS: f64 = 100.0;
        let distance = offset.x.hypot(offset.y);
        if distance.is_nan() || distance <= 0.0 {
            return MomentumStep::Moved;
        }
        let before = self.view().center(WrapMode::Unwrapped);
        let steps = f64::min((distance / MAX_STEP).ceil(), MAX_STEPS);
        let step = ScreenCoordinate::new(offset.x / steps, offset.y / steps);
        let bounded = self.state.limits().bounds.is_some();
        for _ in 0..steps as u32 {
            if self.globe_on_screen() {
                if self.step_globe_pan(&step, velocity, gesture) {
                    return MomentumStep::Bounced;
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
            let scale = self.view().scale();
            let (x_bounds, y_bounds) = self.state.flat_center_bounds_at_scale(scale);
            let (hit_x, hit_y) =
                center_offset(self.view().world(), &unwrapped, scale).map_or((false, false), |(rx, ry)| {
                    let hx = x_bounds.is_some_and(|b| rx < b.rest_min - 1e-4 || rx > b.rest_max + 1e-4);
                    let hy = y_bounds.is_some_and(|b| ry < b.rest_min - 1e-4 || ry > b.rest_max + 1e-4);
                    (hx, hy)
                });
            let mut camera = CameraOptions {
                center: Some(if bounded { unwrapped } else { self.view().world().wrap(unwrapped) }),
                ..Default::default()
            };
            let mut zoom = self.state.view().zoom();
            self.state.constrain_camera_and_zoom_to_bounds(&mut camera, &mut zoom);
            let elastic_zoom = self.is_elastic_zoom_active();
            self.state.with_elastic(elastic_zoom, false, |state| {
                state.set_lat_lng_zoom(&camera.center.unwrap_or(unwrapped), zoom);
            });
            if (hit_x || hit_y) && self.queue_flat_pan_wall_bounce(hit_x, hit_y, velocity, gesture) {
                return MomentumStep::Bounced;
            }
        }
        if self.view().center(WrapMode::Unwrapped) == before { MomentumStep::Stopped } else { MomentumStep::Moved }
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
        gesture: Option<GestureSerial>,
    ) -> MomentumStep {
        let angle = pixels * turn.turn.radians_per_pixel * turn.radius / self.globe_radius_pixels();
        if !angle.is_finite() {
            return MomentumStep::Stopped;
        }
        let before = (self.view().center(WrapMode::Unwrapped), self.view().angle());
        let camera = VerticalPerspectiveProjection::turn_camera(self.state.view(), &turn.turn, angle);
        if self.apply_globe_pan_step(&camera.center, Some(camera.bearing), velocity, gesture) {
            return MomentumStep::Bounced;
        }
        if (self.view().center(WrapMode::Unwrapped), self.view().angle()) == before {
            MomentumStep::Stopped
        } else {
            MomentumStep::Moved
        }
    }

    /// One pan step on the globe, as a drag around the view center
    /// ([`Self::move_by_with_anchor`] without an anchor) makes it: the
    /// planet turns, on the sphere at the center's altitude, the bearing too
    /// when it is free. Returns `true` if a wall bounce was queued.
    fn step_globe_pan(
        &mut self,
        step: &ScreenCoordinate,
        velocity: ScreenCoordinate,
        gesture: Option<GestureSerial>,
    ) -> bool {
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
        self.apply_globe_pan_step(&center, bearing, velocity, gesture)
    }

    /// Places a globe momentum pan step within resting limits and queues an
    /// elastic wall bounce if it hits a pole limit or geographic bound.
    fn apply_globe_pan_step(
        &mut self,
        raw_center: &LatLng,
        bearing: Option<f64>,
        velocity: ScreenCoordinate,
        gesture: Option<GestureSerial>,
    ) -> bool {
        let checked = self.state.bounds_copy(raw_center);
        let (lon_bounds, lat_bounds) = self.state.globe_center_bounds_at(self.view().zoom(), checked.latitude());
        let hit_lon = lon_bounds
            .is_some_and(|b| checked.longitude() < b.rest_min - 1e-6 || checked.longitude() > b.rest_max + 1e-6);
        let hit_lat = lat_bounds
            .is_some_and(|b| checked.latitude() < b.rest_min - 1e-6 || checked.latitude() > b.rest_max + 1e-6);
        self.set_globe_center_and_bearing(raw_center, bearing);
        (hit_lon || hit_lat) && self.queue_globe_pan_wall_bounce(hit_lon, hit_lat, velocity, gesture)
    }

    /// Moves the globe's center to `center`, as far as the limits let it, and
    /// turns the bearing to `bearing` if one is given; the zoom keeps the
    /// planet's size as the latitude changes.
    fn set_globe_center_and_bearing(&mut self, center: &LatLng, bearing: Option<f64>) {
        let center = self.state.constrained_center(center, self.view().zoom());
        let zoom = self.view().zoom()
            + VerticalPerspectiveProjection::zoom_adjustment(
                self.view().center(WrapMode::Wrapped).latitude(),
                center.latitude(),
            );
        if let Some(bearing) = bearing {
            self.state.set_angle(mln_style::math::deg2rad(-bearing));
        }
        let elastic_zoom = self.is_elastic_zoom_active();
        self.state.with_elastic(elastic_zoom, false, |state| state.set_lat_lng_zoom(&center, zoom));
    }

    fn step_zoom(
        &mut self,
        zoom: f64,
        velocity: f64,
        anchor_screen: Option<ScreenCoordinate>,
        gesture: Option<GestureSerial>,
    ) -> MomentumStep {
        let before = self.state.view().zoom();
        let anchor = self.momentum_anchor(anchor_screen, MOMENTUM_ZOOM);
        let center = self.view().center(WrapMode::Unwrapped);
        let rest_min = self.state.resting_min_zoom_at_latitude(center.latitude());
        let rest_max = self.state.limits().max_zoom;
        let raw = before + zoom;
        let hit_wall = if zoom > 0.0 && raw > rest_max + 1e-12 {
            Some(rest_max)
        } else if zoom < 0.0 && raw < rest_min - 1e-12 {
            Some(rest_min)
        } else {
            None
        };
        let mut target = mln_style::math::clamp_f64(raw, self.state.min_zoom_at_latitude(center.latitude()), rest_max);
        let elastic_pan = self.is_elastic_pan_active();
        let mut camera = CameraOptions { center: Some(center), ..Default::default() };
        if !elastic_pan {
            self.state.constrain_camera_and_zoom_to_bounds(&mut camera, &mut target);
        } else if let Some(min_screen_zoom) = self.state.min_zoom_for_screen_bounds() {
            target = target.max(min_screen_zoom.min(rest_max));
        }
        self.state.with_elastic(false, elastic_pan, |state| {
            state.set_lat_lng_zoom(&camera.center.unwrap_or(center), target);
        });
        match anchor {
            // On the globe the zoom around the anchor is the globe's, as in
            // apply_transitions.
            Some((point, lat_lng, height)) if self.globe_on_screen() && self.state.view().zoom() != before => {
                let zoom_delta = self.state.view().zoom() - before;
                let free_bearing = self.is_globe_trackball();
                VerticalPerspectiveProjection::zoom_around_point(
                    &mut self.state,
                    &point,
                    &lat_lng,
                    height,
                    zoom_delta,
                    free_bearing,
                );
            }
            _ => self.hold_momentum_anchor(anchor),
        }
        self.clamp_momentum_limits();
        if let Some(wall) = hit_wall
            && velocity != 0.0
            && self.queue_zoom_wall_bounce(wall, velocity, anchor_screen, gesture)
        {
            return MomentumStep::Bounced;
        }
        if self.state.view().zoom() == before { MomentumStep::Stopped } else { MomentumStep::Moved }
    }

    fn clamp_momentum_limits(&mut self) {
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
                if self.is_elastic_pitch_active() {
                    self.state.set_pitch(pitch);
                }
                if self.is_elastic_bearing_active()
                    || (matches!(self.state.limits().bearing, crate::camera::BearingLimit::LockedBelow { .. })
                        && !self.bearing_locked)
                {
                    self.state.set_angle(angle);
                }
            }
        }
        if !self.is_elastic_pitch_active() {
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

    fn step_bearing(&mut self, bearing: f64, anchor: Option<ScreenCoordinate>) {
        if self.bearing_locked {
            return;
        }
        let anchor = self.momentum_anchor(anchor, MOMENTUM_BEARING);
        self.state.set_angle(mln_style::math::wrap(
            self.state.view().angle() - mln_style::math::deg2rad(bearing),
            -PI,
            PI,
        ));
        self.hold_momentum_anchor(anchor);
        self.clamp_momentum_limits();
    }

    fn step_pitch(
        &mut self,
        pitch: f64,
        velocity_deg: f64,
        anchor_screen: Option<ScreenCoordinate>,
        gesture: Option<GestureSerial>,
    ) -> MomentumStep {
        let anchor = self.momentum_anchor(anchor_screen, MOMENTUM_PITCH);
        let before = self.state.view().pitch();
        let min_pitch = self.state.limits().min_pitch;
        let max_pitch = self.state.max_pitch_now();
        let raw = before + mln_style::math::deg2rad(pitch);
        let hit_wall = if pitch > 0.0 && raw > max_pitch + 1e-12 {
            Some(max_pitch)
        } else if pitch < 0.0 && raw < min_pitch - 1e-12 {
            Some(min_pitch)
        } else {
            None
        };
        self.state.set_pitch(mln_style::math::clamp_f64(raw, min_pitch, max_pitch));
        if self.state.view().pitch() != before {
            self.hold_momentum_anchor(anchor);
            self.clamp_momentum_limits();
        }
        if let Some(wall) = hit_wall
            && velocity_deg != 0.0
            && self.queue_pitch_wall_bounce(wall, velocity_deg, anchor_screen, gesture)
        {
            return MomentumStep::Bounced;
        }
        if self.state.view().pitch() == before { MomentumStep::Stopped } else { MomentumStep::Moved }
    }
}
