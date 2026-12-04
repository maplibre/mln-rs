//! Schema-driven Lab core shared by the desktop (`egui`) and web (DOM) apps.
//!
//! Each capability or plugin is one [`Probe`] implementing a small Rust trait
//! and declaring its UI through a fixed set of generic [`ControlKind`]
//! primitives. Hosts render [`LabSnapshot`] generically and forward user
//! actions back into [`Lab`], keeping per-feature UI code out of the shells.

pub mod probes;

use std::fmt::Write as _;

use geo_types::Geometry;
use mln_debug_overlays::{COLLISION_BOXES_LAYER_TYPE, TILE_BOUNDARIES_LAYER_TYPE};
use mln_engine::camera::CameraUpdate;
use mln_engine::geo::{EdgeInsets, ScreenCoordinate};
use mln_engine::tile::feature::Feature;
use mln_runtime::{FeatureState, FeatureStateSelector, Map};
use mln_style::Edit;
use mln_style::error::Error;
use mln_style::feature::{Identifier, Value};
use mln_style::geo::{LatLng, LatLngBounds};
use mln_style::image::StyleImage;
use serde::{Deserialize, Serialize};

/// Layer ID used by the global `org.maplibre.collision-boxes` overlay.
const GLOBAL_COLLISION_BOXES_ID: &str = "lab-global-collision-boxes";
/// Layer ID prefix used by the global `org.maplibre.tile-boundaries` overlay.
const GLOBAL_TILE_BOUNDARIES_PREFIX: &str = "lab-global-tile-boundaries-";

/// Capabilities that vary across Lab hosts (e.g. native desktop vs browser Wasm).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostCapabilities {
    /// True when the host supports network throttling and an ambient SQLite cache.
    pub network_and_cache: bool,
}

/// Host-owned state mirrored into the Lab so probes stay in sync with CLI flags
/// and URL parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostState {
    pub projection: String,
    pub free_bearing: bool,
    pub network: String,
    pub cache_disabled: bool,
}

impl Default for HostState {
    fn default() -> Self {
        Self {
            projection: "style".to_owned(),
            free_bearing: false,
            network: "online".to_owned(),
            cache_disabled: false,
        }
    }
}

/// Grouping of probes in the Lab picker, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProbeCategory {
    Layers,
    Expressions,
    Projections,
    Programmatic,
    Runtime,
}

impl ProbeCategory {
    pub const ALL: [Self; 5] = [Self::Layers, Self::Expressions, Self::Projections, Self::Programmatic, Self::Runtime];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Layers => "Layer plugins",
            Self::Expressions => "Expression plugins",
            Self::Projections => "Projections",
            Self::Programmatic => "Programmatic API",
            Self::Runtime => "Runtime & storage",
        }
    }
}

/// Static metadata describing one Lab probe.
#[derive(Clone, Copy, Debug)]
pub struct ProbeMeta {
    pub id: &'static str,
    pub title: &'static str,
    pub category: ProbeCategory,
    pub summary: &'static str,
    /// Short manual verification items shown in the probe card.
    pub checklist: &'static [&'static str],
    /// When true, tapping the map forwards [`TapEvent`] to this probe even if
    /// global tap inspection is off.
    pub needs_tap: bool,
    /// When true, this probe loads a standalone style document; leaving it
    /// restores the user's selected catalog style.
    pub owns_style: bool,
    /// When true, this probe is only shown on hosts with `network_and_cache`.
    pub requires_network_and_cache: bool,
}

/// One option of a [`ControlKind::Choice`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
}

impl ChoiceOption {
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self { value: value.into(), label: label.into() }
    }
}

/// Visual emphasis of a [`ControlKind::Button`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ButtonStyle {
    Primary,
    Secondary,
}

/// The fixed widget vocabulary every Lab probe renders through.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ControlKind {
    Toggle {
        value: bool,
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
    },
    Choice {
        value: String,
        options: Vec<ChoiceOption>,
    },
    Button {
        style: ButtonStyle,
    },
    Color {
        value: String,
        presets: Vec<String>,
    },
    Text {
        value: String,
        #[serde(default)]
        placeholder: String,
    },
    Readout {
        text: String,
    },
}

/// One control row in a probe's inspector panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Control {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(flatten)]
    pub kind: ControlKind,
}

impl Control {
    #[must_use]
    pub fn toggle(id: &str, label: &str, value: bool) -> Self {
        Self { id: id.to_owned(), label: label.to_owned(), hint: None, kind: ControlKind::Toggle { value } }
    }

    #[must_use]
    pub fn slider(id: &str, label: &str, value: f64, min: f64, max: f64, step: f64, unit: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            hint: None,
            kind: ControlKind::Slider { value, min, max, step, unit: unit.to_owned(), display: None },
        }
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
            hint: None,
            kind: ControlKind::Slider { value, min, max, step, unit: String::new(), display: Some(display.into()) },
        }
    }

    #[must_use]
    pub fn choice(id: &str, label: &str, value: impl Into<String>, options: Vec<ChoiceOption>) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            hint: None,
            kind: ControlKind::Choice { value: value.into(), options },
        }
    }

    #[must_use]
    pub fn button(id: &str, label: &str, style: ButtonStyle) -> Self {
        Self { id: id.to_owned(), label: label.to_owned(), hint: None, kind: ControlKind::Button { style } }
    }

    #[must_use]
    pub fn color(id: &str, label: &str, value: impl Into<String>, presets: &[&str]) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            hint: None,
            kind: ControlKind::Color {
                value: value.into(),
                presets: presets.iter().map(|s| (*s).to_owned()).collect(),
            },
        }
    }

    #[must_use]
    pub fn text(id: &str, label: &str, value: impl Into<String>, placeholder: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            hint: None,
            kind: ControlKind::Text { value: value.into(), placeholder: placeholder.to_owned() },
        }
    }

    #[must_use]
    pub fn readout(id: &str, label: &str, text: impl Into<String>) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            hint: None,
            kind: ControlKind::Readout { text: text.into() },
        }
    }

    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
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

/// Global Lab overlays available on top of any style or probe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalOverlays {
    pub collision_boxes: bool,
    pub tile_boundaries: bool,
    pub tap_inspect: bool,
}

/// Summary row for the probe picker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeListItem {
    pub id: String,
    pub title: String,
    pub category: ProbeCategory,
    pub category_label: String,
    pub summary: String,
}

/// Full UI state for the currently active probe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActiveProbeSnapshot {
    pub id: String,
    pub title: String,
    pub category: ProbeCategory,
    pub category_label: String,
    pub summary: String,
    pub checklist: Vec<String>,
    pub controls: Vec<Control>,
    pub needs_tap: bool,
    pub owns_style: bool,
}

/// Complete serializable snapshot of the Lab UI state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LabSnapshot {
    pub probes: Vec<ProbeListItem>,
    pub active: Option<ActiveProbeSnapshot>,
    pub overlays: GlobalOverlays,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inspect_readout: Option<String>,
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
            Some(Geometry::LineString(_)) => "LineString",
            Some(Geometry::MultiLineString(_)) => "MultiLineString",
            Some(Geometry::Polygon(_)) => "Polygon",
            Some(Geometry::MultiPolygon(_)) => "MultiPolygon",
            Some(Geometry::GeometryCollection(_)) => "Collection",
            Some(Geometry::Line(_)) => "Line",
            Some(Geometry::Rect(_)) => "Rect",
            Some(Geometry::Triangle(_)) => "Triangle",
            None => "None",
        };
        let mut properties: Vec<(String, String)> =
            feature.properties.iter().take(8).map(|(k, v)| (k.clone(), format_value(v))).collect();
        properties.sort_by(|a, b| a.0.cmp(&b.0));
        Self { layer: feature.layer.clone(), id, geometry, properties }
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
        Value::Array(items) => format!("[{} items]", items.len()),
        Value::Object(map) => format!("{{{} keys}}", map.len()),
    }
}

/// Formats rendered-feature query hits into a compact multiline readout.
#[must_use]
pub fn format_query_hits(screen: ScreenCoordinate, lng_lat: Option<LatLng>, hits: &[QueryHit]) -> String {
    let mut out = String::new();
    let _ = write!(out, "Tap ({:.0}, {:.0})", screen.x, screen.y);
    if let Some(pos) = lng_lat {
        let _ = write!(out, " -> {:.5}, {:.5}", pos.latitude(), pos.longitude());
    }
    if hits.is_empty() {
        out.push_str("\nNo rendered features hit.");
        return out;
    }
    let _ = write!(out, "\n{} feature{} hit:", hits.len(), if hits.len() == 1 { "" } else { "s" });
    for (idx, hit) in hits.iter().take(6).enumerate() {
        let _ = write!(out, "\n{}. ", idx + 1);
        if !hit.layer.is_empty() {
            let _ = write!(out, "[{}] ", hit.layer);
        }
        let _ = write!(out, "{}", hit.geometry);
        if let Some(id) = &hit.id {
            let _ = write!(out, " #{id}");
        }
        if !hit.properties.is_empty() {
            let pairs: Vec<String> = hit.properties.iter().take(4).map(|(k, v)| format!("{k}={v}")).collect();
            let _ = write!(out, " ({})", pairs.join(", "));
        }
    }
    if hits.len() > 6 {
        let _ = write!(out, "\n… +{} more", hits.len() - 6);
    }
    out
}

/// Host-level side effects emitted by [`Lab`] methods.
#[derive(Clone, Debug)]
pub enum LabEffect {
    /// Load a probe-owned standalone style JSON.
    LoadStyleJson { json: String, dark: bool },
    /// Load a named style from `examples/styles.json` (e.g. `"liberty-3d"`).
    LoadCatalogStyle(&'static str),
    /// Restore the user's selected catalog style after leaving a style-owning probe.
    RestoreCatalogStyle,
    /// Move the map camera through the host (updates gestures, hash, compare).
    Camera(Box<CameraUpdate>),
    /// Fit camera to geographic bounds with padding and animation duration.
    FitBounds { bounds: LatLngBounds, padding: EdgeInsets, duration_ms: u64 },
    /// Override the map projection (`None` reverts to the style's own).
    SetProjection(Option<String>),
    /// Toggle globe free bearing.
    SetFreeBearing(bool),
    /// Sync `OpeningHoursClock` across map + tile workers and invalidate `org.maplibre.is-open-now`.
    SyncOpeningHoursClock(i64),
    /// Native-only: apply a network throttling profile (`online`, `fast-4g`, `slow-4g`, `3g`, `offline`).
    SetNetwork(String),
    /// Native-only: disable or re-enable the ambient cache.
    SetCacheDisabled(bool),
    /// Native-only: reset the cache database and reload.
    ResetCache,
    /// Run `RenderSession::query_rendered_features` and feed results back to [`Lab::on_query_result`].
    QueryRenderedFeatures { screen: ScreenCoordinate, layers: Option<Vec<String>> },
}

/// Context passed into [`Probe`] hooks to mutate the live map and queue [`LabEffect`]s.
pub struct ProbeCx<'a> {
    map: &'a Map,
    host: &'a HostState,
    effects: &'a mut Vec<LabEffect>,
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

/// A single self-contained interactive Lab probe.
pub trait Probe: Send {
    fn meta(&self) -> ProbeMeta;
    fn controls(&self, host: &HostState) -> Vec<Control>;

    /// Called when the probe becomes active.
    fn activate(&mut self, cx: &mut ProbeCx<'_>);

    /// Called whenever a style finishes loading while this probe is active.
    /// Patch probes re-attach their overlay sources and layers here.
    fn on_style_loaded(&mut self, _cx: &mut ProbeCx<'_>) {}

    /// Called when the user changes one of this probe's controls.
    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>);

    /// Called when the user taps the map and `meta().needs_tap` is true.
    fn on_tap(&mut self, _tap: TapEvent, _cx: &mut ProbeCx<'_>) {}

    /// Called when a `QueryRenderedFeatures` effect initiated by this probe finishes.
    fn on_query_result(&mut self, _tap: TapEvent, _hits: &[QueryHit], _cx: &mut ProbeCx<'_>) {}

    /// Returns true while this probe wants periodic [`tick`](Self::tick) calls.
    fn needs_tick(&self) -> bool {
        false
    }

    /// Periodic update for animated probes (e.g. simulated GPS walk or clock scrub).
    fn tick(&mut self, _dt_ms: f64, _cx: &mut ProbeCx<'_>) {}

    /// Called when switching away from this probe.
    fn deactivate(&mut self, _cx: &mut ProbeCx<'_>) {}
}

/// Top-level Lab controller owned by both desktop and web hosts.
pub struct Lab {
    probes: Vec<Box<dyn Probe>>,
    active: Option<usize>,
    overlays: GlobalOverlays,
    host: HostState,
    inspect_readout: Option<String>,
    last_tap: Option<TapEvent>,
    /// Incremented whenever UI-visible state changes so hosts can diff cheaply.
    revision: u64,
}

impl Lab {
    #[must_use]
    pub fn new(capabilities: HostCapabilities) -> Self {
        let probes = probes::all_probes()
            .into_iter()
            .filter(|probe| !probe.meta().requires_network_and_cache || capabilities.network_and_cache)
            .collect();
        Self {
            probes,
            active: None,
            overlays: GlobalOverlays::default(),
            host: HostState::default(),
            inspect_readout: None,
            last_tap: None,
            revision: 1,
        }
    }

    /// Monotonically increasing revision bumped on every UI-visible state change.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// ID of the active probe, if any.
    #[must_use]
    pub fn active_probe_id(&self) -> Option<&'static str> {
        self.active.and_then(|idx| self.probes.get(idx)).map(|p| p.meta().id)
    }

    /// Whether the active probe owns the style document (vs patching the catalog style).
    #[must_use]
    pub fn active_owns_style(&self) -> bool {
        self.active.and_then(|idx| self.probes.get(idx)).is_some_and(|p| p.meta().owns_style)
    }

    /// Whether any probe wants periodic `tick()` calls right now.
    #[must_use]
    pub fn needs_tick(&self) -> bool {
        self.active.and_then(|idx| self.probes.get(idx)).is_some_and(|p| p.needs_tick())
    }

    /// Updates host-mirrored state (projection, free bearing, network, cache).
    pub fn set_host_state(&mut self, host: HostState) {
        if self.host != host {
            self.host = host;
            self.revision += 1;
        }
    }

    /// Returns a snapshot of the entire Lab UI for rendering or JSON serialization.
    #[must_use]
    pub fn snapshot(&self) -> LabSnapshot {
        let probes = self
            .probes
            .iter()
            .map(|probe| {
                let meta = probe.meta();
                ProbeListItem {
                    id: meta.id.to_owned(),
                    title: meta.title.to_owned(),
                    category: meta.category,
                    category_label: meta.category.label().to_owned(),
                    summary: meta.summary.to_owned(),
                }
            })
            .collect();
        let active = self.active.and_then(|idx| self.probes.get(idx)).map(|probe| {
            let meta = probe.meta();
            ActiveProbeSnapshot {
                id: meta.id.to_owned(),
                title: meta.title.to_owned(),
                category: meta.category,
                category_label: meta.category.label().to_owned(),
                summary: meta.summary.to_owned(),
                checklist: meta.checklist.iter().map(|s| (*s).to_owned()).collect(),
                controls: probe.controls(&self.host),
                needs_tap: meta.needs_tap,
                owns_style: meta.owns_style,
            }
        });
        LabSnapshot { probes, active, overlays: self.overlays, inspect_readout: self.inspect_readout.clone() }
    }

    /// Activates the probe with `id`, or returns to free exploration for `None`.
    pub fn select_probe(&mut self, id: Option<&str>, map: &Map) -> Vec<LabEffect> {
        let next = id.and_then(|target| self.probes.iter().position(|p| p.meta().id == target));
        if next == self.active {
            return Vec::new();
        }
        let mut effects = Vec::new();
        let prev_owned_style = self.active_owns_style();
        if let Some(prev) = self.active.take()
            && let Some(probe) = self.probes.get_mut(prev)
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects };
            probe.deactivate(&mut cx);
        }

        self.active = next;
        let next_owns_style = self.active_owns_style();
        if prev_owned_style && !next_owns_style {
            effects.push(LabEffect::RestoreCatalogStyle);
        }

        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects };
            probe.activate(&mut cx);
        }

        self.revision += 1;
        effects
    }

    /// Forwards a control change to the active probe.
    pub fn set_control(&mut self, id: &str, value: ControlValue, map: &Map) -> Vec<LabEffect> {
        let mut effects = Vec::new();
        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects };
            probe.on_control(id, value, &mut cx);
            self.revision += 1;
        }
        effects
    }

    /// Toggles one of the global overlays (`collision-boxes`, `tile-boundaries`, `tap-inspect`).
    pub fn set_global_overlay(&mut self, id: &str, on: bool, map: &Map) -> Vec<LabEffect> {
        let changed = match id {
            "collision-boxes" if self.overlays.collision_boxes != on => {
                self.overlays.collision_boxes = on;
                true
            }
            "tile-boundaries" if self.overlays.tile_boundaries != on => {
                self.overlays.tile_boundaries = on;
                true
            }
            "tap-inspect" if self.overlays.tap_inspect != on => {
                self.overlays.tap_inspect = on;
                if !on {
                    self.inspect_readout = None;
                }
                true
            }
            _ => false,
        };
        if changed {
            apply_global_overlays(map, self.overlays);
            self.revision += 1;
        }
        Vec::new()
    }

    /// Must be called whenever a style finishes loading (`MapEvent::StyleLoaded`).
    pub fn on_style_loaded(&mut self, map: &Map) -> Vec<LabEffect> {
        let mut effects = Vec::new();
        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects };
            probe.on_style_loaded(&mut cx);
        }
        apply_global_overlays(map, self.overlays);
        effects
    }

    /// Must be called when the user single-taps the map canvas.
    pub fn on_tap(&mut self, tap: TapEvent, map: &Map) -> Vec<LabEffect> {
        let mut effects = Vec::new();
        self.last_tap = Some(tap);
        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
            && probe.meta().needs_tap
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects };
            probe.on_tap(tap, &mut cx);
            self.revision += 1;
        }
        if self.overlays.tap_inspect {
            effects.push(LabEffect::QueryRenderedFeatures { screen: tap.screen, layers: None });
        }
        effects
    }

    /// Delivers the result of a [`LabEffect::QueryRenderedFeatures`] back into the Lab.
    pub fn on_query_result(&mut self, screen: ScreenCoordinate, hits: &[QueryHit], map: &Map) -> Vec<LabEffect> {
        let tap = self.last_tap.filter(|t| t.screen == screen).unwrap_or(TapEvent { screen, lng_lat: None });
        let mut effects = Vec::new();
        if self.overlays.tap_inspect {
            self.inspect_readout = Some(format_query_hits(tap.screen, tap.lng_lat, hits));
        }
        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
            && probe.meta().needs_tap
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects };
            probe.on_query_result(tap, hits, &mut cx);
        }
        self.revision += 1;
        effects
    }

    /// Periodic tick for animated probes (call only while [`needs_tick`](Self::needs_tick) is true).
    pub fn tick(&mut self, dt_ms: f64, map: &Map) -> Vec<LabEffect> {
        let mut effects = Vec::new();
        if let Some(idx) = self.active
            && let Some(probe) = self.probes.get_mut(idx)
            && probe.needs_tick()
        {
            let mut cx = ProbeCx { map, host: &self.host, effects: &mut effects };
            probe.tick(dt_ms, &mut cx);
            self.revision += 1;
        }
        effects
    }
}

/// Applies the global `org.maplibre.collision-boxes` and
/// `org.maplibre.tile-boundaries` overlay layers on top of the loaded style.
pub fn apply_global_overlays(map: &Map, overlays: GlobalOverlays) {
    log_sent(map.with_core(move |core| {
        if !core.style_document_loaded() {
            return;
        }
        let existing: Vec<String> = core
            .style()
            .layers()
            .map(|l| l.id().to_owned())
            .filter(|id| id == GLOBAL_COLLISION_BOXES_ID || id.starts_with(GLOBAL_TILE_BOUNDARIES_PREFIX))
            .collect();
        let sources: Vec<String> = if overlays.tile_boundaries {
            core.style()
                .sources()
                .iter()
                .filter(|s| s.info().name != "raster-dem" && s.id() != crate::style::TERRAIN_SOURCE)
                .map(|s| s.id().to_owned())
                .collect()
        } else {
            Vec::new()
        };
        let _ = core.edit_loaded_style(|style| {
            for id in &existing {
                let _ = style.apply(Edit::RemoveLayer(id.clone()));
            }
            for (index, source_id) in sources.iter().enumerate() {
                let layer_id = format!("{GLOBAL_TILE_BOUNDARIES_PREFIX}{index}");
                let json = serde_json::json!({
                    "id": layer_id,
                    "type": TILE_BOUNDARIES_LAYER_TYPE,
                    "source": source_id,
                })
                .to_string();
                let _ = style.add_layer_json(&json, None);
            }
            if overlays.collision_boxes {
                let json = serde_json::json!({
                    "id": GLOBAL_COLLISION_BOXES_ID,
                    "type": COLLISION_BOXES_LAYER_TYPE,
                })
                .to_string();
                let _ = style.add_layer_json(&json, None);
            }
            Ok(())
        });
    }));
}
