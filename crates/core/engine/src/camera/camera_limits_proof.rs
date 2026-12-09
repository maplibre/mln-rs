use mln_style::geo::{LatLng, LatLngBounds};

use super::CameraLimits;
use crate::camera::constants::{MAX_ZOOM, MIN_ZOOM, PITCH_MAX, PITCH_MIN};

/// No bounds, infinite or empty ones, or the box around two locations.
fn any_bounds() -> Option<LatLngBounds> {
    match kani::any::<u8>() {
        0 => None,
        1 => Some(LatLngBounds::infinite()),
        2 => Some(LatLngBounds::empty()),
        _ => {
            let (a, b) = (LatLng::new(kani::any(), kani::any()), LatLng::new(kani::any(), kani::any()));
            kani::assume(a.is_ok() && b.is_ok());
            Some(LatLngBounds::hull(a.unwrap(), b.unwrap()))
        }
    }
}

/// Limits that validate leave the camera somewhere to go within the range
/// that any map allows: each zoom and pitch finite, in that range, and its
/// minimum at most its maximum, whatever numbers they came from.
#[kani::proof]
fn validated_limits_are_ordered_and_within_the_range() {
    let limits = CameraLimits {
        bounds: any_bounds(),
        min_zoom: kani::any(),
        max_zoom: kani::any(),
        min_pitch: kani::any(),
        max_pitch: kani::any(),
    };
    if let Ok(valid) = limits.validated() {
        assert!(MIN_ZOOM <= valid.min_zoom && valid.min_zoom <= valid.max_zoom && valid.max_zoom <= MAX_ZOOM);
        assert!(PITCH_MIN <= valid.min_pitch && valid.min_pitch <= valid.max_pitch && valid.max_pitch <= PITCH_MAX);
        assert!(valid.bounds.is_none_or(|bounds| bounds.valid() && bounds != LatLngBounds::infinite()));
    }
}
