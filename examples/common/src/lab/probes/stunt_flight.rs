//! Showcase: "Stunt flight" (a source's `heightMode` over terrain, and the
//! experimental `line-pitch-alignment`).
//!
//! Replays a made-up drone log over the Lauterbrunnen valley. Its maneuvers
//! are the shapes that are hard to draw as a ribbon: straight up, straight back
//! down, loops, corkscrews, hairpins, a path that crosses itself at one height,
//! and the wobble of a GPS.

use std::f64::consts::{FRAC_PI_2, TAU};
use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_style::geo::LatLng;
use serde_json::{Value, json};

use crate::lab::raised_line::{LineTuning, RaisedLineStyle, Restyle};
use crate::lab::{Control, ControlValue, HostState, LabEffect, PlaceItem, Probe, ProbeCx, ProbeMeta};

const BASE_STYLE: &str = "liberty-3d";

const PATH_SOURCE: &str = "lab-flight-path";
const PATH_LAYER: &str = "lab-flight-path-layer";
const TRACK_SOURCE: &str = "lab-flight-track";
const TRACK_LAYER: &str = "lab-flight-track-layer";
const DRONE_SOURCE: &str = "lab-flight-drone";
const DRONE_LAYER: &str = "lab-flight-drone-layer";
const STALK_LAYER: &str = "lab-flight-stalk-layer";

/// The valley floor south of Lauterbrunnen, and its elevation in meters.
const ORIGIN: [f64; 2] = [7.9085, 46.5930];
const ORIGIN_ELEVATION: f64 = 800.0;
const METERS_PER_DEGREE: f64 = 111_320.0;

const METERS_PER_SECOND: f64 = 60.0;
/// How much of the path the drone's mark covers to either side of it.
const DRONE_HALF_LENGTH: f64 = 9.0;
/// How far below the take-off the line down from the drone goes, into the
/// ground.
const STALK_BELOW: f64 = 80.0;
/// Update the timeline at 5 Hz while playing.
const UI_STEPS_PER_SECOND: f64 = 5.0;

/// A place on the way: meters to the east and north of [`ORIGIN`], and up from
/// its elevation.
type Point = [f64; 3];

/// A part of the flight to look at.
struct Maneuver {
    id: &'static str,
    name: &'static str,
    subtitle: &'static str,
    /// The camera's center, in meters from [`ORIGIN`], zoom and bearing.
    center: [f64; 2],
    zoom: f64,
    bearing: f64,
}

const MANEUVERS: &[Maneuver] = &[
    Maneuver {
        id: "all",
        name: "Whole flight",
        subtitle: "Colored by how fast it climbs",
        center: [60.0, -250.0],
        zoom: 14.9,
        bearing: -12.0,
    },
    Maneuver {
        id: "takeoff",
        name: "Take-off",
        subtitle: "Straight up, then a wobbly GPS",
        center: [90.0, -1170.0],
        zoom: 16.3,
        bearing: -40.0,
    },
    Maneuver {
        id: "corkscrew",
        name: "Corkscrew",
        subtitle: "Every direction at one slope",
        center: [80.0, -830.0],
        zoom: 16.0,
        bearing: -40.0,
    },
    Maneuver {
        id: "loop",
        name: "Loop",
        subtitle: "Over the top and through itself",
        center: [90.0, -430.0],
        zoom: 16.1,
        bearing: -65.0,
    },
    Maneuver {
        id: "eight",
        name: "Figure eight",
        subtitle: "Crosses itself at the same height",
        center: [90.0, -120.0],
        zoom: 16.2,
        bearing: -25.0,
    },
    Maneuver {
        id: "hairpins",
        name: "Hairpins",
        subtitle: "Sharp turns on the way up",
        center: [100.0, 170.0],
        zoom: 16.0,
        bearing: -30.0,
    },
    Maneuver {
        id: "hammerhead",
        name: "Hammerhead",
        subtitle: "Straight up and back down the same line",
        center: [110.0, 390.0],
        zoom: 16.0,
        bearing: -50.0,
    },
    Maneuver {
        id: "stairs",
        name: "Stairs and landing",
        subtitle: "Right angles, a dive and a low pass",
        center: [60.0, 640.0],
        zoom: 15.8,
        bearing: -25.0,
    },
];

/// The points of the made-up log, in order.
fn flight() -> Vec<Point> {
    let mut path: Vec<Point> = vec![[60.0, -1200.0, 4.0], [100.0, -1200.0, 4.0], [100.0, -1200.0, 30.0]];

    // A hovering climb, as a GPS logs it.
    for step in 1..=25 {
        let step = f64::from(step);
        path.push([100.0 + 1.5 * (step * 2.4).sin(), -1200.0 + 1.5 * (step * 3.7).sin(), 30.0 + step * 4.0]);
    }

    // Corkscrew: four and a half turns up.
    for step in 0..=108 {
        let turns = f64::from(step) / 24.0;
        let angle = turns * TAU - FRAC_PI_2;
        path.push([100.0 + 50.0 * angle.cos(), -850.0 + 50.0 * angle.sin(), 130.0 + turns * 20.0]);
    }

    // Loop: over the top, drifting to the east.
    path.push([100.0, -620.0, 40.0]);
    for step in 0..=48 {
        let part = f64::from(step) / 48.0;
        let angle = part * TAU;
        path.push([100.0 + 20.0 * part, -450.0 + 65.0 * angle.sin(), 105.0 - 65.0 * angle.cos()]);
    }

    // Figure eight: level, through its own middle.
    path.push([110.0, -250.0, 60.0]);
    for step in 0..=64 {
        let angle = f64::from(step) / 64.0 * TAU;
        path.push([100.0 + 120.0 * angle.sin(), -130.0 + 120.0 * angle.sin() * angle.cos(), 60.0]);
    }

    // Hairpins, up.
    for step in 0..=6 {
        let east = if step % 2 == 0 { 230.0 } else { -10.0 };
        path.push([east, 40.0 + f64::from(step) * 40.0, 70.0 + f64::from(step) * 18.0]);
    }

    // Hammerhead: up, and back the way it came.
    path.extend([[120.0, 370.0, 20.0], [120.0, 370.0, 220.0], [120.0, 370.0, 20.0]]);

    // Stairs up.
    let mut stair = [120.0, 430.0, 20.0];
    path.push(stair);
    for _ in 0..6 {
        stair[2] += 25.0;
        path.push(stair);
        stair[1] += 25.0;
        path.push(stair);
    }

    // A dive to a low pass, and straight down.
    path.extend([
        [90.0, 640.0, 170.0],
        [30.0, 720.0, 45.0],
        [10.0, 780.0, 25.0],
        [-10.0, 960.0, 25.0],
        [-10.0, 960.0, -8.0],
    ]);
    path
}

/// The flight, and how far along it each of its points is, in meters.
struct Path {
    points: Vec<Point>,
    along: Vec<f64>,
}

impl Path {
    fn new() -> Path {
        let points = flight();
        let mut along = vec![0.0];
        let mut total = 0.0;
        for pair in points.windows(2) {
            total += distance(pair[0], pair[1]);
            along.push(total);
        }
        Path { points, along }
    }

    fn length(&self) -> f64 {
        self.along.last().copied().unwrap_or_default()
    }

    /// The place `along` meters from the start.
    fn at(&self, along: f64) -> Point {
        let next = self.along.partition_point(|&at| at <= along).clamp(1, self.points.len() - 1);
        let (from, to) = (self.points[next - 1], self.points[next]);
        let part = ((along - self.along[next - 1]) / (self.along[next] - self.along[next - 1])).clamp(0.0, 1.0);
        [0, 1, 2].map(|axis| from[axis] + (to[axis] - from[axis]) * part)
    }

    /// The part from `start` to `end` meters from the start.
    fn part(&self, start: f64, end: f64) -> Vec<Point> {
        let within = self.along.iter().zip(&self.points).filter(|(at, _)| **at > start && **at < end);
        std::iter::once(self.at(start)).chain(within.map(|(_, point)| *point)).chain([self.at(end)]).collect()
    }

    /// A `line-gradient` by how steeply the flight climbs or sinks.
    fn climb_gradient(&self) -> Value {
        const STOPS: u32 = 160;
        let mut stops = vec![json!("interpolate"), json!(["linear"]), json!(["line-progress"])];
        let step = self.length() / f64::from(STOPS);
        for stop in 0..=STOPS {
            let at = f64::from(stop) * step;
            let (from, to) = ((at - step).max(0.0), (at + step).min(self.length()));
            let climb = (self.at(to)[2] - self.at(from)[2]) / (to - from);
            stops.push(json!(f64::from(stop) / f64::from(STOPS)));
            stops.push(json!(climb_color(climb)));
        }
        Value::Array(stops)
    }
}

fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2])
}

/// Blue for straight down, through yellow for level, to red for straight up.
fn climb_color(climb: f64) -> String {
    let (level, end) = ([250.0, 190.0, 40.0], if climb > 0.0 { [220.0, 20.0, 60.0] } else { [30.0, 90.0, 235.0] });
    let part = climb.abs().min(1.0);
    let [r, g, b] = [0, 1, 2].map(|channel| (level[channel] + (end[channel] - level[channel]) * part).round());
    format!("rgb({r},{g},{b})")
}

pub(crate) struct StuntFlightProbe {
    path: Path,
    maneuver: String,
    playing: bool,
    follow: bool,
    /// How far along the path the drone is, in meters.
    along: f64,
    tuning: LineTuning,
}

impl Default for StuntFlightProbe {
    fn default() -> Self {
        Self {
            path: Path::new(),
            maneuver: "all".to_owned(),
            playing: true,
            follow: false,
            along: 0.0,
            tuning: LineTuning::new(RaisedLineStyle {
                height_mode: "absolute",
                pitch_alignment: "viewport",
                look: "cased",
                join: "round",
                cap: "round",
                width: 5.0,
                offset: 0.0,
                opacity: 1.0,
            }),
        }
    }
}

impl StuntFlightProbe {
    /// The longitude, latitude and height of `point`, from what the source
    /// reads its heights from.
    fn position(&self, [east, north, up]: Point) -> [f64; 3] {
        let [lon, lat] = lng_lat([east, north]);
        let base = if self.tuning.style().height_mode == "absolute" { ORIGIN_ELEVATION } else { 0.0 };
        [lon, lat, base + up]
    }

    fn line(&self, points: &[Point]) -> Value {
        let positions: Vec<[f64; 3]> = points.iter().map(|&point| self.position(point)).collect();
        json!({ "type": "LineString", "coordinates": positions })
    }

    /// The drone's mark on the path, and the line down from it.
    fn drone(&self) -> Value {
        let at = self.path.at(self.along);
        let start = (self.along - DRONE_HALF_LENGTH).max(0.0);
        let mark = self.path.part(start, (self.along + DRONE_HALF_LENGTH).min(self.path.length()));
        let feature = |part: &str, points: &[Point]| json!({ "type": "Feature", "properties": { "part": part }, "geometry": self.line(points) });
        let stalk = [[at[0], at[1], -STALK_BELOW], at];
        json!({ "type": "FeatureCollection", "features": [feature("drone", &mark), feature("stalk", &stalk)] })
    }

    pub(crate) fn sources_json(&self) -> [(&'static str, String); 3] {
        let path = self.line(&self.path.points);
        [
            (TRACK_SOURCE, json!({ "type": "geojson", "data": path }).to_string()),
            (PATH_SOURCE, self.tuning.source_json(&path)),
            (DRONE_SOURCE, self.tuning.moving_source_json(&self.drone())),
        ]
    }

    pub(crate) fn layers_json(&self) -> Vec<String> {
        let mut paint = vec![("line-color", json!("#e11d48"))];
        if self.tuning.has_gradient() {
            paint.push(("line-gradient", self.path.climb_gradient()));
        }
        // The drone's own lines always face the viewport, to stay in sight.
        let drone = |id: &str, part: &str, cap: &str, paint: Value| {
            json!({
                "id": id, "type": "line", "source": DRONE_SOURCE, "filter": ["==", ["get", "part"], part],
                "layout": { "line-cap": cap, "org.maplibre.mlnrs:line-pitch-alignment": "viewport" },
                "paint": paint,
            })
        };
        let mut layers = vec![json!({
            "id": TRACK_LAYER,
            "type": "line",
            "source": TRACK_SOURCE,
            "paint": { "line-color": "#1e293b", "line-width": 2, "line-opacity": 0.35 },
        })];
        layers.push(drone(STALK_LAYER, "stalk", "butt", json!({ "line-color": "#1e293b", "line-width": 1.5 })));
        layers.extend(self.tuning.layers(PATH_LAYER, PATH_SOURCE, &paint));
        layers.push(drone(DRONE_LAYER, "drone", "round", json!({ "line-color": "#0f172a", "line-width": 11 })));
        layers.iter().map(Value::to_string).collect()
    }

    fn clear(cx: &mut ProbeCx<'_>) {
        LineTuning::remove(cx, PATH_LAYER);
        for layer in [DRONE_LAYER, STALK_LAYER, TRACK_LAYER] {
            cx.remove_layer(layer);
        }
        for source in [DRONE_SOURCE, PATH_SOURCE, TRACK_SOURCE] {
            cx.remove_source(source);
        }
    }

    fn attach(&self, cx: &mut ProbeCx<'_>) {
        Self::clear(cx);
        for (id, source) in self.sources_json() {
            cx.add_source_json(id, &source);
        }
        for layer in self.layers_json() {
            cx.add_layer_json(&layer, None);
        }
    }

    fn move_drone(&self, cx: &mut ProbeCx<'_>) {
        self.tuning.move_source(cx, DRONE_SOURCE, self.drone());
        if self.follow {
            let [east, north, _] = self.path.at(self.along);
            let [lon, lat] = lng_lat([east, north]);
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Jump,
                camera: CameraOptions { center: LatLng::new(lat, lon).ok(), ..Default::default() },
                ..Default::default()
            });
        }
    }

    fn look_at_maneuver(&self, cx: &mut ProbeCx<'_>) {
        let maneuver = MANEUVERS.iter().find(|maneuver| maneuver.id == self.maneuver).unwrap_or(&MANEUVERS[0]);
        let [lon, lat] = lng_lat(maneuver.center);
        cx.camera(CameraUpdate {
            mode: CameraUpdateMode::Ease,
            camera: CameraOptions {
                center: LatLng::new(lat, lon).ok(),
                zoom: Some(maneuver.zoom),
                pitch: Some(63.0),
                bearing: Some(maneuver.bearing),
                roll: Some(0.0),
                ..Default::default()
            },
            animation: AnimationOptions::new(Duration::from_millis(900)),
            phase: GesturePhase::None,
        });
    }

    fn seconds(&self) -> f64 {
        self.along / METERS_PER_SECOND
    }
}

/// The longitude and latitude `east` and `north` meters from [`ORIGIN`].
fn lng_lat([east, north]: [f64; 2]) -> [f64; 2] {
    let [lon, lat] = ORIGIN;
    [lon + east / (METERS_PER_DEGREE * lat.to_radians().cos()), lat + north / METERS_PER_DEGREE]
}

impl Probe for StuntFlightProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "stunt-flight",
            title: "Stunt flight",
            icon: "plane",
            description: "Replay a made-up drone flight below the cliffs of a Swiss valley.",
            needs_tap: false,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let mut controls = vec![
            Control::play("playback", "Play", "Pause", self.playing),
            Control::slider_display(
                "timeline",
                "Timeline",
                self.seconds(),
                0.0,
                self.path.length() / METERS_PER_SECOND,
                0.5,
                format!("{:.0} s · {:.0} m up", self.seconds(), self.path.at(self.along)[2].max(0.0)),
            ),
            Control::switch("follow", "Follow the drone", self.follow),
            Control::places(
                "maneuver",
                "Maneuvers",
                MANEUVERS.iter().map(|m| PlaceItem::new(m.id, m.name, m.subtitle)).collect(),
                Some(self.maneuver.clone()),
            ),
        ];
        controls.extend(self.tuning.controls());
        controls
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::LoadCatalogStyle(BASE_STYLE));
        self.attach(cx);
        self.look_at_maneuver(cx);
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match self.tuning.on_control(id, &value) {
            Restyle::Rebuild => return self.attach(cx),
            Restyle::Properties => return self.tuning.apply(cx, PATH_LAYER),
            Restyle::None => {}
        }
        match (id, value) {
            ("playback", ControlValue::Bool(playing)) => self.playing = playing,
            ("timeline", ControlValue::Number(seconds)) => {
                self.along = (seconds * METERS_PER_SECOND).clamp(0.0, self.path.length());
                self.move_drone(cx);
            }
            ("follow", ControlValue::Bool(follow)) => {
                self.follow = follow;
                self.move_drone(cx);
            }
            ("maneuver", ControlValue::String(maneuver)) => {
                self.maneuver = maneuver;
                self.follow = false;
                self.look_at_maneuver(cx);
            }
            _ => {}
        }
    }

    fn needs_tick(&self) -> bool {
        self.playing
    }

    fn tick(&mut self, dt_ms: f64, cx: &mut ProbeCx<'_>) -> bool {
        let step = |probe: &Self| (probe.seconds() * UI_STEPS_PER_SECOND).floor();
        let before = step(self);
        self.along = (self.along + dt_ms.max(0.0) / 1000.0 * METERS_PER_SECOND) % self.path.length();
        self.move_drone(cx);
        step(self) != before
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        Self::clear(cx);
    }
}
