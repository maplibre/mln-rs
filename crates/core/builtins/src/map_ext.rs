//! Typed helpers for built-in GeoJSON and image sources on [`mln_engine::Map`].

use std::sync::Arc;

use geojson::{GeoJson, GeometryValue};
use mln_engine::Map;
use mln_style::Source;
use mln_style::bitmap::PremultipliedImage;
use mln_style::error::Error;
use mln_style::expression::Functions;
use mln_style::geo::LatLng;
use mln_style::source::SourceData;
use mln_style::sources::geojson::{
    ClusterProperties, GeoJSONOptions, GeoJsonSourceOptions as StyleGeoJsonSourceOptions,
};
use mln_style::sources::image::ImageSourceOptions;
use mln_style::sources::{GeoJsonSourceType, ImageSourceType};

use crate::sources::geojson::{create_geojson_data_in, set_data};
use crate::sources::image::set_image;

/// The options of a GeoJSON source, which stay fixed for as long as the
/// style holds it. The defaults are the style specification's.
#[derive(Clone, Debug, PartialEq)]
pub struct GeoJsonSourceOptions {
    /// The lowest zoom level that the source has tiles for.
    pub min_zoom: u8,
    /// The highest zoom level that the source has tiles for, at most 24.
    pub max_zoom: u8,
    /// How far geometry simplifies, in tile pixels: finite and not negative.
    pub tolerance: f64,
    /// How far each tile reaches past its edges, in tile pixels, at most 512.
    pub buffer: u16,
    /// Whether line features carry their length, for `line-progress`.
    pub line_metrics: bool,
    /// Whether points gather into clusters.
    pub cluster: bool,
    /// How far apart points cluster, in pixels, at most 4095.
    pub cluster_radius: u16,
    /// The highest zoom level that clusters points, at most 30.
    pub cluster_max_zoom: u8,
    /// How many points make a cluster.
    pub cluster_min_points: usize,
    /// The
    /// [`clusterProperties`](https://maplibre.org/maplibre-style-spec/sources/#clusterproperties)
    /// object as JSON text.
    pub cluster_properties: Option<String>,
    /// Source attribution text, if any.
    pub attribution: Option<String>,
}

impl Default for GeoJsonSourceOptions {
    fn default() -> Self {
        Self::from_core(&GeoJSONOptions::default())
    }
}

impl GeoJsonSourceOptions {
    /// Converts `mln_style`'s [`GeoJSONOptions`] into [`GeoJsonSourceOptions`],
    /// serializing any `cluster_properties` back to JSON.
    #[must_use]
    pub fn from_core(options: &GeoJSONOptions) -> Self {
        GeoJsonSourceOptions {
            min_zoom: options.minzoom,
            max_zoom: options.maxzoom,
            tolerance: options.tolerance,
            buffer: options.buffer,
            line_metrics: options.line_metrics,
            cluster: options.cluster,
            cluster_radius: options.cluster_radius,
            cluster_max_zoom: options.cluster_max_zoom,
            cluster_min_points: options.cluster_min_points,
            cluster_properties: cluster_properties_json(options),
            attribution: options.attribution.clone(),
        }
    }

    /// Fails with [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind::InvalidArgument)
    /// for an option out of range.
    pub fn check(&self) -> Result<(), Error> {
        // Tiling stops at zoom 24, and a cluster ID holds its zoom level plus
        // one in five bits.
        if self.max_zoom > 24 {
            return Err(Error::invalid_argument("max_zoom must be an integer within [0, 24]"));
        }
        if self.cluster_max_zoom > 30 {
            return Err(Error::invalid_argument("cluster_max_zoom must be an integer within [0, 30]"));
        }
        if self.min_zoom > self.max_zoom {
            return Err(Error::invalid_argument("min_zoom must be less than or equal to max_zoom"));
        }
        if !self.tolerance.is_finite() || self.tolerance < 0.0 {
            return Err(Error::invalid_argument("tolerance must be finite and non-negative"));
        }
        if self.buffer > 512 {
            return Err(Error::invalid_argument("buffer must be at most 512"));
        }
        if self.cluster_radius > 4095 {
            return Err(Error::invalid_argument("cluster_radius must be at most 4095"));
        }
        Ok(())
    }

    /// Converts these options to `mln_style`'s [`GeoJSONOptions`], validating
    /// bounds and parsing any `cluster_properties` expressions against
    /// `functions`.
    pub fn to_core(&self, functions: &Arc<Functions>) -> Result<GeoJSONOptions, Error> {
        self.check()?;
        let cluster_properties = match &self.cluster_properties {
            Some(json) => parse_cluster_properties(json, functions)?,
            None => ClusterProperties::default(),
        };
        Ok(GeoJSONOptions {
            minzoom: self.min_zoom,
            maxzoom: self.max_zoom,
            tolerance: self.tolerance,
            buffer: self.buffer,
            line_metrics: self.line_metrics,
            cluster: self.cluster,
            cluster_radius: self.cluster_radius,
            cluster_max_zoom: self.cluster_max_zoom,
            cluster_min_points: self.cluster_min_points,
            cluster_properties,
            attribution: self.attribution.clone(),
            ..GeoJSONOptions::default()
        })
    }
}

/// The `clusterProperties` of `options` as a JSON object.
fn cluster_properties_json(options: &GeoJSONOptions) -> Option<String> {
    if options.cluster_properties.is_empty() {
        return None;
    }
    let members = options
        .cluster_properties
        .iter()
        .map(|(key, (map, reduce))| {
            let pair = mln_style::feature::Value::Array(vec![reduce.serialize(), map.serialize()]);
            (key.clone(), mln_style::conversion::value_to_json(&pair))
        })
        .collect::<serde_json::Map<_, _>>();
    Some(serde_json::Value::Object(members).to_string())
}

/// Parses a `clusterProperties` object through the style's conversion of a
/// GeoJSON source, as its one member. Fails with
/// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind::InvalidArgument)
/// for text that isn't such an object.
fn parse_cluster_properties(json: &str, functions: &Arc<Functions>) -> Result<ClusterProperties, Error> {
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|error| Error::invalid_argument(format!("cluster_properties is not valid JSON: {error}")))?;
    if !value.is_object() {
        return Err(Error::invalid_argument("cluster_properties must contain a JSON object"));
    }
    let wrapper = serde_json::json!({ "clusterProperties": value });
    let mut error = mln_style::conversion::Error::default();
    let options = mln_style::conversion::convert_geojson_options(
        &mln_style::conversion::Convertible::from(&wrapper),
        functions,
        &mut error,
    )
    .ok_or_else(|| Error::invalid_argument(format!("GeoJSON source options: {}", error.message)))?;
    Ok(options.cluster_properties)
}

/// Parses GeoJSON text (a feature collection, feature, or geometry).
///
/// Fails with [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind::InvalidArgument)
/// when `json` is not valid JSON or not a valid GeoJSON object.
pub fn parse_geojson(json: &str) -> Result<GeoJson, Error> {
    serde_json::from_str(json).map_err(|error| {
        let what = if error.is_data() { "invalid" } else { "not valid JSON" };
        Error::invalid_argument(format!("GeoJSON data is {what}: {error}"))
    })
}

/// Clustering reads a feature collection of points, so a clustered source
/// refuses other data up front, naming what it found. An empty collection
/// holds nothing to cluster. A source's filter (`filtered`) may drop non-point
/// features, so the build checks those it keeps.
pub fn check_clusterable(geojson: &GeoJson, filtered: bool) -> Result<(), Error> {
    let features = match geojson {
        GeoJson::FeatureCollection(collection) => &collection.features,
        other => {
            let found = if matches!(other, GeoJson::Feature(_)) { "a single feature" } else { "a bare geometry" };
            return Err(Error::invalid_argument(format!(
                "clustered GeoJSON data requires a feature collection; the data is {found}"
            )));
        }
    };
    if filtered {
        return Ok(());
    }
    let is_point = |feature: &geojson::Feature| matches!(&feature.geometry, Some(g) if matches!(g.value, GeometryValue::Point { .. }));
    match features.iter().position(|feature| !is_point(feature)) {
        None => Ok(()),
        Some(index) => Err(Error::invalid_argument(format!(
            "clustered GeoJSON data requires point geometry on every feature; feature {index} has {} geometry",
            features[index].geometry.as_ref().map_or("no", |g| g.value.type_name())
        ))),
    }
}

fn require_loaded(map: &Map) -> Result<(), Error> {
    if map.style_document_loaded() { Ok(()) } else { Err(Error::invalid_state("style is not loaded")) }
}

fn require_new_source(map: &Map, id: &str) -> Result<(), Error> {
    require_loaded(map)?;
    if map.source(id).is_some() {
        return Err(Error::already_exists(format!("source \"{id}\" already exists")));
    }
    Ok(())
}

/// Convenience methods on [`Map`] for built-in GeoJSON and image sources.
pub trait BuiltinSourcesExt {
    /// Adds a GeoJSON source `id` holding `data`, tiled or clustered in the
    /// map's current projection according to `options`.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind::InvalidState)
    /// when no style is loaded,
    /// [`ErrorKind::AlreadyExists`](mln_style::error::ErrorKind::AlreadyExists)
    /// when `id` already exists, and
    /// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind::InvalidArgument)
    /// when `options` or `data` are invalid.
    fn add_geojson_source(&mut self, id: &str, data: GeoJson, options: &GeoJsonSourceOptions) -> Result<(), Error>;

    /// Replaces the data of an existing GeoJSON source `id` with `data`,
    /// tiled or clustered in the map's current projection with the source's
    /// options.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind::InvalidState)
    /// when no style is loaded,
    /// [`ErrorKind::NotFound`](mln_style::error::ErrorKind::NotFound) when `id`
    /// does not exist, and
    /// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind::InvalidArgument)
    /// when `id` is not a GeoJSON source or `data` cannot be tiled or clustered.
    fn set_geojson_source_data(&mut self, id: &str, data: GeoJson) -> Result<(), Error>;

    /// Adds an image source `id` showing `image` at `coordinates`, its four
    /// corners clockwise from the top left.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind::InvalidState)
    /// when no style is loaded and
    /// [`ErrorKind::AlreadyExists`](mln_style::error::ErrorKind::AlreadyExists)
    /// when `id` already exists.
    fn add_image_source(&mut self, id: &str, image: PremultipliedImage, coordinates: [LatLng; 4]) -> Result<(), Error>;

    /// Replaces the image of an existing image source `id`.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind::InvalidState)
    /// when no style is loaded,
    /// [`ErrorKind::NotFound`](mln_style::error::ErrorKind::NotFound) when `id`
    /// does not exist, and
    /// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind::InvalidArgument)
    /// when `id` is not an image source.
    fn set_image_source(&mut self, id: &str, image: PremultipliedImage) -> Result<(), Error>;
}

impl BuiltinSourcesExt for Map {
    fn add_geojson_source(&mut self, id: &str, data: GeoJson, options: &GeoJsonSourceOptions) -> Result<(), Error> {
        require_new_source(self, id)?;
        let functions = Arc::clone(self.style().registry().functions());
        let core_options = Arc::new(options.to_core(&functions)?);
        if core_options.cluster {
            check_clusterable(&data, core_options.filter.is_some())?;
        }
        let world = self.transform_state().view().world().clone();
        let tiled = create_geojson_data_in(data, &core_options, &world)?;
        let source_data = SourceData::<GeoJsonSourceType>::with_description(
            StyleGeoJsonSourceOptions::new(core_options),
            Arc::new(tiled),
        );
        self.add_source(Source::new(id, source_data))
    }

    fn set_geojson_source_data(&mut self, id: &str, data: GeoJson) -> Result<(), Error> {
        require_loaded(self)?;
        let source = self.source(id).ok_or_else(|| Error::not_found(format!("source \"{id}\" does not exist")))?;
        let source_data = SourceData::<GeoJsonSourceType>::recover(source)
            .ok_or_else(|| Error::invalid_argument(format!("source \"{id}\" is not a GeoJSON source")))?;
        let core_options = Arc::clone(&source_data.options.options);
        if core_options.cluster {
            check_clusterable(&data, core_options.filter.is_some())?;
        }
        let world = self.transform_state().view().world().clone();
        let tiled = create_geojson_data_in(data, &core_options, &world)?;
        self.edit_style(|style| style.apply(set_data(id, Some(tiled))))
    }

    fn add_image_source(&mut self, id: &str, image: PremultipliedImage, coordinates: [LatLng; 4]) -> Result<(), Error> {
        require_new_source(self, id)?;
        let options = ImageSourceOptions { url: None, coordinates };
        let source_data = SourceData::<ImageSourceType>::with_description(options, Arc::new(image));
        self.add_source(Source::new(id, source_data))
    }

    fn set_image_source(&mut self, id: &str, image: PremultipliedImage) -> Result<(), Error> {
        require_loaded(self)?;
        self.edit_style(|style| style.apply(set_image(id, image)))
    }
}

#[cfg(test)]
mod tests {
    use mln_engine::{Context, ContextOptions, MapOptions};
    use mln_style::error::ErrorKind;
    use mln_style::tile_id::CanonicalTileID;

    use super::*;
    use crate::sources::geojson::geojson_data;

    const EMPTY_STYLE: &str = r#"{"version":8,"sources":{},"layers":[]}"#;
    const POINT_A: &str = r#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"Point","coordinates":[0.0,0.0]},"properties":{"name":"a"}}]}"#;
    const POINT_B: &str = r#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"Point","coordinates":[10.0,10.0]},"properties":{"name":"b"}}]}"#;

    const LINE: &str = r#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"LineString","coordinates":[[0,0],[1,1]]},"properties":{}}]}"#;

    /// Clustering takes a feature collection of points, or of anything a
    /// filter may drop, and names what it refuses.
    #[rstest::rstest]
    #[case::points(POINT_A, false, None)]
    #[case::an_empty_collection(r#"{"type":"FeatureCollection","features":[]}"#, false, None)]
    #[case::a_line_that_a_filter_may_drop(LINE, true, None)]
    #[case::a_line(LINE, false, Some("feature 0 has LineString geometry"))]
    #[case::a_bare_geometry(r#"{"type":"Point","coordinates":[0,0]}"#, false, Some("the data is a bare geometry"))]
    #[case::a_single_feature(
        r#"{"type":"Feature","geometry":{"type":"Point","coordinates":[0,0]},"properties":{}}"#,
        false,
        Some("the data is a single feature")
    )]
    fn clustering_takes_a_collection_of_points(
        #[case] json: &str,
        #[case] filtered: bool,
        #[case] refused: Option<&str>,
    ) {
        let result = check_clusterable(&parse_geojson(json).unwrap(), filtered);
        match refused {
            None => result.unwrap(),
            Some(reason) => {
                let error = result.unwrap_err();
                assert_eq!(error.kind, ErrorKind::InvalidArgument);
                assert!(error.message.contains(reason), "{}", error.message);
            }
        }
    }

    #[test]
    fn parse_geojson_parses_valid_and_rejects_invalid() {
        let parsed = parse_geojson(POINT_A).expect("valid GeoJSON");
        assert!(matches!(parsed, GeoJson::FeatureCollection(_)));

        let bad_json = parse_geojson("{not json").expect_err("invalid JSON fails");
        assert_eq!(bad_json.kind, ErrorKind::InvalidArgument);
        assert!(bad_json.to_string().contains("not valid JSON"));

        let bad_geojson = parse_geojson(r#"{"type":"Unknown"}"#).expect_err("invalid GeoJSON fails");
        assert_eq!(bad_geojson.kind, ErrorKind::InvalidArgument);
        assert!(bad_geojson.to_string().contains("invalid"));
    }

    #[test]
    fn add_and_update_geojson_source_on_map() {
        let ctx = Context::with_registry(&ContextOptions::default(), crate::registry()).expect("context");
        let mut map = ctx.create_map(MapOptions::default()).expect("map");

        let before_style = map
            .add_geojson_source("points", parse_geojson(POINT_A).expect("GeoJSON"), &GeoJsonSourceOptions::default())
            .expect_err("style must be loaded");
        assert_eq!(before_style.kind, ErrorKind::InvalidState);

        map.set_style_json(EMPTY_STYLE).expect("empty style");
        map.add_geojson_source("points", parse_geojson(POINT_A).expect("GeoJSON"), &GeoJsonSourceOptions::default())
            .expect("add GeoJSON source");

        let source = map.source("points").expect("source exists");
        let first = geojson_data(source).expect("GeoJSON data attached");
        let tile = first.tile(&CanonicalTileID::new(0, 0, 0));
        assert_eq!(tile.len(), 1);
        assert_eq!(tile[0].properties.get("name"), Some(&mln_style::feature::Value::String("a".to_owned())));

        let duplicate = map
            .add_geojson_source("points", parse_geojson(POINT_A).expect("GeoJSON"), &GeoJsonSourceOptions::default())
            .expect_err("duplicate source fails");
        assert_eq!(duplicate.kind, ErrorKind::AlreadyExists);

        map.set_geojson_source_data("points", parse_geojson(POINT_B).expect("GeoJSON")).expect("update GeoJSON source");
        let source = map.source("points").expect("source exists");
        let updated = geojson_data(source).expect("updated GeoJSON data");
        let tile = updated.tile(&CanonicalTileID::new(0, 0, 0));
        assert_eq!(tile.len(), 1);
        assert_eq!(tile[0].properties.get("name"), Some(&mln_style::feature::Value::String("b".to_owned())));

        let missing = map
            .set_geojson_source_data("missing", parse_geojson(POINT_B).expect("GeoJSON"))
            .expect_err("missing source fails");
        assert_eq!(missing.kind, ErrorKind::NotFound);

        let bad_options = GeoJsonSourceOptions { max_zoom: 25, ..GeoJsonSourceOptions::default() };
        let invalid = map
            .add_geojson_source("bad", parse_geojson(POINT_A).expect("GeoJSON"), &bad_options)
            .expect_err("out-of-range options fail");
        assert_eq!(invalid.kind, ErrorKind::InvalidArgument);
    }

    #[test]
    fn add_and_update_image_source_on_map() {
        let ctx = Context::with_registry(&ContextOptions::default(), crate::registry()).expect("context");
        let mut map = ctx.create_map(MapOptions::default()).expect("map");
        map.set_style_json(EMPTY_STYLE).expect("empty style");

        let coords = [
            LatLng::new(1.0, 0.0).expect("latlng"),
            LatLng::new(1.0, 1.0).expect("latlng"),
            LatLng::new(0.0, 1.0).expect("latlng"),
            LatLng::new(0.0, 0.0).expect("latlng"),
        ];
        let red = PremultipliedImage::from_vec(mln_style::size::Size::new(1, 1), vec![255, 0, 0, 255]);
        let blue = PremultipliedImage::from_vec(mln_style::size::Size::new(1, 1), vec![0, 0, 255, 255]);

        map.add_image_source("overlay", red, coords).expect("add image source");
        let source = map.source("overlay").expect("source exists");
        let data = SourceData::<ImageSourceType>::recover(source).expect("image source");
        assert_eq!(data.options.coordinates, coords);
        assert_eq!(
            data.description::<PremultipliedImage>().map(|img| img.data.as_slice()),
            Some(&[255, 0, 0, 255][..])
        );

        map.set_image_source("overlay", blue).expect("update image source");
        let source = map.source("overlay").expect("source exists");
        let data = SourceData::<ImageSourceType>::recover(source).expect("image source");
        assert_eq!(
            data.description::<PremultipliedImage>().map(|img| img.data.as_slice()),
            Some(&[0, 0, 255, 255][..])
        );
    }
}
