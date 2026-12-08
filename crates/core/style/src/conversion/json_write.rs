//! Compact JSON and GeoJSON serialization without `serde_json::Serializer`
//! (`zmij`) or `geojson`'s serde glue.

#[cfg(not(target_family = "wasm"))]
use std::fmt::Write as _;

use geo_types::{Coord, Geometry, LineString, Polygon};
pub use mln_wire::json::{Object as BorrowedJsonObject, Value as BorrowedJson};

pub use crate::conversion::borrowed::members as borrowed_members;
use crate::conversion::borrowed::{Json, borrowed_json_to_value};
use crate::expression::value::{Value as ExprValue, to_feature_value};
use crate::feature::{Feature, Identifier, Value};
use crate::string::to_string_double;

/// Parses `json` into a borrowed JSON tree without allocating a
/// `serde_json::Value` (`indexmap`).
pub fn parse_borrowed(json: &str) -> Result<BorrowedJson<'_>, String> {
    mln_wire::json::parse(json)
}

/// Parses `json` into a [`Value`] via `serde_json_borrow`.
pub fn parse_value(json: &str) -> Result<Value, String> {
    let borrowed = parse_borrowed(json)?;
    Ok(borrowed_json_to_value(&borrowed))
}

/// Appends `s` as a JSON-quoted string (RFC 8259).
pub fn write_str(out: &mut String, s: &str) {
    out.push('"');
    let mut start = 0usize;
    for (i, b) in s.bytes().enumerate() {
        let esc = match b {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            0x08 => "\\b",
            0x0c => "\\f",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0x00..=0x1f => "",
            _ => continue,
        };
        if start < i {
            out.push_str(&s[start..i]);
        }
        if esc.is_empty() {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            out.push_str("\\u00");
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 0x0f)]));
        } else {
            out.push_str(esc);
        }
        start = i + 1;
    }
    if start < s.len() {
        out.push_str(&s[start..]);
    }
    out.push('"');
}

/// Appends a finite `f64` matching `serde_json`'s number formatting (ensuring
/// floats include a decimal point unless scientific notation is used), or
/// `null` for NaN/infinity.
pub fn write_f64(out: &mut String, value: f64) {
    if !value.is_finite() {
        out.push_str("null");
        return;
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let start = out.len();
        let _ = write!(out, "{value}");
        if !out[start..].bytes().any(|b| matches!(b, b'.' | b'e' | b'E')) {
            out.push_str(".0");
        }
    }
    #[cfg(target_family = "wasm")]
    {
        if value == 0.0 {
            out.push_str(if value.is_sign_negative() { "-0.0" } else { "0.0" });
            return;
        }
        let s = to_string_double(value);
        out.push_str(&s);
        if !s.bytes().any(|b| matches!(b, b'.' | b'e' | b'E')) {
            out.push_str(".0");
        }
    }
}

fn write_js_f64(out: &mut String, d: f64) {
    if d.is_finite() {
        out.push_str(&to_string_double(d));
    } else {
        out.push_str("null");
    }
}

fn write_u64(out: &mut String, mut n: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    for &b in &buf[i..] {
        out.push(char::from(b));
    }
}

fn write_i64(out: &mut String, n: i64) {
    if n < 0 {
        out.push('-');
    }
    write_u64(out, n.unsigned_abs());
}

fn write_value_inner(out: &mut String, value: &Value, js: bool) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Uint(u) => write_u64(out, *u),
        Value::Int(i) => write_i64(out, *i),
        Value::Double(d) => {
            if js {
                write_js_f64(out, *d);
            } else {
                write_f64(out, *d);
            }
        }
        Value::String(s) => write_str(out, s),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value_inner(out, item, js);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_str(out, k);
                out.push(':');
                write_value_inner(out, v, js);
            }
            out.push('}');
        }
    }
}

/// Appends a `mln_style::feature::Value` as compact JSON.
pub fn write_value(out: &mut String, value: &Value) {
    write_value_inner(out, value, false);
}

/// Serializes an ordered slice of `(key, value)` object entries to compact JSON,
/// preserving entry order.
#[must_use]
pub fn object_entries_to_string(entries: &[(String, Value)]) -> String {
    let mut out = String::new();
    out.push('{');
    for (i, (k, v)) in entries.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_str(&mut out, k);
        out.push(':');
        write_value(&mut out, v);
    }
    out.push('}');
    out
}

/// Serializes a [`Value`] to compact JSON.
#[must_use]
pub fn value_to_string(value: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, value);
    out
}

/// Appends a `serde_json_borrow::Value` as compact JSON.
pub fn write_borrowed(out: &mut String, value: &Json<'_>) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Number(n) => {
            if let Some(u) = n.as_u64() {
                write_u64(out, u);
            } else if let Some(i) = n.as_i64() {
                write_i64(out, i);
            } else {
                write_f64(out, n.as_f64());
            }
        }
        Json::Str(s) => write_str(out, s),
        Json::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_borrowed(out, item);
            }
            out.push(']');
        }
        Json::Object(obj) => {
            out.push('{');
            for (i, (k, v)) in obj.as_vec().iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_str(out, k);
                out.push(':');
                write_borrowed(out, v);
            }
            out.push('}');
        }
    }
}

/// Serializes a borrowed JSON value to compact JSON text.
#[must_use]
pub fn borrowed_to_string(value: &Json<'_>) -> String {
    let mut out = String::new();
    write_borrowed(&mut out, value);
    out
}

/// Appends a [`Value`] using ECMAScript's `JSON.stringify` number formatting
/// (`to_string_double`, with `null` for non-finite numbers).
pub fn write_value_js(out: &mut String, value: &Value) {
    write_value_inner(out, value, true);
}

/// Appends an expression [`ExprValue`] matching ECMAScript `JSON.stringify`
/// (including `Color::stringify()`, `Padding` as `[t, r, b, l]`, etc.).
pub fn write_expr_value_js(out: &mut String, value: &ExprValue) {
    match value {
        ExprValue::Null => out.push_str("null"),
        ExprValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        ExprValue::Number(n) => write_js_f64(out, *n),
        ExprValue::String(s) => write_str(out, s),
        ExprValue::Color(c) => write_str(out, &c.stringify()),
        ExprValue::ColorArray(v) => {
            out.push('[');
            for (i, c) in v.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_str(out, &c.stringify());
            }
            out.push(']');
        }
        ExprValue::Collator(_) => {
            debug_assert!(false, "stringify of a Collator");
            out.push_str("null");
        }
        ExprValue::NumberArray(_)
        | ExprValue::Padding(_)
        | ExprValue::ProjectionDefinition(_)
        | ExprValue::VariableAnchorOffsetCollection(_)
        | ExprValue::Formatted(_)
        | ExprValue::Image(_) => write_value_js(out, &to_feature_value(value)),
        ExprValue::Array(arr) => {
            out.push('[');
            for (i, item) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_expr_value_js(out, item);
            }
            out.push(']');
        }
        ExprValue::Object(obj) => {
            out.push('{');
            for (i, (k, v)) in obj.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_str(out, k);
                out.push(':');
                write_expr_value_js(out, v);
            }
            out.push('}');
        }
    }
}

/// Serializes an expression [`ExprValue`] matching ECMAScript `JSON.stringify`.
#[must_use]
pub fn stringify_expr_value(value: &ExprValue) -> String {
    let mut out = String::new();
    write_expr_value_js(&mut out, value);
    out
}

fn write_coord(out: &mut String, c: Coord<f64>) {
    out.push('[');
    write_f64(out, c.x);
    out.push(',');
    write_f64(out, c.y);
    out.push(']');
}

fn write_line_coords(out: &mut String, line: &LineString<f64>) {
    out.push('[');
    for (i, &c) in line.0.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_coord(out, c);
    }
    out.push(']');
}

fn write_polygon_coords(out: &mut String, poly: &Polygon<f64>) {
    out.push('[');
    write_line_coords(out, poly.exterior());
    for ring in poly.interiors() {
        out.push(',');
        write_line_coords(out, ring);
    }
    out.push(']');
}

fn write_geom_header(out: &mut String, ty: &str, key: &str, open_array: bool) {
    out.push_str(r#"{"type":""#);
    out.push_str(ty);
    out.push_str(r#"",""#);
    out.push_str(key);
    out.push_str(if open_array { "\":[" } else { "\":" });
}

/// Appends a [`geo_types::Geometry<f64>`] as a GeoJSON Geometry object.
pub fn write_geometry(out: &mut String, geometry: &Geometry<f64>) {
    match geometry {
        Geometry::Point(p) => {
            write_geom_header(out, "Point", "coordinates", false);
            write_coord(out, p.0);
            out.push('}');
        }
        Geometry::MultiPoint(mp) => {
            write_geom_header(out, "MultiPoint", "coordinates", true);
            for (i, p) in mp.0.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_coord(out, p.0);
            }
            out.push_str("]}");
        }
        Geometry::LineString(ls) => {
            write_geom_header(out, "LineString", "coordinates", false);
            write_line_coords(out, ls);
            out.push('}');
        }
        Geometry::MultiLineString(mls) => {
            write_geom_header(out, "MultiLineString", "coordinates", true);
            for (i, ls) in mls.0.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_line_coords(out, ls);
            }
            out.push_str("]}");
        }
        Geometry::Polygon(poly) => {
            write_geom_header(out, "Polygon", "coordinates", false);
            write_polygon_coords(out, poly);
            out.push('}');
        }
        Geometry::MultiPolygon(mp) => {
            write_geom_header(out, "MultiPolygon", "coordinates", true);
            for (i, poly) in mp.0.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_polygon_coords(out, poly);
            }
            out.push_str("]}");
        }
        Geometry::GeometryCollection(gc) => {
            write_geom_header(out, "GeometryCollection", "geometries", true);
            for (i, g) in gc.0.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_geometry(out, g);
            }
            out.push_str("]}");
        }
        Geometry::Line(l) => {
            write_geom_header(out, "LineString", "coordinates", true);
            write_coord(out, l.start);
            out.push(',');
            write_coord(out, l.end);
            out.push_str("]}");
        }
        Geometry::Rect(r) => {
            write_geom_header(out, "Polygon", "coordinates", false);
            write_polygon_coords(out, &crate::geometry::rect_to_polygon(r));
            out.push('}');
        }
        Geometry::Triangle(t) => {
            write_geom_header(out, "Polygon", "coordinates", false);
            write_polygon_coords(out, &crate::geometry::triangle_to_polygon(t));
            out.push('}');
        }
    }
}

/// Appends a [`Feature<f64>`] as a GeoJSON Feature object.
pub fn write_geojson_feature(out: &mut String, feature: &Feature<f64>) {
    out.push_str(r#"{"type":"Feature","#);
    let has_id =
        !matches!(&feature.id, Identifier::Null) && !matches!(&feature.id, Identifier::Double(d) if !d.is_finite());
    if has_id {
        out.push_str(r#""id":"#);
        match &feature.id {
            Identifier::Uint(u) => write_u64(out, *u),
            Identifier::Int(i) => write_i64(out, *i),
            Identifier::Double(d) => write_f64(out, *d),
            Identifier::String(s) => write_str(out, s),
            Identifier::Null => {}
        }
        out.push(',');
    }
    out.push_str(r#""geometry":"#);
    match &feature.geometry {
        Some(g) => write_geometry(out, g),
        None => out.push_str("null"),
    }
    out.push_str(r#","properties":{"#);
    for (i, (k, v)) in feature.properties.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_str(out, k);
        out.push(':');
        write_value(out, v);
    }
    out.push_str("}}");
}

/// Serializes a [`Feature<f64>`] to a GeoJSON Feature string.
#[must_use]
pub fn feature_to_geojson_string(feature: &Feature<f64>) -> String {
    let mut out = String::new();
    write_geojson_feature(&mut out, feature);
    out
}

/// Serializes a slice of [`Feature<f64>`] to a GeoJSON `FeatureCollection` string.
#[must_use]
pub fn features_to_geojson_collection_string(features: &[Feature<f64>]) -> String {
    let mut out = String::from(r#"{"type":"FeatureCollection","features":["#);
    for (i, feature) in features.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_geojson_feature(&mut out, feature);
    }
    out.push_str("]}");
    out
}

fn insert_bbox_and_foreign(
    obj: &mut crate::feature::ValueObject,
    bbox: Option<&geojson::Bbox>,
    foreign: Option<&geojson::JsonObject>,
) {
    if let Some(bbox) = bbox {
        let mut out = Vec::with_capacity(bbox.len());
        for &n in bbox {
            out.push(Value::Double(n));
        }
        obj.insert("bbox".to_owned(), Value::Array(out));
    }
    if let Some(foreign) = foreign {
        for (k, v) in foreign {
            obj.insert(k.clone(), crate::conversion::json_to_value(v));
        }
    }
}

/// Converts a [`geojson::GeoJson`] to a [`Value`] directly without pulling in
/// `geojson`'s `serde::Serialize` implementation.
#[must_use]
pub fn geojson_to_value(geojson: &geojson::GeoJson) -> Value {
    match geojson {
        geojson::GeoJson::Geometry(g) => geojson_geometry_to_value(g),
        geojson::GeoJson::Feature(f) => geojson_feature_to_value(f),
        geojson::GeoJson::FeatureCollection(fc) => {
            let mut obj = crate::feature::ValueObject::new();
            obj.insert("type".to_owned(), Value::String("FeatureCollection".to_owned()));
            let mut features = Vec::with_capacity(fc.features.len());
            for f in &fc.features {
                features.push(geojson_feature_to_value(f));
            }
            obj.insert("features".to_owned(), Value::Array(features));
            insert_bbox_and_foreign(&mut obj, fc.bbox.as_ref(), fc.foreign_members.as_ref());
            Value::Object(obj)
        }
    }
}

fn pos_to_value(p: &geojson::Position) -> Value {
    let mut out = Vec::with_capacity(p.as_slice().len());
    for &n in p.as_slice() {
        out.push(Value::Double(n));
    }
    Value::Array(out)
}

fn line_to_value(l: &[geojson::Position]) -> Value {
    let mut out = Vec::with_capacity(l.len());
    for p in l {
        out.push(pos_to_value(p));
    }
    Value::Array(out)
}

fn poly_to_value(poly: &[Vec<geojson::Position>]) -> Value {
    let mut out = Vec::with_capacity(poly.len());
    for r in poly {
        out.push(line_to_value(r));
    }
    Value::Array(out)
}

fn geojson_geometry_to_value(g: &geojson::Geometry) -> Value {
    let mut obj = crate::feature::ValueObject::new();
    let (ty, coords) = match &g.value {
        geojson::GeometryValue::Point { coordinates } => ("Point", Some(pos_to_value(coordinates))),
        geojson::GeometryValue::MultiPoint { coordinates } => ("MultiPoint", Some(line_to_value(coordinates))),
        geojson::GeometryValue::LineString { coordinates } => ("LineString", Some(line_to_value(coordinates))),
        geojson::GeometryValue::MultiLineString { coordinates } => {
            ("MultiLineString", Some(poly_to_value(coordinates)))
        }
        geojson::GeometryValue::Polygon { coordinates } => ("Polygon", Some(poly_to_value(coordinates))),
        geojson::GeometryValue::MultiPolygon { coordinates } => {
            let mut out = Vec::with_capacity(coordinates.len());
            for p in coordinates {
                out.push(poly_to_value(p));
            }
            ("MultiPolygon", Some(Value::Array(out)))
        }
        geojson::GeometryValue::GeometryCollection { geometries } => {
            obj.insert("type".to_owned(), Value::String("GeometryCollection".to_owned()));
            let mut out = Vec::with_capacity(geometries.len());
            for geom in geometries {
                out.push(geojson_geometry_to_value(geom));
            }
            obj.insert("geometries".to_owned(), Value::Array(out));
            ("GeometryCollection", None)
        }
    };
    if let Some(coords) = coords {
        obj.insert("type".to_owned(), Value::String(ty.to_owned()));
        obj.insert("coordinates".to_owned(), coords);
    }
    insert_bbox_and_foreign(&mut obj, g.bbox.as_ref(), g.foreign_members.as_ref());
    Value::Object(obj)
}

fn geojson_feature_to_value(f: &geojson::Feature) -> Value {
    let mut obj = crate::feature::ValueObject::new();
    obj.insert("type".to_owned(), Value::String("Feature".to_owned()));
    if let Some(id) = &f.id {
        let id_val = match id {
            geojson::feature::Id::String(s) => Value::String(s.clone()),
            geojson::feature::Id::Number(n) => {
                if let Some(u) = n.as_u64() {
                    Value::Uint(u)
                } else if let Some(i) = n.as_i64() {
                    Value::Int(i)
                } else {
                    n.as_f64().map_or(Value::Null, Value::Double)
                }
            }
        };
        obj.insert("id".to_owned(), id_val);
    }
    obj.insert("geometry".to_owned(), f.geometry.as_ref().map_or(Value::Null, geojson_geometry_to_value));
    let props = match &f.properties {
        Some(map) => {
            let mut p = crate::feature::ValueObject::new();
            for (k, v) in map {
                p.insert(k.clone(), crate::conversion::json_to_value(v));
            }
            Value::Object(p)
        }
        None => Value::Null,
    };
    obj.insert("properties".to_owned(), props);
    insert_bbox_and_foreign(&mut obj, f.bbox.as_ref(), f.foreign_members.as_ref());
    Value::Object(obj)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feature::PropertyMap;

    #[test]
    fn escapes_strings_and_formats_values() {
        let mut s = String::new();
        write_str(&mut s, "a\"b\\c\n\t\x01");
        assert_eq!(s, r#""a\"b\\c\n\t\u0001""#);
        assert_eq!(value_to_string(&Value::Double(1.0)), "1.0");
        assert_eq!(value_to_string(&Value::Double(f64::NAN)), "null");
    }

    #[test]
    fn geojson_feature_matches_geojson_crate() {
        let mut props = PropertyMap::new();
        props.insert("name".into(), Value::String("ok".into()));
        props.insert("n".into(), Value::Uint(3));
        let feat = Feature {
            geometry: Some(Geometry::Point(geo_types::Point::new(1.5, -2.0))),
            properties: props,
            id: Identifier::Uint(7),
        };
        let ours: serde_json::Value = serde_json::from_str(&feature_to_geojson_string(&feat)).unwrap();
        let theirs: serde_json::Value = serde_json::from_str(&geojson::Feature::from(&feat).to_string()).unwrap();
        assert_eq!(ours, theirs);
    }
}
