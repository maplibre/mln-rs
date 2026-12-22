//! Showcase: "Lines in the air" (`heightMode` of a GeoJSON source, and the
//! experimental `line-pitch-alignment` of a line layer).
//!
//! Draws a few shapes over real hills and buildings with every combination of
//! the properties that decide how a raised line looks, to compare them by eye.
//! The shapes keep their heights whichever way the map reads them.

use std::f64::consts::TAU;
use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_style::geo::LatLng;
use serde_json::{Value, json};

use crate::lab::{Control, ControlValue, HostState, LabEffect, PlaceItem, Probe, ProbeCx, ProbeMeta, SegmentOption};
use crate::style::TERRAIN_SOURCE;

const BASE_STYLE: &str = "liberty-3d";
const PITCH_ALIGNMENT: &str = "org.maplibre.mlnrs:line-pitch-alignment";

const SOURCE: &str = "lab-raised-lines";
const TRACK_SOURCE: &str = "lab-raised-lines-track";
const TRACK_LAYER: &str = "lab-raised-lines-track-layer";
const CASING_LAYER: &str = "lab-raised-lines-casing";
const LINE_LAYER: &str = "lab-raised-lines-layer";

/// Levi's Plaza, San Francisco: flat and a few meters above the sea, below
/// Telegraph Hill to its west.
const ORIGIN: [f64; 2] = [-122.4010, 37.8022];
const METERS_PER_DEGREE: f64 = 111_320.0;

/// Degrees that "Orbit" turns the camera by in a second.
const ORBIT_DEGREES_PER_SECOND: f64 = 20.0;

const LINE_COLOR: &str = "#e11d48";

/// A point of a shape: meters to the east and north of [`ORIGIN`], and up.
type Point = [f64; 3];

struct Shape {
    id: &'static str,
    name: &'static str,
    subtitle: &'static str,
    /// The camera's center, in meters from [`ORIGIN`], and its zoom.
    view: ([f64; 2], f64),
    lines: fn() -> Vec<Vec<Point>>,
}

const SHAPES: &[Shape] = &[
    Shape {
        id: "drone",
        name: "Drone hop",
        subtitle: "Straight up, across and down",
        view: ([0.0, 0.0], 17.1),
        lines: || {
            vec![vec![
                [-130.0, -60.0, 2.0],
                [-80.0, -60.0, 2.0],
                [-80.0, -60.0, 110.0],
                [50.0, -60.0, 110.0],
                [50.0, 60.0, 110.0],
                [50.0, 60.0, 2.0],
                [110.0, 60.0, 2.0],
            ]]
        },
    },
    Shape {
        id: "poles",
        name: "Leaning poles",
        subtitle: "From 45° to straight up",
        view: ([0.0, 0.0], 17.1),
        lines: || {
            let lean = |degrees: f64| 80.0 * degrees.to_radians().tan();
            [45.0, 30.0, 15.0, 5.0, 1.0, 0.0]
                .into_iter()
                .zip([-190.0, -110.0, -40.0, 20.0, 60.0, 100.0])
                .map(|(degrees, x)| vec![[x, 0.0, 2.0], [x + lean(degrees), 0.0, 82.0]])
                .collect()
        },
    },
    Shape {
        id: "spiral",
        name: "Spiral climb",
        subtitle: "Every direction and a steady slope",
        view: ([0.0, 20.0], 17.0),
        lines: || {
            let turn = |step: u32| {
                let angle = f64::from(step) / 32.0 * TAU;
                [45.0 * angle.cos(), 45.0 * angle.sin(), 2.0 + f64::from(step) * 1.1]
            };
            vec![(0..=128).map(turn).collect()]
        },
    },
    Shape {
        id: "wobble",
        name: "Wobbly climb",
        subtitle: "Nearly straight up, as logged by GPS",
        view: ([0.0, 20.0], 17.2),
        lines: || {
            let wobble = |step: u32, rate: f64| 1.2 * (f64::from(step) * rate).sin();
            let climb = (0..=24).map(|step| [wobble(step, 2.4), wobble(step, 3.7), 2.0 + f64::from(step) * 5.0]);
            let mut line = vec![[-70.0, 0.0, 2.0]];
            line.extend(climb);
            line.push([90.0, 0.0, 122.0]);
            vec![line]
        },
    },
    Shape {
        id: "switchbacks",
        name: "Switchbacks",
        subtitle: "Sharp turns that climb",
        view: ([0.0, 0.0], 17.1),
        lines: || {
            let corner = |step: u32| {
                let x = if step.is_multiple_of(2) { -90.0 } else { 90.0 };
                [x, -70.0 + f64::from(step) * 24.0, 5.0 + f64::from(step) * 14.0]
            };
            vec![(0..=6).map(corner).collect()]
        },
    },
    Shape {
        id: "span",
        name: "Across the hill",
        subtitle: "60 meters up, all the way",
        view: ([-400.0, 40.0], 15.9),
        lines: || vec![(0..=14).map(|step| [-40.0 - f64::from(step) * 55.0, f64::from(step) * 6.0, 60.0]).collect()],
    },
];

pub(crate) struct RaisedLinesProbe {
    shape: String,
    height_mode: String,
    pitch_alignment: String,
    look: String,
    join: String,
    cap: String,
    width: f64,
    offset: f64,
    exaggeration: f64,
    track: bool,
    orbit: bool,
    /// The `terrain` of the style before this showcase changed it, as JSON.
    saved_terrain: Option<String>,
}

impl Default for RaisedLinesProbe {
    fn default() -> Self {
        Self {
            shape: "drone".to_owned(),
            height_mode: "ground".to_owned(),
            pitch_alignment: "map".to_owned(),
            look: "cased".to_owned(),
            join: "round".to_owned(),
            cap: "butt".to_owned(),
            width: 10.0,
            offset: 0.0,
            exaggeration: 1.0,
            track: true,
            orbit: false,
            saved_terrain: None,
        }
    }
}

impl RaisedLinesProbe {
    fn shape(&self) -> &'static Shape {
        SHAPES.iter().find(|shape| shape.id == self.shape).unwrap_or(&SHAPES[0])
    }

    fn data(&self) -> Value {
        let lines: Vec<Vec<Point>> = (self.shape().lines)()
            .into_iter()
            .map(|line| {
                line.into_iter()
                    .map(|[east, north, up]| {
                        let [lon, lat] = position([east, north]);
                        [lon, lat, up]
                    })
                    .collect()
            })
            .collect();
        json!({ "type": "MultiLineString", "coordinates": lines })
    }

    pub(crate) fn sources_json(&self) -> [(&'static str, String); 2] {
        let track = json!({ "type": "geojson", "data": self.data() });
        let line = json!({
            "type": "geojson",
            "data": self.data(),
            "heightMode": self.height_mode,
            "lineMetrics": self.look == "gradient",
        });
        [(TRACK_SOURCE, track.to_string()), (SOURCE, line.to_string())]
    }

    fn layout(&self) -> [(&'static str, Value); 3] {
        [(PITCH_ALIGNMENT, json!(self.pitch_alignment)), ("line-join", json!(self.join)), ("line-cap", json!(self.cap))]
    }

    pub(crate) fn layers_json(&self) -> Vec<String> {
        let layout: serde_json::Map<String, Value> =
            self.layout().into_iter().map(|(property, value)| (property.to_owned(), value)).collect();
        let mut layers = Vec::new();
        if self.track {
            layers.push(json!({
                "id": TRACK_LAYER,
                "type": "line",
                "source": TRACK_SOURCE,
                "paint": { "line-color": "#334155", "line-width": 4, "line-opacity": 0.6 },
            }));
        }
        if self.look == "cased" {
            layers.push(json!({
                "id": CASING_LAYER,
                "type": "line",
                "source": SOURCE,
                "layout": layout,
                "paint": { "line-color": "#ffffff", "line-width": self.width + 4.0, "line-offset": self.offset },
            }));
        }
        let mut paint = json!({ "line-color": LINE_COLOR, "line-width": self.width, "line-offset": self.offset });
        match self.look.as_str() {
            "dashed" => paint["line-dasharray"] = json!([2, 1]),
            "gradient" => {
                paint["line-gradient"] =
                    json!(["interpolate", ["linear"], ["line-progress"], 0, "#2563eb", 0.5, "#a21caf", 1, "#f59e0b"]);
            }
            _ => {}
        }
        layers.push(json!({ "id": LINE_LAYER, "type": "line", "source": SOURCE, "layout": layout, "paint": paint }));
        layers.iter().map(Value::to_string).collect()
    }

    fn clear(cx: &mut ProbeCx<'_>) {
        for layer in [LINE_LAYER, CASING_LAYER, TRACK_LAYER] {
            cx.remove_layer(layer);
        }
        for source in [SOURCE, TRACK_SOURCE] {
            cx.remove_source(source);
        }
    }

    fn attach(&self, cx: &mut ProbeCx<'_>) {
        Self::clear(cx);
        for (id, source) in self.sources_json() {
            cx.add_source_json(id, &source);
        }
        self.add_layers(cx);
    }

    fn add_layers(&self, cx: &mut ProbeCx<'_>) {
        for layer in self.layers_json() {
            cx.add_layer_json(&layer, None);
        }
    }

    /// Sets `property` of the line, and of its casing if it has one.
    fn set_property(&self, cx: &mut ProbeCx<'_>, property: &str, value: &Value) {
        if self.look == "cased" {
            let casing = if property == "line-width" { json!(self.width + 4.0) } else { value.clone() };
            cx.set_layer_property(CASING_LAYER, property, &casing.to_string());
        }
        cx.set_layer_property(LINE_LAYER, property, &value.to_string());
    }

    fn apply_layout(&self, cx: &mut ProbeCx<'_>) {
        for (property, value) in self.layout() {
            self.set_property(cx, property, &value);
        }
    }

    fn apply_terrain(&mut self, cx: &mut ProbeCx<'_>) {
        if cx.map.source(TERRAIN_SOURCE).is_none() {
            return;
        }
        if self.saved_terrain.is_none() {
            self.saved_terrain = cx.map.style().root_property_json("terrain").ok().flatten();
        }
        let terrain = json!({ "source": TERRAIN_SOURCE, "exaggeration": self.exaggeration });
        cx.set_root_property("terrain", &terrain.to_string());
    }

    fn fly(&self, cx: &mut ProbeCx<'_>) {
        let (center, zoom) = self.shape().view;
        let [lon, lat] = position(center);
        if let Ok(center) = LatLng::new(lat, lon) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(zoom),
                    pitch: Some(62.0),
                    bearing: Some(-20.0),
                    roll: Some(0.0),
                    ..Default::default()
                },
                animation: AnimationOptions::new(Duration::from_millis(800)),
                phase: GesturePhase::None,
            });
        }
    }
}

/// The longitude and latitude `east` and `north` meters from [`ORIGIN`].
fn position([east, north]: [f64; 2]) -> [f64; 2] {
    let [lon, lat] = ORIGIN;
    [lon + east / (METERS_PER_DEGREE * lat.to_radians().cos()), lat + north / METERS_PER_DEGREE]
}

impl Probe for RaisedLinesProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "raised-lines",
            title: "Lines in the air",
            icon: "route",
            description: "Flight paths and poles above hills, and how their ribbons turn.",
            needs_tap: false,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let options =
            |options: &[(&str, &str)]| options.iter().map(|(id, name)| SegmentOption::new(*id, *name)).collect();
        vec![
            Control::places(
                "shape",
                "Shape",
                SHAPES.iter().map(|shape| PlaceItem::new(shape.id, shape.name, shape.subtitle)).collect(),
                Some(self.shape.clone()),
            ),
            Control::segmented(
                "height-mode",
                "Heights are",
                &self.height_mode,
                options(&[("none", "Ignored"), ("ground", "Above ground"), ("absolute", "Above sea")]),
            ),
            Control::segmented(
                "pitch-alignment",
                "Ribbon faces",
                &self.pitch_alignment,
                options(&[("map", "Up (map)"), ("viewport", "You (viewport)")]),
            ),
            Control::segmented_compact(
                "look",
                "Look",
                &self.look,
                options(&[("solid", "Solid"), ("cased", "Cased"), ("dashed", "Dashed"), ("gradient", "Gradient")]),
            ),
            Control::play("orbit", "Orbit", "Stop", self.orbit),
            Control::slider("width", "Width", self.width, 1.0, 30.0, 1.0, " px"),
            Control::slider("offset", "Sideways offset", self.offset, -30.0, 30.0, 1.0, " px"),
            Control::segmented_compact(
                "join",
                "Corners",
                &self.join,
                options(&[("miter", "Miter"), ("round", "Round"), ("bevel", "Bevel")]),
            ),
            Control::segmented_compact(
                "cap",
                "Ends",
                &self.cap,
                options(&[("butt", "Butt"), ("round", "Round"), ("square", "Square")]),
            ),
            Control::slider_display(
                "exaggeration",
                "Terrain exaggeration",
                self.exaggeration,
                0.0,
                3.0,
                0.1,
                format!("{:.1}×", self.exaggeration),
            ),
            Control::switch("track", "Show track on the ground", self.track),
            Control::stat(
                "properties",
                format!("heightMode: {} · line-pitch-alignment: {}", self.height_mode, self.pitch_alignment),
            ),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::LoadCatalogStyle(BASE_STYLE));
        self.attach(cx);
        self.apply_terrain(cx);
        self.fly(cx);
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.saved_terrain = None;
        self.attach(cx);
        self.apply_terrain(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("shape", ControlValue::String(shape)) => {
                self.shape = shape;
                self.attach(cx);
                self.fly(cx);
            }
            ("height-mode", ControlValue::String(mode)) => {
                self.height_mode = mode;
                self.attach(cx);
            }
            ("look", ControlValue::String(look)) => {
                self.look = look;
                self.attach(cx);
            }
            ("pitch-alignment", ControlValue::String(alignment)) => {
                self.pitch_alignment = alignment;
                self.apply_layout(cx);
            }
            ("join", ControlValue::String(join)) => {
                self.join = join;
                self.apply_layout(cx);
            }
            ("cap", ControlValue::String(cap)) => {
                self.cap = cap;
                self.apply_layout(cx);
            }
            ("width", ControlValue::Number(width)) => {
                self.width = width.clamp(1.0, 30.0);
                self.set_property(cx, "line-width", &json!(self.width));
            }
            ("offset", ControlValue::Number(offset)) => {
                self.offset = offset.clamp(-30.0, 30.0);
                self.set_property(cx, "line-offset", &json!(self.offset));
            }
            ("exaggeration", ControlValue::Number(exaggeration)) => {
                self.exaggeration = exaggeration.clamp(0.0, 3.0);
                self.apply_terrain(cx);
            }
            ("track", ControlValue::Bool(track)) => {
                self.track = track;
                self.attach(cx);
            }
            ("orbit", ControlValue::Bool(orbit)) => self.orbit = orbit,
            _ => {}
        }
    }

    fn needs_tick(&self) -> bool {
        self.orbit
    }

    fn tick(&mut self, dt_ms: f64, cx: &mut ProbeCx<'_>) -> bool {
        let turn = ORBIT_DEGREES_PER_SECOND * dt_ms.max(0.0) / 1000.0;
        cx.camera(CameraUpdate {
            mode: CameraUpdateMode::Jump,
            camera: CameraOptions { bearing: Some(cx.map.camera().bearing + turn), ..Default::default() },
            ..Default::default()
        });
        false
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        self.orbit = false;
        Self::clear(cx);
        if let Some(terrain) = self.saved_terrain.take() {
            cx.set_root_property("terrain", &terrain);
        }
    }
}

#[cfg(test)]
mod tests {
    use mln_engine::{Context, ContextOptions, Map, MapOptions};

    use super::*;
    use crate::lab::Lab;

    fn property(map: &Map, layer: &str, property: &str) -> Value {
        let json = map.style().layer_property_json(layer, property).unwrap();
        json.map_or(Value::Null, |json| serde_json::from_str(&json).unwrap())
    }

    fn exaggeration(map: &Map) -> Value {
        let terrain = map.style().root_property_json("terrain").unwrap().unwrap();
        serde_json::from_str::<Value>(&terrain).unwrap()["exaggeration"].clone()
    }

    /// Each choice reaches the map, and leaving puts the style back.
    #[test]
    fn choices_reach_the_line_and_leaving_restores_the_style() {
        let context = Context::with_registry(&ContextOptions::default(), crate::registry()).unwrap();
        let mut map = context.create_map(MapOptions::default()).unwrap();
        map.set_style_json(
            r#"{
                "version": 8,
                "sources": { "terrain": { "type": "raster-dem", "tiles": ["https://example.com/{z}/{x}/{y}.png"] } },
                "terrain": { "source": "terrain", "exaggeration": 1.3 },
                "layers": []
            }"#,
        )
        .unwrap();
        let mut lab = Lab::new();
        let _ = lab.select_probe(Some("raised-lines"), &mut map);
        assert_eq!(exaggeration(&map), 1.0);
        let choose = |lab: &mut Lab, map: &mut Map, id: &str, value: &str| {
            let _ = lab.set_control(id, ControlValue::String(value.to_owned()), map);
            assert!(map.style().layer(LINE_LAYER).is_some(), "{id} {value}");
        };

        for (id, name, value) in [
            ("pitch-alignment", PITCH_ALIGNMENT, "viewport"),
            ("join", "line-join", "bevel"),
            ("cap", "line-cap", "round"),
        ] {
            choose(&mut lab, &mut map, id, value);
            assert_eq!(property(&map, LINE_LAYER, name), value);
            assert_eq!(property(&map, CASING_LAYER, name), value);
        }
        let _ = lab.set_control("width", ControlValue::Number(6.0), &mut map);
        assert_eq!(property(&map, LINE_LAYER, "line-width"), 6.0);
        assert_eq!(property(&map, CASING_LAYER, "line-width"), 10.0);
        for mode in ["none", "absolute", "ground"] {
            choose(&mut lab, &mut map, "height-mode", mode);
        }
        for shape in SHAPES {
            choose(&mut lab, &mut map, "shape", shape.id);
        }
        choose(&mut lab, &mut map, "look", "dashed");
        assert_eq!(property(&map, LINE_LAYER, "line-dasharray"), json!([2.0, 1.0]));
        choose(&mut lab, &mut map, "look", "gradient");
        assert_ne!(property(&map, LINE_LAYER, "line-gradient"), Value::Null);
        assert!(map.style().layer(CASING_LAYER).is_none());

        let _ = lab.select_probe(None, &mut map);
        assert_eq!(map.style().layers().count(), 0);
        assert!(map.source(SOURCE).is_none());
        assert_eq!(exaggeration(&map), 1.3);
    }
}
