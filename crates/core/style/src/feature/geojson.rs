//! The `geojson` crate's features as [`Feature`]s and back. Geometry goes
//! through the crate's own `geo_types` conversions. Properties become
//! [`Value`]s, which keep JSON's unsigned, signed and floating-point numbers
//! apart for the expression engine, and ids become [`Identifier`]s.

use geo_types::{
    Coord, Geometry, GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon,
};
use geojson::feature::Id;
use geojson::{Error, GeoJson, GeometryValue, Position};
use serde_json::Value as Json;

pub use super::geojson_parse::{
    ParseError, ParsedGeoJson, parse_feature_direct, parse_geometry_direct, parse_geometry_value, parse_slice,
    parse_slice_direct, parse_str, parse_str_direct, parse_value,
};
use super::{Feature, Identifier, PropertyMap, Value};

/// The features of `geojson`. A bare geometry is one feature without
/// properties or id.
#[cfg_attr(target_family = "wasm", expect(clippy::needless_pass_by_value, reason = "signature matches native"))]
pub fn features(geojson: GeoJson) -> Result<Vec<Feature<f64>>, Error> {
    #[cfg(target_family = "wasm")]
    {
        features_ref(&geojson)
    }
    #[cfg(not(target_family = "wasm"))]
    match geojson {
        GeoJson::Geometry(g) => Ok(vec![Feature::new(geometry(g)?)]),
        GeoJson::Feature(f) => Ok(vec![Feature::try_from(f)?]),
        GeoJson::FeatureCollection(c) => {
            // Not `collect`, which would keep the larger buffer of the
            // `geojson` crate's features.
            let mut features = Vec::with_capacity(c.features.len());
            for f in c.features {
                features.push(Feature::try_from(f)?);
            }
            Ok(features)
        }
    }
}

/// The features of `geojson` without consuming or cloning `geojson`.
pub fn features_ref(geojson: &GeoJson) -> Result<Vec<Feature<f64>>, Error> {
    match geojson {
        GeoJson::Geometry(g) => Ok(vec![Feature::new(geometry_ref(g)?)]),
        GeoJson::Feature(f) => Ok(vec![feature_from_ref(f)?]),
        GeoJson::FeatureCollection(c) => {
            let mut features = Vec::with_capacity(c.features.len());
            for f in &c.features {
                features.push(feature_from_ref(f)?);
            }
            Ok(features)
        }
    }
}

fn feature_from_ref(feature: &geojson::Feature) -> Result<Feature<f64>, Error> {
    let geometry = feature.geometry.as_ref().map(geometry_ref).transpose()?;
    let properties = match &feature.properties {
        Some(map) => {
            let mut props = PropertyMap::new();
            for (k, v) in map {
                props.insert(k.clone(), crate::conversion::json_to_value(v));
            }
            props
        }
        None => PropertyMap::new(),
    };
    let id = match &feature.id {
        None => Identifier::Null,
        Some(Id::String(s)) => Identifier::String(s.clone()),
        Some(Id::Number(n)) => number_to_identifier(n),
    };
    Ok(Feature { geometry, properties, id })
}

fn coord(p: &Position) -> Result<Coord<f64>, Error> {
    if p.len() < 2 {
        return Err(Error::PositionTooShort(p.len()));
    }
    Ok(Coord { x: p[0], y: p[1] })
}

fn line_string(positions: &[Position]) -> Result<LineString<f64>, Error> {
    let mut coords = Vec::with_capacity(positions.len());
    for p in positions {
        coords.push(coord(p)?);
    }
    Ok(LineString(coords))
}

fn polygon(rings: &[Vec<Position>]) -> Result<Polygon<f64>, Error> {
    let Some((first, rest)) = rings.split_first() else {
        return Ok(Polygon::new(LineString(Vec::new()), Vec::new()));
    };
    let exterior = line_string(first)?;
    let mut interiors = Vec::with_capacity(rest.len());
    for ring in rest {
        interiors.push(line_string(ring)?);
    }
    Ok(Polygon::new(exterior, interiors))
}

/// `geometry` as `geo_types`, without consuming or cloning it. Fails on a
/// position of fewer than two numbers.
pub fn geometry_ref(geometry: &geojson::Geometry) -> Result<Geometry<f64>, Error> {
    match &geometry.value {
        GeometryValue::Point { coordinates } => Ok(Geometry::Point(Point(coord(coordinates)?))),
        GeometryValue::MultiPoint { coordinates } => {
            let mut pts = Vec::with_capacity(coordinates.len());
            for p in coordinates {
                pts.push(Point(coord(p)?));
            }
            Ok(Geometry::MultiPoint(MultiPoint(pts)))
        }
        GeometryValue::LineString { coordinates } => Ok(Geometry::LineString(line_string(coordinates)?)),
        GeometryValue::MultiLineString { coordinates } => {
            let mut lines = Vec::with_capacity(coordinates.len());
            for l in coordinates {
                lines.push(line_string(l)?);
            }
            Ok(Geometry::MultiLineString(MultiLineString(lines)))
        }
        GeometryValue::Polygon { coordinates } => Ok(Geometry::Polygon(polygon(coordinates)?)),
        GeometryValue::MultiPolygon { coordinates } => {
            let mut polys = Vec::with_capacity(coordinates.len());
            for p in coordinates {
                polys.push(polygon(p)?);
            }
            Ok(Geometry::MultiPolygon(MultiPolygon(polys)))
        }
        GeometryValue::GeometryCollection { geometries } => {
            let mut geoms = Vec::with_capacity(geometries.len());
            for g in geometries {
                geoms.push(geometry_ref(g)?);
            }
            Ok(Geometry::GeometryCollection(GeometryCollection(geoms)))
        }
    }
}

/// `geometry` as `geo_types`. Fails on a position of fewer than two
/// numbers, which the crate reads but its conversion can't take.
#[expect(clippy::needless_pass_by_value, reason = "public API takes geojson::Geometry by value")]
pub fn geometry(geometry: geojson::Geometry) -> Result<Geometry<f64>, Error> {
    geometry_ref(&geometry)
}

/// Formats a [`geojson::Error`] without calling `<geojson::Feature as Display>::fmt`
/// (which pulls in `serde_json::Serializer` and `zmij`).
#[must_use]
pub fn format_error(err: &Error) -> String {
    #[cfg(target_family = "wasm")]
    {
        let _ = err;
        "invalid geojson".to_owned()
    }
    #[cfg(not(target_family = "wasm"))]
    match err {
        Error::PositionTooShort(n) => format!("A position must contain two or more elements, but got `{n}`"),
        Error::InvalidGeometryConversion { expected_type, found_type } => {
            format!("Expected type: `{expected_type}`, but found `{found_type}`")
        }
        Error::FeatureHasNoGeometry(_) => {
            "Attempted to convert a feature without a geometry into a geo_types::Geometry".to_owned()
        }
        Error::ExpectedType { expected, actual } => {
            format!("Expected GeoJSON type `{expected}`, found `{actual}`")
        }
        Error::GeometryCollectionWithoutGeometriesKey => {
            "Encountered GeometryCollection with no `geometries` key".to_owned()
        }
        Error::InvalidWriterState(msg) => format!("invalid writer state: {msg}"),
        Error::Io(e) => format!("IO Error: {e}"),
        Error::InvalidGeometryDimensions { dimensions, .. } => {
            format!("Encountered geometry with unexpected coordinates dimensions: {dimensions}")
        }
        Error::GeometryWithoutCoordinatesKey { .. } => "Encountered geometry with no `coordinates` key".to_owned(),
        Error::MalformedGeoJson(_) => "Error while deserializing GeoJSON".to_owned(),
    }
}

impl TryFrom<geojson::Feature> for Feature<f64> {
    type Error = Error;

    fn try_from(feature: geojson::Feature) -> Result<Self, Error> {
        #[cfg(target_family = "wasm")]
        {
            feature_from_ref(&feature)
        }
        #[cfg(not(target_family = "wasm"))]
        Ok(Feature {
            geometry: feature.geometry.map(geometry).transpose()?,
            properties: feature.properties.map(property_map).unwrap_or_default(),
            id: feature.id.map_or(Identifier::Null, Identifier::from),
        })
    }
}

/// The `geojson` crate's feature, with an object of properties and no `id`
/// for a null id or one JSON can't hold (NaN, infinite).
impl From<&Feature<f64>> for geojson::Feature {
    fn from(feature: &Feature<f64>) -> Self {
        let id = match &feature.id {
            Identifier::Null => None,
            Identifier::Uint(u) => Some(Id::Number((*u).into())),
            Identifier::Int(i) => Some(Id::Number((*i).into())),
            Identifier::Double(d) => serde_json::Number::from_f64(*d).map(Id::Number),
            Identifier::String(s) => Some(Id::String(s.clone())),
        };
        geojson::Feature {
            bbox: None,
            geometry: feature.geometry.as_ref().map(|g| geojson::Geometry::new(GeometryValue::from(g))),
            id,
            properties: Some(feature.properties.iter().map(|(k, v)| (k.clone(), Json::from(v))).collect()),
            foreign_members: None,
        }
    }
}

fn number_to_identifier(n: &serde_json::Number) -> Identifier {
    match number(n) {
        Value::Uint(u) => Identifier::Uint(u),
        Value::Int(i) => Identifier::Int(i),
        Value::Double(d) => Identifier::Double(d),
        _ => Identifier::Null,
    }
}

impl From<Id> for Identifier {
    fn from(id: Id) -> Self {
        match id {
            Id::String(s) => Identifier::String(s),
            Id::Number(n) => number_to_identifier(&n),
        }
    }
}

/// A JSON number as `u64` if it is one, else `i64`, else `f64`.
fn number(n: &serde_json::Number) -> Value {
    if let Some(u) = n.as_u64() {
        Value::Uint(u)
    } else if let Some(i) = n.as_i64() {
        Value::Int(i)
    } else {
        Value::Double(n.as_f64().unwrap_or(f64::NAN))
    }
}

fn property_map(object: serde_json::Map<String, Json>) -> PropertyMap {
    object.into_iter().map(|(k, v)| (k, Value::from(v))).collect()
}

impl From<Json> for Value {
    fn from(json: Json) -> Self {
        match json {
            Json::Null => Value::Null,
            Json::Bool(b) => Value::Bool(b),
            Json::Number(n) => number(&n),
            Json::String(s) => Value::String(s),
            Json::Array(values) => {
                let mut array = Vec::with_capacity(values.len());
                array.extend(values.into_iter().map(Value::from));
                Value::Array(array)
            }
            Json::Object(object) => Value::Object(property_map(object)),
        }
    }
}

/// JSON of a value; NaN and infinite doubles, which JSON can't hold, are
/// `null`.
impl From<&Value> for Json {
    fn from(value: &Value) -> Self {
        match value {
            Value::Null => Json::Null,
            Value::Bool(b) => Json::Bool(*b),
            Value::Uint(u) => Json::from(*u),
            Value::Int(i) => Json::from(*i),
            Value::Double(d) => serde_json::Number::from_f64(*d).map_or(Json::Null, Json::Number),
            Value::String(s) => Json::String(s.clone()),
            Value::Array(values) => Json::Array(values.iter().map(Json::from).collect()),
            Value::Object(object) => Json::Object(object.iter().map(|(k, v)| (k.clone(), Json::from(v))).collect()),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn properties_keep_unsigned_signed_and_double_numbers_apart() {
        let feature: geojson::Feature = serde_json::from_value(json!({
            "type": "Feature",
            "geometry": null,
            "properties": {"u": 10, "i": -10, "d": 2.5, "s": "a", "b": true, "n": null, "nested": [5, {"k": "v"}]},
        }))
        .unwrap();
        let feature = Feature::try_from(feature).unwrap();
        assert_eq!(feature.geometry, None);
        let p = &feature.properties;
        assert_eq!(p["u"], Value::Uint(10));
        assert_eq!(p["i"], Value::Int(-10));
        assert_eq!(p["d"], Value::Double(2.5));
        assert_eq!(p["s"], Value::String("a".to_owned()));
        assert_eq!(p["b"], Value::Bool(true));
        assert_eq!(p["n"], Value::Null);
        let object = PropertyMap::from_iter([("k".to_owned(), Value::String("v".to_owned()))]);
        assert_eq!(p["nested"], Value::Array(vec![Value::Uint(5), Value::Object(object)]));
    }

    #[test]
    fn ids_map_to_identifiers_and_back() {
        for (id, identifier) in [
            (json!(1234), Identifier::Uint(1234)),
            (json!(-5), Identifier::Int(-5)),
            (json!(1.5), Identifier::Double(1.5)),
            (json!("abcd"), Identifier::String("abcd".to_owned())),
            (json!(null), Identifier::Null),
        ] {
            let json = json!({"type": "Feature", "id": id, "geometry": {"type": "Point", "coordinates": [1, 2]}});
            let feature = Feature::try_from(serde_json::from_value::<geojson::Feature>(json).unwrap()).unwrap();
            assert_eq!(feature.id, identifier);
            let back = serde_json::to_value(geojson::Feature::from(&feature)).unwrap();
            assert_eq!(back.get("id"), (identifier != Identifier::Null).then_some(&id));
            assert_eq!(back["geometry"], json!({"type": "Point", "coordinates": [1.0, 2.0]}));
        }
    }

    #[test]
    fn a_bare_geometry_is_one_feature() {
        let features = features(r#"{"type": "LineString", "coordinates": [[0, 0], [1, 1]]}"#.parse().unwrap()).unwrap();
        assert_eq!(features.len(), 1);
        assert!(matches!(features[0].geometry, Some(Geometry::LineString(_))));
        assert!(features[0].properties.is_empty());
    }

    /// The crate reads `[1]` as a position, and its conversion would index
    /// its missing second number.
    #[test]
    fn a_short_position_is_an_error() {
        for json in [
            r#"{"type": "LineString", "coordinates": [[1], [2, 3]]}"#,
            r#"{"type": "Polygon", "coordinates": [[[0, 0], [1], [1, 1], [0, 0]]]}"#,
        ] {
            let error = features(json.parse().unwrap()).unwrap_err();
            assert!(matches!(error, Error::PositionTooShort(_)), "{json}: {error}");
        }
    }
}
