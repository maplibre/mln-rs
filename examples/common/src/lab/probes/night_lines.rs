//! Showcase: "Neon & watercolor" (`mln-rs-image-process`).
//!
//! Real OpenFreeMap vector tiles routed through offscreen image-processing
//! targets for two distinct stylized looks:
//! - **Neon**: Tokyo railways and expressways with drop-shadow `offset`,
//!   high-precision `blur`, and incandescent `ramp`.
//! - **Watercolor**: Stockholm archipelago on warm cotton paper with
//!   `high`-precision `blur`, map-anchored `adaptive` `noise`, `threshold`,
//!   inner pigment `high-pass`, standalone `gradient`, and `viewport` paper
//!   grain.

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_image_process::LAYER_TYPE;
use mln_style::geo::LatLng;

use crate::lab::{Control, ControlValue, HostState, LabEffect, Probe, ProbeCx, ProbeMeta, SegmentOption};

const ACCENT_PRESETS: &[&str] = &["#f59e0b", "#38bdf8", "#ec4899", "#22c55e", "#a78bfa"];

/// Returns `(neon_halo_rgba, watercolor_pigment_edge)` tuned to `accent`.
fn palette_tones(accent: &str) -> (&'static str, &'static str) {
    match accent {
        "#38bdf8" => ("rgba(14, 116, 144, 0.55)", "#155e75"),
        "#ec4899" => ("rgba(157, 23, 77, 0.55)", "#831843"),
        "#22c55e" => ("rgba(22, 101, 52, 0.55)", "#166534"),
        "#a78bfa" => ("rgba(91, 33, 182, 0.55)", "#4c1d95"),
        _ => ("rgba(180, 83, 9, 0.55)", "#92400e"),
    }
}

pub(crate) struct NightLinesProbe {
    pub(crate) look: String,
    spread: f64,
    accent: String,
}

impl Default for NightLinesProbe {
    fn default() -> Self {
        Self { look: "neon".to_owned(), spread: 10.0, accent: "#f59e0b".to_owned() }
    }
}

impl NightLinesProbe {
    pub(crate) fn build_style_json(&self) -> String {
        let (neon_halo, pigment_edge) = palette_tones(&self.accent);
        let (name, targets, layers) = if self.look == "watercolor" {
            let soften = self.spread.max(2.0);
            (
                "OpenFreeMap · Watercolor",
                serde_json::json!([
                    { "id": "water-raw", "precision": "standard" },
                    { "id": "water-wash", "precision": "high" },
                    { "id": "parks-raw", "precision": "standard" }
                ]),
                serde_json::json!([
                    { "id": "paper-bg", "type": "background", "paint": { "background-color": "#f4ede1" } },
                    {
                        "id": "paper-vignette",
                        "type": LAYER_TYPE,
                        "org.maplibre:operations": [
                            { "type": "gradient", "kind": "radial", "center": [0, 0] },
                            { "type": "color", "color": "#d9ccb4" },
                            { "type": "opacity", "value": 0.28 }
                        ]
                    },
                    {
                        "id": "parks-source",
                        "type": "fill",
                        "source": "openmaptiles",
                        "source-layer": "landcover",
                        "filter": ["in", ["get", "class"], ["literal", ["wood", "grass", "wetland"]]],
                        "org.maplibre:destination-target": "parks-raw",
                        "paint": { "fill-color": "#ffffff" }
                    },
                    {
                        "id": "parks-wash",
                        "type": LAYER_TYPE,
                        "org.maplibre:source-target": "parks-raw",
                        "org.maplibre:operations": [
                            { "type": "blur", "size": (soften * 0.55).max(2.0) },
                            { "type": "noise", "size": 16, "amount": 0.24, "anchor": "adaptive" },
                            { "type": "threshold", "cutoff": 0.48 },
                            { "type": "color", "color": "#9ab58a" },
                            { "type": "opacity", "value": 0.42 }
                        ]
                    },
                    {
                        "id": "water-source",
                        "type": "fill",
                        "source": "openmaptiles",
                        "source-layer": "water",
                        "org.maplibre:destination-target": "water-raw",
                        "paint": { "fill-color": "#ffffff" }
                    },
                    {
                        "id": "water-shape",
                        "type": LAYER_TYPE,
                        "org.maplibre:source-target": "water-raw",
                        "org.maplibre:destination-target": "water-wash",
                        "org.maplibre:operations": [
                            { "type": "blur", "size": soften },
                            { "type": "noise", "size": 18, "amount": 0.28, "anchor": "adaptive" },
                            { "type": "threshold", "cutoff": 0.5 }
                        ]
                    },
                    {
                        "id": "water-fill",
                        "type": LAYER_TYPE,
                        "org.maplibre:source-target": "water-wash",
                        "org.maplibre:operations": [
                            { "type": "noise", "size": 28, "amount": 0.22, "anchor": "adaptive" },
                            { "type": "color", "color": self.accent },
                            { "type": "opacity", "value": 0.68 }
                        ]
                    },
                    {
                        "id": "water-pigment-edge",
                        "type": LAYER_TYPE,
                        "org.maplibre:source-target": "water-wash",
                        "org.maplibre:operations": [
                            { "type": "high-pass", "size": (soften * 0.45).max(2.5) },
                            { "type": "color", "color": pigment_edge },
                            { "type": "opacity", "value": 0.65 }
                        ]
                    },
                    {
                        "id": "roads-ink",
                        "type": "line",
                        "source": "openmaptiles",
                        "source-layer": "transportation",
                        "filter": ["in", ["get", "class"], ["literal", ["motorway", "trunk", "primary", "secondary"]]],
                        "layout": { "line-cap": "round", "line-join": "round" },
                        "paint": {
                            "line-color": "#645341",
                            "line-opacity": 0.55,
                            "line-width": [
                                "interpolate", ["linear"], ["zoom"],
                                10, 0.7,
                                14, 1.8
                            ]
                        }
                    },
                    {
                        "id": "paper-grain",
                        "type": LAYER_TYPE,
                        "org.maplibre:operations": [
                            { "type": "gradient", "kind": "linear", "length": 100_000 },
                            { "type": "noise", "size": 4, "amount": 0.35, "anchor": "viewport" },
                            { "type": "color", "color": "#7a6852" },
                            { "type": "opacity", "value": 0.08 }
                        ]
                    }
                ]),
            )
        } else {
            (
                "OpenFreeMap · Neon",
                serde_json::json!([{ "id": "transit", "precision": "high" }]),
                serde_json::json!([
                    { "id": "bg", "type": "background", "paint": { "background-color": "#090d16" } },
                    {
                        "id": "water",
                        "type": "fill",
                        "source": "openmaptiles",
                        "source-layer": "water",
                        "paint": { "fill-color": "#050810" }
                    },
                    {
                        "id": "parks",
                        "type": "fill",
                        "source": "openmaptiles",
                        "source-layer": "park",
                        "paint": { "fill-color": "#0c1520" }
                    },
                    {
                        "id": "buildings",
                        "type": "fill",
                        "source": "openmaptiles",
                        "source-layer": "building",
                        "paint": { "fill-color": "#111928", "fill-opacity": 0.85 }
                    },
                    {
                        "id": "local-streets",
                        "type": "line",
                        "source": "openmaptiles",
                        "source-layer": "transportation",
                        "filter": ["in", ["get", "class"], ["literal", ["secondary", "tertiary", "minor"]]],
                        "paint": { "line-color": "#1d293c", "line-width": 0.9 }
                    },
                    {
                        "id": "glow-source",
                        "type": "line",
                        "source": "openmaptiles",
                        "source-layer": "transportation",
                        "filter": ["in", ["get", "class"], ["literal", ["motorway", "trunk", "primary", "rail", "transit"]]],
                        "layout": { "line-cap": "round", "line-join": "round" },
                        "org.maplibre:destination-target": "transit",
                        "paint": {
                            "line-color": "#ffffff",
                            "line-width": [
                                "interpolate", ["linear"], ["zoom"],
                                10, 2.6,
                                14, 5.6
                            ]
                        }
                    },
                    {
                        "id": "glow-shadow",
                        "type": LAYER_TYPE,
                        "org.maplibre:source-target": "transit",
                        "org.maplibre:operations": [
                            { "type": "offset", "translate": [3, 4] },
                            { "type": "blur", "size": (self.spread * 0.65).max(2.0) },
                            { "type": "color", "color": "#02040a" },
                            { "type": "opacity", "value": 0.78 }
                        ]
                    },
                    {
                        "id": "glow-ramp",
                        "type": LAYER_TYPE,
                        "org.maplibre:source-target": "transit",
                        "org.maplibre:operations": [
                            { "type": "blur", "size": self.spread },
                            {
                                "type": "ramp",
                                "stops": [
                                    [0.0, "rgba(0, 0, 0, 0)"],
                                    [0.16, neon_halo],
                                    [0.54, self.accent],
                                    [0.92, "#fff9eb"]
                                ]
                            }
                        ]
                    },
                    {
                        "id": "road-cores",
                        "type": "line",
                        "source": "openmaptiles",
                        "source-layer": "transportation",
                        "filter": ["in", ["get", "class"], ["literal", ["motorway", "trunk", "primary", "rail", "transit"]]],
                        "layout": { "line-cap": "round", "line-join": "round" },
                        "paint": {
                            "line-color": "#fffaf0",
                            "line-opacity": 0.78,
                            "line-width": [
                                "interpolate", ["linear"], ["zoom"],
                                10, 0.75,
                                14, 1.6
                            ]
                        }
                    }
                ]),
            )
        };

        serde_json::json!({
            "version": 8,
            "name": name,
            "org.maplibre:targets": targets,
            "sources": {
                "openmaptiles": {
                    "type": "vector",
                    "url": "https://tiles.openfreemap.org/planet"
                }
            },
            "layers": layers
        })
        .to_string()
    }

    fn reload(&self, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::LoadStyleJson { json: self.build_style_json(), dark: self.look != "watercolor" });
    }

    fn move_to_scene(&self, cx: &mut ProbeCx<'_>, animate: bool) {
        let (lat, lon, zoom) = if self.look == "watercolor" {
            (59.3293, 18.0686, 11.4) // Stockholm archipelago
        } else {
            (35.6762, 139.7503, 12.2) // Central Tokyo rail & expressways
        };
        if let Ok(center) = LatLng::new(lat, lon) {
            cx.camera(CameraUpdate {
                mode: if animate { CameraUpdateMode::Ease } else { CameraUpdateMode::Jump },
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(zoom),
                    pitch: Some(0.0),
                    bearing: Some(0.0),
                    ..Default::default()
                },
                animation: AnimationOptions::new(Duration::from_millis(if animate { 650 } else { 0 })),
                phase: GesturePhase::None,
            });
        }
    }
}

impl Probe for NightLinesProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "night-lines",
            title: "Neon & watercolor",
            icon: "sparkles",
            description: "Tokyo neon rails and Stockholm watercolor on live tiles.",
            needs_tap: false,
            owns_style: true,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let (spread_label, accent_label) =
            if self.look == "watercolor" { ("Wash soften", "Pigment") } else { ("Glow spread", "Neon color") };
        vec![
            Control::segmented(
                "look",
                "Look",
                &self.look,
                vec![SegmentOption::new("neon", "Neon"), SegmentOption::new("watercolor", "Watercolor")],
            ),
            Control::slider("spread", spread_label, self.spread, 2.0, 24.0, 1.0, " px"),
            Control::swatches("accent", accent_label, &self.accent, ACCENT_PRESETS),
            Control::stat("source", "Live OpenFreeMap vector tiles (OpenStreetMap)"),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.reload(cx);
        self.move_to_scene(cx, false);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("look", ControlValue::String(v)) => {
                self.look = v;
                if self.look == "watercolor" && self.accent == "#f59e0b" {
                    self.accent = "#38bdf8".to_owned();
                } else if self.look == "neon" && self.accent == "#38bdf8" {
                    self.accent = "#f59e0b".to_owned();
                }
                self.reload(cx);
                self.move_to_scene(cx, true);
            }
            ("spread", ControlValue::Number(v)) => {
                self.spread = v;
                self.reload(cx);
            }
            ("accent", ControlValue::String(v)) => {
                self.accent = v;
                self.reload(cx);
            }
            _ => {}
        }
    }
}
