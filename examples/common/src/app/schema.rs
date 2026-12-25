//! Serializable UI schema shared between the Rust showcase state machine and
//! the web (React/Radix) and desktop (`egui`) hosts.

use std::fmt::Write as _;

use geo_types::Geometry;
use mln_engine::camera::CameraOptions;
use mln_engine::geo::ScreenCoordinate;
use mln_engine::tile::feature::Feature;
use mln_style::feature::{Identifier, Value};
use mln_style::geo::LatLng;
use serde::{Deserialize, Serialize};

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
}

impl LiveCamera {
    /// Mirrors a map camera snapshot into a [`LiveCamera`] payload.
    #[must_use]
    pub fn from_camera(camera: &CameraOptions) -> Self {
        let center = camera.center.unwrap_or_default();
        Self {
            latitude: center.latitude(),
            longitude: center.longitude(),
            zoom: camera.zoom.unwrap_or_default(),
            pitch: camera.pitch.unwrap_or_default(),
            bearing: camera.bearing.unwrap_or_default(),
            roll: camera.roll.unwrap_or_default(),
            fov: camera.fov.unwrap_or(36.87),
        }
    }
}

impl Default for LiveCamera {
    fn default() -> Self {
        Self { latitude: 0.0, longitude: 0.0, zoom: 2.0, pitch: 0.0, bearing: 0.0, roll: 0.0, fov: 36.87 }
    }
}

/// Static metadata describing one showcase.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Copy, Debug, Serialize)]
pub struct DemoInfo {
    pub id: &'static str,
    pub title: &'static str,
    /// Lucide icon name (e.g. `"clock"`, `"sparkles"`, `"compass"`).
    pub icon: &'static str,
    /// Plain-English one-line description (<= 70 characters, zero jargon).
    pub description: &'static str,
    #[serde(skip)]
    pub base: super::Base,
}

/// One option inside a segmented pill bar.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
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

/// Visual layout for a segmented control.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SegmentStyle {
    #[default]
    Pills,
    Compact,
}

/// Camera field tracked live on the host so camera sliders move smoothly with
/// user drags without re-serializing the full snapshot on every animation frame.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CameraField {
    Pitch,
    Bearing,
    Roll,
    Fov,
}

/// One destination row in a [`ControlKind::Places`] list.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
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
        let subtitle = subtitle.into();
        Self { id: id.into(), name: name.into(), subtitle: (!subtitle.is_empty()).then_some(subtitle) }
    }
}

/// Control primitives rendered identically by the web and desktop shells.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ControlKind {
    Segmented {
        value: String,
        options: Vec<SegmentOption>,
        style: SegmentStyle,
    },
    Slider {
        value: f64,
        min: f64,
        max: f64,
        step: f64,
        unit: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        display: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        live: Option<CameraField>,
    },
    Switch {
        value: bool,
    },
    Search {
        value: String,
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
    },
}

/// One control row in a showcase's sheet.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Control {
    pub id: String,
    pub label: String,
    pub kind: ControlKind,
}

/// The panel that rendered a control. Each new visit has a distinct identity.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Panel {
    Demo(u32),
    Camera,
    Lod,
}

/// An edit sent from either host to [`super::App::edit`].
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlEdit {
    pub panel: Panel,
    pub id: String,
    pub value: ControlValue,
}

impl Panel {
    #[must_use]
    pub fn edit(self, id: &str, value: ControlValue) -> ControlEdit {
        ControlEdit { panel: self, id: id.to_owned(), value }
    }
}

/// User interaction value sent from a host back to [`super::App::edit`].
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
pub enum ControlValue {
    Bool(bool),
    Number(f64),
    String(String),
    Trigger,
}

/// Developer overlay toggles in the top-right Tools and Level of detail
/// popovers.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolState {
    /// Draws the borders of each source's tiles (`org.maplibre.mlnrs.plugin.tile-boundaries`).
    pub tile_borders: bool,
    /// Tints the map with a color for each tile (`org.maplibre.mlnrs.plugin.tile-debug-color`).
    pub tile_colors: bool,
    /// Draws symbol placement collision boxes (`org.maplibre.mlnrs.plugin.collision-boxes`).
    pub label_boxes: bool,
    /// Inspect rendered features at the pointer or a tap.
    pub inspect: bool,
}

/// Map popup for inspection or a showcase feature tap.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapPopup {
    pub screen_x: f64,
    pub screen_y: f64,
    pub title: String,
    pub subtitle: String,
    pub rows: Vec<(String, String)>,
}

/// A popover in the map's instrument column.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Instrument {
    Tools,
    Camera,
    Lod,
}

/// The gallery and toolbar layout, read once per host.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Serialize)]
pub struct Gallery {
    pub showcases: Vec<DemoInfo>,
    pub style_groups: Vec<StyleGroup>,
    pub instruments: Vec<(Instrument, &'static str)>,
}

/// Styles from a single provider, or the group of one-off providers.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Serialize)]
pub struct StyleGroup {
    pub heading: String,
    pub keys: Vec<String>,
}

/// Full UI state for the currently active showcase.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActiveDemoSnapshot {
    pub id: String,
    pub controls: Vec<Control>,
    pub visit: u32,
    pub owns_style: bool,
}

/// Mutable UI state. Titles and descriptions live in the gallery.
#[cfg_attr(target_family = "wasm", derive(tsify::Tsify))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppSnapshot {
    pub active: Option<ActiveDemoSnapshot>,
    /// The Camera popover's controls, independent of the active showcase.
    pub camera: Vec<Control>,
    /// The Level of detail popover's controls, independent of the active
    /// showcase.
    pub lod: Vec<Control>,
    pub lod_settings: super::lod::LodState,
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

/// The top feature and the number underneath it, independent of the pointer's
/// position. Only the top feature's properties need formatting on hover.
#[derive(PartialEq, Eq)]
pub struct Inspection {
    first: QueryHit,
    more: usize,
}

impl Inspection {
    #[must_use]
    pub fn from_features(features: &[Feature]) -> Option<Self> {
        let mut visible = features.iter().filter(|f| !super::overlays::is_tool_overlay_layer(&f.layer));
        let first = QueryHit::from_feature(visible.next()?);
        Some(Self { first, more: visible.count() })
    }

    #[must_use]
    pub fn popup(&self, screen: ScreenCoordinate) -> MapPopup {
        popup_from_hits(TapEvent { screen, lng_lat: None }, Some(&self.first), self.more)
    }
}

pub(super) fn popup_from_hits(tap: TapEvent, first: Option<&QueryHit>, more: usize) -> MapPopup {
    if let Some(first) = first {
        let title = first.prop("name").or_else(|| first.prop("name:en")).or_else(|| first.prop("title")).map_or_else(
            || if first.layer.is_empty() { first.geometry.to_owned() } else { first.layer.clone() },
            str::to_owned,
        );
        let mut subtitle = if first.layer.is_empty() {
            first.geometry.to_owned()
        } else {
            format!("{} in {}", first.geometry, first.layer)
        };
        if more > 0 {
            let _ = write!(subtitle, " (+{more} more)");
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
