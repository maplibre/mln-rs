//! Probe for `org.maplibre.ngon` (`mln-rs-ngon`).

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_ngon::LAYER_TYPE;
use mln_style::geo::LatLng;

use crate::lab::{
    ChoiceOption, Control, ControlValue, HostState, LabEffect, Probe, ProbeCategory, ProbeCx, ProbeMeta, QueryHit,
    TapEvent, format_query_hits,
};

const SOURCE_ID: &str = "lab-ngon-points";
const LAYER_ID: &str = "lab-ngon-layer";

pub(crate) struct NgonProbe {
    data_driven_corners: bool,
    corners: f64,
    radius: f64,
    rotate: f64,
    stroke_width: f64,
    blur: f64,
    pitch_alignment: String,
    pitch_scale: String,
    readout: String,
}

impl Default for NgonProbe {
    fn default() -> Self {
        Self {
            data_driven_corners: true,
            corners: 6.0,
            radius: 18.0,
            rotate: 0.0,
            stroke_width: 2.5,
            blur: 0.0,
            pitch_alignment: "viewport".to_owned(),
            pitch_scale: "map".to_owned(),
            readout: "Tap any polygon to verify rendered-feature hit-testing (stroke included).".to_owned(),
        }
    }
}

impl NgonProbe {
    fn source_json() -> String {
        let palette = ["#e63946", "#f4a261", "#2a9d8f", "#457b9d", "#8338ec", "#ff006e", "#3a86ff", "#fb5607"];
        let mut features = Vec::new();
        let center_lon = 4.8952;
        let center_lat = 52.3702;
        for i in 0..8usize {
            let angle = (i as f64 / 8.0) * std::f64::consts::TAU;
            let sides = (i + 3) as u32;
            let lon = center_lon + 0.012 * angle.cos();
            let lat = center_lat + 0.0075 * angle.sin();
            features.push(serde_json::json!({
                "type": "Feature",
                "id": sides,
                "geometry": { "type": "Point", "coordinates": [lon, lat] },
                "properties": {
                    "name": format!("{sides}-gon"),
                    "sides": sides,
                    "color": palette[i % palette.len()],
                }
            }));
        }
        serde_json::json!({
            "type": "geojson",
            "data": { "type": "FeatureCollection", "features": features }
        })
        .to_string()
    }

    fn corners_expr(&self) -> serde_json::Value {
        if self.data_driven_corners { serde_json::json!(["get", "sides"]) } else { serde_json::json!(self.corners) }
    }

    fn attach(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(LAYER_ID);
        cx.remove_source(SOURCE_ID);
        cx.add_source_json(SOURCE_ID, &Self::source_json());
        let layer = serde_json::json!({
            "id": LAYER_ID,
            "type": LAYER_TYPE,
            "source": SOURCE_ID,
            "paint": {
                "ngon-corners": self.corners_expr(),
                "ngon-radius": self.radius,
                "ngon-rotate": self.rotate,
                "ngon-color": ["get", "color"],
                "ngon-stroke-width": self.stroke_width,
                "ngon-stroke-color": "#111827",
                "ngon-blur": self.blur,
                "ngon-pitch-alignment": self.pitch_alignment,
                "ngon-pitch-scale": self.pitch_scale,
            }
        })
        .to_string();
        cx.add_layer_json(&layer, None);
    }

    fn set_paint(cx: &ProbeCx<'_>, prop: &str, value: &serde_json::Value) {
        cx.set_layer_property(LAYER_ID, prop, &value.to_string());
    }
}

impl Probe for NgonProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "ngon",
            title: "N-gon Polygons",
            category: ProbeCategory::Layers,
            summary: "Regular 3–360 sided polygons at GeoJSON points with data-driven corners, rotation, stroke, and pitch alignment.",
            checklist: &[
                "Toggle data-driven corners (3-gon to 10-gon) vs uniform slider",
                "Tilt the map and flip pitch alignment between viewport and map",
                "Tap a polygon edge to verify stroke hit-testing",
            ],
            needs_tap: true,
            owns_style: false,
            requires_network_and_cache: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        vec![
            Control::toggle("data-driven", "Data-driven corners (3..10)", self.data_driven_corners),
            Control::slider("corners", "Uniform corners", self.corners, 3.0, 12.0, 1.0, ""),
            Control::slider("radius", "Radius", self.radius, 6.0, 48.0, 1.0, " px"),
            Control::slider("rotate", "Rotate", self.rotate, 0.0, 360.0, 5.0, "°"),
            Control::slider("stroke", "Stroke width", self.stroke_width, 0.0, 10.0, 0.5, " px"),
            Control::slider("blur", "Edge blur", self.blur, 0.0, 1.0, 0.05, ""),
            Control::choice(
                "pitch-alignment",
                "Pitch alignment",
                &self.pitch_alignment,
                vec![ChoiceOption::new("viewport", "Viewport"), ChoiceOption::new("map", "Map")],
            ),
            Control::choice(
                "pitch-scale",
                "Pitch scale",
                &self.pitch_scale,
                vec![ChoiceOption::new("map", "Map"), ChoiceOption::new("viewport", "Viewport")],
            ),
            Control::readout("hit", "Hit Test", &self.readout),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
        if let Ok(center) = LatLng::new(52.3702, 4.8952) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(13.2),
                    pitch: Some(35.0),
                    ..Default::default()
                },
                animation: AnimationOptions::new(Duration::from_millis(500)),
                phase: GesturePhase::None,
            });
        }
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("data-driven", ControlValue::Bool(on)) => {
                self.data_driven_corners = on;
                Self::set_paint(cx, "ngon-corners", &self.corners_expr());
            }
            ("corners", ControlValue::Number(v)) => {
                self.corners = v;
                self.data_driven_corners = false;
                Self::set_paint(cx, "ngon-corners", &serde_json::json!(v));
            }
            ("radius", ControlValue::Number(v)) => {
                self.radius = v;
                Self::set_paint(cx, "ngon-radius", &serde_json::json!(v));
            }
            ("rotate", ControlValue::Number(v)) => {
                self.rotate = v;
                Self::set_paint(cx, "ngon-rotate", &serde_json::json!(v));
            }
            ("stroke", ControlValue::Number(v)) => {
                self.stroke_width = v;
                Self::set_paint(cx, "ngon-stroke-width", &serde_json::json!(v));
            }
            ("blur", ControlValue::Number(v)) => {
                self.blur = v;
                Self::set_paint(cx, "ngon-blur", &serde_json::json!(v));
            }
            ("pitch-alignment", ControlValue::String(v)) => {
                self.pitch_alignment = v;
                Self::set_paint(cx, "ngon-pitch-alignment", &serde_json::json!(self.pitch_alignment));
            }
            ("pitch-scale", ControlValue::String(v)) => {
                self.pitch_scale = v;
                Self::set_paint(cx, "ngon-pitch-scale", &serde_json::json!(self.pitch_scale));
            }
            _ => {}
        }
    }

    fn on_tap(&mut self, tap: TapEvent, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::QueryRenderedFeatures { screen: tap.screen, layers: Some(vec![LAYER_ID.to_owned()]) });
    }

    fn on_query_result(&mut self, tap: TapEvent, hits: &[QueryHit], _cx: &mut ProbeCx<'_>) {
        self.readout = format_query_hits(tap.screen, tap.lng_lat, hits);
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.remove_layer(LAYER_ID);
        cx.remove_source(SOURCE_ID);
    }
}
