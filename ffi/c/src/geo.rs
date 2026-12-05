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
