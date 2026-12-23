//! Showcase: "Drone flight" (raised lines that face the viewport, with a
//! `line-gradient`): the replay of a made-up drone log around the buttes of
//! Monument Valley.

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_style::geo::LatLng;
use serde_json::{Value, json};

use crate::lab::{Control, ControlValue, HostState, LabEffect, Probe, ProbeCx, ProbeMeta, SegmentOption};

const BASE_STYLE: &str = "satellite-3d";
/// See assets/drone-flight/README.md.
const LOG: &str = include_str!("../../../assets/drone-flight/log.json");
/// Between two entries of the log.
const LOG_SECONDS: f64 = 2.0;

const PATH_SOURCE: &str = "lab-drone-path";
const AHEAD_LAYER: &str = "lab-drone-ahead";
const FLOWN_LAYER: &str = "lab-drone-flown";
const DRONE_SOURCE: &str = "lab-drone";
const PLUMB_LAYER: &str = "lab-drone-plumb";
const DRONE_LAYER: &str = "lab-drone-mark";

const METERS_PER_DEGREE: f64 = 111_320.0;
/// How many times faster than it was flown the replay is.
const PLAYBACK_SPEED: f64 = 15.0;
/// Update the readout at 5 Hz while playing.
const UI_STEPS_PER_SECOND: f64 = 5.0;
/// How many colors the flown path has at most.
const GRADIENT_STOPS: usize = 120;
/// How long the chase camera takes to turn most of the way to the drone's
/// heading, in seconds.
const TURN_SECONDS: f64 = 1.2;

/// What colors the path: its name, unit, and the values at the ends of
/// [`COLORS`].
struct Metric {
    id: &'static str,
    name: &'static str,
    unit: &'static str,
    range: [f64; 2],
}

const METRICS: &[Metric] = &[
    Metric { id: "speed", name: "Speed", unit: "m/s", range: [2.0, 24.0] },
    Metric { id: "altitude", name: "Altitude", unit: "m", range: [0.0, 430.0] },
    Metric { id: "climb", name: "Climb", unit: "m/s", range: [-5.0, 5.0] },
];

const COLORS: [[f64; 3]; 4] = [[40.0, 110.0, 255.0], [30.0, 220.0, 200.0], [255.0, 220.0, 60.0], [255.0, 60.0, 60.0]];

/// Where the drone is at an entry of the log, and how it flies there.
#[derive(Clone, Copy)]
struct Entry {
    /// Longitude, latitude and altitude above the sea, in meters.
    at: [f64; 3],
    /// How far it has flown, in meters.
    flown: f64,
    /// In meters a second.
    speed: f64,
    climb: f64,
}

pub(crate) struct DroneFlightProbe {
    log: Vec<Entry>,
    seconds: f64,
    playing: bool,
    metric: &'static Metric,
    chasing: bool,
    /// The chase camera's, which follows the drone's heading smoothly.
    bearing: f64,
}

impl Default for DroneFlightProbe {
    fn default() -> Self {
        Self { log: read_log(), seconds: 0.0, playing: true, metric: &METRICS[0], chasing: false, bearing: 0.0 }
    }
}

fn read_log() -> Vec<Entry> {
    let places: Vec<[f64; 3]> = serde_json::from_str(LOG).unwrap_or_default();
    let mut log: Vec<Entry> = Vec::with_capacity(places.len());
    for at in places {
        let from = log.last().map_or(Entry { at, flown: 0.0, speed: 0.0, climb: 0.0 }, |entry| *entry);
        let [east, north] = offset(from.at, at);
        let (up, distance) = (at[2] - from.at[2], east.hypot(north).hypot(at[2] - from.at[2]));
        let (speed, climb) = (distance / LOG_SECONDS, up / LOG_SECONDS);
        log.push(Entry { at, flown: from.flown + distance, speed, climb });
    }
    log
}

/// How far east and north `b` is of the near `a`, in meters.
fn offset(a: [f64; 3], b: [f64; 3]) -> [f64; 2] {
    [(b[0] - a[0]) * a[1].to_radians().cos() * METERS_PER_DEGREE, (b[1] - a[1]) * METERS_PER_DEGREE]
}

fn mix(a: f64, b: f64, part: f64) -> f64 {
    a + (b - a) * part
}

impl DroneFlightProbe {
    fn duration(&self) -> f64 {
        self.log.len().saturating_sub(1) as f64 * LOG_SECONDS
    }

    fn at(&self, seconds: f64) -> Entry {
        let index = (seconds / LOG_SECONDS).clamp(0.0, self.log.len().saturating_sub(1) as f64);
        let (from, to) = (self.log[index.floor() as usize], self.log[index.ceil() as usize]);
        let part = index.fract();
        Entry {
            at: [0, 1, 2].map(|axis| mix(from.at[axis], to.at[axis], part)),
            flown: mix(from.flown, to.flown, part),
            speed: mix(from.speed, to.speed, part),
            climb: mix(from.climb, to.climb, part),
        }
    }

    fn value(&self, entry: &Entry) -> f64 {
        match self.metric.id {
            "speed" => entry.speed,
            "climb" => entry.climb,
            _ => entry.at[2] - self.log[0].at[2],
        }
    }

    fn color(&self, entry: &Entry) -> String {
        let [low, high] = self.metric.range;
        let place = ((self.value(entry) - low) / (high - low)).clamp(0.0, 1.0) * (COLORS.len() - 1) as f64;
        let (from, to) = (COLORS[place.floor() as usize], COLORS[place.ceil() as usize]);
        let [r, g, b] = [0, 1, 2].map(|channel| mix(from[channel], to[channel], place.fract()).round());
        format!("rgb({r},{g},{b})")
    }

    /// The `line-gradient` of the path up to the drone, and nothing past it.
    fn gradient(&self) -> Value {
        let length = self.log.last().map_or(1.0, |entry| entry.flown);
        let here = self.at(self.seconds);
        let progress = here.flown / length;
        let mut stops = vec![json!("interpolate"), json!(["linear"]), json!(["line-progress"])];
        let step = self.log.len().div_ceil(GRADIENT_STOPS);
        let mut last = -1.0;
        for entry in self.log.iter().step_by(step).chain([&here]) {
            let at = (entry.flown / length).min(progress);
            if at > last {
                stops.extend([json!(at), json!(self.color(entry))]);
                last = at;
            }
        }
        stops.extend([json!(last + 1e-4), json!("rgba(0,0,0,0)")]);
        Value::Array(stops)
    }

    /// The drone, as a dash along its way, and a plumb line to the ground.
    fn drone(&self) -> Value {
        let line = |part: &str, ends: [[f64; 3]; 2]| {
            json!({
                "type": "Feature",
                "properties": { "part": part },
                "geometry": { "type": "LineString", "coordinates": ends },
            })
        };
        let [lon, lat, up] = self.at(self.seconds).at;
        let ends = [self.at(self.seconds - 0.5).at, self.at(self.seconds + 0.5).at];
        // From well below the ground, which hides it.
        let plumb = [[lon, lat, self.log[0].at[2] - 200.0], [lon, lat, up]];
        json!({ "type": "FeatureCollection", "features": [line("drone", ends), line("plumb", plumb)] })
    }

    fn layers(&self) -> [Value; 4] {
        let line = |id: &str, source: &str, filter: Value, paint: Value| {
            json!({
                "id": id, "type": "line", "source": source, "filter": filter, "paint": paint,
                "layout": {
                    "line-join": "round", "line-cap": "round",
                    "org.maplibre.mlnrs:line-pitch-alignment": "viewport",
                },
            })
        };
        let part = |part: &str| json!(["==", ["get", "part"], part]);
        let ahead = json!({ "line-color": "#ffffff", "line-width": 2, "line-opacity": 0.35 });
        let flown = json!({ "line-width": 6, "line-gradient": self.gradient() });
        let plumb = json!({ "line-color": "#ffffff", "line-width": 1.5, "line-opacity": 0.8 });
        [
            line(AHEAD_LAYER, PATH_SOURCE, json!(true), ahead),
            line(FLOWN_LAYER, PATH_SOURCE, json!(true), flown),
            line(PLUMB_LAYER, DRONE_SOURCE, part("plumb"), plumb),
            line(DRONE_LAYER, DRONE_SOURCE, part("drone"), json!({ "line-color": "#ffffff", "line-width": 13 })),
        ]
    }

    fn clear(cx: &mut ProbeCx<'_>) {
        for layer in [DRONE_LAYER, PLUMB_LAYER, FLOWN_LAYER, AHEAD_LAYER] {
            cx.remove_layer(layer);
        }
        for source in [DRONE_SOURCE, PATH_SOURCE] {
            cx.remove_source(source);
        }
    }

    fn attach(&self, cx: &mut ProbeCx<'_>) {
        Self::clear(cx);
        let path: Vec<[f64; 3]> = self.log.iter().map(|entry| entry.at).collect();
        cx.add_raised_source(PATH_SOURCE, &json!({ "type": "LineString", "coordinates": path }));
        cx.add_raised_source(DRONE_SOURCE, &self.drone());
        for layer in self.layers() {
            cx.add_layer_json(&layer.to_string(), None);
        }
    }

    fn show(&self, cx: &mut ProbeCx<'_>) {
        cx.set_raised_data(DRONE_SOURCE, self.drone());
        cx.set_layer_property(FLOWN_LAYER, "line-gradient", &self.gradient().to_string());
    }

    /// The drone's heading, over long enough that a hover doesn't spin it.
    fn heading(&self) -> Option<f64> {
        let [east, north] = offset(self.at(self.seconds - 4.0).at, self.at(self.seconds + 4.0).at);
        (east.hypot(north) > 5.0).then(|| east.atan2(north).to_degrees())
    }

    fn chase(&self, cx: &mut ProbeCx<'_>, mode: CameraUpdateMode) {
        let [lon, lat, _] = self.at(self.seconds).at;
        look(cx, mode, [lon, lat], 14.6, 72.0, self.bearing);
    }

    fn overview(cx: &mut ProbeCx<'_>) {
        look(cx, CameraUpdateMode::Ease, [-110.0835, 36.9850], 13.7, 66.0, 20.0);
    }
}

fn look(cx: &mut ProbeCx<'_>, mode: CameraUpdateMode, [lon, lat]: [f64; 2], zoom: f64, pitch: f64, bearing: f64) {
    cx.camera(CameraUpdate {
        mode,
        camera: CameraOptions {
            center: LatLng::new(lat, lon).ok(),
            zoom: Some(zoom),
            pitch: Some(pitch),
            bearing: Some(bearing),
            roll: Some(0.0),
            ..Default::default()
        },
        animation: AnimationOptions::new(Duration::from_millis(900)),
        phase: GesturePhase::None,
    });
}

impl Probe for DroneFlightProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "drone-flight",
            title: "Drone flight",
            icon: "plane",
            description: "Replay a flight around the buttes of Monument Valley.",
            needs_tap: false,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let clock = |seconds: f64| format!("{}:{:02}", seconds as u32 / 60, seconds as u32 % 60);
        let here = self.at(self.seconds);
        let Metric { unit, range: [low, high], .. } = self.metric;
        vec![
            Control::play("playback", "Play", "Pause", self.playing),
            Control::slider_display(
                "timeline",
                "Timeline",
                self.seconds,
                0.0,
                self.duration(),
                LOG_SECONDS,
                clock(self.seconds),
            ),
            Control::stat(
                "readout",
                format!(
                    "{:.0} m/s · {:.0} m up · climbing {:+.1} m/s",
                    here.speed,
                    here.at[2] - self.log[0].at[2],
                    here.climb
                ),
            ),
            Control::segmented(
                "metric",
                "Color by",
                self.metric.id,
                METRICS.iter().map(|metric| SegmentOption::new(metric.id, metric.name)).collect(),
            ),
            Control::stat("legend", format!("Blue {low} {unit} · red {high} {unit}")),
            Control::segmented(
                "camera",
                "Camera",
                if self.chasing { "chase" } else { "overview" },
                vec![SegmentOption::new("overview", "Overview"), SegmentOption::new("chase", "Chase")],
            ),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::LoadCatalogStyle(BASE_STYLE));
        self.attach(cx);
        Self::overview(cx);
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("playback", ControlValue::Bool(playing)) => self.playing = playing,
            ("timeline", ControlValue::Number(seconds)) => {
                self.seconds = seconds.clamp(0.0, self.duration());
                self.show(cx);
                if self.chasing {
                    self.bearing = self.heading().unwrap_or(self.bearing);
                    self.chase(cx, CameraUpdateMode::Jump);
                }
            }
            ("metric", ControlValue::String(id)) => {
                self.metric = METRICS.iter().find(|metric| metric.id == id).unwrap_or(self.metric);
                self.show(cx);
            }
            ("camera", ControlValue::String(camera)) => {
                self.chasing = camera == "chase";
                if self.chasing {
                    self.bearing = self.heading().unwrap_or(self.bearing);
                    self.chase(cx, CameraUpdateMode::Jump);
                } else {
                    Self::overview(cx);
                }
            }
            _ => {}
        }
    }

    fn needs_tick(&self) -> bool {
        self.playing
    }

    fn tick(&mut self, dt_ms: f64, cx: &mut ProbeCx<'_>) -> bool {
        let seconds = dt_ms.max(0.0) / 1000.0;
        let step = |at: f64| (at / PLAYBACK_SPEED * UI_STEPS_PER_SECOND).floor();
        let before = step(self.seconds);
        self.seconds = (self.seconds + seconds * PLAYBACK_SPEED) % self.duration();
        self.show(cx);
        if self.chasing {
            if let Some(heading) = self.heading() {
                let turn = (heading - self.bearing + 180.0).rem_euclid(360.0) - 180.0;
                self.bearing += turn * (1.0 - (-seconds / TURN_SECONDS).exp());
            }
            self.chase(cx, CameraUpdateMode::Jump);
        }
        step(self.seconds) != before
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        Self::clear(cx);
    }
}
