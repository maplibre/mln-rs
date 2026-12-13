//! The camera the recognizer moves: `mln_runtime::Map`, and in this crate's
//! tests a bare transform.

use std::sync::Arc;

use mln_style::geo::LatLng;
use mln_style::range::Range;
use mln_style::size::Size;
use parking_lot::Mutex;

use crate::camera::{CameraDelta, CameraUpdate, GestureId, TransformState, TransitionEnd};
use crate::geo::ScreenCoordinate;
use crate::gestures::{Notch, NotchFeed};

/// Camera commands and spatial queries used by a recognizer. Commands
/// may apply asynchronously and must be processed in submission order.
pub trait GestureCamera {
    /// The viewport's width and height, in logical pixels.
    fn viewport(&self) -> Size;
    fn lat_lng_for_pixel(&self, pixel: ScreenCoordinate) -> Option<LatLng>;
    /// The `(center, zoom)` that fits the screen box from `a` to `b` (logical
    /// pixels, y down) in the viewport, or `None` when the box is degenerate or
    /// covers no visible ground (such as a box drawn in the sky).
    fn camera_for_box(&self, a: ScreenCoordinate, b: ScreenCoordinate) -> Option<(LatLng, f64)>;
    /// Report notches for the matching gesture and its post-release motion.
    /// Keep the feed even when silent until the gesture ends or the camera closes.
    fn watch_notches(&mut self, feed: NotchFeed);
    /// Change the current gesture's zoom, bearing and pitch notches in command order.
    fn update_notches(&mut self, gesture: GestureId, notches: [Vec<Notch>; 3]);
    /// Applies a delta as [`Map::apply_camera_delta`](crate::map::Map::apply_camera_delta)
    /// does. The recognizer only sends valid deltas.
    fn apply_camera_delta(&mut self, delta: &CameraDelta);
    /// Applies a gesture's last delta, as `apply_camera_delta` does, and
    /// returns how its command ends: the end of the momentum it starts,
    /// whose speed a press that stops it can carry.
    fn release(&mut self, delta: &CameraDelta) -> PendingEnd;
    fn update_camera(&mut self, update: &CameraUpdate);
    /// Stop only motion belonging to this gesture.
    fn cancel_gesture_motion(&mut self, gesture: GestureId);
}

/// Where a camera command's end arrives: the camera keeps a clone and sets
/// it when the command ends, and the recognizer takes it.
#[derive(Clone, Debug, Default)]
pub struct PendingEnd(Arc<Mutex<Option<TransitionEnd>>>);

impl PendingEnd {
    pub fn set(&self, end: TransitionEnd) {
        *self.0.lock() = Some(end);
    }

    /// The command's end, once it has come; `None` before.
    #[must_use]
    pub(crate) fn take(&self) -> Option<TransitionEnd> {
        self.0.lock().take()
    }
}

/// The least and greatest zoom that `state` may take at `latitude`: on the
/// globe the least falls toward the poles, and `ConstrainMode::Screen` bounds
/// raise it to the zoom they fill the screen at.
#[must_use]
pub fn zoom_range(state: &TransformState, latitude: f64) -> Range<f64> {
    let dom = state.domain().zoom(latitude, false);
    Range::new(dom.rest_min, dom.rest_max)
}
