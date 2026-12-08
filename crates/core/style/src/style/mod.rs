use std::sync::Arc;

use crate::conversion::Convertible;
use crate::crs::WorldMapping;
use crate::error::Error;
use crate::expression::GlobalStateMap;
use crate::feature::Value;
use crate::filter::Filter;
use crate::font_face::FontFaces;
use crate::geo::LatLng;
use crate::layer::{Layer, LayerList, SourceKind};
use crate::light::Light;
use crate::member::{Members, Place, is_extension_member};
use crate::projection::Projection;
use crate::property::transition::{HostTransitionSettings, PropertyTransition};
use crate::registry::StyleRegistry;
use crate::sky::Sky;
use crate::source::{Source, SourceList};
use crate::sprite::Sprite;
use crate::style::edit::Edit;
use crate::style::parse::Parser;
use crate::terrain::Terrain;
use crate::{image, log_target, sort};

pub mod diff;
pub(crate) mod edit;
pub(crate) mod json;
pub(crate) mod parse;
#[cfg(test)]
mod tests;

/// The camera that a style's root properties set: `center`, `centerAltitude`,
/// `zoom`, `bearing`, `pitch` and `roll`. A parsed style sets every member,
/// to the style spec's default where the document leaves it out; an empty
/// style sets none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StyleCamera {
    pub center: Option<LatLng>,
    /// In meters above sea level.
    pub center_altitude: Option<f64>,
    pub zoom: Option<f64>,
    /// In degrees.
    pub bearing: Option<f64>,
    /// In degrees.
    pub pitch: Option<f64>,
    /// In degrees.
    pub roll: Option<f64>,
}

/// Why a style failed to load.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub enum StyleLoadError {
    /// The style document isn't a valid style.
    Parse(String),
    /// The style's request failed, such as with a 404 or a missing file.
    Load(String),
}

/// Why a style failed to load on `wasm32`: 1-byte `Copy` discriminant with
/// static diagnostics and zero `Drop` glue.
#[cfg(target_family = "wasm")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StyleLoadError(bool);

#[cfg(target_family = "wasm")]
impl std::fmt::Display for StyleLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

#[cfg(target_family = "wasm")]
impl std::error::Error for StyleLoadError {}

#[cfg(target_family = "wasm")]
#[expect(non_snake_case, reason = "source-compatible with enum variant constructors on native")]
impl StyleLoadError {
    #[inline]
    #[must_use]
    pub fn Parse(_message: String) -> Self {
        StyleLoadError(true)
    }

    #[inline]
    #[must_use]
    pub fn Load(_message: String) -> Self {
        StyleLoadError(false)
    }
}

impl StyleLoadError {
    /// Whether the failure came from parsing the style document.
    #[must_use]
    #[cfg_attr(target_family = "wasm", expect(clippy::trivially_copy_pass_by_ref, reason = "non-Copy on native"))]
    pub const fn is_parse(&self) -> bool {
        #[cfg(not(target_family = "wasm"))]
        {
            matches!(self, StyleLoadError::Parse(_))
        }
        #[cfg(target_family = "wasm")]
        {
            self.0
        }
    }

    /// What failed, for people.
    #[must_use]
    pub fn message(&self) -> &str {
        #[cfg(not(target_family = "wasm"))]
        {
            match self {
                StyleLoadError::Parse(message) | StyleLoadError::Load(message) => message,
            }
        }
        #[cfg(target_family = "wasm")]
        {
            if self.0 { "style parse error" } else { "style load error" }
        }
    }
}

/// The images of a style, sorted by id.
pub(crate) type ImageList = Vec<Arc<image::StyleImage>>;

/// A version of a map's style: what a style document describes, after the
/// edits made since.
///
/// A style is a value. [`apply`](Self::apply) makes an [`Edit`]; nothing
/// else changes it. Its parts (layers, sources, images, light, sky,
/// terrain, projection, global state, extension members and the document's
/// own members) sit behind their own `Arc`s, so a clone is cheap and an edit
/// copies only the part it changes. Two versions whose part `Arc`s are the
/// same pointer have the same part, which
/// [`is_same_version`](Self::is_same_version) and
/// [`StyleDiff::between`](crate::diff::StyleDiff::between) read.
#[derive(Clone)]
pub struct Style {
    registry: Arc<StyleRegistry>,
    /// The document, for the root properties that edits don't change.
    json: Arc<str>,
    name: Arc<str>,
    default_camera: StyleCamera,
    layers: Arc<LayerList>,
    /// The sources, in the order they were added.
    sources: Arc<SourceList>,
    images: Arc<ImageList>,
    light: Arc<Light>,
    sky: Option<Arc<Sky>>,
    terrain: Option<Arc<Terrain>>,
    projection: Arc<Projection>,
    /// The root's extension members.
    members: Arc<Members>,
    transition: PropertyTransition,
    host_transition_settings: HostTransitionSettings,
    /// What the `global-state` expressions read.
    global_state: Arc<GlobalStateMap>,
    /// The defaults that the document's root `state` gives.
    global_state_defaults: Arc<GlobalStateMap>,
    sprites: Arc<[Sprite]>,
    glyph_url: Arc<str>,
    /// The document's `font-faces`, if it has them.
    font_faces: Option<Arc<FontFaces>>,
}

// The map and a renderer on another thread share versions.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Style>();
};

impl std::fmt::Debug for Style {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Style")
            .field("name", &self.name)
            .field("layers", &self.layers)
            .field("sources", &self.sources)
            .finish_non_exhaustive()
    }
}

impl Style {
    /// An empty style whose JSON, layers and filters parse against
    /// `registry`.
    #[must_use]
    pub fn new(registry: Arc<StyleRegistry>) -> Self {
        Style {
            registry,
            json: Arc::from(""),
            name: Arc::from(""),
            default_camera: StyleCamera::default(),
            layers: Arc::default(),
            sources: Arc::default(),
            images: Arc::default(),
            light: Arc::default(),
            sky: None,
            terrain: None,
            projection: Arc::default(),
            members: Arc::default(),
            transition: PropertyTransition::default(),
            host_transition_settings: HostTransitionSettings::default(),
            global_state: Arc::default(),
            global_state_defaults: Arc::default(),
            sprites: Arc::from([]),
            glyph_url: Arc::from(""),
            font_faces: None,
        }
    }

    /// The style that the style document `json` describes, parsed against
    /// `registry`. Fails with why `json` isn't a style.
    pub fn from_json(registry: &Arc<StyleRegistry>, json: &str) -> Result<Style, Error> {
        let mut parser = Parser::new(registry);
        parser.parse(json)?;

        let global_state_defaults = Arc::new(parser.global_state_defaults);
        let global_state = Arc::clone(&global_state_defaults);

        let mut sources = SourceList::default();
        for source in parser.sources {
            // A parsed style cannot contain duplicate source ids (they are
            // object keys).
            if sources.get(source.id()).is_some() {
                crate::log_error!(target: log_target::PARSE_STYLE, source_id = %source.id(), "Source already exists");
                continue;
            }
            sources.set(source);
        }
        let sources = Arc::new(sources);

        // The parser drops duplicate layer ids, so the layers go in at once
        // without `AddLayer`'s lookup. A layer incompatible with its source
        // is logged and skipped.
        let mut valid_layers = Vec::new();
        for mut layer in parser.layers {
            if let Err(error) = check_layer_source(&sources, &layer) {
                crate::log_error!(target: log_target::PARSE_STYLE, %error, "Layer is invalid");
                continue;
            }
            layer.reevaluate_visibility(&global_state);
            valid_layers.push(layer);
        }
        let mut layers = LayerList::default();
        layers.extend(valid_layers);

        let terrain = parser.terrain.and_then(|terrain| match check_terrain(&sources, &terrain) {
            Ok(()) => Some(Arc::new(terrain)),
            Err(error) => {
                crate::log_error!(target: log_target::PARSE_STYLE, %error, "Terrain is invalid");
                None
            }
        });

        let mut style = Style {
            registry: Arc::clone(registry),
            json: Arc::from(json),
            name: Arc::from(parser.name.as_str()),
            default_camera: StyleCamera {
                center: Some(parser.lat_lng),
                center_altitude: Some(parser.center_altitude),
                zoom: Some(parser.zoom),
                bearing: Some(parser.bearing),
                pitch: Some(parser.pitch),
                roll: Some(parser.roll),
            },
            layers: Arc::new(layers),
            sources,
            images: Arc::default(),
            light: Arc::new(parser.light),
            sky: parser.sky.map(Arc::new),
            terrain,
            projection: Arc::new(parser.projection),
            members: Arc::new(parser.members),
            transition: parser.transition,
            host_transition_settings: HostTransitionSettings::default(),
            global_state,
            global_state_defaults,
            sprites: Arc::from(parser.sprites),
            glyph_url: Arc::from(parser.glyph_url.as_str()),
            font_faces: parser.font_faces,
        };
        style.capture_projection_global_state(None);
        Ok(style)
    }

    #[must_use]
    pub fn registry(&self) -> &Arc<StyleRegistry> {
        &self.registry
    }

    /// The style document, without the edits made since it parsed.
    #[must_use]
    pub fn json(&self) -> &str {
        &self.json
    }

    /// The document's sprites.
    #[must_use]
    pub fn sprites(&self) -> &[Sprite] {
        &self.sprites
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn default_camera(&self) -> StyleCamera {
        self.default_camera
    }

    #[must_use]
    pub fn glyph_url(&self) -> &str {
        &self.glyph_url
    }

    #[must_use]
    pub fn font_faces(&self) -> Option<&Arc<FontFaces>> {
        self.font_faces.as_ref()
    }

    /// The style's default transition, its root `transition`.
    #[must_use]
    pub fn transition(&self) -> PropertyTransition {
        self.transition
    }

    #[must_use]
    pub fn host_transition_settings(&self) -> HostTransitionSettings {
        self.host_transition_settings
    }

    #[must_use]
    pub fn light(&self) -> &Arc<Light> {
        &self.light
    }

    #[must_use]
    pub fn sky(&self) -> Option<&Arc<Sky>> {
        self.sky.as_ref()
    }

    #[must_use]
    pub fn terrain(&self) -> Option<&Arc<Terrain>> {
        self.terrain.as_ref()
    }

    #[must_use]
    pub fn projection(&self) -> &Arc<Projection> {
        &self.projection
    }

    /// How lng/lat maps to the world square that the style is drawn in: the
    /// mapping of the registered projection that its projection names, if
    /// the registry has it, else Mercator's.
    #[must_use]
    pub fn world(&self) -> WorldMapping {
        self.registry.world(&self.projection)
    }

    /// The extension members of the style's root.
    #[must_use]
    pub fn members(&self) -> &Arc<Members> {
        &self.members
    }

    /// What the style's `global-state` expressions read.
    #[must_use]
    pub fn global_state(&self) -> &Arc<GlobalStateMap> {
        &self.global_state
    }

    /// The defaults that the style's root `state` gives.
    #[must_use]
    pub fn global_state_defaults(&self) -> &Arc<GlobalStateMap> {
        &self.global_state_defaults
    }

    /// The images, sorted by id.
    #[must_use]
    pub fn images(&self) -> &Arc<Vec<Arc<image::StyleImage>>> {
        &self.images
    }

    #[must_use]
    pub fn image(&self, id: &str) -> Option<&Arc<image::StyleImage>> {
        self.images.iter().find(|image| image.id == id)
    }

    /// The style's sources, in the order they were added.
    #[must_use]
    pub fn sources(&self) -> &Arc<SourceList> {
        &self.sources
    }

    /// The source `id`.
    #[must_use]
    pub fn source(&self, id: &str) -> Option<&Source> {
        self.sources.get(id)
    }

    /// The layers in drawing order, bottom first.
    #[must_use]
    pub fn layer_list(&self) -> &Arc<LayerList> {
        &self.layers
    }

    /// The layers, bottom first.
    pub fn layers(&self) -> impl DoubleEndedIterator<Item = &Layer> + ExactSizeIterator {
        self.layers.iter()
    }

    /// The place of the layer `id` in drawing order, bottom first.
    #[must_use]
    pub fn layer_index(&self, layer_id: &str) -> Option<usize> {
        self.layers.index_of(layer_id)
    }

    #[must_use]
    pub fn layer(&self, layer_id: &str) -> Option<&Layer> {
        self.layers.get(layer_id)
    }

    /// Makes `edit`. Fails with [`ErrorKind::NotFound`](crate::error::ErrorKind)
    /// for a layer the style lacks, with `AlreadyExists` for a layer id it
    /// has, and with `InvalidArgument` for a value that doesn't fit, and
    /// leaves the style as it was when it fails. An edit that changes
    /// nothing leaves every part's `Arc` as it was.
    pub fn apply(&mut self, edit: Edit) -> Result<(), Error> {
        match edit {
            Edit::AddLayer { layer, before } => self.add_layer_inner(layer, before.as_deref())?,
            Edit::RemoveLayer(id) => {
                if self.layers.get(&id).is_none() {
                    return Err(layer_not_found(&id));
                }
                Arc::make_mut(&mut self.layers).remove(&id);
            }
            Edit::MoveLayer { id, before } => self.move_layer_inner(&id, before.as_deref())?,
            Edit::SetLayer(layer) => {
                check_layer_source(&self.sources, &layer)?;
                let Some(index) = self.layers.index_of(layer.id()) else {
                    return Err(layer_not_found(layer.id()));
                };
                self.commit_layer_update(index, layer);
            }
            Edit::SetLayerProperty { layer, name, value } => {
                self.apply_layer_property(&layer, &name, &Convertible::from(&value))?;
            }
            Edit::SetLayerFilter { layer, filter } => {
                let (index, mut target) = self.layer_for_update(&layer)?;
                target.set_filter(&filter);
                self.commit_layer_update(index, target);
            }
            Edit::SetLayerZoomRange { layer, min, max } => {
                let (index, mut target) = self.layer_for_update(&layer)?;
                target.set_min_zoom(min);
                target.set_max_zoom(max);
                self.commit_layer_update(index, target);
            }
            Edit::SetLayerVisibility { layer, visibility } => {
                let (index, mut target) = self.layer_for_update(&layer)?;
                target.set_visibility(visibility);
                self.commit_layer_update(index, target);
            }
            Edit::SetLight(light) => self.set_light(light),
            Edit::SetSky(sky) => self.set_sky(sky),
            Edit::SetTerrain(terrain) => self.set_terrain(terrain)?,
            Edit::SetProjection(projection) => self.set_projection(projection),
            Edit::SetMember { name, value } => {
                self.apply_member(&name, &Convertible::from(&value))?;
            }
            Edit::SetTransition(transition) => self.transition = transition,
            Edit::SetHostTransitionSettings(settings) => self.host_transition_settings = settings,
            Edit::SetGlobalState { name, value } => self.set_global_state(&name, &value),
            Edit::SetGlobalStateDefaults(defaults) => self.set_global_state_defaults(defaults),
            Edit::AddImage(image) => {
                let images = Arc::make_mut(&mut self.images);
                let index = images.partition_point(|other| other.id < image.id);
                if images.get(index).is_some_and(|other| other.id == image.id) {
                    images[index] = image;
                } else {
                    images.insert(index, image);
                }
            }
            Edit::RemoveImage(id) => {
                let Some(index) = self.images.iter().position(|image| image.id == id) else {
                    crate::log_warn!(target: log_target::GENERAL, image_id = %id, "Image is not present in style, cannot remove");
                    return Ok(());
                };
                Arc::make_mut(&mut self.images).remove(index);
            }
            Edit::AddImages(images) => self.add_images(images),
            Edit::AddSource(source) => {
                if self.sources.get(source.id()).is_some() {
                    return Err(Error::already_exists(crate::error::diag!(
                        "source exists",
                        "source \"{}\" already exists",
                        source.id()
                    )));
                }
                for layer in self.layers.iter().filter(|layer| layer.source_id() == source.id()) {
                    check_source_feeds(&source, layer)?;
                }
                Arc::make_mut(&mut self.sources).set(source);
            }
            Edit::RemoveSource(id) => {
                if self.sources.get(&id).is_none() {
                    return Err(source_not_found(&id));
                }
                Arc::make_mut(&mut self.sources).remove(&id);
            }
            Edit::SetSourceDescription { id, instance, load, description } => {
                let Some(source) = self.sources.get(&id) else { return Ok(()) };
                if source.instance() != instance || source.data().load() != load {
                    return Ok(());
                }
                let source = source.with_description(description);
                Arc::make_mut(&mut self.sources).set(source);
            }
            Edit::SetSourceCommon { id, common } => {
                let source = self.sources.get(&id).ok_or_else(|| source_not_found(&id))?;
                if *source.common() != common {
                    let source = source.with_common(common);
                    Arc::make_mut(&mut self.sources).set(source);
                }
            }
            Edit::UpdateSource { id, update } => {
                let source = self.sources.get(&id).ok_or_else(|| source_not_found(&id))?;
                let instance = source.instance();
                if let Some(source) = update(source)? {
                    debug_assert!(source.id() == id && source.instance() == instance, "an update keeps its source");
                    Arc::make_mut(&mut self.sources).set(source);
                }
            }
        }
        Ok(())
    }

    /// Whether `other` is the same version as `self`: every part is the same
    /// `Arc`, and the transitions are equal. O(1): it walks nothing.
    #[must_use]
    pub fn is_same_version(&self, other: &Style) -> bool {
        fn same_option<T: ?Sized>(a: Option<&Arc<T>>, b: Option<&Arc<T>>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        }
        Arc::ptr_eq(&self.layers, &other.layers)
            && Arc::ptr_eq(&self.sources, &other.sources)
            && Arc::ptr_eq(&self.images, &other.images)
            && Arc::ptr_eq(&self.light, &other.light)
            && same_option(self.sky.as_ref(), other.sky.as_ref())
            && same_option(self.terrain.as_ref(), other.terrain.as_ref())
            && Arc::ptr_eq(&self.projection, &other.projection)
            && Arc::ptr_eq(&self.members, &other.members)
            && self.transition == other.transition
            && self.host_transition_settings == other.host_transition_settings
            && Arc::ptr_eq(&self.global_state, &other.global_state)
            && Arc::ptr_eq(&self.registry, &other.registry)
            && Arc::ptr_eq(&self.json, &other.json)
            && Arc::ptr_eq(&self.name, &other.name)
            && self.default_camera == other.default_camera
            && Arc::ptr_eq(&self.sprites, &other.sprites)
            && Arc::ptr_eq(&self.glyph_url, &other.glyph_url)
            && same_option(self.font_faces.as_ref(), other.font_faces.as_ref())
            && Arc::ptr_eq(&self.global_state_defaults, &other.global_state_defaults)
    }

    /// Returns the index and a copy of the layer `id` to mutate.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn layer_for_update(&self, id: &str) -> Result<(usize, Layer), Error> {
        let Some((index, layer)) = self.layers.get_full(id) else {
            return Err(layer_not_found(id));
        };
        Ok((index, layer.clone()))
    }

    /// Keeps `copy` at `index` if it changed the layer's style data, with its
    /// visibility re-evaluated.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn commit_layer_update(&mut self, index: usize, mut copy: Layer) {
        if self.layers.get_index(index).is_some_and(|layer| !Arc::ptr_eq(layer.style(), copy.style())) {
            copy.reevaluate_visibility(&self.global_state);
            Arc::make_mut(&mut self.layers).replace(index, copy);
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn insert_layer_checked(&mut self, mut layer: Layer, before: Option<&str>) {
        // The global state is not available while the layer itself is parsed.
        layer.reevaluate_visibility(&self.global_state);
        let inserted = Arc::make_mut(&mut self.layers).insert_before(layer, before);
        debug_assert!(inserted.is_ok());
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn add_layer_inner(&mut self, layer: Layer, before: Option<&str>) -> Result<(), Error> {
        check_layer_source(&self.sources, &layer)?;
        if self.layers.get(layer.id()).is_some() {
            return Err(Error::already_exists(crate::error::diag!(
                "layer exists",
                "Layer {} already exists",
                layer.id()
            )));
        }
        self.insert_layer_checked(layer, before);
        Ok(())
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn move_layer_inner(&mut self, id: &str, before: Option<&str>) -> Result<(), Error> {
        if self.layers.get(id).is_none() {
            return Err(layer_not_found(id));
        }
        if before == Some(id) {
            return Ok(());
        }
        Arc::make_mut(&mut self.layers).move_before(id, before);
        Ok(())
    }

    pub(crate) fn set_light(&mut self, light: Light) {
        self.light = Arc::new(light);
    }

    pub(crate) fn set_sky(&mut self, sky: Option<Sky>) {
        self.sky = sky.map(Arc::new);
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn set_terrain(&mut self, terrain: Option<Terrain>) -> Result<(), Error> {
        if let Some(terrain) = &terrain {
            check_terrain(&self.sources, terrain)?;
        }
        if self.terrain.as_deref() != terrain.as_ref() {
            self.terrain = terrain.map(Arc::new);
        }
        Ok(())
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn set_projection(&mut self, projection: Projection) {
        self.projection = Arc::new(projection);
        self.capture_projection_global_state(None);
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn set_global_state_defaults(&mut self, defaults: GlobalStateMap) {
        self.global_state_defaults = Arc::new(defaults);
        self.global_state = Arc::clone(&self.global_state_defaults);
        self.reevaluate_layer_visibilities();
        self.capture_projection_global_state(None);
    }

    /// Sets a global state property. A null value resets the property to the
    /// default that the style's root `state` gives (or null).
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn set_global_state(&mut self, property: &str, value: &Value) {
        let mut new_value = value;
        if matches!(value, Value::Null)
            && let Some(default) = self.global_state_defaults.get(property)
        {
            new_value = default;
        }
        if self.global_state.get(property).is_some_and(|current| state_values_equal(current, new_value)) {
            return;
        }
        Arc::make_mut(&mut self.global_state).insert(property.to_owned(), new_value.clone());
        self.reevaluate_layer_visibilities();
        self.capture_projection_global_state(Some(property));
    }

    /// Gives the projection the current global state if it reads the
    /// property `changed` (any property when `None`), as a new `Arc` so the
    /// map shares it with the transform again.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn capture_projection_global_state(&mut self, changed: Option<&str>) {
        if self.projection.reads_global_state(changed) {
            Arc::make_mut(&mut self.projection).capture_global_state(&self.global_state);
        }
    }

    /// Re-evaluates the visibility expressions of all layers against the
    /// current global state.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn reevaluate_layer_visibilities(&mut self) {
        let mut changed = Vec::new();
        for (index, layer) in self.layers.iter().enumerate() {
            let mut copy = layer.clone();
            copy.reevaluate_visibility(&self.global_state);
            if !Arc::ptr_eq(layer.style(), copy.style()) {
                changed.push((index, copy));
            }
        }
        if changed.is_empty() {
            return;
        }
        let layers = Arc::make_mut(&mut self.layers);
        for (index, layer) in changed {
            layers.replace(index, layer);
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn apply_layer_property(
        &mut self,
        layer: &str,
        name: &str,
        value: &Convertible<'_>,
    ) -> Result<(), Error> {
        let (index, mut target) = self.layer_for_update(layer)?;
        set_layer_property(&self.registry, &mut target, name, value)?;
        check_layer_source(&self.sources, &target)?;
        self.commit_layer_update(index, target);
        Ok(())
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn apply_member(&mut self, name: &str, value: &Convertible<'_>) -> Result<(), Error> {
        let value = self
            .registry
            .member_value(Place::Root, name, value)
            .map_err(|error| Error::invalid_argument(error.message))?;
        if self.members.json(name) != value.as_ref().map(|(json, _)| json) {
            Arc::make_mut(&mut self.members).set(name, value);
        }
        Ok(())
    }

    /// Adds a sprite's images, each replacing the image with its id.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn add_images(&mut self, images: Vec<Arc<image::StyleImage>>) {
        let mut new_images = (*self.images).clone();
        let mut remaining = Vec::new();
        for image in images {
            let first = new_images.partition_point(|a| a.id < image.id);
            if first < new_images.len() && image.id == new_images[first].id {
                new_images[first] = image;
            } else {
                remaining.push(image);
            }
        }
        new_images.extend(remaining);
        sort::sort_by(&mut new_images, |a, b| a.id.cmp(&b.id));
        self.images = Arc::new(new_images);
    }
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn source_not_found(id: &str) -> Error {
    let _ = id;
    Error::not_found(crate::error::diag!("not found", "source \"{id}\" does not exist"))
}

/// Sets the property `name` of `layer` to the style JSON `value`: a layer
/// type's property or transition, `filter`, `minzoom`, `maxzoom`, `source`
/// or `source-layer`, where null resets the ones with a default, or an
/// extension member, which null unsets.
fn set_layer_property(
    registry: &StyleRegistry,
    layer: &mut Layer,
    name: &str,
    value: &Convertible<'_>,
) -> Result<(), Error> {
    let type_info = layer.info();
    #[cfg(not(target_family = "wasm"))]
    let id = layer.id().to_owned();
    if is_extension_member(name) {
        let value = registry.member_value(Place::Layer, name, value).map_err(|error| {
            let _ = &error;
            Error::invalid_argument(crate::error::diag!("invalid layer", "layer \"{id}\": {}", error.message))
        })?;
        layer.set_member(name, value);
        return Ok(());
    }
    if (name == "source" || name == "source-layer") && type_info.source == SourceKind::None {
        // A layer that takes no source would ignore the value.
        return Err(Error::invalid_argument(crate::error::diag!(
            "invalid property",
            "{} layer \"{id}\" does not take a {name}",
            type_info.name
        )));
    }
    let is_null = value.is_undefined();
    match name {
        "filter" if is_null => layer.set_filter(&Filter::default()),
        "minzoom" if is_null => layer.set_min_zoom(f64::NEG_INFINITY),
        "maxzoom" if is_null => layer.set_max_zoom(f64::INFINITY),
        _ => {
            if let Some(error) = layer.set_property(name, value, None) {
                let _ = &error;
                return Err(Error::invalid_argument(crate::error::diag!(
                    "invalid property",
                    "property \"{name}\" of layer \"{id}\": {}",
                    error.message
                )));
            }
        }
    }
    Ok(())
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn layer_not_found(id: &str) -> Error {
    let _ = id;
    Error::not_found(crate::error::diag!("layer not found", "layer \"{id}\" does not exist"))
}

/// Fails when `layer`'s source is in `sources` and doesn't feed layers of
/// the layer's type.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn check_layer_source(sources: &SourceList, layer: &Layer) -> Result<(), Error> {
    match sources.get(layer.source_id()) {
        Some(source) => check_source_feeds(source, layer),
        None => Ok(()),
    }
}

/// Fails when `layer` takes a source and `source` doesn't feed layers of its
/// type.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn check_source_feeds(source: &Source, layer: &Layer) -> Result<(), Error> {
    let kind = layer.info().source;
    if !matches!(kind, SourceKind::None | SourceKind::Any) && source.info().layer_kind != kind {
        let message = crate::error::diag!(
            "incompatible source",
            "Layer '{}' is not compatible with source '{}'",
            layer.id(),
            source.id()
        );
        return Err(Error::invalid_argument(message));
    }
    Ok(())
}

/// Fails when `terrain`'s exaggeration isn't a finite number of at least 0, or
/// its source is in `sources` and isn't a `raster-dem` source. A source the
/// style lacks passes: the terrain waits for a source with that id.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn check_terrain(sources: &SourceList, terrain: &Terrain) -> Result<(), Error> {
    if !(terrain.exaggeration >= 0.0 && terrain.exaggeration.is_finite()) {
        return Err(Error::invalid_argument(crate::error::diag_str!(
            "invalid terrain",
            "Terrain exaggeration must be a finite number of at least 0"
        )));
    }
    if let Some(source) = sources.get(&terrain.source)
        && source.info().layer_kind != SourceKind::RasterDem
    {
        let message =
            crate::error::diag!("invalid terrain", "Terrain source '{}' is not a raster-dem source", terrain.source);
        return Err(Error::invalid_argument(message));
    }
    Ok(())
}

/// Equality on state values that, unlike the exact-type variant equality,
/// treats numerically equal numbers of different arithmetic types as equal
/// (e.g. a style default parsed as an integer vs. a runtime-set double).
fn state_values_equal(a: &Value, b: &Value) -> bool {
    fn to_double(v: &Value) -> Option<f64> {
        match v {
            Value::Uint(u) => Some(*u as f64),
            Value::Int(i) => Some(*i as f64),
            Value::Double(d) => Some(*d),
            _ => None,
        }
    }
    if let Some(a) = to_double(a) {
        return match to_double(b) {
            Some(b) => a == b,
            None => false,
        };
    }
    match (a, b) {
        (Value::Array(array_a), Value::Array(array_b)) => {
            array_a.len() == array_b.len() && array_a.iter().zip(array_b.iter()).all(|(x, y)| state_values_equal(x, y))
        }
        (Value::Object(object_a), Value::Object(object_b)) => {
            if object_a.len() != object_b.len() {
                return false;
            }
            object_a.iter().all(|(key, value)| match object_b.get(key) {
                Some(other) => state_values_equal(value, other),
                None => false,
            })
        }
        _ => a == b,
    }
}
