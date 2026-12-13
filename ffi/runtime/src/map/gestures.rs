//! A map as the camera that `mln_engine::gestures`' recognizer moves: it reads the
//! map's published snapshot and ground, and sends camera commands, without
//! waiting for them.

use mln_engine::camera::{CameraDelta, CameraUpdate, GestureId};
use mln_engine::geo::ScreenCoordinate;
use mln_engine::gestures::{GestureCamera, Notch, NotchFeed, PendingEnd};
use mln_style::geo::{LatLng, WrapMode};
use mln_style::size::Size;

use crate::completion::Reply;
use crate::log_target;
use crate::map::Map;

/// Logs a command that a released map refused, which the recognizer can't
/// act on.
fn sent<T>(result: Result<T, mln_style::error::Error>) -> Option<T> {
    result
        .map_err(
            |error| tracing::warn!(target: log_target::GENERAL, error = %error, "A gesture's camera command failed"),
        )
        .ok()
}

impl GestureCamera for Map {
    fn viewport(&self) -> Size {
        self.published(|state| state.snapshot.view.extent.size).unwrap_or_default()
    }

    /// On the ground the map draws, so that a box zoom over terrain centers
    /// on the ground it boxed, and in the projection it draws in.
    fn lat_lng_for_pixel(&self, pixel: ScreenCoordinate) -> Option<LatLng> {
        self.view_converter(None).ok()?.lat_lng_for_pixel(&pixel, WrapMode::Unwrapped).ok()
    }

    fn camera_for_box(&self, a: ScreenCoordinate, b: ScreenCoordinate) -> Option<(LatLng, f64)> {
        self.view_converter(None).ok()?.camera_for_box(a, b)
    }

    fn watch_notches(&mut self, feed: NotchFeed) {
        sent(self.with_core(move |map| map.watch_notches(feed), Reply::ignore()));
    }

    fn update_notches(&mut self, gesture: GestureId, notches: [Vec<Notch>; 3]) {
        sent(self.with_core(move |map| map.update_notches(gesture, notches), Reply::ignore()));
    }

    fn apply_camera_delta(&mut self, delta: &CameraDelta) {
        sent(Map::apply_camera_delta(self, delta.clone(), Reply::ignore()));
    }

    fn release(&mut self, delta: &CameraDelta) -> PendingEnd {
        let end = PendingEnd::default();
        let ended = end.clone();
        sent(self.apply_camera_delta_then(
            delta.clone(),
            move |result| {
                if let Ok(result) = result {
                    ended.set(result);
                }
            },
            Reply::ignore(),
        ));
        end
    }

    fn update_camera(&mut self, update: &CameraUpdate) {
        sent(Map::update_camera(self, update.clone(), Reply::ignore()));
    }

    fn cancel_gesture_motion(&mut self, gesture: GestureId) {
        sent(self.with_core(move |map| map.cancel_gesture_motion(gesture), Reply::ignore()));
    }
}
