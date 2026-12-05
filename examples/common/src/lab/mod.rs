//! Schema-driven Showcase & Tools core shared by the web (React/Tailwind/Radix)
//! and desktop (`egui`) apps.
//!
//! Each showcase implements [`Probe`] and declares its controls through a small
//! set of generic [`ControlKind`] primitives. Hosts render [`LabSnapshot`]
//! generically and forward user actions back into [`Lab`].

pub mod probes;

use std::fmt::Write as _;

use geo_types::Geometry;
use mln_debug_overlays::{COLLISION_BOXES_LAYER_TYPE, TILE_BOUNDARIES_LAYER_TYPE, TILE_DEBUG_COLOR_EXPRESSION};
use mln_engine::camera::{CameraUpdate, CameraUpdateMode};
use mln_engine::geo::{EdgeInsets, ScreenCoordinate};
use mln_engine::gestures::{GestureAnchor, GestureOptions};
use mln_engine::map::CameraChange;
use mln_engine::tile::feature::Feature;
use mln_runtime::{FeatureState, FeatureStateSelector, Map};
use mln_style::Edit;
use mln_style::error::Error;
use mln_style::feature::{Identifier, Value};
use mln_style::geo::{LatLng, LatLngBounds};
use mln_style::image::StyleImage;
use serde::{Deserialize, Serialize};

/// Layer ID used by the global `org.maplibre.collision-boxes` tool overlay.
const TOOL_COLLISION_BOXES_ID: &str = "lab-tool-collision-boxes";
/// Layer ID prefix used by the global `org.maplibre.tile-boundaries` tool overlay.
const TOOL_TILE_BOUNDARIES_PREFIX: &str = "lab-tool-tile-boundaries-";
/// Source + layer IDs used by the faint tile-color tint bundled with Tile grid.
const TOOL_TILE_TINT_SOURCE: &str = "lab-tool-tile-tint-source";
const TOOL_TILE_TINT_LAYER: &str = "lab-tool-tile-tint-layer";

/// Live camera state mirrored from the host so camera sliders and scale stats
/// stay synchronized with user drags, tilts, and zooms.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveCamera {
    pub latitude: f64,
    pub longitude: f64,
    pub zoom: f64,
    pub pitch: f64,
    pub bearing: f64,
    pub roll: f64,
    pub fov: f64,
    pub padding: f64,
}

impl Default for LiveCamera {
    fn default() -> Self {
        Self { latitude: 0.0, longitude: 0.0, zoom: 2.0, pitch: 0.0, bearing: 0.0, roll: 0.0, fov: 36.87, padding: 0.0 }
    }
}

/// Capabilities that vary across hosts (e.g. native desktop vs browser Wasm).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostCapabilities {
    /// True when the host supports network throttling and an ambient SQLite cache.
    pub network_and_cache: bool,
}

/// Host-owned state mirrored into the Lab so controls stay in sync with URL
/// parameters, CLI flags, and gestures.
#[derive(Clone, Debug, PartialEq)]
pub struct HostState {
    pub projection: String,
    pub free_bearing: bool,
    pub network: String,
    pub cache_disabled: bool,
    pub camera: LiveCamera,
}

impl Default for HostState {
    fn default() -> Self {
        Self {
            projection: "style".to_owned(),
            free_bearing: false,
            network: "online".to_owned(),
            cache_disabled: false,
            camera: LiveCamera::default(),
        }
    }
}

/// Static metadata describing one Showcase.
#[derive(Clone, Copy, Debug)]
pub struct ProbeMeta {
    pub id: &'static str,
    pub title: &'static str,
    /// Lucide icon name (e.g. `"clock"`, `"sparkles"`, `"compass"`).
    pub icon: &'static str,
    /// Plain-English one-line description (<= 70 characters, zero jargon).
    pub description: &'static str,
    /// When true, tapping the map forwards [`TapEvent`] to this showcase even
    /// if global Tap inspect is off.
    pub needs_tap: bool,
    /// When true, this showcase loads its own style document; leaving it
    /// restores the user's selected catalog style.
    pub owns_style: bool,
}

/// One segment in a [`ControlKind::Segmented`] control.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentOption {
    pub value: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

impl SegmentOption {
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self { value: value.into(), label: label.into(), icon: None }
    }

    #[must_use]
    pub fn with_icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

/// Visual layout hint for [`ControlKind::Segmented`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SegmentStyle {
    #[default]
    Pills,
    Compact,
}

/// Camera property bound to a live-synced slider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CameraField {
    Pitch,
    Bearing,
    Roll,
    Fov,
    Padding,
}

/// One destination row in a [`ControlKind::Places`] list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaceItem {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
}

impl PlaceItem {
    #[must_use]
    pub fn new(id: impl Into<String>, name: impl Into<String>, subtitle: impl Into<String>) -> Self {
        Self { id: id.into(), name: name.into(), subtitle: Some(subtitle.into()) }
    }
}

/// The fixed widget vocabulary every showcase renders through.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ControlKind {
    Segmented {
        value: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        values: Vec<String>,
        options: Vec<SegmentOption>,
        #[serde(default)]
        multi: bool,
        #[serde(default)]
        style: SegmentStyle,
    },
    Slider {
        value: f64,
        min: f64,
        max: f64,
        step: f64,
        #[serde(default)]
        unit: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        display: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        live: Option<CameraField>,
    },
    Switch {
        value: bool,
    },
    Swatches {
        value: String,
        presets: Vec<String>,
    },
    Search {
        value: String,
        #[serde(default)]
        placeholder: String,
    },
    Places {
        items: Vec<PlaceItem>,
        #[serde(skip_serializing_if = "Option::is_none")]
        active: Option<String>,
    },
    Play {
        playing: bool,
        play_label: String,
        pause_label: String,
    },
    Stat {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        clear_id: Option<String>,
    },
}

/// One control row in a showcase's sheet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Control {
    pub id: String,
    pub label: String,
    #[serde(flatten)]
    pub kind: ControlKind,
}

impl Control {
    #[must_use]
    pub fn segmented(id: &str, label: &str, value: impl Into<String>, options: Vec<SegmentOption>) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            kind: ControlKind::Segmented {
                value: value.into(),
                values: Vec::new(),
                options,
                multi: false,
                style: SegmentStyle::Pills,
            },
        }
    }

    #[must_use]
    pub fn segmented_compact(id: &str, label: &str, value: impl Into<String>, options: Vec<SegmentOption>) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            kind: ControlKind::Segmented {
                value: value.into(),
                values: Vec::new(),
                options,
                multi: false,
                style: SegmentStyle::Compact,
            },
        }
    }

    #[must_use]
    pub fn segmented_multi(id: &str, label: &str, values: Vec<String>, options: Vec<SegmentOption>) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            kind: ControlKind::Segmented {
                value: String::new(),
                values,
                options,
                multi: true,
                style: SegmentStyle::Pills,
            },
        }
    }

    #[must_use]
    pub fn slider(id: &str, label: &str, value: f64, min: f64, max: f64, step: f64, unit: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            kind: ControlKind::Slider { value, min, max, step, unit: unit.to_owned(), display: None, live: None },
        }
    }

    #[must_use]
    pub fn with_live(mut self, field: CameraField) -> Self {
        if let ControlKind::Slider { live, .. } = &mut self.kind {
            *live = Some(field);
        }
        self
    }

    #[must_use]
    pub fn slider_display(
        id: &str,
        label: &str,
        value: f64,
        min: f64,
        max: f64,
        step: f64,
        display: impl Into<String>,
    ) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            kind: ControlKind::Slider {
                value,
                min,
                max,
                step,
                unit: String::new(),
                display: Some(display.into()),
                live: None,
            },
        }
    }

    #[must_use]
    pub fn switch(id: &str, label: &str, value: bool) -> Self {
        Self { id: id.to_owned(), label: label.to_owned(), kind: ControlKind::Switch { value } }
    }

    #[must_use]
    pub fn swatches(id: &str, label: &str, value: impl Into<String>, presets: &[&str]) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            kind: ControlKind::Swatches {
                value: value.into(),
                presets: presets.iter().map(|s| (*s).to_owned()).collect(),
            },
        }
    }

    #[must_use]
    pub fn search(id: &str, label: &str, value: impl Into<String>, placeholder: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            kind: ControlKind::Search { value: value.into(), placeholder: placeholder.to_owned() },
        }
    }

    #[must_use]
    pub fn places(id: &str, label: &str, items: Vec<PlaceItem>, active: Option<String>) -> Self {
        Self { id: id.to_owned(), label: label.to_owned(), kind: ControlKind::Places { items, active } }
    }

    #[must_use]
    pub fn play(id: &str, play_label: &str, pause_label: &str, playing: bool) -> Self {
        Self {
            id: id.to_owned(),
            label: String::new(),
            kind: ControlKind::Play { playing, play_label: play_label.to_owned(), pause_label: pause_label.to_owned() },
        }
    }

    #[must_use]
    pub fn stat(id: &str, text: impl Into<String>) -> Self {
        Self { id: id.to_owned(), label: String::new(), kind: ControlKind::Stat { text: text.into(), clear_id: None } }
    }

    #[must_use]
    pub fn stat_clearable(id: &str, text: impl Into<String>, clear_id: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: String::new(),
            kind: ControlKind::Stat { text: text.into(), clear_id: Some(clear_id.to_owned()) },
        }
    }
}

/// User interaction value sent from a host back to [`Lab::set_control`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
pub enum ControlValue {
    Bool(bool),
    Number(f64),
    String(String),
    Trigger,
}

/// Developer overlay toggles in the top-right Tools popover.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolState {
    /// Draws tile borders (`org.maplibre.tile-boundaries`) and a faint tile tint.
    pub tile_grid: bool,
    /// Draws symbol placement collision boxes (`org.maplibre.collision-boxes`).
    pub label_boxes: bool,
    /// Tap anywhere on the map to inspect rendered features in an anchored popup.
    pub inspect: bool,
}

/// Anchored map popup displayed for Tap Inspect or showcase feature taps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapPopup {
    pub screen_x: f64,
    pub screen_y: f64,
    pub title: String,
    pub subtitle: String,
    pub rows: Vec<(String, String)>,
}

/// Summary row for the showcase gallery.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeListItem {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub description: String,
}

/// Full UI state for the currently active showcase.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActiveProbeSnapshot {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub description: String,
    pub controls: Vec<Control>,
    pub needs_tap: bool,
    pub owns_style: bool,
}

/// Complete serializable snapshot of the Showcase & Tools UI state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LabSnapshot {
    pub showcases: Vec<ProbeListItem>,
    pub active: Option<ActiveProbeSnapshot>,
    pub tools: ToolState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub popup: Option<MapPopup>,
}

/// A single tap on the map canvas, in logical pixels and (when projectable)
/// geographic coordinates.
#[derive(Clone, Copy, Debug)]
pub struct TapEvent {
    pub screen: ScreenCoordinate,
    pub lng_lat: Option<LatLng>,
}

/// Summarized feature returned by `RenderSession::query_rendered_features`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryHit {
    pub layer: String,
    pub id: Option<String>,
    pub geometry: &'static str,
    pub properties: Vec<(String, String)>,
}

impl QueryHit {
    #[must_use]
    pub fn from_feature(feature: &Feature) -> Self {
        let id = match &feature.id {
            Identifier::Null => None,
            Identifier::Uint(v) => Some(v.to_string()),
            Identifier::Int(v) => Some(v.to_string()),
            Identifier::Double(v) => Some(format!("{v}")),
            Identifier::String(s) => Some(s.clone()),
        };
        let geometry = match &feature.geometry {
            Some(Geometry::Point(_)) => "Point",
            Some(Geometry::MultiPoint(_)) => "MultiPoint",
            Some(Geometry::LineString(_) | Geometry::Line(_)) => "Line",
            Some(Geometry::MultiLineString(_)) => "MultiLine",
            Some(Geometry::Polygon(_)) => "Polygon",
            Some(Geometry::MultiPolygon(_)) => "MultiPolygon",
            Some(Geometry::GeometryCollection(_)) => "Collection",
            Some(Geometry::Rect(_)) => "Rect",
            Some(Geometry::Triangle(_)) => "Triangle",
            None => "Feature",
        };
        let mut properties: Vec<(String, String)> =
            feature.properties.iter().take(10).map(|(k, v)| (k.clone(), format_value(v))).collect();
        properties.sort_by(|a, b| a.0.cmp(&b.0));
        Self { layer: feature.layer.clone(), id, geometry, properties }
    }

    #[must_use]
    pub fn prop(&self, key: &str) -> Option<&str> {
        self.properties.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

fn format_value(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Uint(u) => u.to_string(),
        Value::Double(d) => format!("{d:.4}").trim_end_matches('0').trim_end_matches('.').to_owned(),
        Value::String(s) => s.clone(),
        Value::Array(items) => format!("{} items", items.len()),
        Value::Object(map) => format!("{} fields", map.len()),
    }
}

/// Builds a structured [`MapPopup`] from generic rendered-feature query hits.
#[must_use]
pub fn popup_from_hits(tap: TapEvent, hits: &[QueryHit]) -> MapPopup {
    if let Some(first) = hits.first() {
        let title = first.prop("name").or_else(|| first.prop("name:en")).or_else(|| first.prop("title")).map_or_else(
            || if first.layer.is_empty() { first.geometry.to_owned() } else { first.layer.clone() },
            str::to_owned,
        );
        let mut subtitle = if first.layer.is_empty() {
            first.geometry.to_owned()
        } else {
            format!("{} in {}", first.geometry, first.layer)
        };
        if hits.len() > 1 {
            let _ = write!(subtitle, " (+{} more)", hits.len() - 1);
        }
        let mut rows: Vec<(String, String)> =
            first.properties.iter().filter(|(k, _)| k != "name").take(6).cloned().collect();
        if let Some(pos) = tap.lng_lat {
            rows.push(("Location".to_owned(), format!("{:.5}, {:.5}", pos.latitude(), pos.longitude())));
        }
        MapPopup { screen_x: tap.screen.x, screen_y: tap.screen.y, title, subtitle, rows }
    } else {
        let rows = tap
            .lng_lat
            .map(|pos| vec![("Location".to_owned(), format!("{:.5}, {:.5}", pos.latitude(), pos.longitude()))])
            .unwrap_or_default();
        MapPopup {
            screen_x: tap.screen.x,
            screen_y: tap.screen.y,
            title: "No feature here".to_owned(),
            subtitle: "Try tapping a label, road, or marker".to_owned(),
            rows,
        }
    }
}

/// Host-level side effects emitted by [`Lab`] methods.
#[derive(Clone, Debug)]
pub enum LabEffect {
    /// Load a showcase-owned standalone style JSON.
    LoadStyleJson { json: String, dark: bool },
    /// Load a named style from `examples/styles.json` (e.g. `"liberty-3d"`).
    LoadCatalogStyle(&'static str),
    /// Restore the user's selected catalog style after leaving a style-owning showcase.
    RestoreCatalogStyle,
    /// Move the map camera through the host (updates gestures, hash, compare).
    Camera(Box<CameraUpdate>),
    /// Fit camera to geographic bounds with padding, motion mode, and optional animation duration.
    FitBounds { bounds: LatLngBounds, padding: EdgeInsets, mode: CameraUpdateMode, duration_ms: Option<u64> },
    /// Override the map projection (`None` reverts to the style's own).
    SetProjection(Option<String>),
    /// Toggle globe free bearing.
    SetFreeBearing(bool),
    /// Toggle center-anchored zoom/rotation gestures (used while following a live puck).
    SetCenterAnchoredZoom(bool),
    /// Sync `OpeningHoursClock` across map + tile workers and invalidate `org.maplibre.is-open-now`.
    SyncOpeningHoursClock(i64),
    /// Run `RenderSession::query_rendered_features` and feed results back to [`Lab::on_query_result`].
    QueryRenderedFeatures { screen: ScreenCoordinate, layers: Option<Vec<String>> },
}

/// Context passed into [`Probe`] hooks to mutate the live map and queue [`LabEffect`]s.
pub struct ProbeCx<'a> {
    map: &'a Map,
    host: &'a HostState,
    effects: &'a mut Vec<LabEffect>,
    popup: &'a mut Option<MapPopup>,
}

impl ProbeCx<'_> {
    #[must_use]
    pub fn map(&self) -> &Map {
        self.map
    }

    #[must_use]
    pub fn host(&self) -> &HostState {
        self.host
    }

    pub fn emit(&mut self, effect: LabEffect) {
        self.effects.push(effect);
    }

    pub fn camera(&mut self, update: CameraUpdate) {
        self.effects.push(LabEffect::Camera(Box::new(update)));
    }

    pub fn set_popup(&mut self, popup: Option<MapPopup>) {
        *self.popup = popup;
    }

    pub fn add_source_json(&self, id: &str, json: &str) {
        log_sent(self.map.add_style_source_json(id, json));
    }

    pub fn remove_source(&self, id: &str) {
        log_sent(self.map.remove_style_source(id));
    }

    pub fn add_layer_json(&self, json: &str, before: Option<&str>) {
        log_sent(self.map.add_style_layer_json(json, before.map(str::to_owned)));
    }

    pub fn remove_layer(&self, id: &str) {
        log_sent(self.map.remove_style_layer(id));
    }

    pub fn set_layer_property(&self, layer_id: &str, property: &str, value_json: &str) {
        log_sent(self.map.set_style_layer_property(layer_id, property, value_json));
    }

    pub fn set_geojson(&self, source_id: &str, geojson: &str) {
        log_sent(self.map.set_geojson_source_data(source_id, geojson));
    }

    pub fn set_feature_state(&self, selector: &FeatureStateSelector, state: FeatureState) {
        log_sent(self.map.set_feature_state(selector, state));
    }

    pub fn remove_feature_state(&self, selector: &FeatureStateSelector) {
        log_sent(self.map.remove_feature_state(selector));
    }

    pub fn set_style_image(&self, image: StyleImage) {
        log_sent(self.map.set_style_image(image));
    }

    pub fn remove_style_image(&self, id: &str) {
        log_sent(self.map.remove_style_image(id));
    }

    pub fn set_global_state(&self, key: &str, value_json: &str) {
        log_sent(self.map.set_global_state_property(key, value_json));
    }
}

fn log_sent<T: Send + 'static>(result: Result<mln_runtime::Completion<T>, Error>) {
    match result {
        Ok(completion) => completion.on_complete(|outcome| {
            if let Err(err) = outcome {
                tracing::debug!(error = %err.message, "lab map command returned error");
            }
        }),
        Err(err) => tracing::debug!(error = %err.message, "lab map command refused"),
    }
}

/// A single self-contained interactive showcase.
pub trait Probe: Send {
    fn meta(&self) -> ProbeMeta;
    fn controls(&self, host: &HostState) -> Vec<Control>;

    /// Called when the showcase becomes active.
    fn activate(&mut self, cx: &mut ProbeCx<'_>);

    /// Called whenever a style finishes loading while this showcase is active.
    fn on_style_loaded(&mut self, _cx: &mut ProbeCx<'_>) {}

    /// Called when the user changes one of this showcase's controls.
    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>);

    /// Called when the user taps the map and `meta().needs_tap` is true.
    fn on_tap(&mut self, _tap: TapEvent, _cx: &mut ProbeCx<'_>) {}

    /// Called when a `QueryRenderedFeatures` effect initiated by this showcase finishes.
    fn on_query_result(&mut self, _tap: TapEvent, _hits: &[QueryHit], _cx: &mut ProbeCx<'_>) {}

    /// Returns true while this showcase wants periodic [`tick`](Self::tick) calls.
    fn needs_tick(&self) -> bool {
        false
    }

    /// Periodic update for animated showcases. Returns `true` if UI controls changed.
    fn tick(&mut self, _dt_ms: f64, _cx: &mut ProbeCx<'_>) -> bool {
        false
    }

    /// Called when the map reports a camera change (e.g. a user pan gesture).
    /// Returns `true` if UI controls changed.
    fn on_camera_change(&mut self, _change: CameraChange, _cx: &mut ProbeCx<'_>) -> bool {
        false
    }

    /// Called when switching away from this showcase.
    fn deactivate(&mut self, _cx: &mut ProbeCx<'_>) {}
}

/// Top-level Showcase & Tools controller owned by both web and desktop hosts.
pub struct Lab {
    probes: Vec<Box<dyn Probe>>,
    active: Option<usize>,
    tools: ToolState,
    host: HostState,
    popup: Option<MapPopup>,
    last_tap: Option<TapEvent>,
    /// Camera update deferred until a restored catalog style finishes loading
    /// (e.g. leaving a custom planar projection for Mercator).
    pending_camera: Option<Box<CameraUpdate>>,
    /// Incremented whenever UI-visible state changes so hosts can diff cheaply.
    revision: u64,
}

impl Lab {
    #[must_use]
    pub fn new(_capabilities: HostCapabilities) -> Self {
        Self {
            probes: probes::all_probes(),
            active: None,
            tools: ToolState::default(),
            host: HostState::default(),
            popup: None,
            last_tap: None,
            pending_camera: None,
            revision: 1,
        }
    }

    /// Monotonically increasing revision bumped on every UI-visible state change.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// ID of the active showcase, if any.
    #[must_use]
    pub fn active_probe_id(&self) -> Option<&'static str> {
        self.active.and_then(|idx| self.probes.get(idx)).map(|p| p.meta().id)
    }

    /// Whether the active showcase owns the style document (vs patching the catalog style).
    #[must_use]
    pub fn active_owns_style(&self) -> bool {
        self.active.and_then(|idx| self.probes.get(idx)).is_some_and(|p| p.meta().owns_style)
    }

    /// Whether any showcase wants periodic `tick()` calls right now.
    #[must_use]
    pub fn needs_tick(&self) -> bool {
        self.active.and_then(|idx| self.probes.get(idx)).is_some_and(|p| p.needs_tick())
    }

    /// Updates host-mirrored state (projection, free bearing, network, cache).
    pub fn set_host_state(&mut self, host: HostState) {
        let camera = self.host.camera;
        let next = HostState { camera, ..host };
        if self.host != next {
            self.host = next;
            self.revision += 1;
        }
    }

    /// Updates the live camera without bumping snapshot revision on every drag
    /// frame; bumps revision only when the active showcase shows a zoom-derived
    /// stat that visibly changed.
    pub fn set_live_camera(&mut self, camera: LiveCamera) {
        let prev_zoom_tenth = (self.host.camera.zoom * 10.0).round() as i32;
        let next_zoom_tenth = (camera.zoom * 10.0).round() as i32;
        let prev_lat_deg = self.host.camera.latitude.round() as i32;
        let next_lat_deg = camera.latitude.round() as i32;
        self.host.camera = camera;
        if (prev_zoom_tenth != next_zoom_tenth || prev_lat_deg != next_lat_deg)
            && self.active_probe_id() == Some("true-width")
        {
            self.revision += 1;
        }
    }

    /// Dismisses the anchored map popup.
    pub fn clear_popup(&mut self) {
        if self.popup.take().is_some() {
            self.revision += 1;
        }
    }

    /// Returns a snapshot of the Showcase & Tools UI for rendering or JSON serialization.
    #[must_use]
    pub fn snapshot(&self) -> LabSnapshot {
        let showcases = self
            .probes
            .iter()
            .map(|probe| {
                let meta = probe.meta();
                ProbeListItem {
                    id: meta.id.to_owned(),
                    title: meta.title.to_owned(),
                    icon: meta.icon.to_owned(),
                    description: meta.description.to_owned(),
                }
            })
            .collect();
        let active = self.active.and_then(|idx| self.probes.get(idx)).map(|probe| {
            let meta = probe.meta();
            ActiveProbeSnapshot {
                id: meta.id.to_owned(),
                title: meta.title.to_owned(),
                icon: meta.icon.to_owned(),
                description: meta.description.to_owned(),
                controls: probe.controls(&self.host),
                needs_tap: meta.needs_tap,
                owns_style: meta.owns_style,
            }
        });
        LabSnapshot { showcases, active, tools: self.tools, popup: self.popup.clone() }
    }

    /// Activates the showcase with `id`, or stops the active showcase for `None`.
    pub fn select_probe(&mut self, id: Option<&str>, map: &Map) -> Vec<LabEffect> {
        let next = id.and_then(|target| self.probes.iter().position(|p| p.meta().id == target));
        if next == self.active {
            return Vec::new();
        }
        let mut effects = Vec::new();
        let prev_owned_style = self.active_owns_style();
        self.popup = None;
        self.pending_camera = None;
        let mut deactivate_effects = Vec::new();
        if let Some(prev) = self.active.take()
            && let Some(probe) = self.probes.get_mut(prev)
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut deactivate_effects, popup: &mut self.popup };
            probe.deactivate(&mut cx);
        }

        self.active = next;
        let next_owns_style = self.active_owns_style();
        if prev_owned_style && !next_owns_style {
            // Defer deactivate camera jumps until the catalog style's projection
            // replaces the outgoing showcase's custom projection (e.g. planar).
            for effect in deactivate_effects {
                if let LabEffect::Camera(update) = effect {
                    if self.active.is_none() {
                        self.pending_camera = Some(update);
                    }
                } else {
                    effects.push(effect);
                }
            }
            effects.push(LabEffect::RestoreCatalogStyle);
        } else {
            effects.extend(deactivate_effects);
        }

        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects, popup: &mut self.popup };
            probe.activate(&mut cx);
        }

        self.revision += 1;
        effects
    }

    /// Forwards a control change to the active showcase.
    pub fn set_control(&mut self, id: &str, value: ControlValue, map: &Map) -> Vec<LabEffect> {
        let mut effects = Vec::new();
        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects, popup: &mut self.popup };
            probe.on_control(id, value, &mut cx);
            self.revision += 1;
        }
        effects
    }

    /// Toggles one of the developer tools (`tile-grid`, `label-boxes`, `inspect`).
    pub fn set_tool(&mut self, id: &str, on: bool, map: &Map) -> Vec<LabEffect> {
        let changed = match id {
            "tile-grid" if self.tools.tile_grid != on => {
                self.tools.tile_grid = on;
                true
            }
            "label-boxes" if self.tools.label_boxes != on => {
                self.tools.label_boxes = on;
                true
            }
            "inspect" if self.tools.inspect != on => {
                self.tools.inspect = on;
                if !on {
                    self.popup = None;
                }
                true
            }
            _ => false,
        };
        if changed {
            apply_tool_overlays(map, self.tools);
            self.revision += 1;
        }
        Vec::new()
    }

    /// Must be called whenever a style finishes loading (`MapEvent::StyleLoaded`).
    pub fn on_style_loaded(&mut self, map: &Map) -> Vec<LabEffect> {
        let mut effects = Vec::new();
        if let Some(update) = self.pending_camera.take() {
            effects.push(LabEffect::Camera(update));
        }
        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects, popup: &mut self.popup };
            probe.on_style_loaded(&mut cx);
        }
        apply_tool_overlays(map, self.tools);
        effects
    }

    /// Must be called when the user single-taps the map canvas.
    pub fn on_tap(&mut self, tap: TapEvent, map: &Map) -> Vec<LabEffect> {
        let mut effects = Vec::new();
        self.last_tap = Some(tap);
        let mut handled_by_probe = false;
        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
            && probe.meta().needs_tap
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects, popup: &mut self.popup };
            probe.on_tap(tap, &mut cx);
            handled_by_probe = true;
            self.revision += 1;
        }
        if self.tools.inspect {
            effects.push(LabEffect::QueryRenderedFeatures { screen: tap.screen, layers: None });
        } else if !handled_by_probe && self.popup.take().is_some() {
            self.revision += 1;
        }
        effects
    }

    /// Delivers the result of a [`LabEffect::QueryRenderedFeatures`] back into the Lab.
    pub fn on_query_result(&mut self, screen: ScreenCoordinate, hits: &[QueryHit], map: &Map) -> Vec<LabEffect> {
        let tap = self.last_tap.filter(|t| t.screen == screen).unwrap_or(TapEvent { screen, lng_lat: None });
        let mut effects = Vec::new();
        let mut probe_set_popup = false;
        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
            && probe.meta().needs_tap
        {
            let before = self.popup.clone();
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects, popup: &mut self.popup };
            probe.on_query_result(tap, hits, &mut cx);
            probe_set_popup = self.popup != before && self.popup.is_some();
        }
        if self.tools.inspect && !probe_set_popup {
            self.popup = Some(popup_from_hits(tap, hits));
        }
        self.revision += 1;
        effects
    }

    /// Periodic tick for animated showcases (call only while [`needs_tick`](Self::needs_tick) is true).
    pub fn tick(&mut self, dt_ms: f64, map: &Map) -> Vec<LabEffect> {
        let mut effects = Vec::new();
        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
            && probe.needs_tick()
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects, popup: &mut self.popup };
            if probe.tick(dt_ms, &mut cx) {
                self.revision += 1;
            }
        }
        effects
    }

    /// Forwards a map camera-change notification so active showcases can react
    /// to user gestures (such as disengaging Follow mode on a pan).
    pub fn on_camera_change(&mut self, change: CameraChange, map: &Map) -> Vec<LabEffect> {
        let mut effects = Vec::new();
        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects, popup: &mut self.popup };
            if probe.on_camera_change(change, &mut cx) {
                self.revision += 1;
            }
        }
        effects
    }
}

/// Builds [`GestureOptions`] for normal browsing (`center_anchored = false`)
/// or live-location following (`center_anchored = true`), where zoom and
/// rotation gestures hold the padded camera center instead of the cursor or
/// pinch midpoint.
#[must_use]
pub fn gesture_options_for_follow(center_anchored: bool) -> GestureOptions {
    let mut options = GestureOptions::default();
    if center_anchored {
        options.gestures.pinch.zoom_anchor = GestureAnchor::CameraCenter;
        options.gestures.pinch.rotate_anchor = GestureAnchor::CameraCenter;
        options.gestures.double_tap.anchor = GestureAnchor::CameraCenter;
        options.gestures.two_finger_tap.anchor = GestureAnchor::CameraCenter;
        options.gestures.tap_drag.anchor = GestureAnchor::CameraCenter;
        options.gestures.drag.rotate_anchor = GestureAnchor::CameraCenter;
    }
    options
}

/// Applies the developer tool overlays (`org.maplibre.tile-boundaries` +
/// faint `org.maplibre.tile-debug-color` tint, and `org.maplibre.collision-boxes`)
/// on top of the loaded style.
pub fn apply_tool_overlays(map: &Map, tools: ToolState) {
    log_sent(map.with_core(move |core| {
        if !core.style_document_loaded() {
            return;
        }
        let existing_layers: Vec<String> = core
            .style()
            .layers()
            .map(|l| l.id().to_owned())
            .filter(|id| {
                id == TOOL_COLLISION_BOXES_ID
                    || id == TOOL_TILE_TINT_LAYER
                    || id.starts_with(TOOL_TILE_BOUNDARIES_PREFIX)
            })
            .collect();
        let has_tint_source = core.style().source(TOOL_TILE_TINT_SOURCE).is_some();
        let sources: Vec<String> = if tools.tile_grid {
            core.style()
                .sources()
                .iter()
                .filter(|s| {
                    s.info().name != "raster-dem"
                        && s.id() != crate::style::TERRAIN_SOURCE
                        && s.id() != TOOL_TILE_TINT_SOURCE
                })
                .map(|s| s.id().to_owned())
                .collect()
        } else {
            Vec::new()
        };
        let _ = core.edit_loaded_style(|style| {
            for id in &existing_layers {
                let _ = style.apply(Edit::RemoveLayer(id.clone()));
            }
            if has_tint_source {
                let _ = style.apply(Edit::RemoveSource(TOOL_TILE_TINT_SOURCE.to_owned()));
            }
            Ok(())
        });
        if tools.tile_grid {
            let world = serde_json::json!({
                "type": "geojson",
                "data": {
                    "type": "Feature",
                    "geometry": {
                        "type": "Polygon",
                        "coordinates": [[[-179.9, -85.0], [179.9, -85.0], [179.9, 85.0], [-179.9, 85.0], [-179.9, -85.0]]]
                    },
                    "properties": {}
                }
            })
            .to_string();
            let _ = core.add_source_json(TOOL_TILE_TINT_SOURCE, &world);
        }
        let _ = core.edit_loaded_style(|style| {
            if tools.tile_grid {
                let tint = serde_json::json!({
                    "id": TOOL_TILE_TINT_LAYER,
                    "type": "fill",
                    "source": TOOL_TILE_TINT_SOURCE,
                    "paint": { "fill-color": [TILE_DEBUG_COLOR_EXPRESSION, 0.14] }
                })
                .to_string();
                let _ = style.add_layer_json(&tint, None);

                for (index, source_id) in sources.iter().enumerate() {
                    let layer_id = format!("{TOOL_TILE_BOUNDARIES_PREFIX}{index}");
                    let json = serde_json::json!({
                        "id": layer_id,
                        "type": TILE_BOUNDARIES_LAYER_TYPE,
                        "source": source_id,
                        "paint": {
                            "tile-boundaries-color": "#0F5C99",
                            "tile-boundaries-width": 1.25
                        }
                    })
                    .to_string();
                    let _ = style.add_layer_json(&json, None);
                }
            }
            if tools.label_boxes {
                let json = serde_json::json!({
                    "id": TOOL_COLLISION_BOXES_ID,
                    "type": COLLISION_BOXES_LAYER_TYPE,
                })
                .to_string();
                let _ = style.add_layer_json(&json, None);
            }
            Ok(())
        });
    }));
}
