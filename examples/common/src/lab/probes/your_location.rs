//! Showcase: "Your location" (`mln-rs-location-puck`).
//!
//! A simulated walk across the Brooklyn Bridge into Lower Manhattan, plus
//! quick jumps to 3D Alps terrain and the Date Line.

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_location_puck::LAYER_TYPE;
use mln_style::geo::LatLng;

use crate::lab::{Control, ControlValue, HostState, LabEffect, Probe, ProbeCx, ProbeMeta, SegmentOption, TapEvent};

const PUCK_LAYER: &str = "lab-your-location-puck";
const ROUTE_SOURCE: &str = "lab-your-location-route";
const ROUTE_LAYER: &str = "lab-your-location-route-line";

/// Brooklyn Bridge pedestrian promenade waypoints into City Hall Park.
const BROOKLYN_WALK: &[[f64; 2]] = &[
    [-73.9901, 40.7003],
    [-73.9922, 40.7019],
    [-73.9946, 40.7040],
    [-73.9969, 40.7061],
    [-73.9992, 40.7082],
    [-74.0014, 40.7102],
    [-74.0035, 40.7118],
    [-74.0056, 40.7128],
];

pub(crate) struct YourLocationProbe {
    place: String,
    follow: String,
    signal: String,
    playing: bool,
    position: [f64; 2],
    bearing: f64,
    walk_progress: f64,
    elapsed_ms: f64,
}

impl Default for YourLocationProbe {
    fn default() -> Self {
        let start = BROOKLYN_WALK[0];
        Self {
            place: "brooklyn".to_owned(),
            follow: "free".to_owned(),
            signal: "strong".to_owned(),
            playing: true,
            position: start,
            bearing: 318.0,
            walk_progress: 0.0,
            elapsed_ms: 0.0,
        }
    }
}

impl YourLocationProbe {
    fn accuracy_m(&self) -> f64 {
        if self.signal == "weak" { 110.0 } else { 36.0 }
    }

    fn bearing_accuracy(&self) -> f64 {
        if self.signal == "weak" { 75.0 } else { 32.0 }
    }

    fn route_json() -> String {
        serde_json::json!({
            "type": "geojson",
            "data": {
                "type": "Feature",
                "geometry": { "type": "LineString", "coordinates": BROOKLYN_WALK },
                "properties": {}
            }
        })
        .to_string()
    }

    pub(crate) fn puck_layer_json(&self) -> String {
        serde_json::json!({
            "id": PUCK_LAYER,
            "type": LAYER_TYPE,
            "paint": {
                "puck-position": self.position,
                "puck-bearing": self.bearing,
                "puck-bearing-visible": true,
                "puck-bearing-accuracy": self.bearing_accuracy(),
                "puck-bearing-accuracy-radius": 68.0,
                "puck-accuracy-radius": self.accuracy_m(),
                "puck-accuracy-border-width": 1.5,
                "puck-color": "#0F5C99",
                "puck-radius": 10.0,
                "puck-border-width": 2.5,
                "puck-shadow-radius": 14.0,
                "puck-perspective-compensation": 0.85,
                "puck-tilt-displacement": 4.0
            }
        })
        .to_string()
    }

    fn attach(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(PUCK_LAYER);
        cx.remove_layer(ROUTE_LAYER);
        cx.remove_source(ROUTE_SOURCE);

        if self.place == "brooklyn" {
            cx.add_source_json(ROUTE_SOURCE, &Self::route_json());
            let route = serde_json::json!({
                "id": ROUTE_LAYER,
                "type": "line",
                "source": ROUTE_SOURCE,
                "layout": { "line-cap": "round", "line-join": "round" },
                "paint": {
                    "line-color": "#0F5C99",
                    "line-width": 4,
                    "line-opacity": 0.45,
                    "line-dasharray": [2, 2]
                }
            })
            .to_string();
            cx.add_layer_json(&route, None);
        }

        cx.add_layer_json(&self.puck_layer_json(), None);
    }

    fn sync_puck(&self, cx: &mut ProbeCx<'_>) {
        cx.set_layer_property(PUCK_LAYER, "puck-position", &serde_json::json!(self.position).to_string());
        cx.set_layer_property(PUCK_LAYER, "puck-bearing", &format!("{:.1}", self.bearing));
        if self.follow != "free"
            && let Ok(center) = LatLng::new(self.position[1], self.position[0])
        {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    bearing: (self.follow == "heading").then_some(self.bearing),
                    ..Default::default()
                },
                animation: AnimationOptions::new(Duration::from_millis(260)),
                phase: GesturePhase::None,
            });
        }
    }

    fn jump_to_place(&mut self, cx: &mut ProbeCx<'_>) {
        let (lon, lat, zoom, pitch, bearing) = match self.place.as_str() {
            "alps" => {
                self.playing = false;
                cx.emit(LabEffect::LoadCatalogStyle("liberty-3d"));
                (7.7491, 46.0207, 13.4, 65.0, 215.0) // Zermatt / Matterhorn
            }
            "dateline" => {
                self.playing = false;
                (179.96, -16.82, 11.2, 0.0, 90.0) // Taveuni 180° meridian
            }
            _ => {
                self.walk_progress = 0.0;
                self.playing = true;
                (BROOKLYN_WALK[0][0], BROOKLYN_WALK[0][1], 14.6, 42.0, 318.0)
            }
        };
        self.position = [lon, lat];
        self.bearing = bearing;
        self.attach(cx);
        if let Ok(center) = LatLng::new(lat, lon) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Fly,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(zoom),
                    pitch: Some(pitch),
                    bearing: Some(bearing),
                    ..Default::default()
                },
                animation: AnimationOptions::default(),
                phase: GesturePhase::None,
            });
        }
    }
}

impl Probe for YourLocationProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "your-location",
            title: "Your location",
            icon: "navigation",
            description: "Simulated walk across the Brooklyn Bridge or tap anywhere.",
            needs_tap: true,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        vec![
            Control::play("play", "Walk route", "Pause walk", self.playing),
            Control::segmented(
                "follow",
                "Camera",
                &self.follow,
                vec![
                    SegmentOption::new("free", "Free").with_icon("hand"),
                    SegmentOption::new("follow", "Follow").with_icon("locate-fixed"),
                    SegmentOption::new("heading", "Heading").with_icon("navigation"),
                ],
            ),
            Control::segmented(
                "signal",
                "GPS signal",
                &self.signal,
                vec![SegmentOption::new("strong", "Strong"), SegmentOption::new("weak", "Weak")],
            ),
            Control::segmented(
                "place",
                "Location",
                &self.place,
                vec![
                    SegmentOption::new("brooklyn", "Brooklyn"),
                    SegmentOption::new("alps", "Alps 3D"),
                    SegmentOption::new("dateline", "Date Line"),
                ],
            ),
            Control::stat("source", "Simulated GPS walk · Tap map to move puck"),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.jump_to_place(cx);
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("play", ControlValue::Trigger | ControlValue::Bool(_)) => {
                self.playing = !self.playing;
                self.elapsed_ms = 0.0;
            }
            ("follow", ControlValue::String(v)) => {
                self.follow = v;
                self.sync_puck(cx);
            }
            ("signal", ControlValue::String(v)) => {
                self.signal = v;
                cx.set_layer_property(PUCK_LAYER, "puck-accuracy-radius", &format!("{:.1}", self.accuracy_m()));
                cx.set_layer_property(PUCK_LAYER, "puck-bearing-accuracy", &format!("{:.1}", self.bearing_accuracy()));
            }
            ("place", ControlValue::String(v)) => {
                self.place = v;
                self.jump_to_place(cx);
            }
            _ => {}
        }
    }

    fn on_tap(&mut self, tap: TapEvent, cx: &mut ProbeCx<'_>) {
        if let Some(pos) = tap.lng_lat {
            let prev = self.position;
            let next = [pos.longitude(), pos.latitude()];
            let dx = next[0] - prev[0];
            let dy = next[1] - prev[1];
            if dx.hypot(dy) > 1e-6 {
                self.bearing = dx.atan2(dy).to_degrees().rem_euclid(360.0);
            }
            self.position = next;
            self.playing = false;
            self.sync_puck(cx);
        }
    }

    fn needs_tick(&self) -> bool {
        self.playing
    }

    fn tick(&mut self, dt_ms: f64, cx: &mut ProbeCx<'_>) {
        self.elapsed_ms += dt_ms;
        if self.elapsed_ms < 220.0 {
            return;
        }
        let step = (self.elapsed_ms / 1000.0) * 0.25;
        self.elapsed_ms = 0.0;

        if self.place == "dateline" {
            let mut lon = self.position[0] + 0.025;
            if lon > 180.0 {
                lon -= 360.0;
            }
            self.position[0] = lon;
            self.bearing = 90.0;
            self.sync_puck(cx);
            return;
        }

        let segments = (BROOKLYN_WALK.len() - 1) as f64;
        self.walk_progress = (self.walk_progress + step) % segments;
        let idx = (self.walk_progress.floor() as usize).min(BROOKLYN_WALK.len() - 2);
        let t = self.walk_progress - idx as f64;
        let a = BROOKLYN_WALK[idx];
        let b = BROOKLYN_WALK[idx + 1];
        self.position = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        self.bearing = (b[0] - a[0]).atan2(b[1] - a[1]).to_degrees().rem_euclid(360.0);
        self.sync_puck(cx);
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        self.playing = false;
        cx.remove_layer(PUCK_LAYER);
        cx.remove_layer(ROUTE_LAYER);
        cx.remove_source(ROUTE_SOURCE);
    }
}
