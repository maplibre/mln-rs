//! Gestures: camera deltas and updates relative to where the camera is.

use mln_style::geo::WrapMode;

use super::elastic::{ElasticAxisState, ElasticSpringPlan};
use super::transition::LimitSettle;
use super::{BEARING, CameraCommandId, PITCH, Transform, TransformEvent, ZOOM};
use crate::camera::{
    AnimationOptions, CameraDelta, CameraError, CameraMomentum, CameraOptions, CameraUpdate, CameraUpdateMode,
    GesturePhase, TransitionOutcome,
};
use crate::geo::ScreenCoordinate;
use crate::map::events::{CameraChange, CameraChangeMode, CameraChangeSource, CameraParts};

/// The plane a continuous flat drag holds across its steps.
#[derive(Clone, Copy, Debug)]
pub(super) enum DragPlane {
    /// Holds the grabbed ground at this elevation (meters above sea level),
    /// clamped below the eye on each step.
    Height(f64),
    /// The drag grabbed undrawn terrain below the horizon and pans on the
    /// center's plane instead.
    Center,
}

/// Counts gestures, so that an earlier gesture's momentum doesn't end a later
/// gesture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct GestureSerial(u64);

/// Where a gesture is in its life.
#[derive(Clone, Copy, Debug, Default)]
enum GestureStage {
    #[default]
    Idle,
    /// Between its first `Begin` or `Update` and its `End` or `Cancel`.
    Active {
        /// The last cursor position and captured drag plane of a continuous
        /// flat pan gesture.
        pan_hold: Option<(ScreenCoordinate, DragPlane)>,
    },
    /// After its `End`, until its momentum ends.
    Gliding,
}

/// The gesture that camera deltas and updates with a phase make.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct GestureState {
    serial: GestureSerial,
    /// The fields the gesture changed (`ZOOM`, `BEARING`, `PITCH`), which
    /// alone may settle.
    changed: u16,
    /// The altitude the gesture holds over terrain, once it took it
    /// (see `terrain`).
    pub(super) altitude: Option<f64>,
    stage: GestureStage,
}

impl GestureState {
    /// Whether the gesture runs, its momentum included.
    pub(super) fn in_progress(&self) -> bool {
        !matches!(self.stage, GestureStage::Idle)
    }

    pub(super) fn is_active(&self) -> bool {
        matches!(self.stage, GestureStage::Active { .. })
    }

    pub(super) fn is_gliding(&self) -> bool {
        matches!(self.stage, GestureStage::Gliding)
    }

    pub(super) fn pan_hold(&self) -> Option<(ScreenCoordinate, DragPlane)> {
        match self.stage {
            GestureStage::Active { pan_hold } => pan_hold,
            GestureStage::Idle | GestureStage::Gliding => None,
        }
    }

    /// Holds the pan of an active gesture.
    pub(super) fn set_pan_hold(&mut self, hold: Option<(ScreenCoordinate, DragPlane)>) {
        if let GestureStage::Active { pan_hold } = &mut self.stage {
            *pan_hold = hold;
        }
    }

    /// Starts the next gesture, in the stage the last one left.
    fn next(&mut self) {
        let stage = match self.stage {
            GestureStage::Active { .. } => GestureStage::Active { pan_hold: None },
            stage => stage,
        };
        *self = Self { serial: GestureSerial(self.serial.0.wrapping_add(1)), stage, ..Self::default() };
    }

    fn activate(&mut self) {
        if !self.is_active() {
            self.stage = GestureStage::Active { pan_hold: None };
        }
    }

    fn glide(&mut self) {
        if self.is_active() {
            self.stage = GestureStage::Gliding;
        }
    }

    fn set_gliding(&mut self) {
        self.stage = GestureStage::Gliding;
    }

    /// Records the fields a gesture's change moves.
    fn change(&mut self, parts: CameraParts) {
        self.changed |= (if parts.zoom { ZOOM } else { 0 })
            | (if parts.bearing { BEARING } else { 0 })
            | (if parts.pitch { PITCH } else { 0 });
    }

    /// Drops the snaps of the parts the gesture didn't change: only what it
    /// changed settles.
    fn mask_snaps(&self, momentum: &mut CameraMomentum) {
        for (part, field) in
            [(&mut momentum.zoom, ZOOM), (&mut momentum.bearing, BEARING), (&mut momentum.pitch, PITCH)]
        {
            if self.changed & field == 0 {
                part.snap = None;
            }
        }
    }
}

fn gesture_source(phase: GesturePhase) -> CameraChangeSource {
    if phase == GesturePhase::None { CameraChangeSource::Command } else { CameraChangeSource::Gesture }
}

impl Transform {
    /// Moves the camera relative to where it is, as a gesture does
    /// (the C API's `mln_map_apply_camera_delta`). See
    /// [`CameraDelta`].
    pub(crate) fn apply_camera_delta(&mut self, delta: &CameraDelta) -> Result<CameraCommandId, CameraError> {
        delta.validate()?;
        Ok(self.command(|transform| transform.apply_camera_delta_now(delta)))
    }

    fn apply_camera_delta_now(&mut self, delta: &CameraDelta) {
        let source = gesture_source(delta.phase);
        // A command reports no parts.
        let gesture = delta.phase != GesturePhase::None;
        let pan = CameraParts {
            pan: gesture && delta.offset.is_some_and(|o| o.x != 0.0 || o.y != 0.0),
            ..CameraParts::default()
        };
        let ease = CameraParts {
            zoom: gesture && delta.scale.is_some_and(|scale| scale != 1.0),
            bearing: gesture && delta.bearing.is_some_and(|bearing| bearing != 0.0),
            pitch: gesture && delta.pitch.is_some_and(|pitch| pitch != 0.0),
            ..CameraParts::default()
        };
        let pans = delta.offset.is_some();
        let eases = delta.scale.is_some() || delta.bearing.is_some() || delta.pitch.is_some();
        // With momentum, the command's end is the momentum's, and the delta's
        // own changes, which can't animate, apply before it starts.
        // Otherwise the pan and the ease end the command together.
        let parts = match delta.momentum {
            Some(_) => AnimationOptions::default(),
            None => delta.animation,
        };
        self.silent = delta.momentum.is_some();
        self.join_ends(u32::from(pans) + u32::from(eases));
        self.gesture_phase_before(delta.phase);
        self.gesture.change(ease);
        let before_delta = self.state.view().params().clone();
        self.with_source(source, |transform| {
            if let Some(offset) = delta.offset {
                // Validation keeps the offset finite, so it has a LatLng. The
                // anchor is the point the drag holds, which the globe keeps
                // under it.
                transform.with_parts(pan, |transform| {
                    let _ = transform.move_by_with_anchor(&offset, delta.anchor, &parts);
                });
            }
            if eases {
                let elastic_step = gesture
                    && parts.duration.is_none_or(|d| d.is_zero())
                    && transform.state.limits().elasticity.is_enabled();
                let current = transform.camera_options(None);
                let mut target = if elastic_step {
                    let zoom = delta.scale.map(|scale| transform.elastic_step_zoom(scale.log2(), delta.anchor));
                    let resolved_zoom = zoom.unwrap_or_else(|| transform.view().zoom());
                    let pitch =
                        delta.pitch.map(|pitch| transform.elastic_step_pitch(pitch, resolved_zoom, delta.anchor));
                    let lock_preview = CameraOptions { zoom, anchor: delta.anchor, ..CameraOptions::default() };
                    let bearing =
                        if let Some(bearing_delta) = delta.bearing {
                            if transform.is_bearing_locked_for(&lock_preview) {
                                transform.state.limits().bearing.locked_bearing().and_then(|locked| {
                                    transform.elastic_step_bearing(bearing_delta, locked, delta.anchor)
                                })
                            } else {
                                transform.elastic.bearing = ElasticAxisState::default();
                                Some(current.bearing.unwrap_or(0.0) + bearing_delta)
                            }
                        } else {
                            None
                        };
                    CameraOptions { zoom, bearing, pitch, anchor: delta.anchor, ..CameraOptions::default() }
                } else {
                    let mut target = CameraOptions {
                        zoom: delta.scale.map(|scale| current.zoom.unwrap_or(0.0) + scale.log2()),
                        bearing: delta.bearing.map(|bearing| current.bearing.unwrap_or(0.0) + bearing),
                        pitch: delta.pitch.map(|pitch| current.pitch.unwrap_or(0.0) + pitch),
                        anchor: delta.anchor,
                        ..CameraOptions::default()
                    };
                    if transform.is_bearing_locked_for(&target) {
                        target.bearing = None;
                    }
                    target
                };
                if !elastic_step && transform.is_bearing_locked_for(&target) {
                    target.bearing = None;
                }
                let settle = if elastic_step { LimitSettle::Elastic } else { LimitSettle::None };
                transform.with_parts(ease, |transform| {
                    transform.command(|transform| transform.ease_with(&target, &parts, settle, None));
                });
            }
        });
        if *self.state.view().params() != before_delta || self.moving != 0 {
            self.elastic.clear_resolved_anchors();
        }
        self.silent = false;
        self.latch_bearing_lock();

        let releasing = matches!(delta.phase, GesturePhase::End | GesturePhase::Cancel);
        if delta.phase == GesturePhase::Cancel {
            // Stop any running gesture/momentum transitions without snapping
            // elastic overscroll so the spring-back below starts cleanly from
            // the camera's live position.
            self.cancel_transitions_for_gesture_begin();
        }
        let mut momentum = delta.momentum;
        let elastic_plan = if releasing {
            self.elastic_release_plan(momentum.as_mut(), delta.phase == GesturePhase::Cancel)
        } else {
            ElasticSpringPlan::default()
        };
        let has_elastic = !elastic_plan.is_empty();

        match momentum {
            Some(mut momentum) => {
                self.gesture.mask_snaps(&mut momentum);
                if self.bearing_locked {
                    momentum.bearing = crate::camera::AnchoredMomentum::default();
                }
                // The gesture ends as its momentum starts, rather than in
                // `gesture_phase_after`, so that a momentum with nothing to
                // move, which ends at once, ends it too.
                self.gesture.glide();
                let serial = self.gesture.serial;
                self.with_source(CameraChangeSource::Momentum, |transform| {
                    transform.start_momentum_now(&momentum, &delta.animation, Some(serial));
                });
            }
            None if !pans && !eases => self.end_unstarted(&delta.animation, TransitionOutcome::Completed),
            None => {}
        }
        if has_elastic {
            self.gesture.set_gliding();
            let serial = self.gesture.serial;
            let allow_anchor = !self.has_active_center_momentum();
            self.start_elastic_spring(&elastic_plan, None, Some(serial), allow_anchor);
        }
        if releasing {
            // Clear gesture virtual pulls only after both momentum (including
            // any instant snaps) and elastic springs are installed so there is
            // no gap where an overscrolled axis looks unprotected.
            self.elastic.clear();
        }
        let post_motion = delta.momentum.is_some() || has_elastic;
        self.gesture_phase_after_delta(delta.phase, post_motion);
        self.update_bearing_lock();
    }

    /// Moves the camera to absolute values, as a command or a gesture
    /// (the C API's `mln_map_update_camera`). See [`CameraUpdate`].
    pub(crate) fn update_camera(&mut self, update: &CameraUpdate) -> CameraCommandId {
        self.command(|transform| transform.update_camera_now(update))
    }

    /// Whether interactive bearing changes are locked at the pose `camera`
    /// resolves to after bounds and zoom clamping.
    fn is_bearing_locked_for(&self, camera: &CameraOptions) -> bool {
        let mut preview = *camera;
        let mut target_zoom = self.resolve_target_zoom(&preview);
        self.state.constrain_camera_and_zoom_to_bounds(&mut preview, &mut target_zoom);
        let mut target_center = preview.center.unwrap_or_else(|| self.view().center(WrapMode::Unwrapped));
        if let Some(bounds) = self.state.limits().bounds {
            target_center = bounds.constrain(&target_center);
        }
        let mut target_globe = self.is_globe_at_zoom(target_zoom);
        target_zoom = mln_style::math::clamp_f64(
            target_zoom,
            self.state.min_zoom_at_latitude_with(target_center.latitude(), target_globe),
            self.state.limits().max_zoom,
        );
        target_globe = self.is_globe_at_zoom(target_zoom);
        self.bearing_locked_at(target_zoom, target_center.latitude(), target_globe)
    }

    fn update_camera_now(&mut self, update: &CameraUpdate) {
        self.gesture_phase_before(update.phase);
        let mut camera = update.camera;
        let mut parts = CameraParts::default();
        if update.phase != GesturePhase::None {
            if self.is_bearing_locked_for(&camera) {
                camera.bearing = None;
            }
            // A gesture's update can repeat a field it doesn't change.
            let current = self.camera_options(None);
            let changes = |value: Option<f64>, now: Option<f64>| value.is_some() && value != now;
            parts = CameraParts {
                pan: camera.center.is_some() && camera.center != current.center,
                zoom: changes(camera.zoom, current.zoom),
                bearing: changes(camera.bearing, current.bearing),
                pitch: changes(camera.pitch, current.pitch),
            };
            self.gesture.change(parts);
        }
        self.with_source(gesture_source(update.phase), |transform| {
            transform.with_parts(parts, |transform| match update.mode {
                CameraUpdateMode::Jump => {
                    transform.ease(&camera, &AnimationOptions { duration: None, ..update.animation });
                }
                CameraUpdateMode::Ease => transform.ease(&camera, &update.animation),
                CameraUpdateMode::Fly => transform.fly(&camera, &update.animation, false),
            });
        });
        self.gesture_phase_after(update.phase, false);
        if update.phase != GesturePhase::None {
            self.update_bearing_lock();
        }
    }

    /// `Begin` cancels the running commands, and `Begin` and `Update` mark
    /// the gesture, before its change applies, so that the change follows
    /// the gesture rules (an ease doesn't fly, and wraps the longitude as a
    /// drag). The first phase after a gesture ended starts a new one, which
    /// an earlier gesture's momentum no longer ends.
    fn gesture_phase_before(&mut self, phase: GesturePhase) {
        if phase != GesturePhase::None && (phase == GesturePhase::Begin || !self.gesture.is_active()) {
            self.gesture.next();
            // A new gesture with the bearing free turns the globe from its own
            // start, even where the last one let go.
            if self.globe_drag_hold.as_ref().is_some_and(|hold| matches!(hold.grip, super::GlobeGrip::Trackball(_))) {
                self.globe_drag_hold = None;
            }
        }
        if phase == GesturePhase::Begin {
            self.cancel_transitions_for_gesture_begin();
        }
        if matches!(phase, GesturePhase::Begin | GesturePhase::Update) {
            self.gesture.activate();
        }
    }

    /// `Cancel` cancels the running commands after its change applies, and
    /// `End` and `Cancel` end the gesture: at once, or when its momentum
    /// ends. A gesture that ends at once comes to rest
    /// ([`Self::come_to_rest`]), and reports the camera's change if that
    /// moves it, though the picture stays.
    fn gesture_phase_after(&mut self, phase: GesturePhase, momentum: bool) {
        if phase == GesturePhase::Cancel {
            self.cancel_transitions();
        }
        self.gesture_phase_after_delta(phase, momentum);
    }

    fn gesture_phase_after_delta(&mut self, phase: GesturePhase, momentum: bool) {
        if matches!(phase, GesturePhase::End | GesturePhase::Cancel) && !momentum {
            self.gesture.stage = GestureStage::Idle;
            if self.come_to_rest() {
                // Coming to rest moves no part.
                let change = CameraChange {
                    mode: CameraChangeMode::Immediate,
                    source: CameraChangeSource::Gesture,
                    parts: CameraParts::default(),
                };
                self.emit(TransformEvent::CameraWillChange(change));
                self.emit(TransformEvent::CameraDidChange(change));
            }
        }
    }

    /// Runs `start` with the commands it starts reporting `parts` as what
    /// they move.
    pub(super) fn with_parts<R>(&mut self, parts: CameraParts, start: impl FnOnce(&mut Self) -> R) -> R {
        let previous = std::mem::replace(&mut self.parts, parts);
        let result = start(self);
        self.parts = previous;
        result
    }

    /// The end of a gesture's momentum ends the gesture, unless another
    /// gesture started since or another transition of the same gesture (such
    /// as an elastic spring-back) is still running.
    pub(super) fn end_gesture_momentum(&mut self, gesture: Option<GestureSerial>) {
        if gesture == Some(self.gesture.serial)
            && self.gesture.is_gliding()
            && !self.transitions.iter().any(|t| t.gesture == gesture)
        {
            self.gesture.stage = GestureStage::Idle;
        }
    }

    #[cfg(test)]
    pub(crate) fn set_gesture_in_progress(&mut self, in_progress: bool) {
        self.gesture.stage = if in_progress { GestureStage::Gliding } else { GestureStage::Idle };
    }

    #[must_use]
    pub(crate) fn is_gesture_in_progress(&self) -> bool {
        self.gesture.in_progress()
    }
}
