//! The language-neutral rules of custom sources, whose tiles a host
//! supplies: the options that a source type and each of its style sources
//! take, and the GeoJSON that a host answers a geometry tile with.

use std::sync::Arc;

use geojson::GeoJson;
use mln_builtins::sources::geojson::{TileFeatures, tile};
use mln_style::constants;
use mln_style::crs::WorldMapping;
use mln_style::error::Error;
use mln_style::geo::{LatLng, LatLngBounds};
use mln_style::layer::SourceKind;
use mln_style::range::Range;
use mln_style::sources::geojson::features_to_world;
use mln_style::tile_id::CanonicalTileID;
use mln_style::tileset::{RasterEncoding, Scheme};

use crate::log_target;

/// The highest zoom level of a source type that names none.
pub const DEFAULT_MAX_ZOOM: u8 = 22;

/// How GeoJSON that a host answers a geometry tile with is cut into tile
/// coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct TileOptions {
    pub tolerance: f64,
    pub tile_size: u16,
    pub buffer: u16,
    pub clip: bool,
    pub wrap: bool,
}

impl Default for TileOptions {
    fn default() -> Self {
        Self { tolerance: 0.375, tile_size: constants::TILE_SIZE_I, buffer: 128, clip: false, wrap: false }
    }
}

/// The options of a registered source type: the defaults of its style
/// sources.
#[derive(Clone, Debug)]
pub struct SourceTypeConfig {
    pub layer_kind: SourceKind,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub tile_size: u16,
    pub scheme: Scheme,
    pub bounds: Option<LatLngBounds>,
    pub attribution: Option<String>,
    pub dem_encoding: RasterEncoding,
    /// Whether the host is asked for tiles that the map can do without.
    pub fetches_optional: bool,
    pub tile_options: TileOptions,
    /// Whether the type names a tile buffer, which then applies to its
    /// raster sources too.
    pub explicit_buffer: bool,
}

/// The options of one style source of a custom type: its type's defaults
/// with the style JSON's overrides.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceConfig {
    pub zoom_range: Range<u8>,
    pub tile_size: u16,
    pub scheme: Scheme,
    pub bounds: Option<LatLngBounds>,
    pub attribution: Option<String>,
    pub dem_encoding: RasterEncoding,
    pub fetches_optional: bool,
    pub tile_options: Arc<TileOptions>,
}

/// A zoom level that is a whole number within `[0, maximum]`. `name` names
/// it in the error.
///
/// # Errors
///
/// An invalid argument for any other number.
pub fn whole_zoom(zoom: f64, maximum: u8, name: &str) -> Result<u8, Error> {
    if zoom.is_finite() && (0.0..=f64::from(maximum)).contains(&zoom) && zoom.fract() == 0.0 {
        Ok(zoom as u8)
    } else {
        Err(Error::invalid_argument(format!("{name} must be an integer within [0, {maximum}]")))
    }
}

/// A simplification tolerance: finite and not negative.
///
/// # Errors
///
/// An invalid argument for any other number.
pub fn tolerance(tolerance: f64) -> Result<f64, Error> {
    if tolerance.is_finite() && tolerance >= 0.0 {
        Ok(tolerance)
    } else {
        Err(Error::invalid_argument("tolerance must be finite and non-negative"))
    }
}

/// A tile size: a power of two up to the tile extent.
///
/// # Errors
///
/// An invalid argument for any other size.
pub fn tile_size(tile_size: u32) -> Result<u16, Error> {
    let extent = constants::EXTENT as u32;
    if !tile_size.is_power_of_two() || tile_size > extent {
        return Err(Error::invalid_argument("tile_size must be a power of two within [1, 8192]"));
    }
    Ok(tile_size as u16)
}

/// A tile buffer in pixels of a tile `tile_size` wide, which must fit in a
/// `u16` once scaled to the tile extent.
///
/// # Errors
///
/// An invalid argument for a wider buffer.
pub fn buffer(buffer: u32, tile_size: u16) -> Result<u16, Error> {
    let extent = constants::EXTENT as u32;
    let max_buffer = u32::from(u16::MAX) / (extent / u32::from(tile_size));
    if buffer > max_buffer {
        return Err(Error::invalid_argument(format!(
            "buffer must be at most {max_buffer} for a tile_size of {tile_size}"
        )));
    }
    Ok(buffer as u16)
}

/// The GeoJSON that a host answers a geometry tile with: a
/// `FeatureCollection`, a `Feature` or a `Geometry`, as a
/// `FeatureCollection`. It parses on the caller's thread: `serde_json`'s
/// recursion limit bounds the stack it takes.
///
/// # Errors
///
/// An invalid argument when `json` is empty, isn't JSON, or isn't GeoJSON.
pub fn parse_tile_geojson(json: &str) -> Result<GeoJson, Error> {
    if json.is_empty() {
        return Err(Error::invalid_argument("GeoJSON data must not be empty"));
    }
    let geojson: GeoJson = serde_json::from_str(json).map_err(|error| {
        let what = if error.is_data() { "invalid" } else { "not valid JSON" };
        Error::invalid_argument(format!("GeoJSON data is {what}: {error}"))
    })?;
    Ok(match geojson {
        GeoJson::FeatureCollection(_) => geojson,
        GeoJson::Feature(feature) => GeoJson::from(vec![feature]),
        GeoJson::Geometry(geometry) => GeoJson::from(vec![geojson::Feature::from(geometry)]),
    })
}

/// Cuts `geojson` for `tile_id` in the world square of `world`. Features
/// that aren't valid GeoJSON features are logged, and the tile is empty.
#[must_use]
pub fn tile_features(
    geojson: GeoJson,
    tile_id: &CanonicalTileID,
    options: &TileOptions,
    world: &WorldMapping,
) -> TileFeatures {
    if !matches!(&geojson, GeoJson::FeatureCollection(c) if !c.features.is_empty()) {
        return TileFeatures::new();
    }
    let features = match mln_style::feature::geojson::features(geojson) {
        Ok(features) => features,
        Err(e) => {
            tracing::error!(target: log_target::GENERAL, error = %e, "Invalid plugin source GeoJSON tile data");
            return TileFeatures::new();
        }
    };
    let scale = f64::from(constants::EXTENT / i32::from(options.tile_size.max(1)));
    let tile_options = tile::TileOptions {
        extent: constants::EXTENT as u16,
        buffer: (scale * f64::from(options.buffer)).round() as u16,
        tolerance: scale * options.tolerance,
        ..Default::default()
    };
    let wrap = options.wrap && world.wraps();
    let features = features_to_world(features, world);
    tile::cut_tile(&features, tile_id.z, tile_id.x, tile_id.y, &tile_options, wrap, options.clip)
}

/// The options of a style source of the type `defaults` describes, with the
/// overrides of its style JSON `options_json`: `minzoom`, `maxzoom`,
/// `tileSize`, `scheme`, `bounds`, `attribution`, `encoding`, `buffer`,
/// `tolerance`, `clip` and `wrap`. It ignores other members.
///
/// # Errors
///
/// What is wrong with the JSON, for JSON that isn't an object or a member
/// of the wrong type or out of range.
pub fn resolve_instance_config(defaults: &SourceTypeConfig, options_json: &str) -> Result<InstanceConfig, String> {
    let value: serde_json::Value =
        serde_json::from_str(options_json).map_err(|e| format!("source options are not valid JSON: {e}"))?;
    let Some(obj) = value.as_object() else {
        return Err("source options must be a JSON object".to_owned());
    };

    let mut min_zoom = defaults.min_zoom;
    let mut max_zoom = defaults.max_zoom;
    let mut tile_size = defaults.tile_size;
    let mut scheme = defaults.scheme;
    let mut bounds = defaults.bounds;
    let mut attribution = defaults.attribution.clone();
    let mut dem_encoding = defaults.dem_encoding;
    let mut tile_options = defaults.tile_options.clone();
    let mut buffer_u32 = u32::from(defaults.tile_options.buffer);
    let mut explicit_buffer = defaults.explicit_buffer;

    if let Some(v) = obj.get("minzoom") {
        let n = v.as_f64().ok_or_else(|| "minzoom must be a number".to_owned())?;
        min_zoom = whole_zoom(n, 32, "min_zoom").map_err(|e| e.message)?;
    }
    if let Some(v) = obj.get("maxzoom") {
        let n = v.as_f64().ok_or_else(|| "maxzoom must be a number".to_owned())?;
        max_zoom = whole_zoom(n, 32, "max_zoom").map_err(|e| e.message)?;
    }
    if min_zoom > max_zoom {
        return Err("min_zoom must be less than or equal to max_zoom".to_owned());
    }

    if let Some(v) = obj.get("tileSize") {
        let n = v.as_f64().ok_or_else(|| "tileSize must be a number".to_owned())?;
        if !n.is_finite() || n < 0.0 || n.fract() != 0.0 || n > f64::from(u32::MAX) {
            return Err("tile_size must be a power of two within [1, 8192]".to_owned());
        }
        tile_size = self::tile_size(n as u32).map_err(|e| e.message)?;
        tile_options.tile_size = tile_size;
    }

    if let Some(v) = obj.get("scheme") {
        let s = v.as_str().ok_or_else(|| "scheme must be a string".to_owned())?;
        scheme = match s {
            "xyz" => Scheme::Xyz,
            "tms" => Scheme::Tms,
            other => return Err(format!("unknown tile scheme \"{other}\"; expected \"xyz\" or \"tms\"")),
        };
    }

    if let Some(v) = obj.get("bounds") {
        let arr = v.as_array().ok_or_else(|| "bounds must be an array of 4 numbers".to_owned())?;
        if arr.len() != 4 {
            return Err("bounds must be an array of 4 numbers [west, south, east, north]".to_owned());
        }
        let mut coords = [0.0f64; 4];
        for (slot, item) in coords.iter_mut().zip(arr) {
            let n = item.as_f64().ok_or_else(|| "bounds entries must be finite numbers".to_owned())?;
            if !n.is_finite() {
                return Err("bounds entries must be finite numbers".to_owned());
            }
            *slot = n;
        }
        let [west, south, east, north] = coords;
        let sw = LatLng::new(south, west).map_err(|e| format!("invalid bounds southwest: {e}"))?;
        let ne = LatLng::new(north, east).map_err(|e| format!("invalid bounds northeast: {e}"))?;
        if sw.latitude() > ne.latitude() || sw.longitude() > ne.longitude() {
            return Err("bounds southwest must be less than or equal to northeast".to_owned());
        }
        bounds = Some(LatLngBounds::hull(sw, ne));
    }

    if let Some(v) = obj.get("attribution") {
        let s = v.as_str().ok_or_else(|| "attribution must be a string".to_owned())?;
        if s.contains('\0') {
            return Err("attribution must not contain NUL bytes".to_owned());
        }
        attribution = (!s.is_empty()).then(|| s.to_owned());
    }

    if let Some(v) = obj.get("encoding") {
        let s = v.as_str().ok_or_else(|| "encoding must be a string".to_owned())?;
        dem_encoding = match s {
            "mapbox" => RasterEncoding::Mapbox,
            "terrarium" => RasterEncoding::Terrarium,
            other => {
                return Err(format!("unknown raster-dem encoding \"{other}\"; expected \"mapbox\" or \"terrarium\""));
            }
        };
    }

    if let Some(v) = obj.get("buffer") {
        let n = v.as_f64().ok_or_else(|| "buffer must be a non-negative integer".to_owned())?;
        if !n.is_finite() || n < 0.0 || n.fract() != 0.0 || n > f64::from(u32::MAX) {
            return Err("buffer must be a non-negative integer".to_owned());
        }
        buffer_u32 = n as u32;
        explicit_buffer = true;
    }

    if defaults.layer_kind == SourceKind::Geometry || explicit_buffer {
        tile_options.buffer = buffer(buffer_u32, tile_size).map_err(|e| e.message)?;
    }

    if let Some(v) = obj.get("tolerance") {
        let n = v.as_f64().ok_or_else(|| "tolerance must be a number".to_owned())?;
        tile_options.tolerance = tolerance(n).map_err(|e| e.message)?;
    }

    if let Some(v) = obj.get("clip") {
        tile_options.clip = v.as_bool().ok_or_else(|| "clip must be a boolean".to_owned())?;
    }

    if let Some(v) = obj.get("wrap") {
        tile_options.wrap = v.as_bool().ok_or_else(|| "wrap must be a boolean".to_owned())?;
    }

    Ok(InstanceConfig {
        zoom_range: Range::new(min_zoom, max_zoom),
        tile_size,
        scheme,
        bounds,
        attribution,
        dem_encoding,
        fetches_optional: defaults.fetches_optional,
        tile_options: Arc::new(tile_options),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_from_the_host() -> GeoJson {
        r#"{"type": "FeatureCollection", "features": [{"type": "Feature", "properties": {},
            "geometry": {"type": "Polygon", "coordinates": [[[0, 20], [20, 20], [20, 40], [0, 40], [0, 20]]]}}]}"#
            .parse()
            .unwrap()
    }

    fn box_corners(features: &TileFeatures) -> [(i16, i16); 2] {
        let [feature] = &features[..] else { panic!("one feature: {features:?}") };
        let Some(geo_types::Geometry::Polygon(polygon)) = &feature.geometry else { panic!("a polygon") };
        let ring = &polygon.exterior().0;
        let (xs, ys) = (ring.iter().map(|c| c.x), ring.iter().map(|c| c.y));
        [(xs.clone().min().unwrap(), ys.clone().min().unwrap()), (xs.max().unwrap(), ys.max().unwrap())]
    }

    #[test]
    fn the_hosts_geojson_is_cut_in_the_world_square_of_a_registered_projection() {
        let registry = crate::registry::default_registry();
        let identity = registry.style().projection("identity").unwrap();
        let root = CanonicalTileID::new(0, 0, 0);

        let tile = tile_features(box_from_the_host(), &root, &TileOptions::default(), identity);
        assert_eq!([(4096, 2276), (5006, 3186)], box_corners(&tile));

        let tile = tile_features(box_from_the_host(), &root, &TileOptions::default(), &WorldMapping::default());
        assert_eq!([(4096, 3101), (4551, 3631)], box_corners(&tile));
    }

    #[test]
    fn a_tile_answer_is_one_feature_collection() {
        for json in [
            r#"{"type":"FeatureCollection","features":[]}"#,
            r#"{"type":"Feature","geometry":{"type":"Point","coordinates":[1,2]},"properties":{}}"#,
            r#"{"type":"Point","coordinates":[1,2]}"#,
        ] {
            assert!(matches!(parse_tile_geojson(json), Ok(GeoJson::FeatureCollection(_))), "{json}");
        }
        for (json, expected) in [
            ("", "GeoJSON data must not be empty"),
            ("{", "GeoJSON data is not valid JSON"),
            (r#"{"type":"Nothing"}"#, "GeoJSON data is invalid"),
        ] {
            let message = parse_tile_geojson(json).unwrap_err().message;
            assert!(message.starts_with(expected), "{message}");
        }
    }

    #[test]
    fn style_json_overrides_validate_and_override_defaults() {
        let defaults = SourceTypeConfig {
            layer_kind: SourceKind::Geometry,
            min_zoom: 0,
            max_zoom: 22,
            tile_size: 512,
            scheme: Scheme::Xyz,
            bounds: None,
            attribution: Some("Default".to_owned()),
            dem_encoding: RasterEncoding::Mapbox,
            fetches_optional: false,
            tile_options: TileOptions::default(),
            explicit_buffer: false,
        };
        let resolved = resolve_instance_config(
            &defaults,
            r#"{"type":"custom","minzoom":2,"maxzoom":10,"tileSize":256,"scheme":"tms","bounds":[-10,-20,30,40],"attribution":"Override","buffer":64,"tolerance":0.5,"clip":true,"wrap":true,"extra_param":42}"#,
        )
        .unwrap();
        assert_eq!(resolved.zoom_range, Range::new(2, 10));
        assert_eq!(resolved.tile_size, 256);
        assert_eq!(resolved.scheme, Scheme::Tms);
        assert!(resolved.bounds.is_some());
        assert_eq!(resolved.attribution.as_deref(), Some("Override"));
        assert_eq!(resolved.tile_options.buffer, 64);
        assert_eq!(resolved.tile_options.tolerance, 0.5);
        assert!(resolved.tile_options.clip);
        assert!(resolved.tile_options.wrap);

        // Malformed values are rejected with clear errors.
        assert!(resolve_instance_config(&defaults, r#"{"minzoom":10,"maxzoom":4}"#).is_err());
        assert!(resolve_instance_config(&defaults, r#"{"tileSize":300}"#).is_err());
        assert!(resolve_instance_config(&defaults, r#"{"scheme":"bogus"}"#).is_err());
        assert!(resolve_instance_config(&defaults, r#"{"bounds":[1,2,3]}"#).is_err());
        assert!(resolve_instance_config(&defaults, r#"{"bounds":[10,10,-10,-10]}"#).is_err());
        assert!(resolve_instance_config(&defaults, r#"{"encoding":"invalid"}"#).is_err());
        assert!(resolve_instance_config(&defaults, r#"{"tileSize":256,"buffer":70000}"#).is_err());
        assert!(resolve_instance_config(&defaults, r#"{"tolerance":-1}"#).is_err());
        assert!(resolve_instance_config(&defaults, r#"{"clip":"yes"}"#).is_err());
        assert!(resolve_instance_config(&defaults, r#"{"wrap":1}"#).is_err());
    }
}
