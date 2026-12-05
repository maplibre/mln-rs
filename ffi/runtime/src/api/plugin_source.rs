//! Register asynchronous tile source types, answer their tile requests from
//! any thread, and reload the tiles of sources whose tiles a host's plugin
//! supplies.

use std::sync::Arc;

use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;
use mln_style::layer::SourceKind;
use mln_style::source::SourceInstance;
use mln_style::tileset::{RasterEncoding, Scheme};

use crate::api::map::{LatLngBounds, Map, MapUpdate};
use crate::api::projection::CrsBounds;
use crate::api::registry::RegistryBuilder;
use crate::api::style::{CanonicalTileId, StyleRasterDemEncoding};
use crate::custom_source::{self, DEFAULT_MAX_ZOOM, SourceTypeConfig, TileOptions};
use crate::plugin_source::provider::{self, RequestState, SourceHandler};
use crate::plugin_source::{self, SourceTiles};
use crate::vocab::{Completion, Json};
use crate::{ffi, style};

/// Whether a plugin source counts tile rows from the north (XYZ) or the south
/// (TMS).
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum PluginTileScheme {
    Xyz = 0,
    Tms = 1,
}

/// How urgently the map needs a tile.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum PluginTileNecessity {
    Required = 0,
    /// A tile that the map prefetches, or shows in place of a tile that
    /// hasn't loaded.
    Optional = 1,
}

/// The default GeoJSON tiling options of a geometry plugin source type.
#[ffi::options(unsized)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PluginGeometrySourceOptions {
    /// The tile buffer's width in pixels, 128 by default. `buffer` * 8192 /
    /// the tile size must be at most 65535.
    #[ffi(bit = 0)]
    pub buffer: Option<u32>,
    /// The simplification tolerance in pixels, 0.375 by default.
    #[ffi(bit = 1)]
    pub tolerance: Option<f64>,
    /// Whether to cut geometry at the outer edge of a tile's buffer, false by
    /// default.
    #[ffi(bit = 2)]
    pub clip: Option<bool>,
    /// Whether to wrap geometry across the antimeridian, false by default.
    #[ffi(bit = 3)]
    pub wrap: Option<bool>,
}

/// The default elevation options of a raster DEM plugin source type.
#[ffi::options(unsized)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PluginRasterDemSourceOptions {
    /// How the tiles encode elevation, [`StyleRasterDemEncoding::Mapbox`] by
    /// default.
    #[ffi(bit = 0)]
    pub encoding: Option<StyleRasterDemEncoding>,
}

/// The kind of tiles that a plugin source type supplies, with the kind's
/// defaults.
#[ffi::union(c_kind = "plugin_source_kind")]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(u32)]
pub enum PluginSourceKindOptions {
    /// GeoJSON, Mapbox Vector Tiles or MapLibre Tiles.
    Geometry(PluginGeometrySourceOptions) = 1,
    /// Encoded images.
    #[default]
    Raster = 2,
    /// Encoded images of elevation.
    RasterDem(PluginRasterDemSourceOptions) = 3,
}

/// A plugin source type and its sources' defaults, for
/// [`RegistryBuilder::register_source_type`].
///
/// A source of the type in style JSON overrides these defaults with its
/// standard members, `minzoom`, `maxzoom`, `tileSize`, `scheme`, `bounds`
/// and `attribution`, and the kind's, `encoding`, `buffer`, `tolerance`,
/// `clip` and `wrap`. Each fetch passes the source's JSON object as it is.
#[ffi::options]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginSourceTypeOptions {
    /// The type's name, the sources' `"type"` in style JSON.
    pub name: String,
    /// The kind of tiles that the type's sources supply.
    pub kind: PluginSourceKindOptions,
    /// The lowest zoom level, a whole number from 0 to 32, 0 by default.
    #[ffi(bit = 0)]
    pub min_zoom: Option<f64>,
    /// The highest zoom level, a whole number from 0 to 32, 22 by default.
    #[ffi(bit = 1)]
    pub max_zoom: Option<f64>,
    /// The width of a tile in pixels, a power of two from 1 to 8192, 512 by
    /// default.
    #[ffi(bit = 2)]
    pub tile_size: Option<u32>,
    /// How the type counts tile rows, [`PluginTileScheme::Xyz`] by default.
    #[ffi(bit = 3)]
    pub scheme: Option<PluginTileScheme>,
    /// The area that the type's tiles cover, or none for the whole world.
    #[ffi(bit = 4)]
    pub bounds: Option<LatLngBounds>,
    /// The attribution of the type's sources, or none.
    pub attribution: Option<String>,
    /// Whether the sources also fetch the tiles that the map needs only
    /// [optionally](PluginTileNecessity::Optional), false by default.
    #[ffi(bit = 5)]
    pub fetches_optional: Option<bool>,
}

impl PluginSourceTypeOptions {
    /// The type's name and its sources' defaults, checked.
    fn config(self) -> Result<(String, SourceTypeConfig), Error> {
        style::require_text(&self.name, "name")?;
        let min_zoom = self.min_zoom.map_or(Ok(0), |zoom| custom_source::whole_zoom(zoom, 32, "min_zoom"))?;
        let max_zoom =
            self.max_zoom.map_or(Ok(DEFAULT_MAX_ZOOM), |zoom| custom_source::whole_zoom(zoom, 32, "max_zoom"))?;
        if min_zoom > max_zoom {
            return Err(Error::invalid_argument("min_zoom must be less than or equal to max_zoom"));
        }
        let defaults = TileOptions::default();
        let tile_size = self.tile_size.map_or(Ok(defaults.tile_size), custom_source::tile_size)?;
        let scheme = match self.scheme {
            None | Some(PluginTileScheme::Xyz) => Scheme::Xyz,
            Some(PluginTileScheme::Tms) => Scheme::Tms,
        };
        let bounds = self.bounds.map(style::bounds).transpose()?;
        let mut tile_options = TileOptions { tile_size, ..defaults };
        let mut dem_encoding = RasterEncoding::Mapbox;
        let mut explicit_buffer = false;
        let layer_kind = match self.kind {
            PluginSourceKindOptions::Geometry(geometry) => {
                explicit_buffer = geometry.buffer.is_some();
                let buffer = geometry.buffer.unwrap_or(u32::from(tile_options.buffer));
                tile_options.buffer = custom_source::buffer(buffer, tile_size)?;
                tile_options.tolerance =
                    geometry.tolerance.map_or(Ok(tile_options.tolerance), custom_source::tolerance)?;
                tile_options.clip = geometry.clip.unwrap_or(tile_options.clip);
                tile_options.wrap = geometry.wrap.unwrap_or(tile_options.wrap);
                SourceKind::Geometry
            }
            PluginSourceKindOptions::Raster => SourceKind::Raster,
            PluginSourceKindOptions::RasterDem(dem) => {
                if dem.encoding == Some(StyleRasterDemEncoding::Terrarium) {
                    dem_encoding = RasterEncoding::Terrarium;
                }
                SourceKind::RasterDem
            }
        };
        let config = SourceTypeConfig {
            layer_kind,
            min_zoom,
            max_zoom,
            tile_size,
            scheme,
            bounds,
            attribution: self.attribution.filter(|attribution| !attribution.is_empty()),
            dem_encoding,
            fetches_optional: self.fetches_optional.unwrap_or(false),
            tile_options,
            explicit_buffer,
        };
        Ok((self.name, config))
    }
}

/// A tile fetch that the map asks a plugin source for.
#[ffi::record(sized)]
#[derive(Clone, Debug, PartialEq)]
pub struct PluginTileFetchInfo {
    /// The source's ID in the map's style.
    pub source_id: String,
    /// The source's object in the style, as it is.
    pub options_json: Json,
    /// The tile, whose rows count as the source's
    /// [scheme](PluginSourceTypeOptions::scheme) says.
    pub tile_id: CanonicalTileId,
    pub necessity: PluginTileNecessity,
    /// The name of the map's projection, `"mercator"` or a registered
    /// projection's.
    pub projection_name: String,
    /// The tile's bounds in the projection's coordinates.
    pub tile_bounds: CrsBounds,
}

/// When a delivered tile was modified and when it expires, which the map's
/// cache keeps to the second.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PluginTileTimes {
    #[ffi(bit = 0)]
    pub modified_unix_ms: Option<i64>,
    #[ffi(bit = 1)]
    pub expires_unix_ms: Option<i64>,
}

/// A geometry tile as GeoJSON: a `FeatureCollection`, a `Feature` or a
/// geometry.
#[ffi::record]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginTileJson {
    pub json: Json,
    pub times: PluginTileTimes,
}

/// A tile's encoded bytes.
#[ffi::record]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginTileBytes {
    pub bytes: Vec<u8>,
    pub times: PluginTileTimes,
}

/// Why a tile failed to load.
#[ffi::record]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginTileError {
    pub message: String,
    /// Whether the map may ask for the tile again, such as before it renders
    /// a still image.
    pub retrying: bool,
}

/// The answer to a plugin source's tile request, for
/// [`TileRequest::deliver`].
#[ffi::union(sized, c_kind = "plugin_tile_response_kind")]
#[derive(Clone, Debug, PartialEq)]
#[repr(u32)]
pub enum PluginTileResponse {
    /// GeoJSON, for a geometry source.
    GeoJson(PluginTileJson) = 1,
    /// Mapbox Vector Tile bytes, for a geometry source. Empty bytes are an
    /// empty tile.
    Mvt(PluginTileBytes) = 2,
    /// MapLibre Tile bytes, for a geometry source. Empty bytes are an empty
    /// tile.
    Mlt(PluginTileBytes) = 3,
    /// A PNG, JPEG or WebP image, for a raster or raster DEM source.
    EncodedImage(PluginTileBytes) = 4,
    /// An empty tile, for a source of any kind.
    Empty(PluginTileTimes) = 5,
    /// No tile, so the map shows the tiles of lower zoom levels in its place.
    Missing = 6,
    /// A failure to load the tile.
    Error(PluginTileError) = 7,
}

/// A plugin source's tile fetch, which its host answers.
///
/// Answer it once with [deliver](Self::deliver), now or later. Dropping it
/// without an answer fails the tile load.
///
/// # Threads
///
/// Any thread may answer it.
#[ffi::object]
#[derive(Clone)]
pub struct TileRequest(Arc<RequestState>);

impl TileRequest {
    pub(crate) fn new(state: Arc<RequestState>) -> Self {
        Self(state)
    }
}

#[ffi::export]
impl TileRequest {
    /// Answers the request.
    ///
    /// The map ignores the answer to a request that it
    /// [cancelled](Self::cancellation). A failed answer fails the tile load,
    /// as dropping the request does.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the response doesn't suit the
    ///   source's kind, such as GeoJSON, MVT or MLT for a raster source or
    ///   an encoded image for a geometry source, when the GeoJSON fails to
    ///   parse, or when an encoded image's bytes are empty.
    /// - [`ErrorKind::InvalidState`] when the request was answered.
    pub fn deliver(self, response: PluginTileResponse) -> Result<(), Error> {
        self.0.deliver(response)
    }

    /// Waits for the map to cancel the request, as it does once it no longer
    /// needs the tile or reloads it, so that the source can stop working on
    /// it.
    ///
    /// Completes with true once the map cancels the request, at once if it
    /// has, and with false once the request is answered or dropped first.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the request was answered, or an
    ///   earlier cancellation of it is pending.
    #[ffi(execution = operation)]
    pub fn cancellation(&self) -> Result<Completion<bool>, Error> {
        self.0.cancellation()
    }
}

/// Fetches the tiles of a plugin source type's sources.
///
/// Answer `request` with [`TileRequest::deliver`], now or later, from any
/// thread. A request dropped without an answer fails its tile load.
#[ffi::callback(stream(capacity = 256, overflow = drop_newest, item = TileRequested))]
pub trait PluginSourceFetchTileCallback: Send + Sync {
    /// A fetch of the tile that `info` describes.
    fn fetch(&self, info: PluginTileFetchInfo, request: TileRequest);
}

/// A tile fetch that the map asks a plugin source for, with the request that
/// answers it.
#[ffi::record]
pub struct TileRequested {
    /// The tile that the map asks for.
    pub info: PluginTileFetchInfo,
    /// The request, which its answer takes and dropping fails.
    pub request: TileRequest,
}

/// The handler of a plugin source type, for
/// [`RegistryBuilder::register_source_type`].
#[ffi::registration]
pub struct PluginSourceHandler {
    pub callback: Box<dyn PluginSourceFetchTileCallback>,
}

#[ffi::export]
impl RegistryBuilder {
    /// Registers a plugin source type, whose sources' tiles a callback
    /// fetches.
    ///
    /// The builder keeps the callback until it's built or dropped, and then
    /// its registry, each runtime, map source and tile request that uses the
    /// type, until they are all gone.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the name is empty, a zoom level
    ///   isn't a whole number from 0 to 32 or the lowest is greater than the
    ///   highest, the tile size isn't a power of two from 1 to 8192, the
    ///   bounds are invalid, the tolerance is negative or not finite, or the
    ///   buffer is too wide for the tile size.
    /// - [`ErrorKind::InvalidState`] when the builder was built.
    /// - [`ErrorKind::AlreadyExists`] when the builder has a source type of
    ///   the name.
    #[ffi(stream = "tile_requests")]
    pub fn register_source_type(
        &self,
        options: PluginSourceTypeOptions,
        handler: PluginSourceHandler,
    ) -> Result<(), Error> {
        let (name, config) = options.config()?;
        let handler = Arc::new(SourceHandler { callback: handler.callback });
        self.with_builder(|builder, keep_alive| {
            provider::register(builder, name, config, &handler)?;
            keep_alive.push(handler);
            Ok::<_, Error>(())
        })
    }
}

/// Runs `reload` on the tiles of the plugin source named `source_id`, with
/// `checked`, in its place among the map's commands.
fn reload<T: Send + 'static>(
    map: &Map,
    source_id: &str,
    checked: Result<T, Error>,
    reload: impl Fn(&dyn SourceTiles, &T) + Send + 'static,
) -> Result<Completion<MapUpdate>, Error> {
    style::require_text(source_id, "source_id")?;
    let id = source_id.to_owned();
    let find = move |core: &mut mln_engine::map::Map| -> Result<SourceInstance, Error> {
        let source = core.source(&id).ok_or_else(|| Error::not_found(format!("source \"{id}\" does not exist")))?;
        if !plugin_source::is_plugin_source(source) {
            return Err(Error::invalid_argument(format!("source \"{id}\" is not a plugin source")));
        }
        Ok(source.instance())
    };
    let handle = map.inner().clone();
    let sent = map.inner().with_core(move |core| {
        let value = checked?;
        let instance = find(core)?;
        plugin_source::for_each(instance, |tiles| reload(tiles, &value));
        Ok(())
    })?;
    Ok(sent.and_then(move |result: Result<(), Error>| {
        result?;
        let (generation, render_update_generation) =
            handle.snapshot().map_or((0, 0), |snapshot| (snapshot.generation, snapshot.update_generation));
        Ok(MapUpdate { generation, render_update_generation })
    }))
}

#[ffi::export]
impl Map {
    /// Makes a plugin source ask for a tile again when the map needs it.
    ///
    /// `tile_id` uses the source's configured `scheme`.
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
    /// - [`ErrorKind::InvalidArgument`] when `tile_id` is out of range or the
    ///   source named `source_id` isn't a plugin source.
    #[ffi(execution = command)]
    pub fn invalidate_source_tile(
        &self,
        source_id: &str,
        tile_id: CanonicalTileId,
    ) -> Result<Completion<MapUpdate>, Error> {
        reload(self, source_id, tile_id.to_tile_id("tile_id"), |tiles, tile| tiles.invalidate_tile(*tile))
    }

    /// Makes a plugin source ask again for the tiles intersecting `bounds`
    /// that the map still needs.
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
    /// - [`ErrorKind::InvalidArgument`] when `bounds` is invalid or the source
    ///   named `source_id` isn't a plugin source.
    #[ffi(execution = command)]
    pub fn invalidate_source_region(
        &self,
        source_id: &str,
        bounds: LatLngBounds,
    ) -> Result<Completion<MapUpdate>, Error> {
        reload(self, source_id, style::bounds(bounds), |tiles, bounds| tiles.invalidate_region(*bounds))
    }

    /// Clears all live and cached tiles of a plugin source so they load
    /// anew.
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
    ///   isn't a plugin source.
    #[ffi(execution = command)]
    pub fn clear_source_tiles(&self, source_id: &str) -> Result<Completion<MapUpdate>, Error> {
        reload(self, source_id, Ok(()), |tiles, ()| tiles.clear_tiles())
    }
}
