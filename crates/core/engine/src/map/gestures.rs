//! [`GestureCamera`] implementation for [`Map`], so
//! `GestureRecognizer<mln_engine::Map>` drives the map directly.

use mln_style::geo::{LatLng, WrapMode};
use mln_style::range::Range;
use mln_style::size::Size;

use super::Map;
use crate::camera::{CameraDelta, CameraOptions, CameraUpdate};
use crate::geo::ScreenCoordinate;
use crate::gestures::{GestureCamera, PendingEnd, zoom_range};
use crate::log_target;

impl GestureCamera for Map {
    fn viewport(&self) -> Size {
        self.transform_state().view().size()
    }

    fn camera(&self) -> CameraOptions {
        CameraOptions::from(self.camera())
    }

    fn zoom_range(&self) -> Range<f64> {
        let state = self.transform_state();
        zoom_range(state, self.camera().center.latitude())
    }

    fn lat_lng_for_pixel(&self, pixel: ScreenCoordinate) -> Option<LatLng> {
        self.view_converter().lat_lng_for_pixel(&pixel, WrapMode::Unwrapped).ok()
    }

    fn camera_for_box(&self, a: ScreenCoordinate, b: ScreenCoordinate) -> Option<(LatLng, f64)> {
        self.view_converter().camera_for_box(a, b)
    }

    fn apply_camera_delta(&mut self, delta: &CameraDelta) {
        if let Err(error) = self.apply_camera_delta(delta) {
            tracing::warn!(target: log_target::GENERAL, error = %error, "A gesture's camera delta failed");
        }
    }

    fn release(&mut self, delta: &CameraDelta) -> PendingEnd {
        let end = PendingEnd::default();
        match self.apply_camera_delta(delta) {
            Ok(command) => {
                self.pending_gesture_ends.insert(command, end.clone());
                self.resolve_gesture_ends();
            }
            Err(error) => {
                tracing::warn!(target: log_target::GENERAL, error = %error, "A gesture's release delta failed");
            }
        }
        end
    }

    fn update_camera(&mut self, update: &CameraUpdate) {
        let _ = self.update_camera(update);
    }

    fn cancel_transitions_with_id(&mut self, transition_id: u64) {
        self.cancel_transitions_with_id(transition_id);
    }
}
