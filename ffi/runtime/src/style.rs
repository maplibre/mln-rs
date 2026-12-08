//! The map handle's style commands: sources and their data, images,
//! layers, the light, the global state and transitions.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use geojson::GeoJson;
use mln_builtins::sources::geojson::{GeoJSONData, create_geojson_data_in, set_data};
use mln_builtins::sources::image::set_image;
use mln_builtins::{check_clusterable, parse_geojson};
use mln_style::bitmap::PremultipliedImage;
use mln_style::crs::WorldMapping;
use mln_style::error::Error;
use mln_style::geo::LatLng;
use mln_style::hash::HashMap;
use mln_style::image::StyleImage;
use mln_style::source::SourceData;
use mln_style::sources::{GeoJSONOptions, GeoJsonSourceType, ImageSourceType};
use mln_style::{Edit, HostTransitionSettings, PropertyTransition, Source, SourceInstance};

use crate::completion::{Completion, Resolver};
use crate::map::{Applied, Map, MapEntry, MapId, apply_command, flush, missing_map, style_not_loaded};
use crate::runtime::{Background, Outbox, RuntimeCore, post};

/// The settings of a source that its style JSON doesn't fix, which
/// [`Map::set_style_source_options`] changes. `None` keeps a setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceOptions {
    /// Whether the source keeps its tiles out of the persistent cache.
    pub volatile: Option<bool>,
    /// Whether a GeoJSON source builds its tiles while the map renders, in
    /// place of the `synchronousUpdate` of its JSON.
    pub synchronous_tiling: Option<bool>,
}

/// The image of an image source: the URL it loads it from, or its pixels.
#[derive(Clone, Debug)]
pub enum ImageSourceContent {
    Url(String),
    Image(PremultipliedImage),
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
    waiting: Option<(GeoJson, Resolver<Applied>)>,
}

/// The GeoJSON sources whose new data is still being built, by source ID.
#[derive(Default)]
pub(crate) struct GeoJsonUpdates(HashMap<String, GeoJsonUpdate>);

/// Cancels the GeoJSON data that waits for sources that left the style.
pub(crate) fn reconcile(entry: &mut MapEntry, outbox: &mut Outbox) {
    let map = &entry.map;
    entry.geojson_updates.0.retain(|id, update| {
        if map.source(id).is_some_and(|found| found.instance() == update.instance) {
            return true;
        }
        let cancelled = || Err(Error::cancelled("the source left the style before its data was ready"));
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
    for (_, mut update) in entry.geojson_updates.0.drain() {
        let cancelled = || Err(Error::cancelled("the map was released before the data was ready"));
        if let Some((_, resolver)) = update.building.take() {
            outbox.resolve(resolver, cancelled());
        }
        if let Some((_, resolver)) = update.waiting.take() {
            outbox.resolve(resolver, cancelled());
        }
    }
}

fn quote(id: &str) -> String {
    format!("\"{id}\"")
}

fn require_loaded(map: &mln_engine::map::Map) -> Result<(), Error> {
    if map.style_document_loaded() { Ok(()) } else { Err(style_not_loaded()) }
}

fn source_not_found(id: &str) -> Error {
    Error::not_found(format!("source {} does not exist", quote(id)))
}

fn find_source<'a>(map: &'a mln_engine::map::Map, id: &str) -> Result<&'a Source, Error> {
    map.source(id).ok_or_else(|| source_not_found(id))
}

/// The error for the source `id`, which isn't `kind`, as in `source "water"
/// is not a GeoJSON source`.
fn not_a(id: &str, kind: &str) -> Error {
    Error::invalid_argument(format!("source {} is not {kind}", quote(id)))
}

/// The data of the source `id`, a GeoJSON source.
fn geojson_data<'a>(map: &'a mln_engine::map::Map, id: &str) -> Result<&'a SourceData<GeoJsonSourceType>, Error> {
    SourceData::recover(find_source(map, id)?).ok_or_else(|| not_a(id, "a GeoJSON source"))
}

/// The data of the source `id`, an image source.
fn image_data<'a>(map: &'a mln_engine::map::Map, id: &str) -> Result<&'a SourceData<ImageSourceType>, Error> {
    SourceData::recover(find_source(map, id)?).ok_or_else(|| not_a(id, "an image source"))
}

/// `source` as style JSON, with the attribution its type reports, such as
/// a tile source's TileJSON's once it loads.
fn source_json(registry: &mln_engine::Registry, source: &Source) -> serde_json::Value {
    let mut json = source.serialize();
    if let (Some(attribution), serde_json::Value::Object(members)) =
        (registry.source_attribution(source).filter(|attribution| !attribution.is_empty()), &mut json)
    {
        members.insert("attribution".to_owned(), attribution.into());
    }
    json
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

impl Map {
    // MARK: - Global state

    /// Sets the value `name` that the style's `global-state` expressions
    /// read, from JSON. See `Style::set_global_state_property_json`.
    pub fn set_global_state_property(
        &self,
        name: impl Into<String>,
        json: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let (name, json) = (name.into(), json.into());
        self.command(move |map| map.set_global_state_property(&name, &json))
    }

    /// The style's global state as a JSON object.
    pub fn global_state(&self) -> Result<Completion<String>, Error> {
        self.query(|map| Ok(map.style().global_state_json()))
    }

    /// Invalidates host-dependent (`Dependency::HOST`) expression functions so
    /// affected layers re-evaluate and affected sources re-lay out. An empty
    /// list invalidates all host-dependent functions.
    pub fn invalidate_expression_functions(&self, names: Vec<String>) -> Result<Completion<Applied>, Error> {
        self.command(move |map| {
            if names.is_empty() {
                map.invalidate_expression_functions(None);
            } else {
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                map.invalidate_expression_functions(Some(&refs));
            }
            Ok(())
        })
    }

    // MARK: - Sources

    /// A source of the style as a style JSON source object, or `None` when
    /// the style has no such source. See `Source::serialize`.
    pub fn style_source_json(&self, source_id: impl Into<String>) -> Result<Completion<Option<String>>, Error> {
        let source_id = source_id.into();
        self.query(move |map| Ok(map.source(&source_id).map(|source| source_json(map.registry(), source).to_string())))
    }

    /// The style's sources as a JSON object of each source's style JSON by
    /// its ID, in style order.
    pub fn style_sources_json(&self) -> Result<Completion<String>, Error> {
        self.query(|map| {
            let sources = map.sources().map(|source| (source.id().to_owned(), source_json(map.registry(), source)));
            Ok(serde_json::Value::Object(sources.collect()).to_string())
        })
    }

    /// Changes the settings of a source that `options` sets. Completes with
    /// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind), and changes
    /// nothing, when it sets synchronous tiling on a source that isn't a
    /// GeoJSON source.
    pub fn set_style_source_options(
        &self,
        source_id: impl Into<String>,
        options: SourceOptions,
    ) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        self.command(move |map| {
            require_loaded(map)?;
            let mut common = *find_source(map, &source_id)?.common();
            if options.synchronous_tiling.is_some() {
                geojson_data(map, &source_id)?;
            }
            map.edit_style(|style| {
                if let Some(volatile) = options.volatile {
                    common.volatile = volatile;
                    style.apply(Edit::SetSourceCommon { id: source_id.clone(), common })?;
                }
                match options.synchronous_tiling {
                    Some(enabled) => style.apply(GeoJsonSourceType::set_synchronous(source_id, enabled)),
                    None => Ok(()),
                }
            })
        })
    }

    // MARK: - GeoJSON sources

    /// Makes a GeoJSON source load its data from `url`. Data that a
    /// [`set_geojson_source_data`](Self::set_geojson_source_data) sent before
    /// and that isn't ready yet is cancelled.
    pub fn set_geojson_source_url(
        &self,
        source_id: impl Into<String>,
        url: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let (source_id, url) = (source_id.into(), url.into());
        self.send(
            move |entry, outbox| {
                require_loaded(&entry.map)?;
                let edit = GeoJsonSourceType::set_url(source_id.clone(), url);
                entry.map.edit_style(|style| style.apply(edit))?;
                if let Some((_, resolver)) =
                    entry.geojson_updates.0.get_mut(&source_id).and_then(|update| update.waiting.take())
                {
                    outbox.resolve(resolver, Err(Error::cancelled("the source's URL replaced its data")));
                }
                Ok(())
            },
            |(), entry| entry.applied(),
        )
    }

    /// Replaces the data of a GeoJSON source with the GeoJSON text `json`, a
    /// feature collection, feature or geometry.
    ///
    /// The runtime's thread parses the data, and a background thread
    /// prepares it with the source's options; the command completes once
    /// the source holds it. Later commands don't wait for it. While the
    /// source is still preparing earlier data, only the newest data waits
    /// to follow it. With synchronous tiling on, the command prepares the
    /// data before later commands run.
    ///
    /// Completes with [`ErrorKind::NotFound`](mln_style::error::ErrorKind) when the
    /// style has no such source, with `InvalidArgument` when it isn't a
    /// GeoJSON source, when `json` isn't GeoJSON, or when the source clusters
    /// and the data isn't a feature collection of points, and with
    /// `Cancelled` when newer data replaces it while it waits, or when the
    /// source's URL, its removal, a style load or the map's release replaces
    /// the source's data before it is ready.
    pub fn set_geojson_source_data(
        &self,
        source_id: impl Into<String>,
        json: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let (source_id, json) = (source_id.into(), json.into());
        self.post(move |core, outbox, id, sequence, resolver| {
            if !core.maps.contains_key(&id) {
                return outbox.resolve(resolver, Err(missing_map()));
            }
            let background = core.background();
            apply_command(
                core,
                id,
                sequence,
                outbox,
                move |entry, outbox| match queue_geojson(entry, id, &source_id, &json, resolver, background, outbox) {
                    Ok(installed) => installed,
                    Err((error, resolver)) => {
                        outbox.resolve(resolver, Err(error));
                        None
                    }
                },
                |_, installed, applied, outbox| {
                    if let Some(resolver) = installed {
                        outbox.resolve(resolver, Ok(applied));
                    }
                },
            );
        })
    }

    // MARK: - Images

    /// Adds `image` to the style, or replaces the image with its ID.
    pub fn set_style_image(&self, image: StyleImage) -> Result<Completion<Applied>, Error> {
        self.command(move |map| map.set_style_image(image))
    }

    /// Removes an image from the style. Completes with
    /// [`ErrorKind::NotFound`](mln_style::error::ErrorKind) when the style has no
    /// such image.
    pub fn remove_style_image(&self, image_id: impl Into<String>) -> Result<Completion<Applied>, Error> {
        let image_id = image_id.into();
        self.command(move |map| map.remove_style_image(&image_id))
    }

    /// An image of the style, or `None` when the style has no such image.
    pub fn style_image(&self, image_id: impl Into<String>) -> Result<Completion<Option<Arc<StyleImage>>>, Error> {
        let image_id = image_id.into();
        self.query(move |map| Ok(map.style().image(&image_id).cloned()))
    }

    // MARK: - Image sources

    /// Changes what `coordinates` and `content` give of an image source: its
    /// corners, clockwise from the top left, and its image. Completes with
    /// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind), and
    /// changes nothing, when the source isn't an image source.
    pub fn update_image_source(
        &self,
        source_id: impl Into<String>,
        coordinates: Option<[LatLng; 4]>,
        content: Option<ImageSourceContent>,
    ) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        self.command(move |map| {
            require_loaded(map)?;
            image_data(map, &source_id)?;
            map.edit_style(|style| {
                if let Some(coordinates) = coordinates {
                    style.apply(ImageSourceType::set_coordinates(source_id.clone(), coordinates))?;
                }
                match content {
                    Some(ImageSourceContent::Url(url)) => style.apply(ImageSourceType::set_url(source_id, url)),
                    Some(ImageSourceContent::Image(image)) => style.apply(set_image(source_id, image)),
                    None => Ok(()),
                }
            })
        })
    }

    // MARK: - Layers

    /// The style's layers, from bottom to top.
    pub fn style_layers(&self) -> Result<Completion<Vec<LayerInfo>>, Error> {
        self.query(|map| Ok(map.style().layers().map(layer_info).collect()))
    }

    /// Moves a layer below `before_layer_id`, or above every layer. See
    /// `Style::move_layer` for the errors.
    pub fn move_style_layer(
        &self,
        layer_id: impl Into<String>,
        before_layer_id: Option<String>,
    ) -> Result<Completion<Applied>, Error> {
        let layer_id = layer_id.into();
        self.command(move |map| map.edit_loaded_style(|style| style.move_layer(&layer_id, before_layer_id.as_deref())))
    }

    // MARK: - Transitions

    /// Sets the default transition of the style's paint properties, and the
    /// host's settings for how the style's transitions run.
    pub fn set_style_transition_options(
        &self,
        transition: PropertyTransition,
        host: HostTransitionSettings,
    ) -> Result<Completion<Applied>, Error> {
        self.command(move |map| {
            map.edit_loaded_style(|style| {
                style.apply(Edit::SetTransition(transition))?;
                style.apply(Edit::SetHostTransitionSettings(host))
            })
        })
    }

    /// The default transition of the style's paint properties, and the
    /// host's settings for how the style's transitions run.
    pub fn style_transition_options(&self) -> Result<Completion<(PropertyTransition, HostTransitionSettings)>, Error> {
        self.query(|map| Ok((map.style().transition(), map.style().host_transition_settings())))
    }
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
    background: Background,
    outbox: &mut Outbox,
) -> Result<Option<Resolver<Applied>>, (Error, Resolver<Applied>)> {
    let found = (|| {
        let core = &entry.map;
        require_loaded(core)?;
        let data = geojson_data(core, source_id)?;
        let geojson = parse_geojson(json)?;
        if data.options.options.cluster {
            check_clusterable(&geojson, data.options.options.filter.is_some())?;
        }
        let instance = find_source(core, source_id)?.instance();
        let building = BuildFor::new(core, &data.options.options);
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
                match entry.map.edit_style(|style| style.apply(edit)) {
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
        outbox.resolve(replaced, Err(Error::cancelled("newer data for the source replaced it")));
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
    fn build(&self, geojson: GeoJson) -> Result<Arc<dyn GeoJSONData>, Error> {
        create_geojson_data_in(geojson, &self.options, &self.world)
    }
}

/// Builds `geojson` as `building` says for `update`'s source, whose data is
/// at `load`, on a background thread, then installs it from the runtime's
/// thread.
fn start_geojson(
    update: &mut GeoJsonUpdate,
    map_id: MapId,
    source_id: String,
    (building, load): (BuildFor, u64),
    geojson: GeoJson,
    resolver: Resolver<Applied>,
    background: Background,
) {
    // Numbers each build, so a build that something replaced finds no
    // completion of its own.
    static BUILDS: AtomicU64 = AtomicU64::new(0);
    let build = BUILDS.fetch_add(1, Ordering::Relaxed);
    update.building = Some((build, resolver));
    let next = background.clone();
    background.pool.spawn(move || {
        let data = building.build(geojson);
        post(&background.queue, move |core, outbox| {
            install_geojson(core, map_id, &source_id, (build, load), data, next, outbox);
        });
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
fn install_geojson(
    core: &mut RuntimeCore,
    map_id: MapId,
    source_id: &str,
    (build, load): (u64, u64),
    data: Result<Arc<dyn GeoJSONData>, Error>,
    background: Background,
    outbox: &mut Outbox,
) {
    flush(core, map_id, outbox);
    let Some(entry) = core.maps.get_mut(&map_id) else { return };
    let Some(update) = entry.geojson_updates.0.get_mut(source_id) else { return };
    let Some((_, resolver)) = update.building.take_if(|(building, _)| *building == build) else { return };
    let current = current_geojson(&entry.map, source_id, update.instance);
    let installed = match data {
        Err(error) => Err(error),
        Ok(_) if current.as_ref().is_none_or(|(_, current_load)| *current_load != load) => {
            Err(Error::cancelled("the source's data was replaced before this data was ready"))
        }
        Ok(data) => {
            let edit = set_data(source_id, Some(data));
            entry.map.edit_style(|style| style.apply(edit))
        }
    };
    match (update.waiting.take(), current_geojson(&entry.map, source_id, update.instance)) {
        (Some((geojson, next)), Some(current)) => {
            start_geojson(update, map_id, source_id.to_owned(), current, geojson, next, background);
        }
        (Some((_, next)), None) => outbox.resolve(next, Err(Error::cancelled("the source left the style"))),
        (None, _) => {
            entry.geojson_updates.0.remove(source_id);
        }
    }
    flush(core, map_id, outbox);
    let Some(entry) = core.maps.get(&map_id) else { return };
    outbox.resolve(resolver, installed.map(|()| entry.applied()));
}
