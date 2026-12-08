//! The map handle's style commands: sources and their data, images,
//! layers, the light, the global state and transitions.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(not(target_family = "wasm"))]
use geojson::{GeoJson, GeometryValue};
#[cfg(target_family = "wasm")]
use mln_builtins::sources::geojson::{GeoJSONData, create_geojson_data_from_features_in, set_data};
#[cfg(not(target_family = "wasm"))]
use mln_builtins::sources::geojson::{GeoJSONData, create_geojson_data_in, set_data};
use mln_builtins::sources::image::set_image;
use mln_style::bitmap::PremultipliedImage;
#[cfg(target_family = "wasm")]
use mln_style::collections::VecMap as UpdateMap;
use mln_style::crs::WorldMapping;
use mln_style::error::Error;
use mln_style::expression::Functions;
#[cfg(target_family = "wasm")]
use mln_style::feature::geojson::ParsedGeoJson;
use mln_style::geo::{LatLng, LatLngBounds};
#[cfg(not(target_family = "wasm"))]
use mln_style::hash::HashMap as UpdateMap;
use mln_style::image::StyleImage;
use mln_style::range::Range;
use mln_style::source::SourceData;
use mln_style::sources::image::ImageSourceOptions;
use mln_style::sources::{GeoJSONOptions, GeoJsonSourceType, ImageSourceType, geojson_source};
use mln_style::tileset::{RasterEncoding, Scheme, VectorEncoding};
use mln_style::{Edit, HostTransitionSettings, PropertyTransition, Source, SourceInstance};

use crate::completion::{Completion, Resolver};
#[cfg(not(target_family = "wasm"))]
use crate::completion::{ResolverInner, box_result};
use crate::map::{Applied, Map, MapEntry, MapId, flush, style_not_loaded};
#[cfg(not(target_family = "wasm"))]
use crate::map::{MapOp, OpOutcome};
#[cfg(not(target_family = "wasm"))]
use crate::runtime::{Background, RuntimeTask, post_task};
use crate::runtime::{Outbox, RuntimeCore};

/// The tiles that a source lists in the style itself, rather than at a URL.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceTiles {
    pub urls: Vec<String>,
    pub zoom_range: Range<u8>,
    pub scheme: Scheme,
    pub bounds: Option<LatLngBounds>,
    pub vector_encoding: Option<VectorEncoding>,
    pub raster_encoding: Option<RasterEncoding>,
}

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
    /// object as JSON text, which the runtime's thread parses.
    pub cluster_properties: Option<String>,
    pub attribution: Option<String>,
}

impl Default for GeoJsonSourceOptions {
    fn default() -> Self {
        GeoJsonSourceOptions::from_core(&GeoJSONOptions::default())
    }
}

impl GeoJsonSourceOptions {
    fn from_core(options: &GeoJSONOptions) -> Self {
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

    /// Fails with [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for an
    /// option out of range.
    fn check(&self) -> Result<(), Error> {
        // Tiling stops at zoom 24, and a cluster ID holds its zoom level plus
        // one in five bits.
        if self.max_zoom > 24 {
            return Err(crate::rt_err!(InvalidArgument, "max_zoom must be an integer within [0, 24]"));
        }
        if self.cluster_max_zoom > 30 {
            return Err(crate::rt_err!(InvalidArgument, "cluster_max_zoom must be an integer within [0, 30]"));
        }
        if self.min_zoom > self.max_zoom {
            return Err(crate::rt_err!(InvalidArgument, "min_zoom must be less than or equal to max_zoom"));
        }
        if !self.tolerance.is_finite() || self.tolerance < 0.0 {
            return Err(crate::rt_err!(InvalidArgument, "tolerance must be finite and non-negative"));
        }
        if self.buffer > 512 {
            return Err(crate::rt_err!(InvalidArgument, "buffer must be at most 512"));
        }
        if self.cluster_radius > 4095 {
            return Err(crate::rt_err!(InvalidArgument, "cluster_radius must be at most 4095"));
        }
        Ok(())
    }

    /// Parses the cluster properties on this thread against `functions`, for
    /// a caller that must reject them before it sends the source, which
    /// [`Map::add_geojson_source`] otherwise parses on the runtime's thread.
    /// Fails with [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for
    /// text that isn't a `clusterProperties` object.
    pub fn check_cluster_properties(&self, functions: &Arc<Functions>) -> Result<(), Error> {
        self.cluster_properties.as_deref().map_or(Ok(()), |json| parse_cluster_properties(json, functions).map(drop))
    }

    /// The core's options, with the cluster properties parsed against
    /// `functions`.
    fn into_core(self, functions: &Arc<Functions>) -> Result<GeoJSONOptions, Error> {
        let cluster_properties = match &self.cluster_properties {
            Some(json) => parse_cluster_properties(json, functions)?,
            None => mln_style::sources::geojson::ClusterProperties::default(),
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
            attribution: self.attribution,
            ..GeoJSONOptions::default()
        })
    }
}

/// Parses a `clusterProperties` object through the style's conversion of a
/// GeoJSON source, as its one member. Fails with
/// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for text that isn't
/// such an object.
fn parse_cluster_properties(
    json: &str,
    functions: &Arc<Functions>,
) -> Result<mln_style::sources::geojson::ClusterProperties, Error> {
    let value = mln_style::conversion::json_write::parse_value(json).map_err(|error| {
        #[cfg(target_family = "wasm")]
        let _ = error;
        crate::rt_err!(InvalidArgument, "cluster_properties is not valid JSON: {error}")
    })?;
    if !matches!(value, mln_style::feature::Value::Object(_)) {
        return Err(crate::rt_err!(InvalidArgument, "cluster_properties must contain a JSON object"));
    }
    let mut wrapper_obj = mln_style::feature::ValueObject::new();
    wrapper_obj.insert("clusterProperties".to_owned(), value);
    let wrapper = mln_style::feature::Value::Object(wrapper_obj);
    let mut error = mln_style::conversion::Error::default();
    let options = mln_style::conversion::convert_geojson_options(
        &mln_style::conversion::Convertible::from(&wrapper),
        functions,
        &mut error,
    )
    .ok_or_else(|| crate::rt_err!(InvalidArgument, "GeoJSON source options: {}", error.message))?;
    Ok(options.cluster_properties)
}

/// A source of the map's style.
#[derive(Clone, Debug)]
pub struct SourceInfo {
    pub id: String,
    /// The source's type, such as `geojson`: a type of the style
    /// specification's, or one that the runtime's registry adds.
    pub source_type: &'static str,
    pub is_volatile: bool,
    /// The source's attribution. A tile source with a URL has none until its
    /// TileJSON loads.
    pub attribution: Option<String>,
    pub url: Option<String>,
    /// The tiles a tile source lists in the style itself.
    pub tiles: Option<SourceTiles>,
    /// A tile source's tile size.
    pub tile_size: Option<u16>,
    /// A vector source's tile format.
    pub vector_encoding: Option<VectorEncoding>,
    pub geojson: Option<GeoJsonSourceOptions>,
}

/// A layer of the map's style.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerInfo {
    pub id: String,
    /// The layer's [type](https://maplibre.org/maplibre-style-spec/layers/#type),
    /// such as `fill`.
    pub layer_type: &'static str,
    /// The source's ID, for a layer that takes one.
    pub source_id: Option<String>,
    /// The layer of a vector source that the layer draws.
    pub source_layer: Option<String>,
    pub min_zoom: Option<f64>,
    pub max_zoom: Option<f64>,
    pub visible: bool,
}

#[cfg(not(target_family = "wasm"))]
type PendingGeoJson = GeoJson;
#[cfg(target_family = "wasm")]
type PendingGeoJson = ParsedGeoJson;

/// GeoJSON data for one source: the data being built, and the newest data
/// that waits to follow it.
struct GeoJsonUpdate {
    /// The source the data is for; a source that replaced it under its id
    /// doesn't take it.
    instance: SourceInstance,
    /// The build in progress, by its number, and its completion, which
    /// resolves when the data is installed or when something replaced the
    /// source's data first.
    building: Option<(u64, Resolver<Applied>)>,
    waiting: Option<(PendingGeoJson, Resolver<Applied>)>,
}

/// The GeoJSON sources whose new data is still being built, by source ID.
#[derive(Default)]
pub(crate) struct GeoJsonUpdates(UpdateMap<String, GeoJsonUpdate>);

/// Cancels the GeoJSON data that waits for sources that left the style.
pub(crate) fn reconcile(entry: &mut MapEntry, outbox: &mut Outbox) {
    let map = &entry.core;
    entry.geojson_updates.0.retain(|id, update| {
        if map.source(id).is_some_and(|found| found.instance() == update.instance) {
            return true;
        }
        let cancelled = || Err(crate::rt_err!(Cancelled, "the source left the style before its data was ready"));
        if let Some((_, resolver)) = update.building.take() {
            outbox.resolve(resolver, cancelled());
        }
        if let Some((_, resolver)) = update.waiting.take() {
            outbox.resolve(resolver, cancelled());
        }
        false
    });
}

/// Cancels the GeoJSON data that waits for a released map's sources, before
/// its release completes.
pub(crate) fn release(entry: &mut MapEntry, outbox: &mut Outbox) {
    for (_, mut update) in std::mem::take(&mut entry.geojson_updates.0) {
        let cancelled = || Err(crate::rt_err!(Cancelled, "the map was released before the data was ready"));
        if let Some((_, resolver)) = update.building.take() {
            outbox.resolve(resolver, cancelled());
        }
        if let Some((_, resolver)) = update.waiting.take() {
            outbox.resolve(resolver, cancelled());
        }
    }
}

#[cfg(not(target_family = "wasm"))]
fn quote(id: &str) -> String {
    format!("\"{id}\"")
}

fn require_loaded(map: &mln_engine::map::Map) -> Result<(), Error> {
    if map.style_document_loaded() { Ok(()) } else { Err(style_not_loaded()) }
}

fn source_not_found(id: &str) -> Error {
    #[cfg(target_family = "wasm")]
    let _ = id;
    crate::rt_err!(NotFound, "source {} does not exist", quote(id))
}

fn find_source<'a>(map: &'a mln_engine::map::Map, id: &str) -> Result<&'a Source, Error> {
    map.source(id).ok_or_else(|| source_not_found(id))
}

/// The error for the source `id`, which isn't `kind`, as in `source "water"
/// is not a GeoJSON source`.
fn not_a(id: &str, kind: &str) -> Error {
    #[cfg(target_family = "wasm")]
    let _ = (id, kind);
    crate::rt_err!(InvalidArgument, "source {} is not {kind}", quote(id))
}

/// The data of the source `id`, a GeoJSON source.
fn geojson_data<'a>(map: &'a mln_engine::map::Map, id: &str) -> Result<&'a SourceData<GeoJsonSourceType>, Error> {
    SourceData::recover(find_source(map, id)?).ok_or_else(|| not_a(id, "a GeoJSON source"))
}

/// The data of the source `id`, an image source.
fn image_data<'a>(map: &'a mln_engine::map::Map, id: &str) -> Result<&'a SourceData<ImageSourceType>, Error> {
    SourceData::recover(find_source(map, id)?).ok_or_else(|| not_a(id, "an image source"))
}

fn require_new_source(map: &mln_engine::map::Map, id: &str) -> Result<(), Error> {
    require_loaded(map)?;
    if map.source(id).is_some() {
        return Err(crate::rt_err!(AlreadyExists, "source {} already exists", quote(id)));
    }
    Ok(())
}

/// The `clusterProperties` of `options` as a JSON object.
fn cluster_properties_json(options: &GeoJSONOptions) -> Option<String> {
    if options.cluster_properties.is_empty() {
        return None;
    }
    let mut members = mln_style::feature::ValueObject::new();
    for (key, (map, reduce)) in &options.cluster_properties {
        members.insert(key.clone(), mln_style::feature::Value::Array(vec![reduce.serialize(), map.serialize()]));
    }
    Some(mln_style::conversion::json_write::value_to_string(&mln_style::feature::Value::Object(members)))
}

/// What the API reports about `source`.
fn source_info(registry: &mln_engine::Registry, source: &Source) -> SourceInfo {
    let summary = registry.source_summary(source);
    SourceInfo {
        id: source.id().to_owned(),
        source_type: source.info().name,
        is_volatile: source.common().volatile,
        attribution: registry.source_attribution(source).filter(|attribution| !attribution.is_empty()),
        url: summary.url,
        tiles: summary.inline_tileset.map(|tileset| SourceTiles {
            urls: tileset.tiles,
            zoom_range: tileset.zoom_range,
            scheme: tileset.scheme,
            bounds: tileset.bounds,
            vector_encoding: tileset.vector_encoding,
            raster_encoding: tileset.raster_encoding,
        }),
        tile_size: summary.tile_size,
        vector_encoding: summary.vector_encoding,
        geojson: summary.geojson.map(|options| GeoJsonSourceOptions::from_core(&options)),
    }
}

fn layer_info(layer: &mln_style::Layer) -> LayerInfo {
    LayerInfo {
        id: layer.id().to_owned(),
        layer_type: layer.info().name,
        source_id: Some(layer.source_id()).filter(|id| !id.is_empty()).map(str::to_owned),
        source_layer: Some(layer.source_layer()).filter(|id| !id.is_empty()).map(str::to_owned),
        min_zoom: Some(layer.min_zoom()).filter(|zoom| zoom.is_finite()),
        max_zoom: Some(layer.max_zoom()).filter(|zoom| zoom.is_finite()),
        visible: layer.visibility() != mln_style::types::VisibilityType::None,
    }
}

/// Parses GeoJSON text, on the runtime's thread.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn parse_geojson(json: &str) -> Result<GeoJson, Error> {
    mln_style::feature::geojson::parse_str(json).map_err(|error| {
        let what = if error.is_data() { "invalid" } else { "not valid JSON" };
        crate::rt_err!(InvalidArgument, "GeoJSON data is {what}: {error}")
    })
}

/// Parses GeoJSON text directly into [`ParsedGeoJson`] on `wasm32`.
#[cfg(target_family = "wasm")]
pub(crate) fn parse_geojson(json: &str) -> Result<ParsedGeoJson, Error> {
    mln_style::feature::geojson::parse_str_direct(json)
        .map_err(|_error| crate::rt_err!(InvalidArgument, "GeoJSON data is invalid"))
}

/// Clustering reads a feature collection of points, so a clustered source
/// refuses other data up front, naming what it found. An empty collection
/// holds nothing to cluster. The source's filter (`filtered`) may drop the
/// features that aren't points, so the build checks those it keeps.
#[cfg(not(target_family = "wasm"))]
fn check_clusterable(geojson: &GeoJson, filtered: bool) -> Result<(), Error> {
    let features = match geojson {
        GeoJson::FeatureCollection(collection) => &collection.features,
        other => {
            let found = if matches!(other, GeoJson::Feature(_)) { "a single feature" } else { "a bare geometry" };
            return Err(crate::rt_err!(
                InvalidArgument,
                "clustered GeoJSON data requires a feature collection; the data is {found}"
            ));
        }
    };
    if filtered {
        return Ok(());
    }
    let point = |feature: &geojson::Feature| matches!(&feature.geometry, Some(g) if matches!(g.value, GeometryValue::Point { .. }));
    match features.iter().position(|feature| !point(feature)) {
        None => Ok(()),
        Some(index) => Err(crate::rt_err!(
            InvalidArgument,
            "clustered GeoJSON data requires point geometry on every feature; feature {index} has {} geometry",
            features[index].geometry.as_ref().map_or("no", |g| g.value.type_name())
        )),
    }
}

#[cfg(target_family = "wasm")]
fn check_clusterable(geojson: &ParsedGeoJson, filtered: bool) -> Result<(), Error> {
    let ParsedGeoJson::FeatureCollection(features) = geojson else {
        return Err(crate::rt_err!(InvalidArgument, "clustered GeoJSON data requires a feature collection"));
    };
    if filtered {
        return Ok(());
    }
    let point =
        |feature: &mln_style::feature::Feature<f64>| matches!(&feature.geometry, Some(geo_types::Geometry::Point(_)));
    if features.iter().any(|feature| !point(feature)) {
        return Err(crate::rt_err!(InvalidArgument, "clustered GeoJSON data requires point geometry on every feature"));
    }
    Ok(())
}

/// Style commands and queries dispatched via [`MapOp::Style`].
#[cfg(not(target_family = "wasm"))]
pub(crate) enum StyleOp {
    SetGlobalStateProperty { name: String, json: String },
    GlobalState,
    InvalidateExpressionFunctions(Vec<String>),
    StyleSource(String),
    StyleSources,
    SetStyleSourceVolatile { source_id: String, is_volatile: bool },
    AddGeoJsonSource { source_id: String, options: Box<GeoJsonSourceOptions> },
    SetGeoJsonSourceUrl { source_id: String, url: String },
    SetGeoJsonSourceData { source_id: String, json: String },
    SetGeoJsonSourceSynchronousTiling { source_id: String, enabled: bool },
    SetStyleImage(Box<StyleImage>),
    RemoveStyleImage(String),
    StyleImage(String),
    AddImageSource { source_id: String, coordinates: Box<[LatLng; 4]>, image: Box<PremultipliedImage> },
    SetImageSourceUrl { source_id: String, url: String },
    SetImageSourceImage { source_id: String, image: Box<PremultipliedImage> },
    SetImageSourceCoordinates { source_id: String, coordinates: Box<[LatLng; 4]> },
    ImageSourceCoordinates(String),
    StyleLayer(String),
    StyleLayers,
    MoveStyleLayer { layer_id: String, before_layer_id: Option<String> },
    SetStyleTransitionOptions { transition: PropertyTransition, host: HostTransitionSettings },
    StyleTransitionOptions,
}

#[cfg(not(target_family = "wasm"))]
impl StyleOp {
    pub(crate) fn needs_background(&self) -> bool {
        matches!(self, StyleOp::SetGeoJsonSourceData { .. })
    }
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn execute_style_op(
    entry: &mut MapEntry,
    id: MapId,
    op: StyleOp,
    resolver: &mut Option<ResolverInner>,
    background: Option<Background>,
    outbox: &mut Outbox,
) -> OpOutcome {
    let map = &mut entry.core;
    match op {
        StyleOp::SetGlobalStateProperty { name, json } => {
            OpOutcome::Applied(map.edit_loaded_style(|style| style.set_global_state_property_json(&name, &json)))
        }
        StyleOp::GlobalState => OpOutcome::Value(Ok(Box::new(map.style().global_state_json()))),
        StyleOp::InvalidateExpressionFunctions(names) => {
            if names.is_empty() {
                map.invalidate_expression_functions(None);
            } else {
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                map.invalidate_expression_functions(Some(&refs));
            }
            OpOutcome::Applied(Ok(()))
        }
        StyleOp::StyleSource(source_id) => {
            OpOutcome::Value(Ok(Box::new(map.source(&source_id).map(|source| source_info(map.registry(), source)))))
        }
        StyleOp::StyleSources => {
            let sources: Vec<SourceInfo> = map.sources().map(|source| source_info(map.registry(), source)).collect();
            OpOutcome::Value(Ok(Box::new(sources)))
        }
        StyleOp::SetStyleSourceVolatile { source_id, is_volatile } => OpOutcome::Applied((|| {
            require_loaded(map)?;
            let mut common = *find_source(map, &source_id)?.common();
            common.volatile = is_volatile;
            map.edit_style(|style| style.apply(Edit::SetSourceCommon { id: source_id, common }))
        })()),
        StyleOp::AddGeoJsonSource { source_id, options } => OpOutcome::Applied((|| {
            let functions = Arc::clone(map.style().registry().functions());
            let options = options.into_core(&functions)?;
            require_new_source(map, &source_id)?;
            map.add_source(geojson_source(&source_id, Arc::new(options)))
        })()),
        StyleOp::SetGeoJsonSourceUrl { source_id, url } => {
            let result = (|| {
                require_loaded(&entry.core)?;
                let edit = GeoJsonSourceType::set_url(source_id.clone(), url);
                entry.core.edit_style(|style| style.apply(edit))?;
                if let Some((_, resolver)) =
                    entry.geojson_updates.0.get_mut(&source_id).and_then(|update| update.waiting.take())
                {
                    outbox.resolve(resolver, Err(crate::rt_err!(Cancelled, "the source's URL replaced its data")));
                }
                Ok(())
            })();
            OpOutcome::Applied(result)
        }
        StyleOp::SetGeoJsonSourceData { source_id, json } => {
            let installed = match (resolver.take(), background) {
                (Some(resolver), Some(background)) => {
                    match queue_geojson(
                        entry,
                        id,
                        &source_id,
                        &json,
                        Resolver::from_inner(resolver),
                        background,
                        outbox,
                    ) {
                        Ok(installed) => installed,
                        Err((error, resolver)) => {
                            outbox.resolve(resolver, Err(error));
                            None
                        }
                    }
                }
                _ => None,
            };
            OpOutcome::Deferred(installed)
        }
        StyleOp::SetGeoJsonSourceSynchronousTiling { source_id, enabled } => OpOutcome::Applied((|| {
            require_loaded(map)?;
            map.edit_style(|style| style.apply(GeoJsonSourceType::set_synchronous(source_id, enabled)))
        })()),
        StyleOp::SetStyleImage(image) => {
            OpOutcome::Applied(map.edit_loaded_style(|style| style.apply(Edit::AddImage(Arc::new(*image)))))
        }
        StyleOp::RemoveStyleImage(image_id) => OpOutcome::Applied(map.edit_loaded_style(|style| {
            if style.image(&image_id).is_none() {
                return Err(crate::rt_err!(NotFound, "style image {} does not exist", quote(&image_id)));
            }
            style.apply(Edit::RemoveImage(image_id))
        })),
        StyleOp::StyleImage(image_id) => OpOutcome::Value(Ok(Box::new(map.style().image(&image_id).cloned()))),
        StyleOp::AddImageSource { source_id, coordinates, image } => OpOutcome::Applied((|| {
            require_new_source(map, &source_id)?;
            let options = ImageSourceOptions { url: None, coordinates: *coordinates };
            let data = SourceData::<ImageSourceType>::with_description(options, Arc::new(*image));
            map.add_source(Source::new(&source_id, data))
        })()),
        StyleOp::SetImageSourceUrl { source_id, url } => OpOutcome::Applied((|| {
            require_loaded(map)?;
            map.edit_style(|style| style.apply(ImageSourceType::set_url(source_id, url)))
        })()),
        StyleOp::SetImageSourceImage { source_id, image } => OpOutcome::Applied((|| {
            require_loaded(map)?;
            map.edit_style(|style| style.apply(set_image(source_id, *image)))
        })()),
        StyleOp::SetImageSourceCoordinates { source_id, coordinates } => OpOutcome::Applied((|| {
            require_loaded(map)?;
            map.edit_style(|style| style.apply(ImageSourceType::set_coordinates(source_id, *coordinates)))
        })()),
        StyleOp::ImageSourceCoordinates(source_id) => {
            OpOutcome::Value(box_result(image_data(map, &source_id).map(|data| data.options.coordinates)))
        }
        StyleOp::StyleLayer(layer_id) => OpOutcome::Value(Ok(Box::new(map.style().layer(&layer_id).map(layer_info)))),
        StyleOp::StyleLayers => {
            let layers: Vec<LayerInfo> = map.style().layers().map(layer_info).collect();
            OpOutcome::Value(Ok(Box::new(layers)))
        }
        StyleOp::MoveStyleLayer { layer_id, before_layer_id } => {
            OpOutcome::Applied(map.edit_loaded_style(|style| style.move_layer(&layer_id, before_layer_id.as_deref())))
        }
        StyleOp::SetStyleTransitionOptions { transition, host } => {
            OpOutcome::Applied(map.edit_loaded_style(|style| set_transition_options(style, transition, host)))
        }
        StyleOp::StyleTransitionOptions => OpOutcome::Value(Ok(Box::new(transition_options(map.style())))),
    }
}

#[cfg(target_family = "wasm")]
#[derive(Clone)]
struct WasmBackground {
    pool: mln_engine::exec::pool::Pool,
    runtime: std::sync::Weak<crate::runtime::RuntimeShared>,
}

#[cfg(target_family = "wasm")]
type GeoJsonBackground = WasmBackground;
#[cfg(not(target_family = "wasm"))]
type GeoJsonBackground = Background;

impl Map {
    // MARK: - Global state

    /// Sets the value `name` that the style's `global-state` expressions
    /// read, from JSON. See `Style::set_global_state_property_json`.
    pub fn set_global_state_property(
        &self,
        name: impl Into<String>,
        json: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let name = name.into();
        let json = json.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::SetGlobalStateProperty { name, json }))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_loaded_style_dyn(&mut |style| style.set_global_state_property_json(&name, &json))
        }
    }

    /// The style's global state as a JSON object.
    pub fn global_state(&self) -> Result<Completion<String>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::Style(StyleOp::GlobalState)).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query_fn(|entry| Ok(Box::new(entry.core.style().global_state_json()))).map(Completion::from_inner)
        }
    }

    /// Invalidates host-dependent (`Dependency::HOST`) expression functions so
    /// affected layers re-evaluate and affected sources re-lay out. An empty
    /// list invalidates all host-dependent functions.
    pub fn invalidate_expression_functions(&self, names: Vec<String>) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::InvalidateExpressionFunctions(names)))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied(move |entry, _| {
                if names.is_empty() {
                    entry.core.invalidate_expression_functions(None);
                } else {
                    let mut refs = Vec::with_capacity(names.len());
                    for name in &names {
                        refs.push(name.as_str());
                    }
                    entry.core.invalidate_expression_functions(Some(&refs));
                }
                Ok(())
            })
        }
    }

    // MARK: - Sources

    /// A source of the style, or `None` when the style has no such source.
    pub fn style_source(&self, source_id: impl Into<String>) -> Result<Completion<Option<SourceInfo>>, Error> {
        let source_id = source_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::Style(StyleOp::StyleSource(source_id))).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query(move |entry| {
                let map = &entry.core;
                Ok(map.source(&source_id).map(|source| source_info(map.registry(), source)))
            })
        }
    }

    /// The style's sources, in style order.
    pub fn style_sources(&self) -> Result<Completion<Vec<SourceInfo>>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::Style(StyleOp::StyleSources)).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query_fn(|entry| {
                let map = &entry.core;
                let mut sources = Vec::new();
                for source in map.sources() {
                    sources.push(source_info(map.registry(), source));
                }
                Ok(Box::new(sources))
            })
            .map(Completion::from_inner)
        }
    }

    /// Sets whether a source keeps its tiles out of the persistent cache.
    pub fn set_style_source_volatile(
        &self,
        source_id: impl Into<String>,
        is_volatile: bool,
    ) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::SetStyleSourceVolatile { source_id, is_volatile }))
        }
        #[cfg(target_family = "wasm")]
        {
            let mut source_id = Some(source_id);
            self.run_applied(move |entry, _| {
                let Some(id) = source_id.take() else { return Ok(()) };
                let map = &mut entry.core;
                require_loaded(map)?;
                let mut common = *find_source(map, &id)?.common();
                common.volatile = is_volatile;
                crate::map::apply_style_edit(map, false, Edit::SetSourceCommon { id, common })
            })
        }
    }

    // MARK: - GeoJSON sources

    /// Adds a GeoJSON source with no data and `options`, which stay fixed
    /// for as long as the style holds it.
    pub fn add_geojson_source(
        &self,
        source_id: impl Into<String>,
        options: GeoJsonSourceOptions,
    ) -> Result<Completion<Applied>, Error> {
        options.check()?;
        let source_id = source_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::AddGeoJsonSource { source_id, options: Box::new(options) }))
        }
        #[cfg(target_family = "wasm")]
        {
            let mut options = Some(options);
            self.run_applied(move |entry, _| {
                let Some(options) = options.take() else { return Ok(()) };
                let map = &mut entry.core;
                let functions = Arc::clone(map.style().registry().functions());
                let options = options.into_core(&functions)?;
                require_new_source(map, &source_id)?;
                map.add_source(geojson_source(&source_id, Arc::new(options)))
            })
        }
    }

    /// Makes a GeoJSON source load its data from `url`.
    pub fn set_geojson_source_url(
        &self,
        source_id: impl Into<String>,
        url: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        let url = url.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::SetGeoJsonSourceUrl { source_id, url }))
        }
        #[cfg(target_family = "wasm")]
        {
            let mut url = Some(url);
            self.run_applied(move |entry, outbox| {
                let Some(url) = url.take() else { return Ok(()) };
                require_loaded(&entry.core)?;
                let edit = GeoJsonSourceType::set_url(source_id.clone(), url);
                crate::map::apply_style_edit(&mut entry.core, false, edit)?;
                if let Some((_, resolver)) =
                    entry.geojson_updates.0.get_mut(&source_id).and_then(|update| update.waiting.take())
                {
                    outbox.resolve(resolver, Err(crate::rt_err!(Cancelled, "the source's URL replaced its data")));
                }
                Ok(())
            })
        }
    }

    /// Replaces the data of a GeoJSON source with the GeoJSON text `json`, a
    /// feature collection, feature or geometry.
    pub fn set_geojson_source_data(
        &self,
        source_id: impl Into<String>,
        json: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        let json = json.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::SetGeoJsonSourceData { source_id, json }))
        }
        #[cfg(target_family = "wasm")]
        {
            let (_sent, id, sequence) = self.shared.reserve_send()?;
            let (completion, resolver) = self.shared.completion(self.discard_handler());
            let mut background =
                Some(WasmBackground { pool: self.pool(), runtime: Arc::downgrade(self.runtime_shared()) });
            let mut resolver = Some(resolver);
            let ran = self.runtime_shared().with_core_dyn(&mut |core, outbox| {
                if core.maps.get(&id).is_some_and(|entry| entry.flush_pending.is_set() || entry.core.has_reports()) {
                    flush(core, id, outbox);
                }
                let Some(entry) = core.maps.get_mut(&id) else {
                    if let Some(resolver) = resolver.take() {
                        outbox.resolve(resolver, Err(crate::map::missing_map()));
                    }
                    return;
                };
                let installed = match (resolver.take(), background.take()) {
                    (Some(resolver), Some(background)) => {
                        match queue_geojson(entry, id, &source_id, &json, resolver, background, outbox) {
                            Ok(installed) => installed,
                            Err((error, resolver)) => {
                                outbox.resolve(resolver, Err(error));
                                None
                            }
                        }
                    }
                    _ => None,
                };
                if let Some(entry) = core.maps.get_mut(&id) {
                    entry.applied = sequence;
                }
                flush(core, id, outbox);
                if let Some(resolver) = installed
                    && let Some(entry) = core.maps.get(&id)
                {
                    outbox.resolve(resolver, Ok(entry.applied()));
                }
            });
            if !ran && let Some(resolver) = resolver.take() {
                resolver.resolve(Err(crate::map::missing_map()));
            }
            Ok(completion)
        }
    }

    /// Sets whether a GeoJSON source builds its tiles while the map renders,
    /// in place of the `synchronousUpdate` of the source's JSON.
    pub fn set_geojson_source_synchronous_tiling(
        &self,
        source_id: impl Into<String>,
        enabled: bool,
    ) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::SetGeoJsonSourceSynchronousTiling { source_id, enabled }))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_style_edit(false, GeoJsonSourceType::set_synchronous(source_id, enabled))
        }
    }

    // MARK: - Images

    /// Adds `image` to the style, or replaces the image with its ID.
    pub fn set_style_image(&self, image: StyleImage) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::SetStyleImage(Box::new(image))))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_style_edit(true, Edit::AddImage(Arc::new(image)))
        }
    }

    /// Removes an image from the style.
    pub fn remove_style_image(&self, image_id: impl Into<String>) -> Result<Completion<Applied>, Error> {
        let image_id = image_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::RemoveStyleImage(image_id)))
        }
        #[cfg(target_family = "wasm")]
        {
            let mut image_id = Some(image_id);
            self.run_loaded_style_dyn(&mut |style| {
                let Some(id) = image_id.take() else { return Ok(()) };
                if style.image(&id).is_none() {
                    return Err(crate::rt_err!(NotFound, "style image does not exist"));
                }
                style.apply(Edit::RemoveImage(id))
            })
        }
    }

    /// An image of the style, or `None` when the style has no such image.
    pub fn style_image(&self, image_id: impl Into<String>) -> Result<Completion<Option<Arc<StyleImage>>>, Error> {
        let image_id = image_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::Style(StyleOp::StyleImage(image_id))).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query(move |entry| Ok(entry.core.style().image(&image_id).cloned()))
        }
    }

    // MARK: - Image sources

    /// Adds an image source that shows `image` at `coordinates`, its four
    /// corners clockwise from the top left.
    pub fn add_image_source(
        &self,
        source_id: impl Into<String>,
        coordinates: [LatLng; 4],
        image: PremultipliedImage,
    ) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::AddImageSource {
                source_id,
                coordinates: Box::new(coordinates),
                image: Box::new(image),
            }))
        }
        #[cfg(target_family = "wasm")]
        {
            let mut image = Some(image);
            self.run_applied(move |entry, _| {
                let Some(image) = image.take() else { return Ok(()) };
                let map = &mut entry.core;
                require_new_source(map, &source_id)?;
                let options = ImageSourceOptions { url: None, coordinates };
                let data = SourceData::<ImageSourceType>::with_description(options, Arc::new(image));
                map.add_source(Source::new(&source_id, data))
            })
        }
    }

    /// Makes an image source load its image from `url`.
    pub fn set_image_source_url(
        &self,
        source_id: impl Into<String>,
        url: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        let url = url.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::SetImageSourceUrl { source_id, url }))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_style_edit(false, ImageSourceType::set_url(source_id, url))
        }
    }

    /// Replaces the image of an image source.
    pub fn set_image_source_image(
        &self,
        source_id: impl Into<String>,
        image: PremultipliedImage,
    ) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::SetImageSourceImage { source_id, image: Box::new(image) }))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_style_edit(false, set_image(source_id, image))
        }
    }

    /// Moves the image of an image source to `coordinates`, its four corners
    /// clockwise from the top left.
    pub fn set_image_source_coordinates(
        &self,
        source_id: impl Into<String>,
        coordinates: [LatLng; 4],
    ) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::SetImageSourceCoordinates {
                source_id,
                coordinates: Box::new(coordinates),
            }))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_style_edit(false, ImageSourceType::set_coordinates(source_id, coordinates))
        }
    }

    /// The corners of an image source's image, clockwise from the top left.
    pub fn image_source_coordinates(&self, source_id: impl Into<String>) -> Result<Completion<[LatLng; 4]>, Error> {
        let source_id = source_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::Style(StyleOp::ImageSourceCoordinates(source_id))).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query(move |entry| image_data(&entry.core, &source_id).map(|data| data.options.coordinates))
        }
    }

    // MARK: - Layers

    /// A layer of the style, or `None` when the style has no such layer.
    pub fn style_layer(&self, layer_id: impl Into<String>) -> Result<Completion<Option<LayerInfo>>, Error> {
        let layer_id = layer_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::Style(StyleOp::StyleLayer(layer_id))).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query(move |entry| Ok(entry.core.style().layer(&layer_id).map(layer_info)))
        }
    }

    /// The style's layers, from bottom to top.
    pub fn style_layers(&self) -> Result<Completion<Vec<LayerInfo>>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::Style(StyleOp::StyleLayers)).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query_fn(|entry| {
                let mut layers = Vec::new();
                for layer in entry.core.style().layers() {
                    layers.push(layer_info(layer));
                }
                Ok(Box::new(layers))
            })
            .map(Completion::from_inner)
        }
    }

    /// Moves a layer below `before_layer_id`, or above every layer. See
    /// `Style::move_layer` for the errors.
    #[cfg_attr(target_family = "wasm", expect(clippy::needless_pass_by_value, reason = "public API matches native"))]
    pub fn move_style_layer(
        &self,
        layer_id: impl Into<String>,
        before_layer_id: Option<String>,
    ) -> Result<Completion<Applied>, Error> {
        let layer_id = layer_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::MoveStyleLayer { layer_id, before_layer_id }))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_loaded_style_dyn(&mut |style| style.move_layer(&layer_id, before_layer_id.as_deref()))
        }
    }

    // MARK: - Transitions

    /// Sets the default transition of the style's paint properties, and the
    /// host's settings for how the style's transitions run.
    pub fn set_style_transition_options(
        &self,
        transition: PropertyTransition,
        host: HostTransitionSettings,
    ) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Style(StyleOp::SetStyleTransitionOptions { transition, host }))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_loaded_style_dyn(&mut |style| set_transition_options(style, transition, host))
        }
    }

    /// The default transition of the style's paint properties, and the
    /// host's settings for how the style's transitions run.
    pub fn style_transition_options(&self) -> Result<Completion<(PropertyTransition, HostTransitionSettings)>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::Style(StyleOp::StyleTransitionOptions)).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query_fn(|entry| Ok(Box::new(transition_options(entry.core.style())))).map(Completion::from_inner)
        }
    }
}

/// Sets the style's default transition and the host's transition settings.
fn set_transition_options(
    style: &mut mln_style::Style,
    transition: PropertyTransition,
    host: HostTransitionSettings,
) -> Result<(), Error> {
    style.apply(Edit::SetTransition(transition))?;
    style.apply(Edit::SetHostTransitionSettings(host))
}

/// The style's default transition and the host's transition settings.
fn transition_options(style: &mln_style::Style) -> (PropertyTransition, HostTransitionSettings) {
    (style.transition(), style.host_transition_settings())
}

/// Takes new data for the GeoJSON source `source_id`: builds it now with
/// synchronous tiling on, and returns its resolver for the command to
/// resolve once it ran; otherwise starts building it, or leaves it waiting
/// behind the data being built. An error returns the resolver with it.
fn queue_geojson(
    entry: &mut MapEntry,
    map_id: MapId,
    source_id: &str,
    json: &str,
    resolver: Resolver<Applied>,
    background: GeoJsonBackground,
    outbox: &mut Outbox,
) -> Result<Option<Resolver<Applied>>, (Error, Resolver<Applied>)> {
    let found = (|| {
        require_loaded(&entry.core)?;
        let data = geojson_data(&entry.core, source_id)?;
        let geojson = parse_geojson(json)?;
        if data.options.options.cluster {
            check_clusterable(&geojson, data.options.options.filter.is_some())?;
        }
        let instance = find_source(&entry.core, source_id)?.instance();
        let building = BuildFor::new(&entry.core, &data.options.options);
        Ok((instance, data.load, building, data.options.synchronous_update, geojson))
    })();
    let (instance, load, building, synchronous, geojson) = match found {
        Ok(found) => found,
        Err(error) => return Err((error, resolver)),
    };
    if synchronous {
        return match building.build(geojson) {
            Ok(data) => {
                let edit = set_data(source_id, Some(data));
                #[cfg(not(target_family = "wasm"))]
                let res = entry.core.edit_style(|style| style.apply(edit));
                #[cfg(target_family = "wasm")]
                let res = crate::map::apply_style_edit(&mut entry.core, false, edit);
                match res {
                    Ok(()) => Ok(Some(resolver)),
                    Err(error) => Err((error, resolver)),
                }
            }
            Err(error) => Err((error, resolver)),
        };
    }
    let update = entry.geojson_updates.0.entry(source_id.to_owned()).or_insert_with(|| GeoJsonUpdate {
        instance,
        building: None,
        waiting: None,
    });
    if update.building.is_none() {
        update.instance = instance;
        start_geojson(update, map_id, source_id.to_owned(), (building, load), geojson, resolver, background);
    } else if let Some((_, replaced)) = update.waiting.replace((geojson, resolver)) {
        outbox.resolve(replaced, Err(crate::rt_err!(Cancelled, "newer data for the source replaced it")));
    }
    Ok(None)
}

/// What GeoJSON data is built for: a source's options, and how lng/lat maps
/// to the world square of the map that draws it.
struct BuildFor {
    options: Arc<GeoJSONOptions>,
    world: WorldMapping,
}

impl BuildFor {
    /// Data for a source of `options` that `map` draws.
    fn new(map: &mln_engine::map::Map, options: &Arc<GeoJSONOptions>) -> Self {
        BuildFor { options: Arc::clone(options), world: map.transform_state().view().world().clone() }
    }

    /// The data of `geojson`, tiled in the world square.
    fn build(&self, geojson: PendingGeoJson) -> Result<Arc<dyn GeoJSONData>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            create_geojson_data_in(geojson, &self.options, &self.world)
        }
        #[cfg(target_family = "wasm")]
        {
            let collection = geojson.is_feature_collection();
            create_geojson_data_from_features_in(geojson.into_features(), collection, &self.options, &self.world)
        }
    }
}

/// Payload for [`RuntimeTask::MapInstallGeoJson`] (or direct installation on `wasm32`).
pub(crate) struct InstallGeoJson {
    map_id: MapId,
    source_id: String,
    build: u64,
    load: u64,
    data: Result<Arc<dyn GeoJSONData>, Error>,
    background: GeoJsonBackground,
}

/// Builds `geojson` as `building` says for `update`'s source, whose data is
/// at `load`, on a background thread, then installs it from the runtime's
/// thread.
fn start_geojson(
    update: &mut GeoJsonUpdate,
    map_id: MapId,
    source_id: String,
    (building, load): (BuildFor, u64),
    geojson: PendingGeoJson,
    resolver: Resolver<Applied>,
    background: GeoJsonBackground,
) {
    // Numbers each build, so a build that something replaced finds no
    // completion of its own.
    static BUILDS: AtomicU64 = AtomicU64::new(0);
    let build = BUILDS.fetch_add(1, Ordering::Relaxed);
    update.building = Some((build, resolver));
    let next = background.clone();
    background.pool.spawn(move || {
        let data = building.build(geojson);
        let install = InstallGeoJson { map_id, source_id, build, load, data, background: next };
        #[cfg(not(target_family = "wasm"))]
        post_task(&background.queue, RuntimeTask::MapInstallGeoJson(Box::new(install)));
        #[cfg(target_family = "wasm")]
        if let Some(runtime) = background.runtime.upgrade() {
            let mut install = Some(install);
            let _ = runtime.with_core_dyn(&mut |core, outbox| {
                if let Some(install) = install.take() {
                    install_geojson(core, install, outbox);
                }
            });
        }
    });
}

/// What data for the source `id` is built for, and the data's load, if it's
/// the GeoJSON source `instance`.
fn current_geojson(map: &mln_engine::map::Map, id: &str, instance: SourceInstance) -> Option<(BuildFor, u64)> {
    let source = map.source(id).filter(|source| source.instance() == instance)?;
    let data = SourceData::<GeoJsonSourceType>::recover(source)?;
    Some((BuildFor::new(map, &data.options.options), data.load))
}

/// Installs data that a background thread built, unless something replaced
/// the source's data while it was built, then starts the data that waits.
pub(crate) fn install_geojson(core: &mut RuntimeCore, install: InstallGeoJson, outbox: &mut Outbox) {
    let InstallGeoJson { map_id, source_id, build, load, data, background } = install;
    let source_id = source_id.as_str();
    flush(core, map_id, outbox);
    let Some(entry) = core.maps.get_mut(&map_id) else { return };
    let Some(update) = entry.geojson_updates.0.get_mut(source_id) else { return };
    let Some((_, resolver)) = update.building.take_if(|(building, _)| *building == build) else { return };
    let current = current_geojson(&entry.core, source_id, update.instance);
    let installed = match data {
        Err(error) => Err(error),
        Ok(_) if current.as_ref().is_none_or(|(_, current_load)| *current_load != load) => {
            Err(crate::rt_err!(Cancelled, "the source's data was replaced before this data was ready"))
        }
        Ok(data) => {
            let edit = set_data(source_id, Some(data));
            #[cfg(not(target_family = "wasm"))]
            {
                entry.core.edit_style(|style| style.apply(edit))
            }
            #[cfg(target_family = "wasm")]
            {
                crate::map::apply_style_edit(&mut entry.core, false, edit)
            }
        }
    };
    match (update.waiting.take(), current_geojson(&entry.core, source_id, update.instance)) {
        (Some((geojson, next)), Some(current)) => {
            start_geojson(update, map_id, source_id.to_owned(), current, geojson, next, background);
        }
        (Some((_, next)), None) => outbox.resolve(next, Err(crate::rt_err!(Cancelled, "the source left the style"))),
        (None, _) => {
            entry.geojson_updates.0.remove(source_id);
        }
    }
    flush(core, map_id, outbox);
    let Some(entry) = core.maps.get(&map_id) else { return };
    outbox.resolve(resolver, installed.map(|()| entry.applied()));
}
