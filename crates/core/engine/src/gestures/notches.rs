//! Notch feedback for changes in zoom, bearing and pitch.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use mln_style::time::Instant;
use parking_lot::Mutex;

use crate::camera::GestureId;
use crate::camera::constraints::PeriodicGrid;
use crate::gestures::input::{GestureEvent, NotchSource};
use crate::gestures::options::{Axis, GestureOptions, Notch};

/// The most notches of one [`Notch`] that a single sample checks: a move
/// that crosses more reports one event all the same.
const MAX_CROSSED: usize = 64;
/// A crossing inside this interval still disarms the notch.
const MIN_INTERVAL: Duration = Duration::from_millis(50);

/// The camera end of one gesture's notch stream. Dropping it ends the
/// recognizer's frame requests once it has drained the last events.
#[derive(Debug)]
pub struct NotchFeed {
    /// The gesture whose camera changes this feed observes.
    pub gesture: GestureId,
    notches: [Vec<Notch>; 3],
    shared: Arc<NotchFeedShared>,
}

#[derive(Debug)]
pub(super) struct NotchReceiver {
    pub(super) gesture: GestureId,
    shared: Arc<NotchFeedShared>,
}

#[derive(Debug, Default)]
struct NotchFeedShared {
    feedback: Mutex<Feedback>,
    producer_closed: AtomicBool,
    consumer_closed: AtomicBool,
}

#[derive(Debug, Default)]
struct Feedback {
    events: Vec<GestureEvent>,
    watching: bool,
    pending_edits: usize,
    pending_steps: usize,
}

impl GestureOptions {
    pub(super) fn notch_lists(&self) -> [Vec<Notch>; 3] {
        Axis::ALL.map(|axis| self.notches(axis).to_vec())
    }

    pub(super) fn notches(&self, axis: Axis) -> &[Notch] {
        let options = self.axis(axis);
        if options.enabled { &options.notches } else { &[] }
    }
}

impl NotchFeed {
    pub(super) fn new(gesture: GestureId, options: &GestureOptions) -> (Self, NotchReceiver) {
        let notches = options.notch_lists();
        let watching = notches.iter().any(|list| !list.is_empty());
        let shared = Arc::new(NotchFeedShared {
            feedback: Mutex::new(Feedback { watching, ..Default::default() }),
            ..Default::default()
        });
        (Self { gesture, notches, shared: Arc::clone(&shared) }, NotchReceiver { gesture, shared })
    }

    pub(crate) fn is_consumer_closed(&self) -> bool {
        self.shared.consumer_closed.load(Ordering::Acquire)
    }

    pub(crate) fn watches_any(&self, driven: [bool; 3]) -> bool {
        self.notches.iter().zip(driven).any(|(notches, on)| on && !notches.is_empty())
    }
}

impl Drop for NotchFeed {
    fn drop(&mut self) {
        self.shared.producer_closed.store(true, Ordering::Release);
    }
}

impl NotchReceiver {
    pub(super) fn take(&self) -> Vec<GestureEvent> {
        std::mem::take(&mut self.shared.feedback.lock().events)
    }

    pub(super) fn queue_edit(&self) {
        self.shared.feedback.lock().pending_edits += 1;
    }

    pub(super) fn queue_step(&self) {
        self.shared.feedback.lock().pending_steps += 1;
    }

    pub(super) fn needs_frame(&self, held_still: bool) -> bool {
        let feedback = self.shared.feedback.lock();
        self.is_closed()
            || !feedback.events.is_empty()
            || feedback.pending_edits > 0
            || (feedback.watching && (!held_still || feedback.pending_steps > 0))
    }

    pub(super) fn is_closed(&self) -> bool {
        self.shared.producer_closed.load(Ordering::Acquire)
    }
}

impl Drop for NotchReceiver {
    fn drop(&mut self) {
        self.shared.consumer_closed.store(true, Ordering::Release);
    }
}

impl Axis {
    /// How near a notch a value reaches it, and how far it then moves away
    /// before the notch rearms, in the axis's unit. Compose's 1° and 2° for
    /// bearing, and pitch too; zoom's are provisional.
    fn capture_and_rearm(self) -> (f64, f64) {
        match self {
            Axis::Zoom => (0.02, 0.04),
            Axis::Bearing | Axis::Pitch => (1.0, 2.0),
        }
    }
}

/// One notch of a [`Notch`]: its index in the axis's list, and its step from
/// the offset (within a turn, for bearing).
type Key = (usize, i64);

/// The notches of one axis during one gesture.
#[derive(Debug, Default)]
struct AxisWatch {
    /// The value at the last sample.
    last: Option<f64>,
    /// Notches reached and not yet left far enough to rearm.
    disarmed: Vec<Key>,
    last_event: Option<Instant>,
}

impl AxisWatch {
    fn new(axis: Axis, last: Option<f64>, notches: &[Notch]) -> Self {
        let mut state = Self { last, ..Default::default() };
        if let Some(value) = last {
            state.reset_disarmed(axis, notches, value, axis.capture_and_rearm().0);
        }
        state
    }

    fn reset_disarmed(&mut self, axis: Axis, notches: &[Notch], at: f64, capture: f64) {
        self.disarmed.clear();
        for_each_reached(axis, notches, at, 0.0, capture, |key| self.disarmed.push(key));
    }
}

/// An axis reports only once the gesture drives it. A pan on the globe
/// can carry the zoom across a notch without driving it.
#[derive(Debug)]
pub(crate) struct NotchWatch {
    pub(crate) feed: NotchFeed,
    axes: [AxisWatch; 3],
    /// Steps already submitted to the transform, excluding any still queued.
    pub(crate) received_steps: usize,
}

impl NotchWatch {
    pub(crate) fn new(values: [Option<f64>; 3], feed: NotchFeed) -> Self {
        let axes = Axis::ALL.map(|axis| AxisWatch::new(axis, values[axis.index()], &feed.notches[axis.index()]));
        Self { feed, axes, received_steps: 0 }
    }

    pub(crate) fn update(&mut self, values: [Option<f64>; 3], notches: [Vec<Notch>; 3], driven: [bool; 3]) {
        for axis in Axis::ALL {
            let i = axis.index();
            // Editing another axis must not rearm a notch or reset its rate limit.
            if self.feed.notches[i] != notches[i] {
                self.axes[i] = AxisWatch::new(axis, values[i], &notches[i]);
            }
        }
        self.feed.notches = notches;
        let mut feedback = self.feed.shared.feedback.lock();
        feedback.watching = self.feed.watches_any(driven);
        feedback.pending_edits = feedback.pending_edits.saturating_sub(1);
    }

    pub(crate) fn finish_steps(&mut self) {
        let mut feedback = self.feed.shared.feedback.lock();
        feedback.pending_steps = feedback.pending_steps.saturating_sub(std::mem::take(&mut self.received_steps));
    }

    pub(crate) fn release(&self, driven: [bool; 3]) {
        self.feed.shared.feedback.lock().watching = self.feed.watches_any(driven);
    }

    pub(crate) fn sample(&mut self, values: [Option<f64>; 3], driven: [bool; 3], now: Instant, source: NotchSource) {
        for (axis, state) in Axis::ALL.into_iter().zip(&mut self.axes) {
            let i = axis.index();
            let notches = &self.feed.notches[i];
            let Some(to) = values[i] else { continue };
            let Some(from) = state.last.replace(to) else { continue };
            if notches.is_empty() {
                continue;
            }
            let (capture, rearm) = axis.capture_and_rearm();
            if !driven[i] {
                state.reset_disarmed(axis, notches, to, capture);
                continue;
            }
            let travel = PeriodicGrid::signed_delta(axis.circular(), from, to);
            if travel == 0.0 {
                continue;
            }
            let mut first = None;
            for_each_reached(axis, notches, from, travel, capture, |key| {
                if !state.disarmed.contains(&key) {
                    state.disarmed.push(key);
                    first.get_or_insert(key);
                }
            });
            state.disarmed.retain(|&(idx, step)| {
                notches
                    .get(idx)
                    .and_then(|n| PeriodicGrid::new(n.spacing, n.offset, axis.circular()))
                    .is_some_and(|grid| PeriodicGrid::distance(axis.circular(), grid.value_at(step), to) <= rearm)
            });
            let Some((index, step)) = first else { continue };
            if state.last_event.is_some_and(|last| now.saturating_duration_since(last) < MIN_INTERVAL) {
                continue;
            }
            state.last_event = Some(now);
            let notch = notches[index];
            let value = PeriodicGrid::new(notch.spacing, notch.offset, axis.circular())
                .map_or(notch.offset, |grid| grid.value_at(step));
            self.feed.shared.feedback.lock().events.push(GestureEvent::Notch { axis, value, kind: notch.kind, source });
        }
    }
}

/// Visits the notches that a move from `from` by `travel` reaches, within
/// `capture` of its path, in the order of the axis's list (zero heap
/// allocation).
fn for_each_reached(axis: Axis, notches: &[Notch], from: f64, travel: f64, capture: f64, mut visit: impl FnMut(Key)) {
    let (low, high) = (from + travel.min(0.0) - capture, from + travel.max(0.0) + capture);
    for (index, notch) in notches.iter().enumerate() {
        if let Some(grid) = PeriodicGrid::new(notch.spacing, notch.offset, axis.circular()) {
            grid.for_each_step_in_range(low, high, MAX_CROSSED, |step| visit((index, step)));
        }
    }
}

#[cfg(test)]
#[path = "notches_test.rs"]
mod notches_test;
