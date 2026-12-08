//! Compact GeoJSON parser over `serde_json_borrow::Value` and
//! `serde_json::Value`.
//!
//! Avoids instantiating the `geojson` crate's `#[serde(tag = "type")]` +
//! `#[serde(flatten)]` deserializers across multiple serde reader types
//! (~200 KiB of Wasm).

use core::fmt;

use geojson::{Bbox, Feature, FeatureCollection, GeoJson, Geometry, GeometryValue, Position};
#[cfg(not(target_arch = "wasm32"))]
use mln_wire::json::Scanner;
use mln_wire::json::{Object as BorrowMap, Value as BorrowValue};

/// Failure to parse GeoJSON text or a JSON value as GeoJSON.
#[cfg(not(target_family = "wasm"))]
#[derive(Debug)]
pub enum ParseError {
    /// The input was not valid UTF-8 or valid JSON syntax.
    Json(String),
    /// The JSON syntax was valid, but did not conform to GeoJSON.
    Data(String),
}

/// Failure to parse GeoJSON text or a JSON value as GeoJSON on `wasm32`:
/// 1-byte `Copy` tag with static diagnostics and zero `Drop` glue.
#[cfg(target_family = "wasm")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The input was not valid UTF-8 or valid JSON syntax.
    Json,
    /// The JSON syntax was valid, but did not conform to GeoJSON.
    Data,
}

impl ParseError {
    /// Whether the JSON parsed syntactically but failed GeoJSON validation.
    #[must_use]
    #[cfg_attr(target_family = "wasm", expect(clippy::trivially_copy_pass_by_ref, reason = "non-Copy on native"))]
    pub const fn is_data(&self) -> bool {
        #[cfg(not(target_family = "wasm"))]
        {
            matches!(self, Self::Data(_))
        }
        #[cfg(target_family = "wasm")]
        {
            matches!(self, Self::Data)
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        #[cfg(not(target_family = "wasm"))]
        match self {
            Self::Json(msg) | Self::Data(msg) => f.write_str(msg),
        }
        #[cfg(target_family = "wasm")]
        match self {
            Self::Json => f.write_str("invalid JSON"),
            Self::Data => f.write_str("invalid GeoJSON"),
        }
    }
}

/// Parses UTF-8 GeoJSON bytes into a [`GeoJson`].
pub fn parse_slice(bytes: &[u8]) -> Result<GeoJson, ParseError> {
    let text = core::str::from_utf8(bytes).map_err(|e| {
        #[cfg(not(target_family = "wasm"))]
        {
            ParseError::Json(e.to_string())
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = e;
            ParseError::Json
        }
    })?;
    parse_str(text)
}

/// Parses a GeoJSON string into a [`GeoJson`].
///
/// Natively this streams coordinates directly into [`Position`] values without
/// materializing intermediate JSON array trees; on `wasm32` it reuses the
/// shared JSON parser and borrowed GeoJSON validator to save code size.
#[cfg(target_arch = "wasm32")]
pub fn parse_str(text: &str) -> Result<GeoJson, ParseError> {
    let value = mln_wire::json::parse(text).map_err(|_| ParseError::Json)?;
    parse_borrowed_inner(&value).map_err(|_| ParseError::Data)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn parse_str(text: &str) -> Result<GeoJson, ParseError> {
    streaming::parse_str(text)
}

#[cfg(not(target_arch = "wasm32"))]
mod streaming {
    use super::{
        Bbox, BorrowValue, Feature, FeatureCollection, GeoJson, Geometry, GeometryValue, ParseError, Position, Scanner,
        borrow_to_serde, parse_geometry_value_from_coords,
    };

    #[cold]
    #[inline(never)]
    fn data_err(msg: &str) -> ParseError {
        ParseError::Data(msg.to_owned())
    }

    #[cold]
    #[inline(never)]
    fn skip_and_data_err(s: &mut Scanner<'_>, msg: &str) -> ParseError {
        if let Err(e) = s.parse_value() {
            return ParseError::Json(e);
        }
        ParseError::Data(msg.to_owned())
    }

    /// Parses a GeoJSON string into a [`GeoJson`], streaming coordinates directly
    /// into [`Position`] values without materializing intermediate JSON array trees.
    pub(super) fn parse_str(text: &str) -> Result<GeoJson, ParseError> {
        let mut s = Scanner::new(text);
        s.skip_ws();
        if s.peek() != Some(b'{') {
            s.parse_value().map_err(ParseError::Json)?;
            s.finish().map_err(ParseError::Json)?;
            return Err(data_err("GeoJSON must be a JSON object"));
        }
        let geojson = scan_geojson_object(&mut s)?;
        s.finish().map_err(ParseError::Json)?;
        Ok(geojson)
    }

    fn scan_array<T>(
        s: &mut Scanner<'_>,
        mut f: impl FnMut(&mut Scanner<'_>) -> Result<T, ParseError>,
    ) -> Result<Vec<T>, ParseError> {
        s.skip_ws();
        if s.peek() != Some(b'[') {
            return Err(skip_and_data_err(s, "expected JSON array"));
        }
        s.enter_container().map_err(ParseError::Json)?;
        s.advance();
        s.skip_ws();
        let mut out = Vec::new();
        if s.peek() == Some(b']') {
            s.advance();
            s.exit_container();
            return Ok(out);
        }
        loop {
            out.push(f(s)?);
            s.skip_ws();
            match s.peek() {
                Some(b',') => s.advance(),
                Some(b']') => {
                    s.advance();
                    s.exit_container();
                    return Ok(out);
                }
                _ => return Err(ParseError::Json(s.error("expected `,` or `]`"))),
            }
        }
    }

    fn scan_position(s: &mut Scanner<'_>) -> Result<Position, ParseError> {
        s.skip_ws();
        if s.peek() != Some(b'[') {
            return Err(skip_and_data_err(s, "position must be an array"));
        }
        s.enter_container().map_err(ParseError::Json)?;
        s.advance();
        s.skip_ws();
        if s.peek() == Some(b']') {
            s.advance();
            s.exit_container();
            return Ok(Position::from(Vec::new()));
        }
        let mut stack = [0.0f64; 3];
        let mut len = 0usize;
        let mut overflow: Option<Vec<f64>> = None;
        loop {
            s.skip_ws();
            if !matches!(s.peek(), Some(b'-' | b'0'..=b'9')) {
                return Err(skip_and_data_err(s, "coordinate must be a number"));
            }
            let val = s.parse_f64().map_err(ParseError::Json)?;
            if let Some(vec) = &mut overflow {
                vec.push(val);
            } else if len < 3 {
                stack[len] = val;
                len += 1;
            } else {
                let mut vec = Vec::with_capacity(4);
                vec.extend_from_slice(&stack);
                vec.push(val);
                overflow = Some(vec);
            }
            s.skip_ws();
            match s.peek() {
                Some(b',') => s.advance(),
                Some(b']') => {
                    s.advance();
                    s.exit_container();
                    return Ok(match overflow {
                        Some(vec) => Position::from(vec),
                        None => match len {
                            2 => Position::from([stack[0], stack[1]]),
                            3 => Position::from(stack),
                            _ => Position::from(stack[..len].to_vec()),
                        },
                    });
                }
                _ => return Err(ParseError::Json(s.error("expected `,` or `]`"))),
            }
        }
    }

    #[inline(never)]
    fn scan_positions(s: &mut Scanner<'_>) -> Result<Vec<Position>, ParseError> {
        scan_array(s, scan_position)
    }

    #[inline(never)]
    fn scan_rings(s: &mut Scanner<'_>) -> Result<Vec<Vec<Position>>, ParseError> {
        scan_array(s, scan_positions)
    }

    #[inline(never)]
    fn scan_polygons(s: &mut Scanner<'_>) -> Result<Vec<Vec<Vec<Position>>>, ParseError> {
        scan_array(s, scan_rings)
    }

    #[inline(never)]
    fn scan_bbox(s: &mut Scanner<'_>) -> Result<Option<Bbox>, ParseError> {
        s.skip_ws();
        if s.peek() == Some(b'n') {
            s.parse_null().map_err(ParseError::Json)?;
            return Ok(None);
        }
        let nums = scan_array(s, |s| {
            s.skip_ws();
            if !matches!(s.peek(), Some(b'-' | b'0'..=b'9')) {
                return Err(skip_and_data_err(s, "bbox entry must be a number"));
            }
            s.parse_f64().map_err(ParseError::Json)
        })?;
        Ok(Some(nums))
    }

    fn scan_object_members<'a>(
        s: &mut Scanner<'a>,
        mut on_field: impl FnMut(&str, &mut Scanner<'a>) -> Result<(), ParseError>,
    ) -> Result<(), ParseError> {
        s.skip_ws();
        if s.peek() != Some(b'{') {
            return Err(skip_and_data_err(s, "expected JSON object"));
        }
        s.enter_container().map_err(ParseError::Json)?;
        s.advance();
        s.skip_ws();
        if s.peek() == Some(b'}') {
            s.advance();
            s.exit_container();
            return Ok(());
        }
        loop {
            s.skip_ws();
            let key = s.parse_string().map_err(ParseError::Json)?;
            s.expect(b':').map_err(ParseError::Json)?;
            on_field(key.as_ref(), s)?;
            s.skip_ws();
            match s.peek() {
                Some(b',') => s.advance(),
                Some(b'}') => {
                    s.advance();
                    s.exit_container();
                    return Ok(());
                }
                _ => return Err(ParseError::Json(s.error("expected `,` or `}`"))),
            }
        }
    }

    #[inline(never)]
    fn scan_serde_value(s: &mut Scanner<'_>) -> Result<serde_json::Value, ParseError> {
        let v = s.parse_value().map_err(ParseError::Json)?;
        Ok(borrow_to_serde(&v))
    }

    #[inline(never)]
    fn scan_properties(s: &mut Scanner<'_>) -> Result<Option<geojson::JsonObject>, ParseError> {
        s.skip_ws();
        if s.peek() == Some(b'n') {
            s.parse_null().map_err(ParseError::Json)?;
            return Ok(None);
        }
        if s.peek() != Some(b'{') {
            return Err(skip_and_data_err(s, "feature `properties` must be an object or null"));
        }
        let mut map = geojson::JsonObject::new();
        scan_object_members(s, |k, s| {
            let v = scan_serde_value(s)?;
            map.insert(k.to_owned(), v);
            Ok(())
        })?;
        Ok(Some(map))
    }

    #[inline(never)]
    fn scan_feature_id(s: &mut Scanner<'_>) -> Result<Option<geojson::feature::Id>, ParseError> {
        s.skip_ws();
        match s.peek() {
            Some(b'n') => {
                s.parse_null().map_err(ParseError::Json)?;
                Ok(None)
            }
            Some(b'"') => {
                Ok(Some(geojson::feature::Id::String(s.parse_string().map_err(ParseError::Json)?.into_owned())))
            }
            Some(b'-' | b'0'..=b'9') => {
                let n = s.parse_number().map_err(ParseError::Json)?;
                let num = if let Some(u) = n.as_u64() {
                    serde_json::Number::from(u)
                } else if let Some(i) = n.as_i64() {
                    serde_json::Number::from(i)
                } else {
                    serde_json::Number::from_f64(n.as_f64()).ok_or_else(|| data_err("non-finite feature `id`"))?
                };
                Ok(Some(geojson::feature::Id::Number(num)))
            }
            _ => Err(skip_and_data_err(s, "feature `id` must be a string or number")),
        }
    }

    #[inline(never)]
    fn scan_coordinates_for_type(ty: Option<&str>, s: &mut Scanner<'_>) -> Result<Option<GeometryValue>, ParseError> {
        Ok(Some(match ty {
            Some("Point") => GeometryValue::Point { coordinates: scan_position(s)? },
            Some("MultiPoint") => GeometryValue::MultiPoint { coordinates: scan_positions(s)? },
            Some("LineString") => GeometryValue::LineString { coordinates: scan_positions(s)? },
            Some("MultiLineString") => GeometryValue::MultiLineString { coordinates: scan_rings(s)? },
            Some("Polygon") => GeometryValue::Polygon { coordinates: scan_rings(s)? },
            Some("MultiPolygon") => GeometryValue::MultiPolygon { coordinates: scan_polygons(s)? },
            _ => return Ok(None),
        }))
    }

    #[inline(never)]
    fn scan_optional_geometry(s: &mut Scanner<'_>) -> Result<Option<Geometry>, ParseError> {
        s.skip_ws();
        if s.peek() == Some(b'n') {
            s.parse_null().map_err(ParseError::Json)?;
            Ok(None)
        } else {
            Ok(Some(scan_geometry(s)?))
        }
    }

    #[inline(never)]
    fn scan_type_string(s: &mut Scanner<'_>, err_msg: &str) -> Result<String, ParseError> {
        s.skip_ws();
        if s.peek() != Some(b'"') {
            return Err(skip_and_data_err(s, err_msg));
        }
        Ok(s.parse_string().map_err(ParseError::Json)?.into_owned())
    }

    #[inline(never)]
    fn scan_geometry<'a>(s: &mut Scanner<'a>) -> Result<Geometry, ParseError> {
        let mut ty: Option<String> = None;
        let mut bbox: Option<Bbox> = None;
        let mut value: Option<GeometryValue> = None;
        let mut raw_coords: Option<BorrowValue<'a>> = None;
        let mut geometries: Option<Vec<Geometry>> = None;
        let mut foreign = geojson::JsonObject::new();

        scan_object_members(s, |k, s| match k {
            "type" => {
                ty = Some(scan_type_string(s, "missing geometry `type`")?);
                Ok(())
            }
            "bbox" => {
                bbox = scan_bbox(s)?;
                Ok(())
            }
            "coordinates" => {
                if let Some(v) = scan_coordinates_for_type(ty.as_deref(), s)? {
                    value = Some(v);
                } else {
                    raw_coords = Some(s.parse_value().map_err(ParseError::Json)?);
                }
                Ok(())
            }
            "geometries" => {
                geometries = Some(scan_array(s, scan_geometry)?);
                Ok(())
            }
            other => {
                foreign.insert(other.to_owned(), scan_serde_value(s)?);
                Ok(())
            }
        })?;

        let ty = ty.ok_or_else(|| data_err("missing geometry `type`"))?;
        let geom_value = if ty == "GeometryCollection" {
            if let Some(c) = raw_coords {
                foreign.insert("coordinates".to_owned(), borrow_to_serde(&c));
            }
            GeometryValue::GeometryCollection {
                geometries: geometries.ok_or_else(|| data_err("missing `geometries`"))?,
            }
        } else if let Some(v) = value {
            v
        } else {
            let c = raw_coords.ok_or_else(|| data_err("missing `coordinates`"))?;
            parse_geometry_value_from_coords(&ty, &c).map_err(ParseError::Data)?
        };
        Ok(Geometry { bbox, value: geom_value, foreign_members: (!foreign.is_empty()).then_some(foreign) })
    }

    #[inline(never)]
    fn scan_feature(s: &mut Scanner<'_>) -> Result<Feature, ParseError> {
        let mut ty: Option<String> = None;
        let mut bbox: Option<Bbox> = None;
        let mut geometry: Option<Geometry> = None;
        let mut id: Option<geojson::feature::Id> = None;
        let mut properties: Option<geojson::JsonObject> = None;
        let mut foreign = geojson::JsonObject::new();

        scan_object_members(s, |k, s| match k {
            "type" => {
                ty = Some(scan_type_string(s, "feature must have `type`: `Feature`")?);
                Ok(())
            }
            "bbox" => {
                bbox = scan_bbox(s)?;
                Ok(())
            }
            "geometry" => {
                geometry = scan_optional_geometry(s)?;
                Ok(())
            }
            "id" => {
                id = scan_feature_id(s)?;
                Ok(())
            }
            "properties" => {
                properties = scan_properties(s)?;
                Ok(())
            }
            other => {
                foreign.insert(other.to_owned(), scan_serde_value(s)?);
                Ok(())
            }
        })?;

        if ty.as_deref() != Some("Feature") {
            return Err(data_err("feature must have `type`: `Feature`"));
        }
        Ok(Feature { bbox, geometry, id, properties, foreign_members: (!foreign.is_empty()).then_some(foreign) })
    }

    #[inline(never)]
    fn scan_geojson_object<'a>(s: &mut Scanner<'a>) -> Result<GeoJson, ParseError> {
        let mut ty: Option<String> = None;
        let mut bbox: Option<Bbox> = None;
        let mut features: Option<Vec<Feature>> = None;
        let mut geometry: Option<Geometry> = None;
        let mut id: Option<geojson::feature::Id> = None;
        let mut properties: Option<geojson::JsonObject> = None;
        let mut geom_value: Option<GeometryValue> = None;
        let mut raw_coords: Option<BorrowValue<'a>> = None;
        let mut geometries: Option<Vec<Geometry>> = None;
        let mut foreign = geojson::JsonObject::new();

        scan_object_members(s, |k, s| match k {
            "type" => {
                ty = Some(scan_type_string(s, "missing GeoJSON `type` field")?);
                Ok(())
            }
            "bbox" => {
                bbox = scan_bbox(s)?;
                Ok(())
            }
            "features" => {
                features = Some(scan_array(s, scan_feature)?);
                Ok(())
            }
            "geometry" => {
                geometry = scan_optional_geometry(s)?;
                Ok(())
            }
            "id" => {
                id = scan_feature_id(s)?;
                Ok(())
            }
            "properties" => {
                properties = scan_properties(s)?;
                Ok(())
            }
            "coordinates" => {
                if let Some(v) = scan_coordinates_for_type(ty.as_deref(), s)? {
                    geom_value = Some(v);
                } else {
                    raw_coords = Some(s.parse_value().map_err(ParseError::Json)?);
                }
                Ok(())
            }
            "geometries" => {
                geometries = Some(scan_array(s, scan_geometry)?);
                Ok(())
            }
            other => {
                foreign.insert(other.to_owned(), scan_serde_value(s)?);
                Ok(())
            }
        })?;

        let ty = ty.ok_or_else(|| data_err("missing GeoJSON `type` field"))?;
        match ty.as_str() {
            "FeatureCollection" => Ok(GeoJson::FeatureCollection(FeatureCollection {
                bbox,
                features: features.ok_or_else(|| data_err("missing `features`"))?,
                foreign_members: (!foreign.is_empty()).then_some(foreign),
            })),
            "Feature" => Ok(GeoJson::Feature(Feature {
                bbox,
                geometry,
                id,
                properties,
                foreign_members: (!foreign.is_empty()).then_some(foreign),
            })),
            "Point" | "MultiPoint" | "LineString" | "MultiLineString" | "Polygon" | "MultiPolygon"
            | "GeometryCollection" => {
                let value = if ty == "GeometryCollection" {
                    GeometryValue::GeometryCollection {
                        geometries: geometries.ok_or_else(|| data_err("missing `geometries`"))?,
                    }
                } else if let Some(v) = geom_value {
                    v
                } else {
                    let c = raw_coords.ok_or_else(|| data_err("missing `coordinates`"))?;
                    parse_geometry_value_from_coords(&ty, &c).map_err(ParseError::Data)?
                };
                Ok(GeoJson::Geometry(Geometry {
                    bbox,
                    value,
                    foreign_members: (!foreign.is_empty()).then_some(foreign),
                }))
            }
            other => Err(ParseError::Data(format!("unknown GeoJSON type `{other}`"))),
        }
    }
}

#[cfg(target_family = "wasm")]
#[derive(Clone, Copy)]
struct GjErr;
#[cfg(not(target_family = "wasm"))]
type GjErr = String;

#[cfg(not(target_family = "wasm"))]
#[cold]
#[inline(never)]
fn gj_err(msg: &str) -> GjErr {
    msg.to_owned()
}

#[cfg(target_family = "wasm")]
#[inline]
const fn gj_err(_msg: &str) -> GjErr {
    GjErr
}

macro_rules! gj_str {
    ($full:literal) => {
        gj_err(crate::error::diag_str!("invalid geojson", $full))
    };
}

#[inline(never)]
fn parse_geometry_value_from_coords(ty: &str, c: &BorrowValue<'_>) -> Result<GeometryValue, GjErr> {
    match ty {
        "Point" => Ok(GeometryValue::Point { coordinates: parse_position(c)? }),
        "MultiPoint" => Ok(GeometryValue::MultiPoint { coordinates: parse_positions(c)? }),
        "LineString" => Ok(GeometryValue::LineString { coordinates: parse_positions(c)? }),
        "MultiLineString" => Ok(GeometryValue::MultiLineString { coordinates: parse_rings(c)? }),
        "Polygon" => Ok(GeometryValue::Polygon { coordinates: parse_rings(c)? }),
        "MultiPolygon" => {
            let arr = c.as_array().ok_or_else(|| gj_str!("expected array of polygons"))?;
            let mut polys = Vec::with_capacity(arr.len());
            for item in arr {
                polys.push(parse_rings(item)?);
            }
            Ok(GeometryValue::MultiPolygon { coordinates: polys })
        }
        other => {
            #[cfg(target_family = "wasm")]
            {
                let _ = other;
                Err(GjErr)
            }
            #[cfg(not(target_family = "wasm"))]
            {
                Err(format!("unknown geometry type `{other}`"))
            }
        }
    }
}

/// Converts a borrowed JSON value into a [`GeoJson`].
#[cfg(not(target_family = "wasm"))]
pub(crate) fn parse_borrowed(value: &BorrowValue<'_>) -> Result<GeoJson, String> {
    parse_borrowed_inner(value)
}

fn parse_borrowed_inner(value: &BorrowValue<'_>) -> Result<GeoJson, GjErr> {
    let obj = value.as_object().ok_or_else(|| gj_str!("expected GeoJSON object"))?;
    let ty = field(obj, "type").and_then(BorrowValue::as_str).ok_or_else(|| gj_str!("missing GeoJSON `type`"))?;
    match ty {
        "FeatureCollection" => parse_feature_collection(obj).map(GeoJson::FeatureCollection),
        "Feature" => parse_feature(obj).map(GeoJson::Feature),
        "Point" | "MultiPoint" | "LineString" | "MultiLineString" | "Polygon" | "MultiPolygon"
        | "GeometryCollection" => parse_geometry(obj).map(GeoJson::Geometry),
        other => {
            #[cfg(target_family = "wasm")]
            {
                let _ = other;
                Err(GjErr)
            }
            #[cfg(not(target_family = "wasm"))]
            {
                Err(format!("unknown GeoJSON type `{other}`"))
            }
        }
    }
}

/// Converts a `serde_json::Value` into a [`GeoJson`].
pub fn parse_value(value: &serde_json::Value) -> Result<GeoJson, String> {
    let text = crate::conversion::json_write::value_to_string(&crate::conversion::json_to_value(value));
    parse_str(&text).map_err(|e| e.to_string())
}

/// Converts a `serde_json::Value` into a [`Geometry`].
pub fn parse_geometry_value(value: &serde_json::Value) -> Result<Geometry, String> {
    match parse_value(value)? {
        GeoJson::Geometry(g) => Ok(g),
        _ => Err(crate::error::diag_str!("invalid geojson", "expected GeoJSON Geometry").to_owned()),
    }
}

fn field<'a, 's>(obj: &'a BorrowMap<'s>, key: &str) -> Option<&'a BorrowValue<'s>> {
    obj.as_vec().iter().rev().find(|(k, _)| **k == *key).map(|(_, v)| v)
}

fn parse_bbox(obj: &BorrowMap<'_>) -> Result<Option<Bbox>, GjErr> {
    let Some(v) = field(obj, "bbox") else { return Ok(None) };
    if v.is_null() {
        return Ok(None);
    }
    let arr = v.as_array().ok_or_else(|| gj_str!("`bbox` must be an array"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(item.as_f64().ok_or_else(|| gj_str!("`bbox` coordinates must be numbers"))?);
    }
    Ok(Some(out))
}

fn foreign_members(obj: &BorrowMap<'_>, known: &[&str]) -> Option<geojson::JsonObject> {
    #[cfg(target_family = "wasm")]
    {
        let _ = (obj, known);
        None
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let mut map = geojson::JsonObject::new();
        for (k, v) in obj.as_vec() {
            if !known.contains(&&**k) {
                map.insert((**k).to_owned(), borrow_to_serde(v));
            }
        }
        if map.is_empty() { None } else { Some(map) }
    }
}

fn borrow_to_serde(v: &BorrowValue<'_>) -> serde_json::Value {
    match v {
        BorrowValue::Null => serde_json::Value::Null,
        BorrowValue::Bool(b) => serde_json::Value::Bool(*b),
        BorrowValue::Str(s) => serde_json::Value::String(s.to_string()),
        BorrowValue::Number(_) => {
            if let Some(u) = v.as_u64() {
                serde_json::Value::from(u)
            } else if let Some(i) = v.as_i64() {
                serde_json::Value::from(i)
            } else {
                v.as_f64()
                    .and_then(serde_json::Number::from_f64)
                    .map_or(serde_json::Value::Null, serde_json::Value::Number)
            }
        }
        BorrowValue::Array(arr) => serde_json::Value::Array(arr.iter().map(borrow_to_serde).collect()),
        BorrowValue::Object(obj) => {
            let mut map = serde_json::Map::with_capacity(obj.as_vec().len());
            for (k, val) in obj.as_vec() {
                map.insert((**k).to_owned(), borrow_to_serde(val));
            }
            serde_json::Value::Object(map)
        }
    }
}

fn parse_feature_collection(obj: &BorrowMap<'_>) -> Result<FeatureCollection, GjErr> {
    let features_val = field(obj, "features").ok_or_else(|| gj_str!("missing `features`"))?;
    let arr = features_val.as_array().ok_or_else(|| gj_str!("`features` must be an array"))?;
    let mut features = Vec::with_capacity(arr.len());
    for item in arr {
        let fobj = item.as_object().ok_or_else(|| gj_str!("feature must be an object"))?;
        let ty = field(fobj, "type").and_then(BorrowValue::as_str);
        if ty != Some("Feature") {
            return Err(gj_str!("feature must have `type`: `Feature`"));
        }
        features.push(parse_feature(fobj)?);
    }
    Ok(FeatureCollection {
        bbox: parse_bbox(obj)?,
        features,
        foreign_members: foreign_members(obj, &["type", "bbox", "features"]),
    })
}

fn parse_feature(obj: &BorrowMap<'_>) -> Result<Feature, GjErr> {
    let geometry = match field(obj, "geometry") {
        None | Some(BorrowValue::Null) => None,
        Some(v) => {
            let gobj = v.as_object().ok_or_else(|| gj_str!("`geometry` must be an object or null"))?;
            Some(parse_geometry(gobj)?)
        }
    };
    let id = match field(obj, "id") {
        None | Some(BorrowValue::Null) => None,
        Some(BorrowValue::Str(s)) => Some(geojson::feature::Id::String(s.to_string())),
        Some(v @ BorrowValue::Number(_)) => {
            let num = if let Some(u) = v.as_u64() {
                serde_json::Number::from(u)
            } else if let Some(i) = v.as_i64() {
                serde_json::Number::from(i)
            } else {
                let f = v.as_f64().ok_or_else(|| gj_str!("invalid feature `id` number"))?;
                serde_json::Number::from_f64(f).ok_or_else(|| gj_str!("non-finite feature `id`"))?
            };
            Some(geojson::feature::Id::Number(num))
        }
        Some(_) => return Err(gj_str!("feature `id` must be a string or number")),
    };
    let properties = match field(obj, "properties") {
        None | Some(BorrowValue::Null) => None,
        Some(BorrowValue::Object(m)) => {
            let mut map = geojson::JsonObject::with_capacity(m.as_vec().len());
            for (k, val) in m.as_vec() {
                map.insert((**k).to_owned(), borrow_to_serde(val));
            }
            Some(map)
        }
        Some(_) => return Err(gj_str!("feature `properties` must be an object or null")),
    };
    Ok(Feature {
        bbox: parse_bbox(obj)?,
        geometry,
        id,
        properties,
        foreign_members: foreign_members(obj, &["type", "bbox", "geometry", "id", "properties"]),
    })
}

fn parse_position(v: &BorrowValue<'_>) -> Result<Position, GjErr> {
    let arr = v.as_array().ok_or_else(|| gj_str!("position must be an array"))?;
    let mut coords = Vec::with_capacity(arr.len());
    for item in arr {
        coords.push(item.as_f64().ok_or_else(|| gj_str!("coordinate must be a number"))?);
    }
    Ok(Position::from(coords))
}

fn parse_positions(v: &BorrowValue<'_>) -> Result<Vec<Position>, GjErr> {
    let arr = v.as_array().ok_or_else(|| gj_str!("expected array of positions"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(parse_position(item)?);
    }
    Ok(out)
}

fn parse_rings(v: &BorrowValue<'_>) -> Result<Vec<Vec<Position>>, GjErr> {
    let arr = v.as_array().ok_or_else(|| gj_str!("expected array of rings"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(parse_positions(item)?);
    }
    Ok(out)
}

#[inline(never)]
fn parse_geometry(obj: &BorrowMap<'_>) -> Result<Geometry, GjErr> {
    let ty = field(obj, "type").and_then(BorrowValue::as_str).ok_or_else(|| gj_str!("missing geometry `type`"))?;
    let value = if ty == "GeometryCollection" {
        let g = field(obj, "geometries").ok_or_else(|| gj_str!("missing `geometries`"))?;
        let arr = g.as_array().ok_or_else(|| gj_str!("`geometries` must be an array"))?;
        let mut geoms = Vec::with_capacity(arr.len());
        for item in arr {
            let gobj = item.as_object().ok_or_else(|| gj_str!("geometry must be an object"))?;
            geoms.push(parse_geometry(gobj)?);
        }
        GeometryValue::GeometryCollection { geometries: geoms }
    } else {
        let c = field(obj, "coordinates").ok_or_else(|| gj_str!("missing `coordinates`"))?;
        parse_geometry_value_from_coords(ty, c)?
    };
    let known: &[&str] =
        if ty == "GeometryCollection" { &["type", "bbox", "geometries"] } else { &["type", "bbox", "coordinates"] };
    Ok(Geometry { bbox: parse_bbox(obj)?, value, foreign_members: foreign_members(obj, known) })
}

// ---------------------------------------------------------------------------
// Direct zero-`serde_json` GeoJSON parser (into `mln_style::feature::Feature`
// and `geo_types::Geometry` without `geojson::GeoJson` / `serde_json::Map`).
// ---------------------------------------------------------------------------

/// A parsed GeoJSON document represented directly with `mln_style` features and
/// `geo_types` geometries, avoiding intermediate `serde_json::Map` (`indexmap`
/// + `hashbrown`) allocations.
#[derive(Clone, Debug, PartialEq)]
pub enum ParsedGeoJson {
    FeatureCollection(Vec<super::Feature<f64>>),
    Feature(super::Feature<f64>),
    Geometry(geo_types::Geometry<f64>),
}

impl ParsedGeoJson {
    /// Whether this document is a `FeatureCollection`.
    #[must_use]
    pub const fn is_feature_collection(&self) -> bool {
        matches!(self, Self::FeatureCollection(_))
    }

    /// Consumes this document as a list of features; a bare geometry becomes
    /// one feature without properties or id.
    #[must_use]
    pub fn into_features(self) -> Vec<super::Feature<f64>> {
        match self {
            Self::FeatureCollection(features) => features,
            Self::Feature(feature) => vec![feature],
            Self::Geometry(geometry) => vec![super::Feature::new(geometry)],
        }
    }

    /// Every geometry present in this document (a bare geometry, a feature's
    /// geometry if present, or each feature's geometry in a collection).
    #[must_use]
    pub fn geometries(&self) -> Vec<&geo_types::Geometry<f64>> {
        let mut out = Vec::new();
        match self {
            Self::Geometry(geometry) => out.push(geometry),
            Self::Feature(feature) => {
                if let Some(g) = &feature.geometry {
                    out.push(g);
                }
            }
            Self::FeatureCollection(features) => {
                for f in features {
                    if let Some(g) = &f.geometry {
                        out.push(g);
                    }
                }
            }
        }
        out
    }
}

/// Parses UTF-8 GeoJSON bytes directly into a [`ParsedGeoJson`].
pub fn parse_slice_direct(bytes: &[u8]) -> Result<ParsedGeoJson, ParseError> {
    let text = core::str::from_utf8(bytes).map_err(|e| {
        #[cfg(not(target_family = "wasm"))]
        {
            ParseError::Json(e.to_string())
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = e;
            ParseError::Json
        }
    })?;
    parse_str_direct(text)
}

/// Parses a GeoJSON string directly into a [`ParsedGeoJson`].
#[inline(never)]
pub fn parse_str_direct(text: &str) -> Result<ParsedGeoJson, ParseError> {
    let value = mln_wire::json::parse(text).map_err(|e| {
        #[cfg(not(target_family = "wasm"))]
        {
            ParseError::Json(e)
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = e;
            ParseError::Json
        }
    })?;
    parse_borrowed_direct_inner(&value).map_err(|e| {
        #[cfg(not(target_family = "wasm"))]
        {
            ParseError::Data(e)
        }
        #[cfg(target_family = "wasm")]
        {
            let GjErr = e;
            ParseError::Data
        }
    })
}

/// Parses a GeoJSON Geometry string directly into a [`geo_types::Geometry<f64>`].
#[inline(never)]
pub fn parse_geometry_direct(text: &str) -> Result<geo_types::Geometry<f64>, ParseError> {
    match parse_str_direct(text)? {
        ParsedGeoJson::Geometry(geometry) => Ok(geometry),
        _ => {
            #[cfg(not(target_family = "wasm"))]
            {
                Err(ParseError::Data("expected GeoJSON Geometry".to_owned()))
            }
            #[cfg(target_family = "wasm")]
            {
                Err(ParseError::Data)
            }
        }
    }
}

/// Parses a GeoJSON Feature string directly into a [`super::Feature<f64>`].
#[inline(never)]
pub fn parse_feature_direct(text: &str) -> Result<super::Feature<f64>, ParseError> {
    match parse_str_direct(text)? {
        ParsedGeoJson::Feature(feature) => Ok(feature),
        _ => {
            #[cfg(not(target_family = "wasm"))]
            {
                Err(ParseError::Data("expected GeoJSON Feature".to_owned()))
            }
            #[cfg(target_family = "wasm")]
            {
                Err(ParseError::Data)
            }
        }
    }
}

/// Converts a borrowed JSON value directly into a [`ParsedGeoJson`].
#[cfg(target_family = "wasm")]
pub(crate) fn parse_borrowed_direct(value: &BorrowValue<'_>) -> Result<ParsedGeoJson, String> {
    parse_borrowed_direct_inner(value).map_err(|GjErr| "invalid geojson".to_owned())
}

fn validate_bbox(obj: &BorrowMap<'_>) -> Result<(), GjErr> {
    let Some(v) = field(obj, "bbox") else { return Ok(()) };
    if v.is_null() {
        return Ok(());
    }
    let arr = v.as_array().ok_or_else(|| gj_str!("`bbox` must be an array"))?;
    for item in arr {
        item.as_f64().ok_or_else(|| gj_str!("`bbox` coordinates must be numbers"))?;
    }
    Ok(())
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn parse_direct_coord(v: &BorrowValue<'_>) -> Result<geo_types::Coord<f64>, GjErr> {
    let arr = v.as_array().ok_or_else(|| gj_str!("position must be an array"))?;
    if arr.len() < 2 {
        return Err(gj_str!("position must contain at least two coordinates"));
    }
    let x = arr[0].as_f64().ok_or_else(|| gj_str!("coordinate must be a number"))?;
    let y = arr[1].as_f64().ok_or_else(|| gj_str!("coordinate must be a number"))?;
    for item in &arr[2..] {
        item.as_f64().ok_or_else(|| gj_str!("coordinate must be a number"))?;
    }
    Ok(geo_types::Coord { x, y })
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn parse_direct_line(v: &BorrowValue<'_>) -> Result<geo_types::LineString<f64>, GjErr> {
    let arr = v.as_array().ok_or_else(|| gj_str!("expected array of positions"))?;
    let mut coords = Vec::with_capacity(arr.len());
    for item in arr {
        coords.push(parse_direct_coord(item)?);
    }
    Ok(geo_types::LineString(coords))
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn parse_direct_polygon(v: &BorrowValue<'_>) -> Result<geo_types::Polygon<f64>, GjErr> {
    let arr = v.as_array().ok_or_else(|| gj_str!("expected array of rings"))?;
    let Some((first, rest)) = arr.split_first() else {
        return Ok(geo_types::Polygon::new(geo_types::LineString(Vec::new()), Vec::new()));
    };
    let exterior = parse_direct_line(first)?;
    let mut interiors = Vec::with_capacity(rest.len());
    for ring in rest {
        interiors.push(parse_direct_line(ring)?);
    }
    Ok(geo_types::Polygon::new(exterior, interiors))
}

#[inline(never)]
fn parse_direct_geometry(obj: &BorrowMap<'_>) -> Result<geo_types::Geometry<f64>, GjErr> {
    let ty = field(obj, "type").and_then(BorrowValue::as_str).ok_or_else(|| gj_str!("missing geometry `type`"))?;
    parse_direct_geometry_with_type(obj, ty)
}

#[inline(never)]
fn parse_direct_geometry_with_type(obj: &BorrowMap<'_>, ty: &str) -> Result<geo_types::Geometry<f64>, GjErr> {
    validate_bbox(obj)?;
    if ty == "GeometryCollection" {
        let g = field(obj, "geometries").ok_or_else(|| gj_str!("missing `geometries`"))?;
        let arr = g.as_array().ok_or_else(|| gj_str!("`geometries` must be an array"))?;
        let mut geoms = Vec::with_capacity(arr.len());
        for item in arr {
            let gobj = item.as_object().ok_or_else(|| gj_str!("geometry must be an object"))?;
            geoms.push(parse_direct_geometry(gobj)?);
        }
        return Ok(geo_types::Geometry::GeometryCollection(geo_types::GeometryCollection(geoms)));
    }
    let c = field(obj, "coordinates").ok_or_else(|| gj_str!("missing `coordinates`"))?;
    match ty {
        "Point" => Ok(geo_types::Geometry::Point(geo_types::Point(parse_direct_coord(c)?))),
        "MultiPoint" => {
            let arr = c.as_array().ok_or_else(|| gj_str!("expected array of positions"))?;
            let mut pts = Vec::with_capacity(arr.len());
            for item in arr {
                pts.push(geo_types::Point(parse_direct_coord(item)?));
            }
            Ok(geo_types::Geometry::MultiPoint(geo_types::MultiPoint(pts)))
        }
        "LineString" => Ok(geo_types::Geometry::LineString(parse_direct_line(c)?)),
        "MultiLineString" => {
            let arr = c.as_array().ok_or_else(|| gj_str!("expected array of rings"))?;
            let mut lines = Vec::with_capacity(arr.len());
            for item in arr {
                lines.push(parse_direct_line(item)?);
            }
            Ok(geo_types::Geometry::MultiLineString(geo_types::MultiLineString(lines)))
        }
        "Polygon" => Ok(geo_types::Geometry::Polygon(parse_direct_polygon(c)?)),
        "MultiPolygon" => {
            let arr = c.as_array().ok_or_else(|| gj_str!("expected array of polygons"))?;
            let mut polys = Vec::with_capacity(arr.len());
            for item in arr {
                polys.push(parse_direct_polygon(item)?);
            }
            Ok(geo_types::Geometry::MultiPolygon(geo_types::MultiPolygon(polys)))
        }
        other => {
            #[cfg(target_family = "wasm")]
            {
                let _ = other;
                Err(GjErr)
            }
            #[cfg(not(target_family = "wasm"))]
            {
                Err(format!("unknown geometry type `{other}`"))
            }
        }
    }
}

#[inline(never)]
fn parse_direct_feature(obj: &BorrowMap<'_>) -> Result<super::Feature<f64>, GjErr> {
    validate_bbox(obj)?;
    let geometry = match field(obj, "geometry") {
        None | Some(BorrowValue::Null) => None,
        Some(v) => {
            let gobj = v.as_object().ok_or_else(|| gj_str!("`geometry` must be an object or null"))?;
            Some(parse_direct_geometry(gobj)?)
        }
    };
    let id = match field(obj, "id") {
        None | Some(BorrowValue::Null) => super::Identifier::Null,
        Some(BorrowValue::Str(s)) => super::Identifier::String(s.to_string()),
        Some(v @ BorrowValue::Number(_)) => {
            if let Some(u) = v.as_u64() {
                super::Identifier::Uint(u)
            } else if let Some(i) = v.as_i64() {
                super::Identifier::Int(i)
            } else {
                let f = v.as_f64().ok_or_else(|| gj_str!("invalid feature `id` number"))?;
                if !f.is_finite() {
                    return Err(gj_str!("non-finite feature `id`"));
                }
                super::Identifier::Double(f)
            }
        }
        Some(_) => return Err(gj_str!("feature `id` must be a string or number")),
    };
    let properties = match field(obj, "properties") {
        None | Some(BorrowValue::Null) => super::PropertyMap::new(),
        Some(BorrowValue::Object(m)) => {
            let mut props = super::PropertyMap::new();
            for (k, val) in crate::conversion::borrowed::members(m) {
                props.insert(k.to_owned(), crate::conversion::borrowed::borrowed_json_to_value(val));
            }
            props
        }
        Some(_) => return Err(gj_str!("feature `properties` must be an object or null")),
    };
    Ok(super::Feature { geometry, properties, id })
}

#[inline(never)]
fn parse_borrowed_direct_inner(value: &BorrowValue<'_>) -> Result<ParsedGeoJson, GjErr> {
    let obj = value.as_object().ok_or_else(|| gj_str!("expected GeoJSON object"))?;
    let ty = field(obj, "type").and_then(BorrowValue::as_str).ok_or_else(|| gj_str!("missing GeoJSON `type`"))?;
    match ty {
        "FeatureCollection" => {
            validate_bbox(obj)?;
            let features_val = field(obj, "features").ok_or_else(|| gj_str!("missing `features`"))?;
            let arr = features_val.as_array().ok_or_else(|| gj_str!("`features` must be an array"))?;
            let mut features = Vec::with_capacity(arr.len());
            for item in arr {
                let fobj = item.as_object().ok_or_else(|| gj_str!("feature must be an object"))?;
                if field(fobj, "type").and_then(BorrowValue::as_str) != Some("Feature") {
                    return Err(gj_str!("feature must have `type`: `Feature`"));
                }
                features.push(parse_direct_feature(fobj)?);
            }
            Ok(ParsedGeoJson::FeatureCollection(features))
        }
        "Feature" => parse_direct_feature(obj).map(ParsedGeoJson::Feature),
        _ => parse_direct_geometry_with_type(obj, ty).map(ParsedGeoJson::Geometry),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feature::{Identifier, Value};

    #[test]
    fn direct_parser_matches_geojson_crate_for_all_types() {
        let doc = r#"{
            "type": "FeatureCollection",
            "bbox": [0, 0, 10, 10],
            "features": [
                {"type": "Feature", "id": 42, "geometry": {"type": "Point", "coordinates": [1.5, 2.5, 3.0]}, "properties": {"u": 7, "i": -3, "d": 1.25, "b": true, "n": null, "s": "hi", "a": [1, {"k": "v"}]}},
                {"type": "Feature", "id": -9, "geometry": {"type": "MultiPoint", "coordinates": [[0, 1], [2, 3]]}, "properties": null},
                {"type": "Feature", "id": 1.5, "geometry": {"type": "LineString", "coordinates": [[0, 0], [1, 1]]}},
                {"type": "Feature", "id": "abc", "geometry": {"type": "MultiLineString", "coordinates": [[[0, 0], [1, 1]]]}},
                {"type": "Feature", "geometry": {"type": "Polygon", "coordinates": [[[0, 0], [4, 0], [4, 4], [0, 4], [0, 0]], [[1, 1], [2, 1], [2, 2], [1, 2], [1, 1]]]}},
                {"type": "Feature", "geometry": {"type": "MultiPolygon", "coordinates": [[[[0, 0], [1, 0], [1, 1], [0, 0]]]]}},
                {"type": "Feature", "geometry": {"type": "GeometryCollection", "geometries": [{"type": "Point", "coordinates": [5, 6]}]}},
                {"type": "Feature", "geometry": null, "properties": {"dup": 1, "dup": 2}}
            ]
        }"#;
        let expected = crate::feature::geojson::features(parse_str(doc).unwrap()).unwrap();
        let parsed = parse_str_direct(doc).unwrap();
        assert!(parsed.is_feature_collection());
        assert_eq!(parsed.geometries().len(), 7);
        let actual = parsed.into_features();
        assert_eq!(actual, expected);
        assert_eq!(actual[0].id, Identifier::Uint(42));
        assert_eq!(actual[1].id, Identifier::Int(-9));
        assert_eq!(actual[2].id, Identifier::Double(1.5));
        assert_eq!(actual[3].id, Identifier::String("abc".to_owned()));
        assert_eq!(actual[7].properties.get("dup"), Some(&Value::Uint(2)));

        let geom = parse_geometry_direct(r#"{"type":"Polygon","coordinates":[]}"#).unwrap();
        assert!(matches!(geom, geo_types::Geometry::Polygon(_)));

        let feat =
            parse_feature_direct(r#"{"type":"Feature","id":"x","geometry":{"type":"Point","coordinates":[1,2]}}"#)
                .unwrap();
        assert_eq!(feat.id, Identifier::String("x".to_owned()));
    }

    #[test]
    fn direct_parser_rejects_invalid_inputs() {
        for bad in [
            "",
            "[]",
            r#"{"type":"Unknown"}"#,
            r#"{"type":"Point","coordinates":[1]}"#,
            r#"{"type":"Point","coordinates":[1,2,"z"]}"#,
            r#"{"type":"Point","coordinates":[1,2],"bbox":["bad"]}"#,
            r#"{"type":"Feature","id":true,"geometry":null}"#,
            r#"{"type":"Feature","geometry":null,"properties":123}"#,
            r#"{"type":"FeatureCollection","features":[{"type":"Point","coordinates":[0,0]}]}"#,
        ] {
            assert!(parse_str_direct(bad).is_err(), "should reject {bad}");
        }
        assert!(parse_geometry_direct(r#"{"type":"Feature","geometry":null}"#).is_err());
        assert!(parse_feature_direct(r#"{"type":"Point","coordinates":[0,0]}"#).is_err());
    }
}
