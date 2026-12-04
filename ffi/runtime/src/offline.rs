//! The checks on the parts of an offline region's definition.

use geo_types::Geometry;
use mln_style::error::Error;
use mln_style::geo::{LatLng, LatLngBounds};
use mln_style::geometry::for_each_point;

use crate::geometry;

/// A region's style URL, which must not be empty.
///
/// # Errors
///
/// An invalid argument when `url` is empty.
pub fn style_url(url: &str) -> Result<String, Error> {
    if url.is_empty() {
        return Err(Error::invalid_argument("offline region style URL must not be empty"));
    }
    Ok(url.to_owned())
}

/// The bounds of a tile pyramid, whose southwest corner must not be north or
/// east of its northeast corner.
///
/// # Errors
///
/// An invalid argument when the corners are out of order.
pub fn bounds(southwest: LatLng, northeast: LatLng) -> Result<LatLngBounds, Error> {
    if southwest.latitude() > northeast.latitude() || southwest.longitude() > northeast.longitude() {
        return Err(Error::invalid_argument("offline region bounds are invalid"));
    }
    Ok(LatLngBounds::hull(southwest, northeast))
}

/// The GeoJSON geometry of a geometry region, parsed on the parse thread. It
/// must have at least one coordinate.
///
/// # Errors
///
/// An invalid argument when `json` isn't one valid GeoJSON Geometry, as
/// [`geometry::parse`] reports, or when the geometry has no coordinates.
pub fn geometry(json: &str) -> Result<Geometry<f64>, Error> {
    let geometry = geometry::parse(json, "geometry")?;
    let mut points = 0usize;
    for_each_point(&geometry, &mut |_| points += 1);
    if points == 0 {
        return Err(Error::invalid_argument("offline region geometry must contain at least one coordinate"));
    }
    Ok(geometry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_geometry_is_one_geojson_geometry_with_a_coordinate() {
        let message = |json| geometry(json).unwrap_err().message;
        assert!(message("not json").starts_with("geometry is not valid JSON"));
        assert!(message(r#"{"type":"Point"}"#).starts_with("geometry is invalid"));
        let feature = r#"{"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[1,2]}}"#;
        assert_eq!(message(feature), "geometry must contain one GeoJSON Geometry");
        assert_eq!(
            message(r#"{"type":"GeometryCollection","geometries":[]}"#),
            "offline region geometry must contain at least one coordinate"
        );
        assert_eq!(message(""), "geometry must not be empty");
        assert!(geometry(r#"{"type":"Point","coordinates":[1,2]}"#).is_ok());
    }
}
