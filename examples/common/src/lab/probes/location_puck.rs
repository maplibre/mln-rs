//! Probe for `org.maplibre.location-puck` (`mln-rs-location-puck`).

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_location_puck::LAYER_TYPE;
use mln_style::geo::LatLng;

use crate::lab::{
    ButtonStyle, Control, ControlValue, HostState, LabEffect, Probe, ProbeCategory, ProbeCx, ProbeMeta, QueryHit,
    TapEvent, format_query_hits,
};

const LAYER_ID: &str = "lab-location-puck";
const DEFAULT_LON: f64 = 4.8952;
const DEFAULT_LAT: f64 = 52.3702;

pub(crate) struct LocationPuckProbe {
    lon: f64,
    lat: f64,
    bearing: f64,
    bearing_visible: bool,
    bearing_accuracy: f64,
    accuracy_radius: f64,
    puck_radius: f64,
    perspective_compensation: f64,
    tilt_displacement: f64,
    simulate_walk: bool,
    walk_phase: f64,
    anchor_lon: f64,
    anchor_lat: f64,
    readout: String,
}

impl Default for LocationPuckProbe {
    fn default() -> Self {
        Self {
            lon: DEFAULT_LON,
            lat: DEFAULT_LAT,
            bearing: 35.0,
            bearing_visible: true,
            bearing_accuracy: 28.0,
            accuracy_radius: 85.0,
            puck_radius: 10.0,
            perspective_compensation: 0.85,
            tilt_displacement: 4.0,
            simulate_walk: false,
            walk_phase: 0.0,
            anchor_lon: DEFAULT_LON,
            anchor_lat: DEFAULT_LAT,
            readout: "Tap anywhere on the map to move the puck and test hit-testing.".to_owned(),
        }
    }
}

impl LocationPuckProbe {
    fn attach_layer(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(LAYER_ID);
        let layer = serde_json::json!({
            "id": LAYER_ID,
            "type": LAYER_TYPE,
            "paint": {
                "puck-position": [self.lon, self.lat],
                "puck-bearing": self.bearing,
                "puck-bearing-visible": self.bearing_visible,
                "puck-bearing-accuracy": self.bearing_accuracy,
                "puck-bearing-accuracy-radius": 68,
                "puck-accuracy-radius": self.accuracy_radius,
                "puck-accuracy-border-width": 1.5,
                "puck-radius": self.puck_radius,
                "puck-border-width": 2.5,
                "puck-shadow-radius": 14,
                "puck-perspective-compensation": self.perspective_compensation,
                "puck-tilt-displacement": self.tilt_displacement,
            }
        })
        .to_string();
        cx.add_layer_json(&layer, None);
    }

    fn set_paint(cx: &ProbeCx<'_>, prop: &str, value: &serde_json::Value) {
        cx.set_layer_property(LAYER_ID, prop, &value.to_string());
    }
}

impl Probe for LocationPuckProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "location-puck",
            title: "Location Puck",
            category: ProbeCategory::Layers,
            summary: "Fragment-shader GPS puck with heading sector, meter accuracy circle, terrain occlusion, and antimeridian transitions.",
            checklist: &[
                "Tap the map to animate the puck and check hit-testing readout",
                "Jump to Alps terrain and tilt to verify terrain occlusion & lift",
                "Jump to Antimeridian and tap across 180° for shortest-path wrap",
            ],
            needs_tap: true,
            owns_style: false,
            requires_network_and_cache: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        vec![
            Control::toggle("simulate", "Simulate movement", self.simulate_walk),
            Control::toggle("bearing-visible", "Show heading arrow & sector", self.bearing_visible),
            Control::slider("bearing", "Bearing", self.bearing, 0.0, 360.0, 1.0, "°"),
            Control::slider("bearing-accuracy", "Heading sector", self.bearing_accuracy, 0.0, 90.0, 1.0, "°"),
            Control::slider("accuracy-radius", "Accuracy radius", self.accuracy_radius, 0.0, 300.0, 5.0, " m"),
            Control::slider("puck-radius", "Puck radius", self.puck_radius, 4.0, 22.0, 1.0, " px"),
            Control::slider(
                "perspective",
                "Perspective compensation",
                self.perspective_compensation,
                0.0,
                1.0,
                0.05,
                "",
            ),
            Control::slider("tilt-displacement", "Tilt displacement", self.tilt_displacement, 0.0, 20.0, 1.0, " px"),
            Control::button("jump-terrain", "Jump to Swiss Alps (3D terrain)", ButtonStyle::Secondary),
            Control::button("jump-antimeridian", "Jump to Antimeridian (180°)", ButtonStyle::Secondary),
            Control::readout("status", "Location & Hit Test", &self.readout),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach_layer(cx);
        if let Ok(center) = LatLng::new(self.lat, self.lon) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(15.0),
                    pitch: Some(45.0),
                    ..Default::default()
                },
                animation: AnimationOptions::new(Duration::from_millis(600)),
                phase: GesturePhase::None,
            });
        }
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach_layer(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("simulate", ControlValue::Bool(on)) => {
                self.simulate_walk = on;
                self.anchor_lon = self.lon;
                self.anchor_lat = self.lat;
            }
            ("bearing-visible", ControlValue::Bool(on)) => {
                self.bearing_visible = on;
                Self::set_paint(cx, "puck-bearing-visible", &serde_json::json!(on));
            }
            ("bearing", ControlValue::Number(v)) => {
                self.bearing = v;
                Self::set_paint(cx, "puck-bearing", &serde_json::json!(v));
            }
            ("bearing-accuracy", ControlValue::Number(v)) => {
                self.bearing_accuracy = v;
                Self::set_paint(cx, "puck-bearing-accuracy", &serde_json::json!(v));
            }
            ("accuracy-radius", ControlValue::Number(v)) => {
                self.accuracy_radius = v;
                Self::set_paint(cx, "puck-accuracy-radius", &serde_json::json!(v));
            }
            ("puck-radius", ControlValue::Number(v)) => {
                self.puck_radius = v;
                Self::set_paint(cx, "puck-radius", &serde_json::json!(v));
            }
            ("perspective", ControlValue::Number(v)) => {
                self.perspective_compensation = v;
                Self::set_paint(cx, "puck-perspective-compensation", &serde_json::json!(v));
            }
            ("tilt-displacement", ControlValue::Number(v)) => {
                self.tilt_displacement = v;
                Self::set_paint(cx, "puck-tilt-displacement", &serde_json::json!(v));
            }
            ("jump-terrain", ControlValue::Trigger) => {
                self.lon = 7.7491;
                self.lat = 46.0207;
                self.anchor_lon = self.lon;
                self.anchor_lat = self.lat;
                cx.emit(LabEffect::LoadCatalogStyle("liberty-3d"));
                if let Ok(center) = LatLng::new(self.lat, self.lon) {
                    cx.camera(CameraUpdate {
                        mode: CameraUpdateMode::Jump,
                        camera: CameraOptions {
                            center: Some(center),
                            zoom: Some(13.5),
                            pitch: Some(68.0),
                            bearing: Some(215.0),
                            ..Default::default()
                        },
                        ..Default::default()
                    });
                }
                self.readout = "Moved to Zermatt (3D terrain). Orbit to check terrain occlusion.".to_owned();
            }
            ("jump-antimeridian", ControlValue::Trigger) => {
                self.lon = 179.92;
                self.lat = -16.82;
                self.anchor_lon = self.lon;
                self.anchor_lat = self.lat;
                Self::set_paint(cx, "puck-position", &serde_json::json!([self.lon, self.lat]));
                if let Ok(center) = LatLng::new(self.lat, 180.0) {
                    cx.camera(CameraUpdate {
                        mode: CameraUpdateMode::Jump,
                        camera: CameraOptions {
                            center: Some(center),
                            zoom: Some(11.0),
                            pitch: Some(0.0),
                            bearing: Some(0.0),
                            ..Default::default()
                        },
                        ..Default::default()
                    });
                }
                self.readout = "Moved near 180° longitude (Taveuni). Tap across the meridian.".to_owned();
            }
            _ => {}
        }
    }

    fn on_tap(&mut self, tap: TapEvent, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::QueryRenderedFeatures { screen: tap.screen, layers: Some(vec![LAYER_ID.to_owned()]) });
        if let Some(pos) = tap.lng_lat {
            let dlon = pos.longitude() - self.lon;
            let dlat = pos.latitude() - self.lat;
            if dlon.abs() > 1e-7 || dlat.abs() > 1e-7 {
                self.bearing = dlon.atan2(dlat).to_degrees().rem_euclid(360.0);
                Self::set_paint(cx, "puck-bearing", &serde_json::json!(self.bearing));
            }
            self.lon = pos.longitude();
            self.lat = pos.latitude();
            self.anchor_lon = self.lon;
            self.anchor_lat = self.lat;
            Self::set_paint(cx, "puck-position", &serde_json::json!([self.lon, self.lat]));
            self.readout = format!("Puck -> {:.5}, {:.5} (bearing {:.0}°)", self.lat, self.lon, self.bearing);
        }
    }

    fn on_query_result(&mut self, tap: TapEvent, hits: &[QueryHit], _cx: &mut ProbeCx<'_>) {
        if !hits.is_empty() {
            self.readout = format!("Hit puck!\n{}", format_query_hits(tap.screen, tap.lng_lat, hits));
        }
    }

    fn needs_tick(&self) -> bool {
        self.simulate_walk
    }

    fn tick(&mut self, dt_ms: f64, cx: &mut ProbeCx<'_>) {
        self.walk_phase = (self.walk_phase + dt_ms * 0.0012).rem_euclid(std::f64::consts::TAU);
        let radius_deg = 0.0025;
        let lon = self.anchor_lon + radius_deg * self.walk_phase.cos();
        let lat = self.anchor_lat + radius_deg * 0.65 * self.walk_phase.sin();
        let tangent_x = -radius_deg * self.walk_phase.sin();
        let tangent_y = radius_deg * 0.65 * self.walk_phase.cos();
        self.lon = lon;
        self.lat = lat;
        self.bearing = tangent_x.atan2(tangent_y).to_degrees().rem_euclid(360.0);
        Self::set_paint(cx, "puck-position", &serde_json::json!([self.lon, self.lat]));
        Self::set_paint(cx, "puck-bearing", &serde_json::json!(self.bearing));
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        self.simulate_walk = false;
        cx.remove_layer(LAYER_ID);
    }
}
