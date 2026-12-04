//! Probe for `org.maplibre.mix-color` and `org.maplibre.contrast-color`
//! (`mln-rs-color-expressions`).

use mln_color_expressions::{CONTRAST_COLOR_EXPRESSION, MIX_COLOR_EXPRESSION};
use mln_engine::camera::{CameraOptions, CameraUpdate, CameraUpdateMode};
use mln_style::geo::LatLng;

use crate::lab::{ChoiceOption, Control, ControlValue, HostState, LabEffect, Probe, ProbeCategory, ProbeCx, ProbeMeta};

const PRESET_COLORS: [&str; 6] = ["#0f172a", "#2563eb", "#16a34a", "#f59e0b", "#ef4444", "#f8fafc"];

pub(crate) struct ColorExpressionsProbe {
    color_a: String,
    color_b: String,
    mix_t: f64,
    contrast_mode: String,
}

impl Default for ColorExpressionsProbe {
    fn default() -> Self {
        Self {
            color_a: "#0f172a".to_owned(),
            color_b: "#f59e0b".to_owned(),
            mix_t: 0.5,
            contrast_mode: "bw".to_owned(),
        }
    }
}

impl ColorExpressionsProbe {
    pub(crate) fn build_style_json(&self) -> String {
        // 5 vertical swatch columns plus one central live-mixed card at mix_t.
        let mut poly_features = Vec::new();
        let mut label_features = Vec::new();
        let stops = [0.0, 0.25, 0.5, 0.75, 1.0];
        for (i, stop) in stops.iter().enumerate() {
            let x0 = -50.0 + (i as f64) * 20.0;
            let x1 = x0 + 18.0;
            poly_features.push(serde_json::json!({
                "type": "Feature",
                "geometry": { "type": "Polygon", "coordinates": [[[x0, 5.0], [x1, 5.0], [x1, 35.0], [x0, 35.0], [x0, 5.0]]] },
                "properties": { "t": stop }
            }));
            label_features.push(serde_json::json!({
                "type": "Feature",
                "geometry": { "type": "Point", "coordinates": [f64::midpoint(x0, x1), 20.0] },
                "properties": { "t": stop, "label": format!("t = {stop:.2}") }
            }));
        }
        // Bottom live-mix card controlled by `mix_t`.
        poly_features.push(serde_json::json!({
            "type": "Feature",
            "geometry": { "type": "Polygon", "coordinates": [[[-50.0, -32.0], [48.0, -32.0], [48.0, -4.0], [-50.0, -4.0], [-50.0, -32.0]]] },
            "properties": { "t": self.mix_t }
        }));
        label_features.push(serde_json::json!({
            "type": "Feature",
            "geometry": { "type": "Point", "coordinates": [-1.0, -18.0] },
            "properties": { "t": self.mix_t, "label": format!("Live mix t = {:.2} ({} -> {})", self.mix_t, self.color_a, self.color_b) }
        }));

        let mixed = serde_json::json!([MIX_COLOR_EXPRESSION, self.color_a, self.color_b, ["get", "t"]]);
        let text_color = if self.contrast_mode == "custom" {
            serde_json::json!([CONTRAST_COLOR_EXPRESSION, mixed, "#fef08a", "#1e1b4b"])
        } else {
            serde_json::json!([CONTRAST_COLOR_EXPRESSION, mixed])
        };

        serde_json::json!({
            "version": 8,
            "name": "Color Expressions Lab",
            "sources": {
                "swatches": { "type": "geojson", "data": { "type": "FeatureCollection", "features": poly_features } },
                "labels": { "type": "geojson", "data": { "type": "FeatureCollection", "features": label_features } }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "#111827" } },
                {
                    "id": "swatch-fills",
                    "type": "fill",
                    "source": "swatches",
                    "paint": { "fill-color": mixed }
                },
                {
                    "id": "swatch-borders",
                    "type": "line",
                    "source": "swatches",
                    "paint": { "line-color": "rgba(255,255,255,0.25)", "line-width": 1.5 }
                },
                {
                    "id": "swatch-labels",
                    "type": "symbol",
                    "source": "labels",
                    "layout": {
                        "text-field": ["get", "label"],
                        "text-size": 16,
                        "text-allow-overlap": true
                    },
                    "paint": {
                        "text-color": text_color
                    }
                }
            ]
        })
        .to_string()
    }

    fn reload(&self, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::LoadStyleJson { json: self.build_style_json(), dark: true });
    }
}

impl Probe for ColorExpressionsProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "color-expressions",
            title: "Color Expressions",
            category: ProbeCategory::Expressions,
            summary: "RGBA color blending (org.maplibre.mix-color) and WCAG 2.1 label legibility (org.maplibre.contrast-color).",
            checklist: &[
                "Sweep the mix slider and watch the bottom label flip at the WCAG contrast threshold",
                "Pick different Color A / Color B pairs to test dark-to-light ramps",
                "Switch contrast candidates between Black/White and Yellow/Indigo",
            ],
            needs_tap: false,
            owns_style: true,
            requires_network_and_cache: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        vec![
            Control::color("color-a", "Color A (t = 0)", &self.color_a, &PRESET_COLORS),
            Control::color("color-b", "Color B (t = 1)", &self.color_b, &PRESET_COLORS),
            Control::slider("mix-t", "Live mix t", self.mix_t, 0.0, 1.0, 0.02, ""),
            Control::choice(
                "contrast-mode",
                "Contrast candidates",
                &self.contrast_mode,
                vec![
                    ChoiceOption::new("bw", "Auto black / white"),
                    ChoiceOption::new("custom", "Yellow (#fef08a) / Indigo (#1e1b4b)"),
                ],
            ),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.reload(cx);
        if let Ok(center) = LatLng::new(2.0, 0.0) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Jump,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(1.6),
                    bearing: Some(0.0),
                    pitch: Some(0.0),
                    ..Default::default()
                },
                ..Default::default()
            });
        }
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("color-a", ControlValue::String(v)) => {
                self.color_a = v;
                self.reload(cx);
            }
            ("color-b", ControlValue::String(v)) => {
                self.color_b = v;
                self.reload(cx);
            }
            ("mix-t", ControlValue::Number(v)) => {
                self.mix_t = v;
                self.reload(cx);
            }
            ("contrast-mode", ControlValue::String(v)) => {
                self.contrast_mode = v;
                self.reload(cx);
            }
            _ => {}
        }
    }
}
