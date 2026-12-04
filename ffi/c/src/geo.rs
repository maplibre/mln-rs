//! The headers' geometry values: coordinates and bounds, screen points, insets
//! and tile IDs, checked as they enter and converted to the core's types.
//! `mln_ffi_runtime::geometry` parses the GeoJSON geometries that callers pass
//! as text.

use mln_engine::geo::{EdgeInsets, ScreenCoordinate};
use mln_ffi_runtime::api;
use mln_style::geo::{LatLng, LatLngBounds};

use crate::error::Error;
use crate::generated::types::{mln_edge_insets, mln_lat_lng, mln_lat_lng_bounds, mln_screen_point};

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

/// Bounds whose corners are coordinates, with the southwest corner south and
/// west of the northeast one.
pub(crate) fn lat_lng_bounds(bounds: mln_lat_lng_bounds) -> Result<LatLngBounds, Error> {
    let (southwest, northeast) = (lat_lng(bounds.southwest)?, lat_lng(bounds.northeast)?);
    if southwest.latitude() > northeast.latitude() || southwest.longitude() > northeast.longitude() {
        return Err(Error::invalid_argument("bounds southwest must be less than or equal to northeast"));
    }
    Ok(LatLngBounds::hull(southwest, northeast))
}

pub(crate) fn from_lat_lng_bounds(bounds: LatLngBounds) -> mln_lat_lng_bounds {
    mln_lat_lng_bounds { southwest: from_lat_lng(bounds.southwest()), northeast: from_lat_lng(bounds.northeast()) }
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

/// Each point of a caller's array, checked, as [`lat_lngs`] reads
/// coordinates.
///
/// # Safety
///
/// `points` is null or points to `count` readable points.
pub(crate) unsafe fn screen_points(
    points: *const mln_screen_point,
    count: usize,
) -> Result<Vec<ScreenCoordinate>, Error> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if points.is_null() {
        return Err(Error::invalid_argument("points must not be null"));
    }
    // SAFETY: non-null, and the caller's contract.
    let points = unsafe { core::slice::from_raw_parts(points, count) };
    points.iter().copied().map(screen_point).collect()
}

/// Insets that are finite and at least 0. `name` names them in diagnostics.
pub(crate) fn edge_insets(insets: mln_edge_insets, name: &str) -> Result<EdgeInsets, Error> {
    let mln_edge_insets { top, left, bottom, right } = insets;
    if ![top, left, bottom, right].iter().all(|value| value.is_finite() && *value >= 0.0) {
        return Err(Error::invalid_argument(format!("{name} values must be finite and greater than or equal to 0")));
    }
    Ok(EdgeInsets { top, left, bottom, right })
}

pub(crate) fn from_edge_insets(insets: EdgeInsets) -> mln_edge_insets {
    mln_edge_insets { top: insets.top, left: insets.left, bottom: insets.bottom, right: insets.right }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_run_from_southwest_to_northeast() {
        let corner = |latitude, longitude| mln_lat_lng { latitude, longitude };
        let bounds = lat_lng_bounds(mln_lat_lng_bounds { southwest: corner(-1.0, -2.0), northeast: corner(3.0, 4.0) });
        assert_eq!(from_lat_lng_bounds(bounds.unwrap()).northeast.longitude, 4.0);
        let inverted = mln_lat_lng_bounds { southwest: corner(3.0, -2.0), northeast: corner(-1.0, 4.0) };
        assert!(lat_lng_bounds(inverted).unwrap_err().message().contains("southwest"));
    }

    #[test]
    fn arrays_may_be_null_only_when_empty() {
        // SAFETY: null pointers, and a local array of the count passed.
        unsafe {
            assert_eq!(lat_lngs(core::ptr::null(), 0).unwrap(), Vec::<LatLng>::new());
            assert_eq!(lat_lngs(core::ptr::null(), 1).unwrap_err().message(), "coordinates must not be null");
            let points = [mln_screen_point { x: 1.0, y: 2.0 }, mln_screen_point { x: f64::NAN, y: 0.0 }];
            assert_eq!(screen_points(points.as_ptr(), 1).unwrap(), vec![ScreenCoordinate::new(1.0, 2.0)]);
            assert!(screen_points(points.as_ptr(), 2).is_err());
            assert_eq!(screen_points(core::ptr::null(), 2).unwrap_err().message(), "points must not be null");
        }
    }

    #[test]
    fn insets_are_finite_and_not_negative() {
        let insets = mln_edge_insets { top: 1.0, left: 2.0, bottom: 3.0, right: 4.0 };
        assert_eq!(from_edge_insets(edge_insets(insets, "padding").unwrap()).right, 4.0);
        let negative = mln_edge_insets { left: -1.0, ..insets };
        assert!(edge_insets(negative, "padding").unwrap_err().message().starts_with("padding values"));
        assert!(edge_insets(mln_edge_insets { top: f64::INFINITY, ..insets }, "padding").is_err());
    }
}
