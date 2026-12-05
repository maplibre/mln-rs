//! GeoJSON geometries that callers pass as text.

use geo_types::Geometry;
use geojson::GeoJson;
use mln_style::error::Error;

use crate::parse_thread;

/// The GeoJSON geometry object that `json` holds, parsed on the parse
/// thread. `name` names it in diagnostics.
///
/// # Errors
///
/// An invalid argument when `json` is empty, isn't JSON, or holds anything
/// but one valid GeoJSON Geometry. A failure when the parse thread can't run
/// it.
pub fn parse(json: &str, name: &'static str) -> Result<Geometry<f64>, Error> {
    if json.is_empty() {
        return Err(Error::invalid_argument(format!("{name} must not be empty")));
    }
    let json = json.to_owned();
    parse_thread::run(move || {
        let geojson: GeoJson = serde_json::from_str(&json).map_err(|error| {
            let what = if error.is_data() { "is invalid" } else { "is not valid JSON" };
            Error::invalid_argument(format!("{name} {what}: {error}"))
        })?;
        let GeoJson::Geometry(geometry) = geojson else {
            return Err(Error::invalid_argument(format!("{name} must contain one GeoJSON Geometry")));
        };
        mln_style::feature::geojson::geometry(geometry)
            .map_err(|error| Error::invalid_argument(format!("{name} is invalid: {error}")))
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_geometry_is_one_geojson_geometry() {
        let line = parse(r#"{"type":"LineString","coordinates":[[1,2],[3,4]]}"#, "geometry").unwrap();
        assert!(matches!(line, Geometry::LineString(points) if points.0.len() == 2));
        for (json, expected) in [
            ("", "geometry must not be empty"),
            (r#"{"type":"Point""#, "geometry is not valid JSON"),
            (r#"{"type":"Feature","geometry":null,"properties":{}}"#, "geometry must contain one GeoJSON Geometry"),
        ] {
            let message = parse(json, "geometry").unwrap_err().message;
            assert!(message.starts_with(expected), "{message}");
        }
    }
}
