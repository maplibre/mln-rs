//! The headers' geometry values: coordinates and bounds, screen points, insets,
//! focuses, GeoJSON geometries and tile IDs, checked as they enter and
//! converted to the core's types.

use geo_types::Geometry;
use mln_engine::geo::ScreenCoordinate;
use mln_rpc::api::GeoBounds;
use mln_rpc::types::WireCanonicalTileId;
use mln_style::feature::geojson::GeoJson;
use mln_style::geo::{LatLng, LatLngBounds};
use mln_style::tile_id::CanonicalTileID;

use crate::host::error::Error;
use crate::host::{parse_thread, view};

/// A coordinate with a finite latitude from -90 to 90 and a finite longitude,
/// which keeps the copy of the world that the longitude names.
pub(crate) fn wire_lat_lng(coordinate: mln_rpc::types::WireLatLng) -> Result<LatLng, Error> {
    let mln_rpc::types::WireLatLng { latitude, longitude } = coordinate;
    if !(-90.0..=90.0).contains(&latitude) || !longitude.is_finite() {
        return Err(Error::invalid_argument(
            "latitude must be finite and within [-90, 90], and longitude must be finite",
        ));
    }
    Ok(LatLng::new(latitude, longitude)?)
}

pub(crate) fn bounds(input: GeoBounds) -> Result<LatLngBounds, Error> {
    let sw = wire_lat_lng(input.southwest)?;
    let ne = wire_lat_lng(input.northeast)?;
    if sw.latitude() > ne.latitude() || sw.longitude() > ne.longitude() {
        return Err(Error::invalid_argument("bounds southwest must be less than or equal to northeast"));
    }
    Ok(LatLngBounds::hull(sw, ne))
}

pub(crate) fn wire_bounds(input: LatLngBounds) -> GeoBounds {
    GeoBounds { southwest: view::coordinate(input.southwest()), northeast: view::coordinate(input.northeast()) }
}

/// The GeoJSON geometry object that `json` holds, parsed on the parse
/// thread. `name` names it in diagnostics.
pub(crate) fn geometry(json: impl Into<mln_wire::json::JsonInput>, name: &'static str) -> Result<Geometry<f64>, Error> {
    let json = json.into();
    if json.is_empty() {
        return Err(Error::invalid_argument(format!("{name} must not be empty")));
    }
    parse_thread::run(move || {
        let parsed = mln_style::feature::geojson::parse(json.as_slice()).map_err(|error| {
            let what = if error.is_data() { "is invalid" } else { "is not valid JSON" };
            Error::invalid_argument(format!("{name} {what}: {error}"))
        })?;
        let GeoJson::Geometry { geometry, .. } = parsed else {
            return Err(Error::invalid_argument(format!("{name} must contain one GeoJSON Geometry")));
        };
        Ok(geometry)
    })?
}

/// A screen point with finite members.
pub(crate) fn wire_screen_point(point: mln_rpc::types::WireScreenPoint) -> Result<ScreenCoordinate, Error> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return Err(Error::invalid_argument("screen point values must be finite"));
    }
    Ok(ScreenCoordinate::new(point.x, point.y))
}

/// A tile ID at a zoom from 0 to 32 whose `x` and `y` are within the zoom.
pub(crate) fn canonical_tile_id(tile: WireCanonicalTileId, name: &str) -> Result<CanonicalTileID, Error> {
    let z =
        u8::try_from(tile.z).map_err(|_| Error::invalid_argument(format!("{name}.z {} exceeds maximum 32", tile.z)))?;
    CanonicalTileID::try_new(z, tile.x, tile.y)
        .map_err(|error| Error::invalid_argument(format!("{name}: {}", error.message())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_must_be_on_the_globe() {
        let inside = wire_lat_lng(mln_rpc::types::WireLatLng { latitude: 90.0, longitude: 540.0 }).unwrap();
        assert_eq!((inside.latitude(), inside.longitude()), (90.0, 540.0));
        for (latitude, longitude) in [(90.5, 0.0), (f64::NAN, 0.0), (0.0, f64::INFINITY)] {
            let error = wire_lat_lng(mln_rpc::types::WireLatLng { latitude, longitude }).unwrap_err();
            assert!(error.message().contains("within [-90, 90]"), "{error}");
        }
    }

    #[test]
    fn bounds_run_from_southwest_to_northeast() {
        let corner = |latitude, longitude| mln_rpc::types::WireLatLng { latitude, longitude };
        let area = bounds(GeoBounds { southwest: corner(-1.0, -2.0), northeast: corner(3.0, 4.0) });
        assert_eq!(area.unwrap().northeast().longitude(), 4.0);
        let inverted = GeoBounds { southwest: corner(3.0, -2.0), northeast: corner(-1.0, 4.0) };
        assert!(bounds(inverted).unwrap_err().message().contains("southwest"));
    }

    #[test]
    fn a_geometry_is_one_geojson_geometry() {
        let line = geometry(r#"{"type":"LineString","coordinates":[[1,2],[3,4]]}"#, "geometry").unwrap();
        assert!(matches!(line, Geometry::LineString(points) if points.0.len() == 2));
        for (json, expected) in [
            ("", "geometry must not be empty"),
            (r#"{"type":"Point""#, "geometry is not valid JSON"),
            (r#"{"type":"Feature","geometry":null,"properties":{}}"#, "geometry must contain one GeoJSON Geometry"),
        ] {
            let message = geometry(json, "geometry").unwrap_err().message().to_owned();
            assert!(message.starts_with(expected), "{message}");
        }
    }

    #[test]
    fn insets_are_finite_and_not_negative() {
        let insets = mln_rpc::api::view::EdgeInsets { top: 1.0, left: 2.0, bottom: 3.0, right: 4.0 };
        assert_eq!(view::insets(insets, "padding").unwrap().right, 4.0);
        let negative = mln_rpc::api::view::EdgeInsets { left: -1.0, ..insets };
        assert!(view::insets(negative, "padding").unwrap_err().message().starts_with("padding values"));
        assert!(view::insets(mln_rpc::api::view::EdgeInsets { top: f64::INFINITY, ..insets }, "padding").is_err());
    }

    #[test]
    fn tile_ids_stay_within_their_zoom() {
        let tile = canonical_tile_id(WireCanonicalTileId { z: 32, x: u32::MAX, y: 0 }, "tile").unwrap();
        assert_eq!((tile.z, tile.x), (32, u32::MAX));
        assert!(canonical_tile_id(WireCanonicalTileId { z: 33, x: 0, y: 0 }, "tile").is_err());
        assert!(canonical_tile_id(WireCanonicalTileId { z: u32::MAX, x: 0, y: 0 }, "tile").is_err());
        let outside = canonical_tile_id(WireCanonicalTileId { z: 1, x: 2, y: 0 }, "tile_id").unwrap_err();
        assert_eq!(outside.message(), "tile_id: tile coordinates (2, 0) out of range for zoom 1");
    }
}
