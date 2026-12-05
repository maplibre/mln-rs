//! Read and change the sources, layers, and images of a map's style.

use std::sync::Arc;

use mln_runtime::Applied;
use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;
use mln_style::tile_id::CanonicalTileID;

use crate::api::map::{LatLng, LatLngBounds, Map, MapUpdate, UnitBezier};
use crate::vocab::{Completion, Json};
use crate::{ffi, style};

/// A tile's zoom level `z`, column `x`, and row `y`, with row 0 at the north.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CanonicalTileId {
    pub z: u32,
    pub x: u32,
    pub y: u32,
}

impl CanonicalTileId {
    /// The tile, checked to have a zoom level from 0 to 32 and a column and
    /// row within it. `name` names it in the error.
    ///
    /// # Errors
    ///
    /// An invalid argument when the tile is outside those ranges.
    pub fn to_tile_id(self, name: &str) -> Result<CanonicalTileID, Error> {
        let Some(z) = u8::try_from(self.z).ok().filter(|z| *z <= 32) else {
            return Err(Error::invalid_argument(format!("{name}.z must be within [0, 32]")));
        };
        let limit = 1u64 << z;
        if u64::from(self.x) >= limit || u64::from(self.y) >= limit {
            return Err(Error::invalid_argument(format!("{name}.x and {name}.y must be less than 2^{name}.z")));
        }
        Ok(CanonicalTileID::new(z, self.x, self.y))
    }
}

/// The type of a style source.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum StyleSourceType {
    /// A type that a registry adds, such as a plugin source's.
    Unknown = 0,
    Vector = 1,
    Raster = 2,
    RasterDem = 3,
    GeoJson = 4,
    Image = 5,
    Video = 6,
}

/// Whether a tileset counts tile rows from the north (XYZ) or the south (TMS).
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum StyleTileScheme {
    Xyz = 0,
    Tms = 1,
}

/// The format of vector tiles.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum StyleVectorTileEncoding {
    /// Mapbox Vector Tiles.
    Mvt = 0,
    /// MapLibre Tiles.
    Mlt = 1,
}

/// How a raster DEM tile encodes elevation in its colors.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum StyleRasterDemEncoding {
    Mapbox = 0,
    Terrarium = 1,
}

/// A range of image pixels, from `from` to `to`, that stretches to fit text.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImageStretch {
    pub from: f32,
    pub to: f32,
}

/// The area of an image, in image pixels, that text fits inside.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImageContent {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// How an image stretches to fit text along one axis.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum StyleImageTextFit {
    StretchOrShrink = 0,
    StretchOnly = 1,
    Proportional = 2,
}

/// Whether a layer shows.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum StyleLayerVisibility {
    Visible = 0,
    None = 1,
}

/// The tiles of a source, as the style lists them.
#[ffi::record]
#[derive(Clone, Debug, PartialEq)]
pub struct StyleSourceTileInfo {
    pub tile_urls: Vec<String>,
    pub min_zoom: f64,
    pub max_zoom: f64,
    pub scheme: StyleTileScheme,
}

/// Options for a GeoJSON
/// [source](https://maplibre.org/maplibre-style-spec/sources/#geojson).
///
/// Zoom levels are whole numbers.
#[ffi::options]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GeoJsonSourceOptions {
    #[ffi(bit = 0)]
    pub min_zoom: Option<f64>,
    /// The last zoom level that has tiles, at most 24.
    #[ffi(bit = 1)]
    pub max_zoom: Option<f64>,
    /// How far geometry simplifies, in tile pixels: finite and not negative.
    #[ffi(bit = 2)]
    pub tolerance: Option<f64>,
    /// The last zoom level that has clusters, at most 30.
    #[ffi(bit = 3)]
    pub cluster_max_zoom: Option<f64>,
    /// The `clusterProperties` object, or none.
    pub cluster_properties: Option<Json>,
    /// How far each tile reaches past its edges, in tile pixels, at most 512.
    #[ffi(bit = 4)]
    pub buffer: Option<u32>,
    /// How far apart points cluster, in pixels, at most 4095.
    #[ffi(bit = 5)]
    pub cluster_radius: Option<u32>,
    /// The fewest points that make a cluster, at most 4294967295 on a 32-bit
    /// platform.
    #[ffi(bit = 6)]
    pub cluster_min_points: Option<u64>,
    /// Whether line features carry their length, for `line-progress`.
    #[ffi(bit = 7)]
    pub line_metrics: Option<bool>,
    /// Whether points gather into clusters.
    #[ffi(bit = 8)]
    pub cluster: Option<bool>,
}

/// The options of a GeoJSON source in the map's style, as
/// [`GeoJsonSourceOptions`] describes them.
#[ffi::record]
#[derive(Clone, Debug, PartialEq)]
pub struct GeoJsonSourceInfo {
    pub min_zoom: f64,
    pub max_zoom: f64,
    pub tolerance: f64,
    pub cluster_max_zoom: f64,
    /// The `clusterProperties` object, or none.
    pub cluster_properties: Option<Json>,
    pub buffer: u32,
    pub cluster_radius: u32,
    pub cluster_min_points: u64,
    pub line_metrics: bool,
    pub cluster: bool,
}

/// A source in the map's style.
#[ffi::record]
#[derive(Clone, Debug, PartialEq)]
pub struct StyleSourceInfo {
    pub id: String,
    pub source_type: StyleSourceType,
    pub is_volatile: bool,
    /// The source's attribution, if any.
    pub attribution: Option<String>,
    /// The URL of the source's TileJSON or data, if any.
    pub url: Option<String>,
    /// The tiles that the style lists in the source itself, instead of at a
    /// URL.
    #[ffi(bit = 0)]
    pub tile_json: Option<StyleSourceTileInfo>,
    #[ffi(bit = 1)]
    pub bounds: Option<LatLngBounds>,
    #[ffi(bit = 2)]
    pub tile_size: Option<u32>,
    #[ffi(bit = 3)]
    pub vector_encoding: Option<StyleVectorTileEncoding>,
    #[ffi(bit = 4)]
    pub raster_encoding: Option<StyleRasterDemEncoding>,
    /// A GeoJSON source's options.
    #[ffi(bit = 5)]
    pub geo_json: Option<GeoJsonSourceInfo>,
}

/// A layer in the map's style.
#[ffi::record]
#[derive(Clone, Debug, PartialEq)]
pub struct StyleLayerInfo {
    pub id: String,
    /// The layer's [type](https://maplibre.org/maplibre-style-spec/layers/#type),
    /// such as `fill`.
    pub layer_type: String,
    /// The ID of the layer's source, for a layer that has one.
    pub source_id: Option<String>,
    /// The layer of a vector source that the layer draws, if any.
    pub source_layer: Option<String>,
    /// The zoom level where the layer starts to show, or negative infinity
    /// when the layer doesn't set one.
    pub min_zoom: f64,
    /// The zoom level where the layer stops showing, or infinity when the
    /// layer doesn't set one.
    pub max_zoom: f64,
    pub visibility: StyleLayerVisibility,
}

/// An image of 8-bit RGBA pixels whose colors are multiplied by their alpha.
#[ffi::record(sized)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PremultipliedRgba8Image {
    pub width: u32,
    pub height: u32,
    /// The number of bytes from the start of one row to the start of the
    /// next, at least `width` * 4.
    pub stride: u32,
    /// The rows of pixels, `stride` bytes apart, from the top row down.
    #[ffi(c_count = "byte_length")]
    pub pixels: Vec<u8>,
}

/// Options for a style image, as the
/// [sprite](https://maplibre.org/maplibre-style-spec/sprite/) spec describes
/// them.
#[ffi::options]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleImageOptions {
    /// The ranges of columns that stretch, in increasing order without
    /// overlap.
    #[ffi(c_count = "stretch_x_count")]
    pub stretch_x: Vec<ImageStretch>,
    /// The ranges of rows that stretch, in increasing order without overlap.
    #[ffi(c_count = "stretch_y_count")]
    pub stretch_y: Vec<ImageStretch>,
    #[ffi(bit = 4)]
    pub content: Option<ImageContent>,
    #[ffi(bit = 5)]
    pub text_fit_width: Option<StyleImageTextFit>,
    #[ffi(bit = 6)]
    pub text_fit_height: Option<StyleImageTextFit>,
    /// The image's pixels in each logical pixel. Without it, 1.
    #[ffi(bit = 0)]
    pub pixel_ratio: Option<f32>,
    /// Whether the image is a signed distance field, which icons can color.
    #[ffi(bit = 1)]
    pub sdf: Option<bool>,
    /// Keeps the image after no layer uses it. Without it, the map can
    /// remove an image that it asked for with a
    /// [`MapStyleImageMissing`](crate::api::runtime::RuntimeEventType::MapStyleImageMissing)
    /// event.
    #[ffi(bit = 7)]
    pub keep_unused: Option<bool>,
}

/// An image in the map's style.
#[ffi::record]
#[derive(Clone, Debug, PartialEq)]
pub struct StyleImageInfo {
    pub width: u32,
    pub height: u32,
    /// The premultiplied RGBA pixels, in rows of `width` * 4 bytes, from the
    /// top row down.
    pub pixels: Vec<u8>,
    #[ffi(c_count = "stretch_x_count")]
    pub stretch_x: Vec<ImageStretch>,
    #[ffi(c_count = "stretch_y_count")]
    pub stretch_y: Vec<ImageStretch>,
    #[ffi(bit = 0)]
    pub content: Option<ImageContent>,
    #[ffi(bit = 1)]
    pub text_fit_width: Option<StyleImageTextFit>,
    #[ffi(bit = 2)]
    pub text_fit_height: Option<StyleImageTextFit>,
    pub pixel_ratio: f32,
    pub sdf: bool,
    pub keep_unused: bool,
}

/// The default
/// [transition](https://maplibre.org/maplibre-style-spec/transition/) for
/// changes to a style's paint properties.
#[ffi::options]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StyleTransitionOptions {
    #[ffi(bit = 0)]
    pub duration_ms: Option<f64>,
    #[ffi(bit = 1)]
    pub delay_ms: Option<f64>,
    /// Whether symbols fade in and out as the map places them. Without it,
    /// they do.
    #[ffi(bit = 2)]
    pub enable_placement_transitions: Option<bool>,
    /// The share of the change that a transition shows over the share of its
    /// duration. Without it, transitions ease in and out with (0.65, 0, 0.35,
    /// 1). A style can't set it, so loading a style clears it.
    #[ffi(bit = 3)]
    pub easing: Option<UnitBezier>,
}

/// Sends a map command, whose completion reports what it changed.
fn command(
    map: &Map,
    send: impl FnOnce(&mln_runtime::Map) -> Result<Completion<Applied>, Error>,
) -> Result<Completion<MapUpdate>, Error> {
    Ok(send(map.inner())?.map(MapUpdate::from))
}

/// Sends a map command of a value that was checked after the arguments, so
/// that a failure of `checked` completes in its place among the map's
/// commands.
fn command_with<T>(
    map: &Map,
    checked: Result<T, Error>,
    send: impl FnOnce(&mln_runtime::Map, T) -> Result<Completion<Applied>, Error>,
) -> Result<Completion<MapUpdate>, Error> {
    match checked {
        Ok(value) => command(map, |map| send(map, value)),
        Err(error) => Ok(map.inner().with_core(|_| ())?.and_then(move |()| Err(error))),
    }
}

#[ffi::export]
impl Map {
    /// Sets a value that the style's `global-state`
    /// [expressions](https://maplibre.org/maplibre-style-spec/expressions/)
    /// read.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn set_global_state_property(
        &self,
        property_name: &str,
        property_value: Json,
    ) -> Result<Completion<MapUpdate>, Error> {
        let name = property_name.to_owned();
        command(self, |map| map.set_global_state_property(name, property_value.0))
    }

    /// Reads the global state of the map's style as a JSON object.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = query)]
    pub fn get_global_state(&self) -> Result<Completion<Json>, Error> {
        Ok(self.inner().global_state()?.map(Json))
    }

    /// Adds a source to the map's style.
    ///
    /// `source_json` is a
    /// [source](https://maplibre.org/maplibre-style-spec/sources/) object.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::AlreadyExists`] when the style already has a source
    ///   named `source_id`.
    /// - [`ErrorKind::InvalidArgument`] when `source_json` isn't a valid
    ///   source.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn add_style_source_json(&self, source_id: &str, source_json: Json) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(source_id, "source_id")?;
        let id = source_id.to_owned();
        command(self, |map| map.add_style_source_json(id, source_json.0))
    }

    /// Removes a source from the map's style.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no source named
    ///   `source_id`.
    /// - [`ErrorKind::InvalidState`] when a layer still uses the source, or
    ///   while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn remove_style_source(&self, source_id: &str) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(source_id, "source_id")?;
        let id = source_id.to_owned();
        command(self, |map| map.remove_style_source(id))
    }

    /// Reads a source of the map's style, or none when the style has no
    /// source named `source_id`.
    ///
    /// A tile source with a URL has no attribution until its TileJSON loads,
    /// which raises a
    /// [`MapSourceChanged`](crate::api::runtime::RuntimeEventType::MapSourceChanged)
    /// event.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = query)]
    pub fn get_style_source(&self, source_id: &str) -> Result<Completion<Option<StyleSourceInfo>>, Error> {
        style::require_text(source_id, "source_id")?;
        Ok(self.inner().style_source(source_id)?.map(|info| info.map(style::source_info)))
    }

    /// Sets whether a source is volatile.
    ///
    /// The map doesn't store the tiles of a volatile source in the
    /// persistent cache.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no source named
    ///   `source_id`.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn set_style_source_volatile(
        &self,
        source_id: &str,
        is_volatile: bool,
    ) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(source_id, "source_id")?;
        let id = source_id.to_owned();
        command(self, |map| map.set_style_source_volatile(id, is_volatile))
    }

    /// Lists the sources of the map's style.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = query)]
    pub fn list_style_sources(&self) -> Result<Completion<Vec<StyleSourceInfo>>, Error> {
        Ok(self.inner().style_sources()?.map(|sources| sources.into_iter().map(style::source_info).collect()))
    }

    /// Adds a GeoJSON source with no data.
    ///
    /// Give it data with
    /// [`set_geo_json_source_data`](Self::set_geo_json_source_data) or
    /// [`set_geo_json_source_url`](Self::set_geo_json_source_url). Its
    /// options stay fixed for as long as the style holds it.
    ///
    /// `attribution` is the source's
    /// [attribution](https://maplibre.org/maplibre-style-spec/sources/#attribution),
    /// or none.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty, or a
    ///   [GeoJSON source option](GeoJsonSourceOptions) is out of range.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::AlreadyExists`] when the style already has a source
    ///   named `source_id`.
    /// - [`ErrorKind::InvalidArgument`] when an option is out of range.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn add_geo_json_source(
        &self,
        source_id: &str,
        options: GeoJsonSourceOptions,
        attribution: Option<&str>,
    ) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(source_id, "source_id")?;
        let functions = Arc::clone(self.inner().registry().functions());
        let options = style::geojson_options(options, attribution, &functions)?;
        let id = source_id.to_owned();
        command(self, |map| map.add_geojson_source(id, options))
    }

    /// Makes a GeoJSON source load its data from `url`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` or `url` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no source named
    ///   `source_id`.
    /// - [`ErrorKind::InvalidArgument`] when the source named `source_id`
    ///   isn't a GeoJSON source.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn set_geo_json_source_url(&self, source_id: &str, url: &str) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(source_id, "source_id")?;
        style::require_text(url, "url")?;
        let (id, url) = (source_id.to_owned(), url.to_owned());
        command(self, |map| map.set_geojson_source_url(id, url))
    }

    /// Replaces the data of a GeoJSON source.
    ///
    /// `data` is a GeoJSON feature collection, feature, or geometry. The
    /// library prepares it for the source with the source's options, off the
    /// threads that the caller and the runtime use, and the command
    /// completes once the source holds it. Later commands don't wait for it.
    /// While the source is still preparing earlier data, only the newest
    /// data waits to follow it.
    ///
    /// With [synchronous tiling](Self::set_geo_json_source_synchronous_tiling)
    /// on, the command prepares `data` before later commands run, so the data
    /// shows in the next frame.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` or `data` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no source named
    ///   `source_id`.
    /// - [`ErrorKind::InvalidArgument`] when the source named `source_id`
    ///   isn't a GeoJSON source, when `data` isn't valid GeoJSON, or when the
    ///   source clusters and `data` isn't a feature collection of points.
    ///   The source keeps its data.
    /// - [`ErrorKind::Cancelled`] when newer data for the source replaces
    ///   `data` while it waits, or when the source's URL, its removal, a
    ///   style load, or the map's release replaces the source's data before
    ///   `data` is ready.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn set_geo_json_source_data(&self, source_id: &str, data: Json) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(source_id, "source_id")?;
        style::require_text(&data.0, "data")?;
        let id = source_id.to_owned();
        command(self, |map| map.set_geojson_source_data(id, data.0))
    }

    /// Sets whether a GeoJSON source builds its tiles while the map renders.
    ///
    /// Building tiles while the map renders, instead of in the background,
    /// makes new data show in the next frame. The setting replaces the
    /// `synchronousUpdate` member of the source's JSON, which defaults to
    /// false.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no source named
    ///   `source_id`.
    /// - [`ErrorKind::InvalidArgument`] when the source named `source_id`
    ///   isn't a GeoJSON source.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn set_geo_json_source_synchronous_tiling(
        &self,
        source_id: &str,
        enabled: bool,
    ) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(source_id, "source_id")?;
        let id = source_id.to_owned();
        command(self, |map| map.set_geojson_source_synchronous_tiling(id, enabled))
    }

    /// Adds an image to the map's style, or replaces the image named
    /// `image_id`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `image_id` is empty, the image
    ///   has no pixels, a stride shorter than its rows or fewer pixels than
    ///   its rows need, or an [option](StyleImageOptions) is invalid: a pixel
    ///   ratio that isn't finite and positive, stretches that aren't finite,
    ///   increasing and apart, or content insets that aren't finite or run
    ///   backwards.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn set_style_image(
        &self,
        image_id: &str,
        image: PremultipliedRgba8Image,
        options: StyleImageOptions,
    ) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(image_id, "image_id")?;
        let image = style::style_image(image_id.to_owned(), image, options)?;
        command(self, |map| map.set_style_image(image))
    }

    /// Removes an image from the map's style.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `image_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no image named
    ///   `image_id`.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn remove_style_image(&self, image_id: &str) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(image_id, "image_id")?;
        let id = image_id.to_owned();
        command(self, |map| map.remove_style_image(id))
    }

    /// Reads an image of the map's style, or none when the style has no
    /// image named `image_id`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `image_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = query)]
    pub fn get_style_image(&self, image_id: &str) -> Result<Completion<Option<StyleImageInfo>>, Error> {
        style::require_text(image_id, "image_id")?;
        Ok(self.inner().style_image(image_id)?.map(|image| image.as_deref().map(style::image_info)))
    }

    /// Adds an image source that shows `image`.
    ///
    /// `coordinates` are the image's four corners, clockwise from the top
    /// left.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty, there
    ///   aren't four coordinates, a coordinate is off the globe, they all
    ///   match, or the image has no pixels, a stride shorter than its rows or
    ///   fewer pixels than its rows need.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::AlreadyExists`] when the style already has a source
    ///   named `source_id`.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn add_image_source_image(
        &self,
        source_id: &str,
        coordinates: &[LatLng],
        image: PremultipliedRgba8Image,
    ) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(source_id, "source_id")?;
        let corners = style::corners(coordinates)?;
        let image = style::image(image)?;
        let id = source_id.to_owned();
        command(self, |map| map.add_image_source(id, corners, image))
    }

    /// Makes an image source load its image from `url`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` or `url` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no source named
    ///   `source_id`.
    /// - [`ErrorKind::InvalidArgument`] when the source named `source_id`
    ///   isn't an image source.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn set_image_source_url(&self, source_id: &str, url: &str) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(source_id, "source_id")?;
        style::require_text(url, "url")?;
        let (id, url) = (source_id.to_owned(), url.to_owned());
        command(self, |map| map.set_image_source_url(id, url))
    }

    /// Replaces the image of an image source.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty, or the
    ///   image has no pixels, a stride shorter than its rows or fewer pixels
    ///   than its rows need.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no source named
    ///   `source_id`.
    /// - [`ErrorKind::InvalidArgument`] when the source named `source_id`
    ///   isn't an image source.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn set_image_source_image(
        &self,
        source_id: &str,
        image: PremultipliedRgba8Image,
    ) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(source_id, "source_id")?;
        let image = style::image(image)?;
        let id = source_id.to_owned();
        command(self, |map| map.set_image_source_image(id, image))
    }

    /// Moves the image of an image source.
    ///
    /// `coordinates` are the image's four corners, clockwise from the top
    /// left.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty, there
    ///   aren't four coordinates, a coordinate is off the globe, or they all
    ///   match.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no source named
    ///   `source_id`.
    /// - [`ErrorKind::InvalidArgument`] when the source named `source_id`
    ///   isn't an image source.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn set_image_source_coordinates(
        &self,
        source_id: &str,
        coordinates: &[LatLng],
    ) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(source_id, "source_id")?;
        let corners = style::corners(coordinates)?;
        let id = source_id.to_owned();
        command(self, |map| map.set_image_source_coordinates(id, corners))
    }

    /// Reads the corners of an image source's image, clockwise from the top
    /// left.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no source named
    ///   `source_id`.
    /// - [`ErrorKind::InvalidArgument`] when the source named `source_id`
    ///   isn't an image source.
    #[ffi(execution = query)]
    pub fn get_image_source_coordinates(&self, source_id: &str) -> Result<Completion<Vec<LatLng>>, Error> {
        style::require_text(source_id, "source_id")?;
        Ok(self.inner().image_source_coordinates(source_id)?.map(|corners| corners.map(LatLng::from).to_vec()))
    }

    /// Adds a layer to the map's style.
    ///
    /// `layer_json` is a
    /// [layer](https://maplibre.org/maplibre-style-spec/layers/) object. The
    /// layer goes below the layer named `before_layer_id`, or above every
    /// layer without one.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no layer named
    ///   `before_layer_id`, or no source with the ID that the layer uses.
    /// - [`ErrorKind::AlreadyExists`] when the style already has a layer
    ///   with the new layer's ID.
    /// - [`ErrorKind::InvalidArgument`] when `layer_json` isn't a valid
    ///   layer.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn add_style_layer_json(
        &self,
        layer_json: Json,
        before_layer_id: Option<&str>,
    ) -> Result<Completion<MapUpdate>, Error> {
        let before = before_layer_id.filter(|id| !id.is_empty()).map(str::to_owned);
        command(self, |map| map.add_style_layer_json(layer_json.0, before))
    }

    /// Removes a layer from the map's style.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `layer_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no layer named
    ///   `layer_id`.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn remove_style_layer(&self, layer_id: &str) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(layer_id, "layer_id")?;
        let id = layer_id.to_owned();
        command(self, |map| map.remove_style_layer(id))
    }

    /// Reads a layer of the map's style, or none when the style has no
    /// layer named `layer_id`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `layer_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = query)]
    pub fn get_style_layer(&self, layer_id: &str) -> Result<Completion<Option<StyleLayerInfo>>, Error> {
        style::require_text(layer_id, "layer_id")?;
        Ok(self.inner().style_layer(layer_id)?.map(|info| info.map(style::layer_info)))
    }

    /// Lists the layers of the map's style, from bottom to top.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = query)]
    pub fn list_style_layers(&self) -> Result<Completion<Vec<StyleLayerInfo>>, Error> {
        Ok(self.inner().style_layers()?.map(|layers| layers.into_iter().map(style::layer_info).collect()))
    }

    /// Moves a layer of the map's style below the layer named
    /// `before_layer_id`, or above every layer without one.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `layer_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no layer named
    ///   `layer_id` or `before_layer_id`.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn move_style_layer(
        &self,
        layer_id: &str,
        before_layer_id: Option<&str>,
    ) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(layer_id, "layer_id")?;
        let id = layer_id.to_owned();
        let before = before_layer_id.filter(|id| !id.is_empty()).map(str::to_owned);
        command(self, |map| map.move_style_layer(id, before))
    }

    /// Reads a layer of the map's style as a
    /// [layer](https://maplibre.org/maplibre-style-spec/layers/) object, or
    /// none when the style has no layer named `layer_id`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `layer_id` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = query)]
    pub fn get_style_layer_json(&self, layer_id: &str) -> Result<Completion<Option<Json>>, Error> {
        style::require_text(layer_id, "layer_id")?;
        Ok(self.inner().style_layer_json(layer_id)?.map(|json| json.map(Json)))
    }

    /// Sets a [root property](https://maplibre.org/maplibre-style-spec/root/)
    /// of the map's style, such as `light`, `sky`, `projection`, or
    /// `terrain`, without reloading the style.
    ///
    /// `property_name` is a root property other than `sources` and `layers`,
    /// which the source and layer methods change, or an extension's member,
    /// named `<namespace>:<name>`. A `null` `property_value` resets the property to its
    /// default, as if the style didn't set it.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `property_name` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `property_name` isn't a root
    ///   property, is `sources` or `layers`, or when `property_value` isn't a valid
    ///   value for it.
    /// - [`ErrorKind::Unsupported`] when the library can't change the
    ///   property while the style is loaded. Load a style that sets it
    ///   instead.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn set_style_root_property(
        &self,
        property_name: &str,
        property_value: Json,
    ) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(property_name, "property_name")?;
        let name = property_name.to_owned();
        command(self, |map| map.set_style_root_property(name, property_value.0))
    }

    /// Reads a [root property](https://maplibre.org/maplibre-style-spec/root/)
    /// of the map's style, or none when neither the style nor the library
    /// sets it. The library can give a property a value of its own, such as
    /// a default `transition`.
    ///
    /// The value can differ in form from the value that was set: a color set
    /// as `"#ff0000"` reads back as `"rgba(255,0,0,1)"`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `property_name` is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `property_name` isn't a root
    ///   property, or is `sources` or `layers`.
    #[ffi(execution = query)]
    pub fn get_style_root_property(&self, property_name: &str) -> Result<Completion<Option<Json>>, Error> {
        style::require_text(property_name, "property_name")?;
        Ok(self.inner().style_root_property(property_name)?.map(|json| json.map(Json)))
    }

    /// Sets the default transition of the map's style.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the
    ///   [duration](StyleTransitionOptions::duration_ms) or
    ///   [delay](StyleTransitionOptions::delay_ms) is negative or not finite,
    ///   or the [easing](StyleTransitionOptions::easing) has a value that
    ///   isn't finite or an x outside [0, 1].
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn set_style_transition_options(
        &self,
        options: StyleTransitionOptions,
    ) -> Result<Completion<MapUpdate>, Error> {
        command_with(self, style::transition_options(options), mln_runtime::Map::set_style_transition_options)
    }

    /// Reads the default transition of the map's style.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = query)]
    pub fn get_style_transition_options(&self) -> Result<Completion<StyleTransitionOptions>, Error> {
        Ok(self.inner().style_transition_options()?.map(style::from_transition_options))
    }

    /// Sets a property of a layer in the map's style.
    ///
    /// `property_name` is one of the layer's layout or paint
    /// [properties](https://maplibre.org/maplibre-style-spec/layers/),
    /// `filter`, `minzoom`, `maxzoom`, `source`, or `source-layer`, or an
    /// extension's member, named `<namespace>:<name>`. A `null` `property_value` resets
    /// any of these but `source` and `source-layer` to its default.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `layer_id` or `property_name` is
    ///   empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no layer named
    ///   `layer_id`.
    /// - [`ErrorKind::InvalidArgument`] when `property_value` isn't a valid value of
    ///   the property.
    /// - [`ErrorKind::InvalidState`] while the map's style isn't loaded.
    #[ffi(execution = command)]
    pub fn set_style_layer_property(
        &self,
        layer_id: &str,
        property_name: &str,
        property_value: Json,
    ) -> Result<Completion<MapUpdate>, Error> {
        style::require_text(layer_id, "layer_id")?;
        style::require_text(property_name, "property_name")?;
        let (id, name) = (layer_id.to_owned(), property_name.to_owned());
        command(self, |map| map.set_style_layer_property(id, name, property_value.0))
    }

    /// Reads a property of a layer in the map's style, or none when the
    /// layer doesn't set it.
    ///
    /// The value can differ in form from the value that was set: a color set
    /// as `"#ff0000"` reads back as `"rgba(255,0,0,1)"`.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `layer_id` or `property_name` is
    ///   empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::NotFound`] when the style has no layer named
    ///   `layer_id`.
    #[ffi(execution = query)]
    pub fn get_style_layer_property(
        &self,
        layer_id: &str,
        property_name: &str,
    ) -> Result<Completion<Option<Json>>, Error> {
        style::require_text(layer_id, "layer_id")?;
        style::require_text(property_name, "property_name")?;
        Ok(self.inner().style_layer_property(layer_id, property_name)?.map(|json| json.map(Json)))
    }

    /// Makes the style re-evaluate what reads host-dependent expression
    /// functions, those that a native plugin registers as reading the host's
    /// state, in the next frame: the style properties, color ramps, and
    /// tiled layouts that use one of `function_names`, or any of them when
    /// `function_names` is empty.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when a name is empty.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = command)]
    pub fn invalidate_expression_functions(
        &self,
        #[ffi(c_count = "function_count")] function_names: &[String],
    ) -> Result<Completion<MapUpdate>, Error> {
        for name in function_names {
            style::require_text(name, "function_names")?;
        }
        let names = function_names.to_vec();
        command(self, |map| map.invalidate_expression_functions(names))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_ids_stay_within_their_zoom() {
        let tile = CanonicalTileId { z: 32, x: u32::MAX, y: 0 }.to_tile_id("tile").unwrap();
        assert_eq!((tile.z, tile.x), (32, u32::MAX));
        for z in [33, u32::MAX] {
            let error = CanonicalTileId { z, x: 0, y: 0 }.to_tile_id("tile").unwrap_err();
            assert_eq!(error.message, "tile.z must be within [0, 32]");
        }
        let outside = CanonicalTileId { z: 1, x: 2, y: 0 }.to_tile_id("tile_id").unwrap_err();
        assert_eq!(outside.message, "tile_id.x and tile_id.y must be less than 2^tile_id.z");
    }
}
