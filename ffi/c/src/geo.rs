//! The headers' coordinates and screen points, for the exports that take them
//! by hand, checked as they enter and converted to the core's types.
//! `mln_ffi_runtime::geometry` parses the GeoJSON geometries that callers pass
//! as text.

use mln_engine::geo::ScreenCoordinate;
use mln_ffi_runtime::api;
use mln_style::geo::LatLng;

use crate::error::Error;
use crate::generated::types::{mln_lat_lng, mln_screen_point};

/// A coordinate, checked as the binding surface's `LatLng` converts.
pub(crate) fn lat_lng(coordinate: mln_lat_lng) -> Result<LatLng, Error> {
    let mln_lat_lng { latitude, longitude } = coordinate;
    Ok(api::map::LatLng { latitude, longitude }.try_into()?)
}

pub(crate) fn from_lat_lng(coordinate: LatLng) -> mln_lat_lng {
    let api::map::LatLng { latitude, longitude } = coordinate.into();
    mln_lat_lng { latitude, longitude }
}

/// Each coordinate of a caller's array, checked: `count` of them at
/// `coordinates`, which may be null only when `count` is 0.
///
/// # Safety
///
/// `coordinates` is null or points to `count` readable coordinates.
pub(crate) unsafe fn lat_lngs(coordinates: *const mln_lat_lng, count: usize) -> Result<Vec<LatLng>, Error> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if coordinates.is_null() {
        return Err(Error::invalid_argument("coordinates must not be null"));
    }
    // SAFETY: non-null, and the caller's contract.
    let coordinates = unsafe { core::slice::from_raw_parts(coordinates, count) };
    coordinates.iter().copied().map(lat_lng).collect()
}

/// A screen point with finite members.
pub(crate) fn screen_point(point: mln_screen_point) -> Result<ScreenCoordinate, Error> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return Err(Error::invalid_argument("screen point values must be finite"));
    }
    Ok(ScreenCoordinate::new(point.x, point.y))
}

pub(crate) fn from_screen_point(point: ScreenCoordinate) -> mln_screen_point {
    mln_screen_point { x: point.x, y: point.y }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_may_be_null_only_when_empty() {
        // SAFETY: null pointers.
        unsafe {
            assert_eq!(lat_lngs(core::ptr::null(), 0).unwrap(), Vec::<LatLng>::new());
            assert_eq!(lat_lngs(core::ptr::null(), 1).unwrap_err().message(), "coordinates must not be null");
        }
    }
}
