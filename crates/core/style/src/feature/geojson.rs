//! GeoJSON features as [`Feature`]s and back.
//!
//! [`parse_str`] and [`parse_slice`] deserialize GeoJSON text directly into
//! [`Feature<f64>`] via streaming serde visitors, avoiding per-coordinate heap
//! allocations (`Vec<f64>`) and intermediate `serde_json::Value` trees.
//! [`features`] and [`geometry`] convert values already parsed with the
//! `geojson` crate. Properties become [`Value`]s, which keep JSON's unsigned,
//! signed and floating-point numbers apart for the expression engine, and ids
//! become [`Identifier`]s.

use std::fmt;

use geo_types::{
    Coord, Geometry, GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon,
};
use geojson::feature::Id;
use geojson::{Error, GeoJson, GeometryValue, Position};
use serde::de::{self, Deserialize, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value as Json;

use super::{Feature, Identifier, PropertyMap, Value};
use crate::collections::VecMap;

/// The top-level object kind of a parsed GeoJSON document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeoJsonKind {
    FeatureCollection,
    Feature,
    Geometry,
}

/// Features deserialized directly from GeoJSON text, together with the
/// document's top-level kind. A bare geometry becomes a single feature without
/// properties or id.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedGeoJson {
    pub kind: GeoJsonKind,
    pub features: Vec<Feature<f64>>,
}

/// Deserializes GeoJSON text directly into [`ParsedGeoJson`].
pub fn parse_str(json: &str) -> Result<ParsedGeoJson, serde_json::Error> {
    serde_json::from_str(json)
}

/// Deserializes UTF-8 GeoJSON bytes directly into [`ParsedGeoJson`].
pub fn parse_slice(json: &[u8]) -> Result<ParsedGeoJson, serde_json::Error> {
    serde_json::from_slice(json)
}

/// The features of `geojson`. A bare geometry is one feature without
/// properties or id.
pub fn features(geojson: GeoJson) -> Result<Vec<Feature<f64>>, Error> {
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

/// `geometry` as `geo_types`. Fails on a position of fewer than two
/// numbers, which the crate reads but its conversion can't take.
pub fn geometry(geometry: geojson::Geometry) -> Result<Geometry<f64>, Error> {
    convert_geometry_value(geometry.value)
}

fn coord_from_position(position: &Position) -> Result<Coord<f64>, Error> {
    let [x, y, ..] = position.as_slice() else {
        return Err(Error::PositionTooShort(position.len()));
    };
    Ok(Coord { x: *x, y: *y })
}

fn line_string_from_positions(positions: &[Position]) -> Result<LineString<f64>, Error> {
    let mut coords = Vec::with_capacity(positions.len());
    for position in positions {
        coords.push(coord_from_position(position)?);
    }
    Ok(LineString(coords))
}

fn polygon_from_rings(rings: &[Vec<Position>]) -> Result<Polygon<f64>, Error> {
    let Some((first, rest)) = rings.split_first() else {
        return Ok(Polygon::new(LineString(Vec::new()), Vec::new()));
    };
    let exterior = line_string_from_positions(first)?;
    let mut interiors = Vec::with_capacity(rest.len());
    for ring in rest {
        interiors.push(line_string_from_positions(ring)?);
    }
    Ok(Polygon::new(exterior, interiors))
}

fn convert_geometry_value(value: GeometryValue) -> Result<Geometry<f64>, Error> {
    match value {
        GeometryValue::Point { coordinates } => Ok(Geometry::Point(Point(coord_from_position(&coordinates)?))),
        GeometryValue::MultiPoint { coordinates } => {
            let mut points = Vec::with_capacity(coordinates.len());
            for position in &coordinates {
                points.push(Point(coord_from_position(position)?));
            }
            Ok(Geometry::MultiPoint(MultiPoint(points)))
        }
        GeometryValue::LineString { coordinates } => {
            Ok(Geometry::LineString(line_string_from_positions(&coordinates)?))
        }
        GeometryValue::MultiLineString { coordinates } => {
            let mut lines = Vec::with_capacity(coordinates.len());
            for line in &coordinates {
                lines.push(line_string_from_positions(line)?);
            }
            Ok(Geometry::MultiLineString(MultiLineString(lines)))
        }
        GeometryValue::Polygon { coordinates } => Ok(Geometry::Polygon(polygon_from_rings(&coordinates)?)),
        GeometryValue::MultiPolygon { coordinates } => {
            let mut polygons = Vec::with_capacity(coordinates.len());
            for rings in &coordinates {
                polygons.push(polygon_from_rings(rings)?);
            }
            Ok(Geometry::MultiPolygon(MultiPolygon(polygons)))
        }
        GeometryValue::GeometryCollection { geometries } => {
            let mut converted = Vec::with_capacity(geometries.len());
            for g in geometries {
                converted.push(convert_geometry_value(g.value)?);
            }
            Ok(Geometry::GeometryCollection(GeometryCollection(converted)))
        }
    }
}

impl TryFrom<geojson::Feature> for Feature<f64> {
    type Error = Error;

    fn try_from(feature: geojson::Feature) -> Result<Self, Error> {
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

impl From<Id> for Identifier {
    fn from(id: Id) -> Self {
        match id {
            Id::String(s) => Identifier::String(s),
            Id::Number(n) => match number(&n) {
                Value::Uint(u) => Identifier::Uint(u),
                Value::Int(i) => Identifier::Int(i),
                Value::Double(d) => Identifier::Double(d),
                _ => Identifier::Null,
            },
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
    let mut pairs = Vec::with_capacity(object.len());
    for (k, v) in object {
        pairs.push((k, Value::from(v)));
    }
    VecMap::from_pairs(pairs)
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

// MARK: - Direct streaming GeoJSON deserializer

/// A GeoJSON position `[x, y, ...]`: reads the first two numbers directly into
/// a `Coord<f64>` and discards any trailing coordinates (such as elevation `z`)
/// without allocating a `Vec<f64>`.
struct GeoCoord(Coord<f64>);

impl<'de> Deserialize<'de> for GeoCoord {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CoordVisitor;

        impl<'de> Visitor<'de> for CoordVisitor {
            type Value = GeoCoord;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a GeoJSON position of at least two numbers")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let Some(x) = seq.next_element::<f64>()? else {
                    return Err(de::Error::custom("position must have at least 2 elements, got 0"));
                };
                let Some(y) = seq.next_element::<f64>()? else {
                    return Err(de::Error::custom("position must have at least 2 elements, got 1"));
                };
                while seq.next_element::<f64>()?.is_some() {}
                Ok(GeoCoord(Coord { x, y }))
            }
        }

        deserializer.deserialize_seq(CoordVisitor)
    }
}

struct GeoMultiPoint(MultiPoint<f64>);

impl<'de> Deserialize<'de> for GeoMultiPoint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MultiPointVisitor;

        impl<'de> Visitor<'de> for MultiPointVisitor {
            type Value = GeoMultiPoint;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of GeoJSON positions")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut points = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(GeoCoord(coord)) = seq.next_element()? {
                    points.push(Point(coord));
                }
                Ok(GeoMultiPoint(MultiPoint(points)))
            }
        }

        deserializer.deserialize_seq(MultiPointVisitor)
    }
}

struct GeoLineString(LineString<f64>);

impl<'de> Deserialize<'de> for GeoLineString {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LineStringVisitor;

        impl<'de> Visitor<'de> for LineStringVisitor {
            type Value = GeoLineString;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of GeoJSON positions")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut coords = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(GeoCoord(coord)) = seq.next_element()? {
                    coords.push(coord);
                }
                Ok(GeoLineString(LineString(coords)))
            }
        }

        deserializer.deserialize_seq(LineStringVisitor)
    }
}

struct GeoMultiLineString(MultiLineString<f64>);

impl<'de> Deserialize<'de> for GeoMultiLineString {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MultiLineStringVisitor;

        impl<'de> Visitor<'de> for MultiLineStringVisitor {
            type Value = GeoMultiLineString;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of GeoJSON line strings")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut lines = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(GeoLineString(line)) = seq.next_element()? {
                    lines.push(line);
                }
                Ok(GeoMultiLineString(MultiLineString(lines)))
            }
        }

        deserializer.deserialize_seq(MultiLineStringVisitor)
    }
}

struct GeoPolygon(Polygon<f64>);

impl<'de> Deserialize<'de> for GeoPolygon {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct PolygonVisitor;

        impl<'de> Visitor<'de> for PolygonVisitor {
            type Value = GeoPolygon;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of GeoJSON polygon rings")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let Some(GeoLineString(exterior)) = seq.next_element()? else {
                    return Ok(GeoPolygon(Polygon::new(LineString(Vec::new()), Vec::new())));
                };
                let mut interiors = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(GeoLineString(ring)) = seq.next_element()? {
                    interiors.push(ring);
                }
                Ok(GeoPolygon(Polygon::new(exterior, interiors)))
            }
        }

        deserializer.deserialize_seq(PolygonVisitor)
    }
}

struct GeoMultiPolygon(MultiPolygon<f64>);

impl<'de> Deserialize<'de> for GeoMultiPolygon {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MultiPolygonVisitor;

        impl<'de> Visitor<'de> for MultiPolygonVisitor {
            type Value = GeoMultiPolygon;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of GeoJSON polygons")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut polygons = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(GeoPolygon(polygon)) = seq.next_element()? {
                    polygons.push(polygon);
                }
                Ok(GeoMultiPolygon(MultiPolygon(polygons)))
            }
        }

        deserializer.deserialize_seq(MultiPolygonVisitor)
    }
}

struct GeoGeometryCollection(GeometryCollection<f64>);

impl<'de> Deserialize<'de> for GeoGeometryCollection {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CollectionVisitor;

        impl<'de> Visitor<'de> for CollectionVisitor {
            type Value = GeoGeometryCollection;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of GeoJSON geometries")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut geometries = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(DirectGeometry(geometry)) = seq.next_element()? {
                    geometries.push(geometry);
                }
                Ok(GeoGeometryCollection(GeometryCollection(geometries)))
            }
        }

        deserializer.deserialize_seq(CollectionVisitor)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GeometryKind {
    Point,
    MultiPoint,
    LineString,
    MultiLineString,
    Polygon,
    MultiPolygon,
    GeometryCollection,
}

impl GeometryKind {
    fn from_str(s: &str) -> Option<Self> {
        match s {
            "Point" => Some(Self::Point),
            "MultiPoint" => Some(Self::MultiPoint),
            "LineString" => Some(Self::LineString),
            "MultiLineString" => Some(Self::MultiLineString),
            "Polygon" => Some(Self::Polygon),
            "MultiPolygon" => Some(Self::MultiPolygon),
            "GeometryCollection" => Some(Self::GeometryCollection),
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for GeometryKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KindVisitor;

        impl Visitor<'_> for KindVisitor {
            type Value = GeometryKind;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a GeoJSON geometry type")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                GeometryKind::from_str(v).ok_or_else(|| de::Error::custom(format!("unknown geometry type \"{v}\"")))
            }
        }

        deserializer.deserialize_str(KindVisitor)
    }
}

/// Deserializes a `"coordinates"` value directly into the matching
/// [`Geometry<f64>`] variant once its [`GeometryKind`] is known.
struct CoordsSeed(GeometryKind);

impl<'de> DeserializeSeed<'de> for CoordsSeed {
    type Value = Geometry<f64>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        match self.0 {
            GeometryKind::Point => Ok(Geometry::Point(Point(GeoCoord::deserialize(deserializer)?.0))),
            GeometryKind::MultiPoint => Ok(Geometry::MultiPoint(GeoMultiPoint::deserialize(deserializer)?.0)),
            GeometryKind::LineString => Ok(Geometry::LineString(GeoLineString::deserialize(deserializer)?.0)),
            GeometryKind::MultiLineString => {
                Ok(Geometry::MultiLineString(GeoMultiLineString::deserialize(deserializer)?.0))
            }
            GeometryKind::Polygon => Ok(Geometry::Polygon(GeoPolygon::deserialize(deserializer)?.0)),
            GeometryKind::MultiPolygon => Ok(Geometry::MultiPolygon(GeoMultiPolygon::deserialize(deserializer)?.0)),
            GeometryKind::GeometryCollection => {
                Err(de::Error::custom("GeometryCollection must have \"geometries\", not \"coordinates\""))
            }
        }
    }
}

struct DirectGeometry(Geometry<f64>);

impl<'de> Deserialize<'de> for DirectGeometry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        enum Field {
            Type,
            Coordinates,
            Geometries,
            Other,
        }

        impl<'de> Deserialize<'de> for Field {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct FieldVisitor;

                impl Visitor<'_> for FieldVisitor {
                    type Value = Field;

                    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                        f.write_str("a GeoJSON geometry field name")
                    }

                    fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                        Ok(match v {
                            "type" => Field::Type,
                            "coordinates" => Field::Coordinates,
                            "geometries" => Field::Geometries,
                            _ => Field::Other,
                        })
                    }
                }

                deserializer.deserialize_identifier(FieldVisitor)
            }
        }

        struct GeometryVisitor;

        impl<'de> Visitor<'de> for GeometryVisitor {
            type Value = DirectGeometry;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a GeoJSON geometry object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut kind: Option<GeometryKind> = None;
                let mut geometry: Option<Geometry<f64>> = None;
                let mut pending_coords: Option<Json> = None;
                let mut pending_geoms: Option<Json> = None;

                while let Some(field) = map.next_key::<Field>()? {
                    match field {
                        Field::Type => {
                            if kind.is_some() {
                                return Err(de::Error::duplicate_field("type"));
                            }
                            kind = Some(map.next_value()?);
                        }
                        Field::Coordinates => match kind {
                            Some(GeometryKind::GeometryCollection) => {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                            Some(k) => {
                                if geometry.is_some() {
                                    return Err(de::Error::duplicate_field("coordinates"));
                                }
                                geometry = Some(map.next_value_seed(CoordsSeed(k))?);
                            }
                            None => {
                                if pending_coords.is_some() {
                                    return Err(de::Error::duplicate_field("coordinates"));
                                }
                                pending_coords = Some(map.next_value()?);
                            }
                        },
                        Field::Geometries => match kind {
                            Some(GeometryKind::GeometryCollection) => {
                                if geometry.is_some() {
                                    return Err(de::Error::duplicate_field("geometries"));
                                }
                                let GeoGeometryCollection(gc) = map.next_value()?;
                                geometry = Some(Geometry::GeometryCollection(gc));
                            }
                            Some(_) => {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                            None => {
                                if pending_geoms.is_some() {
                                    return Err(de::Error::duplicate_field("geometries"));
                                }
                                pending_geoms = Some(map.next_value()?);
                            }
                        },
                        Field::Other => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }

                let kind = kind.ok_or_else(|| de::Error::missing_field("type"))?;
                if let Some(geometry) = geometry {
                    return Ok(DirectGeometry(geometry));
                }
                finish_geometry(kind, pending_coords, pending_geoms).map(DirectGeometry)
            }
        }

        deserializer.deserialize_map(GeometryVisitor)
    }
}

fn finish_geometry<E: de::Error>(
    kind: GeometryKind,
    pending_coords: Option<Json>,
    pending_geoms: Option<Json>,
) -> Result<Geometry<f64>, E> {
    if kind == GeometryKind::GeometryCollection {
        let value = pending_geoms.ok_or_else(|| de::Error::missing_field("geometries"))?;
        let GeoGeometryCollection(gc) = serde_json::from_value(value).map_err(de::Error::custom)?;
        Ok(Geometry::GeometryCollection(gc))
    } else {
        let value = pending_coords.ok_or_else(|| de::Error::missing_field("coordinates"))?;
        CoordsSeed(kind).deserialize(value).map_err(de::Error::custom)
    }
}

struct DirectValue(Value);

impl<'de> Deserialize<'de> for DirectValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ValueVisitor;

        impl<'de> Visitor<'de> for ValueVisitor {
            type Value = DirectValue;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any valid JSON value")
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(DirectValue(Value::Null))
            }

            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(DirectValue(Value::Bool(v)))
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(DirectValue(Value::Uint(v)))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(DirectValue(if let Ok(u) = u64::try_from(v) { Value::Uint(u) } else { Value::Int(v) }))
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                Ok(DirectValue(Value::Double(v)))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(DirectValue(Value::String(v.to_owned())))
            }

            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(DirectValue(Value::String(v)))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut array = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(DirectValue(item)) = seq.next_element()? {
                    array.push(item);
                }
                Ok(DirectValue(Value::Array(array)))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                Ok(DirectValue(Value::Object(deserialize_property_map(map)?)))
            }
        }

        deserializer.deserialize_any(ValueVisitor)
    }
}

fn deserialize_property_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<PropertyMap, A::Error> {
    let mut pairs = Vec::with_capacity(map.size_hint().unwrap_or(0));
    while let Some((key, DirectValue(value))) = map.next_entry::<String, DirectValue>()? {
        pairs.push((key, value));
    }
    Ok(VecMap::from_pairs(pairs))
}

struct DirectPropertyMap(PropertyMap);

impl<'de> Deserialize<'de> for DirectPropertyMap {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MapVisitor;

        impl<'de> Visitor<'de> for MapVisitor {
            type Value = DirectPropertyMap;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a GeoJSON properties object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                deserialize_property_map(map).map(DirectPropertyMap)
            }
        }

        deserializer.deserialize_map(MapVisitor)
    }
}

struct DirectId(Identifier);

impl<'de> Deserialize<'de> for DirectId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct IdVisitor;

        impl Visitor<'_> for IdVisitor {
            type Value = DirectId;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a GeoJSON feature id (string, number, or null)")
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(DirectId(Identifier::Null))
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(DirectId(Identifier::Uint(v)))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(DirectId(if let Ok(u) = u64::try_from(v) { Identifier::Uint(u) } else { Identifier::Int(v) }))
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                Ok(DirectId(Identifier::Double(v)))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(DirectId(Identifier::String(v.to_owned())))
            }

            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(DirectId(Identifier::String(v)))
            }
        }

        deserializer.deserialize_any(IdVisitor)
    }
}

struct FeatureTypeTag;

impl<'de> Deserialize<'de> for FeatureTypeTag {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TagVisitor;

        impl Visitor<'_> for TagVisitor {
            type Value = FeatureTypeTag;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("the string \"Feature\"")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                if v == "Feature" {
                    Ok(FeatureTypeTag)
                } else {
                    Err(de::Error::custom(format!("expected type \"Feature\", got \"{v}\"")))
                }
            }
        }

        deserializer.deserialize_str(TagVisitor)
    }
}

struct DirectFeature(Feature<f64>);

impl<'de> Deserialize<'de> for DirectFeature {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        enum Field {
            Type,
            Geometry,
            Properties,
            Id,
            Other,
        }

        impl<'de> Deserialize<'de> for Field {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct FieldVisitor;

                impl Visitor<'_> for FieldVisitor {
                    type Value = Field;

                    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                        f.write_str("a GeoJSON Feature field name")
                    }

                    fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                        Ok(match v {
                            "type" => Field::Type,
                            "geometry" => Field::Geometry,
                            "properties" => Field::Properties,
                            "id" => Field::Id,
                            _ => Field::Other,
                        })
                    }
                }

                deserializer.deserialize_identifier(FieldVisitor)
            }
        }

        struct FeatureVisitor;

        impl<'de> Visitor<'de> for FeatureVisitor {
            type Value = DirectFeature;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a GeoJSON Feature object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut has_type = false;
                let mut geometry: Option<Geometry<f64>> = None;
                let mut seen_geometry = false;
                let mut properties: Option<PropertyMap> = None;
                let mut seen_properties = false;
                let mut id: Option<Identifier> = None;

                while let Some(field) = map.next_key::<Field>()? {
                    match field {
                        Field::Type => {
                            if has_type {
                                return Err(de::Error::duplicate_field("type"));
                            }
                            let _ = map.next_value::<FeatureTypeTag>()?;
                            has_type = true;
                        }
                        Field::Geometry => {
                            if seen_geometry {
                                return Err(de::Error::duplicate_field("geometry"));
                            }
                            geometry = map.next_value::<Option<DirectGeometry>>()?.map(|g| g.0);
                            seen_geometry = true;
                        }
                        Field::Properties => {
                            if seen_properties {
                                return Err(de::Error::duplicate_field("properties"));
                            }
                            properties = map.next_value::<Option<DirectPropertyMap>>()?.map(|p| p.0);
                            seen_properties = true;
                        }
                        Field::Id => {
                            if id.is_some() {
                                return Err(de::Error::duplicate_field("id"));
                            }
                            id = Some(map.next_value::<DirectId>()?.0);
                        }
                        Field::Other => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }

                if !has_type {
                    return Err(de::Error::missing_field("type"));
                }
                Ok(DirectFeature(Feature {
                    geometry,
                    properties: properties.unwrap_or_default(),
                    id: id.unwrap_or(Identifier::Null),
                }))
            }
        }

        deserializer.deserialize_map(FeatureVisitor)
    }
}

struct DirectFeatureVec(Vec<Feature<f64>>);

impl<'de> Deserialize<'de> for DirectFeatureVec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FeatureVecVisitor;

        impl<'de> Visitor<'de> for FeatureVecVisitor {
            type Value = DirectFeatureVec;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of GeoJSON Feature objects")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut features = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(DirectFeature(feature)) = seq.next_element()? {
                    features.push(feature);
                }
                Ok(DirectFeatureVec(features))
            }
        }

        deserializer.deserialize_seq(FeatureVecVisitor)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TopKind {
    FeatureCollection,
    Feature,
    Geometry(GeometryKind),
}

impl<'de> Deserialize<'de> for TopKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TopKindVisitor;

        impl Visitor<'_> for TopKindVisitor {
            type Value = TopKind;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a GeoJSON type (FeatureCollection, Feature, or Geometry)")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                match v {
                    "FeatureCollection" => Ok(TopKind::FeatureCollection),
                    "Feature" => Ok(TopKind::Feature),
                    other => GeometryKind::from_str(other)
                        .map(TopKind::Geometry)
                        .ok_or_else(|| de::Error::custom(format!("unknown GeoJSON type \"{other}\""))),
                }
            }
        }

        deserializer.deserialize_str(TopKindVisitor)
    }
}

impl<'de> Deserialize<'de> for ParsedGeoJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        enum Field {
            Type,
            Features,
            Geometry,
            Properties,
            Id,
            Coordinates,
            Geometries,
            Other,
        }

        impl<'de> Deserialize<'de> for Field {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct FieldVisitor;

                impl Visitor<'_> for FieldVisitor {
                    type Value = Field;

                    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                        f.write_str("a GeoJSON field name")
                    }

                    fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                        Ok(match v {
                            "type" => Field::Type,
                            "features" => Field::Features,
                            "geometry" => Field::Geometry,
                            "properties" => Field::Properties,
                            "id" => Field::Id,
                            "coordinates" => Field::Coordinates,
                            "geometries" => Field::Geometries,
                            _ => Field::Other,
                        })
                    }
                }

                deserializer.deserialize_identifier(FieldVisitor)
            }
        }

        struct TopVisitor;

        impl<'de> Visitor<'de> for TopVisitor {
            type Value = ParsedGeoJson;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a GeoJSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut kind: Option<TopKind> = None;

                // Streamed fields populated directly once `kind` is known.
                let mut features: Option<Vec<Feature<f64>>> = None;
                let mut feature_geometry: Option<Option<Geometry<f64>>> = None;
                let mut feature_properties: Option<Option<PropertyMap>> = None;
                let mut feature_id: Option<Identifier> = None;
                let mut bare_geometry: Option<Geometry<f64>> = None;

                // Rare fallback buffers for keys appearing before `"type"`.
                let mut pending_features: Option<Json> = None;
                let mut pending_geometry: Option<Json> = None;
                let mut pending_properties: Option<Json> = None;
                let mut pending_id: Option<Json> = None;
                let mut pending_coords: Option<Json> = None;
                let mut pending_geoms: Option<Json> = None;

                while let Some(field) = map.next_key::<Field>()? {
                    match field {
                        Field::Type => {
                            if kind.is_some() {
                                return Err(de::Error::duplicate_field("type"));
                            }
                            kind = Some(map.next_value()?);
                        }
                        Field::Features => match kind {
                            Some(TopKind::FeatureCollection) => {
                                if features.is_some() || pending_features.is_some() {
                                    return Err(de::Error::duplicate_field("features"));
                                }
                                features = Some(map.next_value::<DirectFeatureVec>()?.0);
                            }
                            Some(_) => {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                            None => {
                                if pending_features.is_some() {
                                    return Err(de::Error::duplicate_field("features"));
                                }
                                pending_features = Some(map.next_value()?);
                            }
                        },
                        Field::Geometry => match kind {
                            Some(TopKind::Feature) => {
                                if feature_geometry.is_some() || pending_geometry.is_some() {
                                    return Err(de::Error::duplicate_field("geometry"));
                                }
                                feature_geometry = Some(map.next_value::<Option<DirectGeometry>>()?.map(|g| g.0));
                            }
                            Some(_) => {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                            None => {
                                if pending_geometry.is_some() {
                                    return Err(de::Error::duplicate_field("geometry"));
                                }
                                pending_geometry = Some(map.next_value()?);
                            }
                        },
                        Field::Properties => match kind {
                            Some(TopKind::Feature) => {
                                if feature_properties.is_some() || pending_properties.is_some() {
                                    return Err(de::Error::duplicate_field("properties"));
                                }
                                feature_properties = Some(map.next_value::<Option<DirectPropertyMap>>()?.map(|p| p.0));
                            }
                            Some(_) => {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                            None => {
                                if pending_properties.is_some() {
                                    return Err(de::Error::duplicate_field("properties"));
                                }
                                pending_properties = Some(map.next_value()?);
                            }
                        },
                        Field::Id => match kind {
                            Some(TopKind::Feature) => {
                                if feature_id.is_some() || pending_id.is_some() {
                                    return Err(de::Error::duplicate_field("id"));
                                }
                                feature_id = Some(map.next_value::<DirectId>()?.0);
                            }
                            Some(_) => {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                            None => {
                                if pending_id.is_some() {
                                    return Err(de::Error::duplicate_field("id"));
                                }
                                pending_id = Some(map.next_value()?);
                            }
                        },
                        Field::Coordinates => match kind {
                            Some(TopKind::Geometry(geom_kind)) if geom_kind != GeometryKind::GeometryCollection => {
                                if bare_geometry.is_some() || pending_coords.is_some() {
                                    return Err(de::Error::duplicate_field("coordinates"));
                                }
                                bare_geometry = Some(map.next_value_seed(CoordsSeed(geom_kind))?);
                            }
                            Some(_) => {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                            None => {
                                if pending_coords.is_some() {
                                    return Err(de::Error::duplicate_field("coordinates"));
                                }
                                pending_coords = Some(map.next_value()?);
                            }
                        },
                        Field::Geometries => match kind {
                            Some(TopKind::Geometry(GeometryKind::GeometryCollection)) => {
                                if bare_geometry.is_some() || pending_geoms.is_some() {
                                    return Err(de::Error::duplicate_field("geometries"));
                                }
                                let GeoGeometryCollection(gc) = map.next_value()?;
                                bare_geometry = Some(Geometry::GeometryCollection(gc));
                            }
                            Some(_) => {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                            None => {
                                if pending_geoms.is_some() {
                                    return Err(de::Error::duplicate_field("geometries"));
                                }
                                pending_geoms = Some(map.next_value()?);
                            }
                        },
                        Field::Other => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }

                let kind = kind.ok_or_else(|| de::Error::missing_field("type"))?;
                match kind {
                    TopKind::FeatureCollection => {
                        let features = match (features, pending_features) {
                            (Some(features), _) => features,
                            (None, Some(value)) => {
                                serde_json::from_value::<DirectFeatureVec>(value).map_err(de::Error::custom)?.0
                            }
                            (None, None) => return Err(de::Error::missing_field("features")),
                        };
                        Ok(ParsedGeoJson { kind: GeoJsonKind::FeatureCollection, features })
                    }
                    TopKind::Feature => {
                        let geometry = match (feature_geometry, pending_geometry) {
                            (Some(geometry), _) => geometry,
                            (None, Some(value)) => serde_json::from_value::<Option<DirectGeometry>>(value)
                                .map_err(de::Error::custom)?
                                .map(|g| g.0),
                            (None, None) => None,
                        };
                        let properties = match (feature_properties, pending_properties) {
                            (Some(properties), _) => properties.unwrap_or_default(),
                            (None, Some(value)) => serde_json::from_value::<Option<DirectPropertyMap>>(value)
                                .map_err(de::Error::custom)?
                                .map(|p| p.0)
                                .unwrap_or_default(),
                            (None, None) => PropertyMap::default(),
                        };
                        let id = match (feature_id, pending_id) {
                            (Some(id), _) => id,
                            (None, Some(value)) => {
                                serde_json::from_value::<DirectId>(value).map_err(de::Error::custom)?.0
                            }
                            (None, None) => Identifier::Null,
                        };
                        Ok(ParsedGeoJson {
                            kind: GeoJsonKind::Feature,
                            features: vec![Feature { geometry, properties, id }],
                        })
                    }
                    TopKind::Geometry(geom_kind) => {
                        let geometry = match bare_geometry {
                            Some(geometry) => geometry,
                            None => finish_geometry(geom_kind, pending_coords, pending_geoms)?,
                        };
                        Ok(ParsedGeoJson { kind: GeoJsonKind::Geometry, features: vec![Feature::new(geometry)] })
                    }
                }
            }
        }

        deserializer.deserialize_map(TopVisitor)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn properties_keep_unsigned_signed_and_double_numbers_apart() {
        let raw = json!({
            "type": "Feature",
            "geometry": null,
            "properties": {"u": 10, "i": -10, "d": 2.5, "s": "a", "b": true, "n": null, "nested": [5, {"k": "v"}]},
        });
        let feature: geojson::Feature = serde_json::from_value(raw.clone()).unwrap();
        let feature = Feature::try_from(feature).unwrap();
        let direct = parse_str(&raw.to_string()).unwrap();
        assert_eq!(direct.kind, GeoJsonKind::Feature);
        assert_eq!(direct.features, vec![feature.clone()]);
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
            let feature = Feature::try_from(serde_json::from_value::<geojson::Feature>(json.clone()).unwrap()).unwrap();
            let direct = parse_str(&json.to_string()).unwrap();
            assert_eq!(direct.features, vec![feature.clone()]);
            assert_eq!(feature.id, identifier);
            let back = serde_json::to_value(geojson::Feature::from(&feature)).unwrap();
            assert_eq!(back.get("id"), (identifier != Identifier::Null).then_some(&id));
            assert_eq!(back["geometry"], json!({"type": "Point", "coordinates": [1.0, 2.0]}));
        }
    }

    #[test]
    fn a_bare_geometry_is_one_feature() {
        let text = r#"{"type": "LineString", "coordinates": [[0, 0], [1, 1]]}"#;
        let parsed = features(text.parse().unwrap()).unwrap();
        let direct = parse_str(text).unwrap();
        assert_eq!(direct.kind, GeoJsonKind::Geometry);
        assert_eq!(direct.features, parsed);
        assert_eq!(parsed.len(), 1);
        assert!(matches!(parsed[0].geometry, Some(Geometry::LineString(_))));
        assert!(parsed[0].properties.is_empty());
    }

    /// The crate reads `[1]` as a position in lines and polygons, and its
    /// conversion would index its missing second number.
    #[test]
    fn a_short_position_is_an_error() {
        for json in [
            r#"{"type": "LineString", "coordinates": [[1], [2, 3]]}"#,
            r#"{"type": "Polygon", "coordinates": [[[0, 0], [1], [1, 1], [0, 0]]]}"#,
        ] {
            let error = features(json.parse().unwrap()).unwrap_err();
            assert!(matches!(error, Error::PositionTooShort(_)), "{json}: {error}");
            let direct_err = parse_str(json).unwrap_err();
            assert!(direct_err.is_data(), "{json}: {direct_err}");
        }
        for json in [r#"{"type": "Point", "coordinates": [1]}"#, r#"{"type": "Point", "coordinates": []}"#] {
            let direct_err = parse_str(json).unwrap_err();
            assert!(direct_err.is_data(), "{json}: {direct_err}");
        }
    }

    #[test]
    fn direct_parse_matches_geojson_crate_for_all_geometry_types_and_3d_coords() {
        let doc = json!({
            "type": "FeatureCollection",
            "bbox": [-180, -90, 180, 90],
            "foreign": {"ignored": [1, 2, 3]},
            "features": [
                {
                    "type": "Feature",
                    "id": 1,
                    "properties": {"z_ignored": true, "a": 1, "b": -2},
                    "geometry": {"type": "Point", "coordinates": [10.5, 20.5, 100.0, 4.0]}
                },
                {
                    "type": "Feature",
                    "properties": null,
                    "geometry": {"type": "MultiPoint", "coordinates": [[1, 2, 3], [4, 5]]}
                },
                {
                    "type": "Feature",
                    "geometry": {"type": "LineString", "coordinates": [[0, 0, 10], [1, 1, 20]]}
                },
                {
                    "type": "Feature",
                    "geometry": {"type": "MultiLineString", "coordinates": [[[0, 0], [1, 1]], [[2, 2], [3, 3]]]}
                },
                {
                    "type": "Feature",
                    "geometry": {
                        "type": "Polygon",
                        "coordinates": [
                            [[0, 0, 1], [10, 0, 1], [10, 10, 1], [0, 10, 1], [0, 0, 1]],
                            [[2, 2], [2, 4], [4, 4], [4, 2], [2, 2]]
                        ]
                    }
                },
                {
                    "type": "Feature",
                    "geometry": {"type": "Polygon", "coordinates": []}
                },
                {
                    "type": "Feature",
                    "geometry": {
                        "type": "MultiPolygon",
                        "coordinates": [
                            [[[0, 0], [1, 0], [1, 1], [0, 0]]],
                            [[[2, 2], [3, 2], [3, 3], [2, 2]]]
                        ]
                    }
                },
                {
                    "type": "Feature",
                    "geometry": {
                        "type": "GeometryCollection",
                        "geometries": [
                            {"type": "Point", "coordinates": [1, 2, 3]},
                            {"type": "LineString", "coordinates": [[0, 0], [5, 5]]}
                        ]
                    }
                }
            ]
        });
        let text = doc.to_string();
        let via_geojson = features(text.parse().unwrap()).unwrap();
        let direct = parse_slice(text.as_bytes()).unwrap();
        assert_eq!(direct.kind, GeoJsonKind::FeatureCollection);
        assert_eq!(direct.features, via_geojson);
    }

    #[test]
    fn direct_parse_handles_out_of_order_keys_and_foreign_members() {
        let cases = [
            r#"{"coordinates": [11.1, 22.2, 33.3], "type": "Point"}"#,
            r#"{"geometries": [{"coordinates": [1, 2], "type": "Point"}], "type": "GeometryCollection"}"#,
            r#"{"properties": {"k": "v"}, "geometry": {"coordinates": [3, 4], "type": "Point"}, "id": "f1", "type": "Feature"}"#,
            r#"{"features": [{"geometry": {"coordinates": [5, 6], "type": "Point"}, "type": "Feature"}], "type": "FeatureCollection"}"#,
        ];
        for text in cases {
            let via_geojson = features(text.parse().unwrap()).unwrap();
            let direct = parse_str(text).unwrap();
            assert_eq!(direct.features, via_geojson, "{text}");
        }
        // Foreign member sharing a GeoJSON key name before `"type"` is ignored.
        let with_foreign = r#"{"features": "foreign", "properties": {"k": "v"}, "geometry": {"coordinates": [3, 4], "type": "Point"}, "id": "f1", "type": "Feature"}"#;
        let direct = parse_str(with_foreign).unwrap();
        assert_eq!(direct.kind, GeoJsonKind::Feature);
        assert_eq!(direct.features.len(), 1);
        assert_eq!(direct.features[0].id, Identifier::String("f1".to_owned()));
        assert_eq!(direct.features[0].geometry, Some(Geometry::Point(Point::new(3.0, 4.0))));
        assert_eq!(direct.features[0].properties.get("k"), Some(&Value::String("v".to_owned())));
    }

    #[test]
    fn direct_parse_rejects_invalid_geojson() {
        let invalid = [
            r#"{"type": "Unknown"}"#,
            r#"{"features": []}"#,
            r#"{"type": "FeatureCollection"}"#,
            r#"{"type": "FeatureCollection", "features": null}"#,
            r#"{"type": "FeatureCollection", "features": [{"type": "Point", "coordinates": [0, 0]}]}"#,
            r#"{"type": "Feature", "properties": 42, "geometry": null}"#,
            r#"{"type": "Feature", "id": true, "geometry": null}"#,
            r#"{"type": "Point"}"#,
            r#"{"type": "GeometryCollection", "coordinates": [0, 0]}"#,
        ];
        for text in invalid {
            let err = parse_str(text).unwrap_err();
            assert!(err.is_data(), "{text}: {err}");
        }
        assert!(!parse_str("{not json").unwrap_err().is_data());
    }
}
