//! Additive gesture steps. Each channel retargets independently, including
//! the two components of a pan.

use std::time::Duration;

use mln_style::constants::DEFAULT_TRANSITION_EASE;
use mln_style::time::Instant;
use mln_style::unitbezier::UnitBezier;

use super::gesture::GestureSerial;
use super::motion::{CommandLedger, Track, TrackKind};
use super::physics::{ScalarPhase, ScalarTrack};
use super::{CameraFields, Command, Transform, TransformEvent};
use crate::camera::constraints::AxisRegimes;
use crate::camera::view::Pose;
use crate::camera::{CameraDelta, Radians, TransitionOutcome};
use crate::geo::ScreenCoordinate;
use crate::gestures::Axis;
use crate::map::events::{CameraChange, CameraChangeMode, CameraChangeSource};

#[derive(Clone, Copy)]
pub(super) struct StepCurve {
    duration: Duration,
    distance: f64,
    applied: f64,
    carry: f64,
    easing: UnitBezier,
}

impl StepCurve {
    fn retarget(previous: Option<(Self, Duration)>, distance: f64, duration: Duration, mut easing: UnitBezier) -> Self {
        if let Some((curve, elapsed)) = previous
            && elapsed < curve.duration
            && distance != 0.0
            && !duration.is_zero()
        {
            // Preserve the current speed with a fixed-length Bézier handle.
            let dt = Duration::from_millis(1);
            let slope = (curve.value(elapsed.saturating_add(dt)) - curve.value(elapsed))
                * duration.div_duration_f64(dt)
                / distance;
            if slope.is_finite() {
                let x = 0.27 / slope.hypot(1.0);
                easing = easing.with_first_control_point(x, slope * x);
            }
        }
        Self { duration, distance, applied: 0.0, carry: 0.0, easing }
    }

    fn value(&self, elapsed: Duration) -> f64 {
        if elapsed >= self.duration {
            self.distance
        } else {
            self.distance * self.easing.solve(elapsed.div_duration_f64(self.duration), 1e-6)
        }
    }

    pub(super) fn remaining(&self) -> f64 {
        (self.distance - self.applied) + self.carry
    }

    pub(super) fn set_carry(&mut self, carry: f64) {
        self.carry = carry;
    }

    pub(super) fn advance(&mut self, elapsed: Duration) -> (f64, bool) {
        let value = self.value(elapsed);
        (
            value - std::mem::replace(&mut self.applied, value) + std::mem::take(&mut self.carry),
            elapsed >= self.duration,
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
enum StepChannel {
    PanX,
    PanY,
    Zoom,
    Bearing,
    Pitch,
}

impl StepChannel {
    fn axis(self) -> Option<Axis> {
        match self {
            Self::PanX | Self::PanY => None,
            Self::Zoom => Some(Axis::Zoom),
            Self::Bearing => Some(Axis::Bearing),
            Self::Pitch => Some(Axis::Pitch),
        }
    }

    fn limit(self, transform: &Transform, distance: f64) -> f64 {
        let view = transform.view();
        match self {
            Self::Zoom => {
                let current = view.mercator_zoom();
                let desired = Pose { scale: (current + distance).to_scale(), ..view.params().pose };
                let resolved =
                    transform.state.resolve_pose(desired, CameraFields::ZOOM, AxisRegimes::RESTING, None).zoom();
                if distance < 0.0 {
                    distance.clamp((resolved - current).min(0.0), 0.0)
                } else {
                    distance.clamp(0.0, (resolved - current).max(0.0))
                }
            }
            Self::Pitch => {
                let range = transform.state.domain().pitch(view.apparent_zoom());
                let current = view.pose().pitch;
                Radians::new(distance)
                    .clamp(
                        (range.rest_min() - current).min(Radians::ZERO),
                        (range.rest_max() - current).max(Radians::ZERO),
                    )
                    .as_f64()
            }
            _ => distance,
        }
    }
}

impl Track {
    pub(super) fn is_step_of(&self, ledger: &CommandLedger, serial: GestureSerial) -> bool {
        matches!(
            self.kind,
            TrackKind::PanStep { .. } | TrackKind::Scalar(ScalarTrack { phase: ScalarPhase::Step(_), .. })
        ) && ledger.group_gesture(self.group) == Some(serial)
    }

    pub(super) fn advance_pan(&mut self, now: Option<Instant>, offset: &mut ScreenCoordinate) {
        self.last_elapsed = self.elapsed(now);
        if let TrackKind::PanStep { horizontal, curve, .. } = &mut self.kind {
            let component = if *horizontal { &mut offset.x } else { &mut offset.y };
            (*component, self.finished) = curve.advance(self.last_elapsed);
        }
    }

    fn step_curve(&self, channel: StepChannel) -> Option<StepCurve> {
        match self.kind {
            TrackKind::PanStep { horizontal: true, curve, .. } if channel == StepChannel::PanX => Some(curve),
            TrackKind::PanStep { horizontal: false, curve, .. } if channel == StepChannel::PanY => Some(curve),
            TrackKind::Scalar(ScalarTrack { axis, phase: ScalarPhase::Step(curve), .. })
                if channel.axis() == Some(axis) =>
            {
                Some(curve)
            }
            _ => None,
        }
    }
}

impl Transform {
    pub(super) fn start_steps(&mut self, cmd: Command, delta: &CameraDelta, serial: GestureSerial, duration: Duration) {
        let start = self.now();
        let offset = delta.offset.unwrap_or_default();
        let (zoom, bearing, pitch) = self.scalar_deltas(delta);
        let easing = delta.animation.easing.unwrap_or(DEFAULT_TRANSITION_EASE);
        let mut fields = CameraFields::NONE;
        let mut live = 0;
        let steps = [
            (StepChannel::PanX, offset.x),
            (StepChannel::PanY, offset.y),
            (StepChannel::Zoom, zoom.unwrap_or_default()),
            (StepChannel::Bearing, bearing.unwrap_or_default().as_f64()),
            (StepChannel::Pitch, pitch.unwrap_or_default().as_f64()),
        ]
        .map(|(channel, amount)| {
            if amount == 0.0 {
                return None;
            }
            let previous = self.tracks.iter_mut().find_map(|track| {
                let curve = track.step_curve(channel)?;
                if !track.is_step_of(&self.ledger, serial) {
                    return None;
                }
                // The field reaper retires only this channel of the old command.
                track.fields = CameraFields::NONE;
                Some((curve, track.elapsed(Some(start))))
            });
            let remaining = previous.map_or(0.0, |(curve, _)| curve.remaining());
            let curve = StepCurve::retarget(previous, channel.limit(self, remaining + amount), duration, easing);
            let (owned, kind) = if let Some(axis) = channel.axis() {
                let mut owned = axis.field();
                if delta.anchor.is_some() {
                    owned |= CameraFields::CENTER;
                }
                (
                    owned,
                    TrackKind::Scalar(ScalarTrack {
                        axis,
                        phase: ScalarPhase::Step(curve),
                        anchor: delta.anchor,
                        snap: None,
                        snap_group: None,
                    }),
                )
            } else {
                let mut owned = CameraFields::CENTER;
                if self.globe_on_screen() && self.is_globe_trackball() {
                    owned |= CameraFields::BEARING;
                }
                (owned, TrackKind::PanStep { horizontal: channel == StepChannel::PanX, curve, anchor: delta.anchor })
            };
            fields |= owned;
            live += 1;
            Some((owned, kind))
        });
        if live == 0 {
            self.end_unstarted(cmd.id, &delta.animation, TransitionOutcome::Completed);
            return;
        }
        let change = CameraChange {
            mode: if duration.is_zero() { CameraChangeMode::Immediate } else { CameraChangeMode::Animated },
            source: CameraChangeSource::Gesture,
            parts: cmd.parts,
        };
        let (replaced, interrupted) = self.release_fields(fields, Some(serial));
        let group = self.ledger.open_group(
            cmd.id,
            delta.animation.transition_id,
            change,
            Some(serial),
            delta.gesture.or(self.gesture.id),
            live,
        );
        let first = self.tracks.len();
        for (fields, kind) in steps.into_iter().flatten() {
            self.tracks.push(Track {
                group,
                fields,
                coupled_fields: fields,
                moving_fields: fields,
                source: change.source,
                start,
                last_elapsed: Duration::ZERO,
                kind,
                finished: false,
            });
        }
        self.update_movement_flags();
        self.finish_groups(replaced, interrupted);
        self.emit(TransformEvent::CameraWillChange(change));
        if duration.is_zero() {
            self.step_physics_tracks(first, Some(start));
            self.keep_clear_of_ground();
            let (done, _, _) = self.reap_tracks(|t, _| t.group == group, |_, _| TransitionOutcome::Completed, false);
            self.update_movement_flags();
            self.finish_groups(done, false);
        }
    }
}
