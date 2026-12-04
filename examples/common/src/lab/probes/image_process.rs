//! Probe for `org.maplibre.image-process` (`mln-rs-image-process`).

use mln_engine::camera::{CameraOptions, CameraUpdate, CameraUpdateMode};
use mln_image_process::LAYER_TYPE;
use mln_style::geo::LatLng;

use crate::lab::{ChoiceOption, Control, ControlValue, HostState, LabEffect, Probe, ProbeCategory, ProbeCx, ProbeMeta};

pub(crate) struct ImageProcessProbe {
    preset: String,
    blur_size: f64,
    threshold_cutoff: f64,
    opacity: f64,
    combine_mode: String,
    precision: String,
}

impl Default for ImageProcessProbe {
    fn default() -> Self {
        Self {
            preset: "road-glow".to_owned(),
            blur_size: 10.0,
            threshold_cutoff: 120.0,
            opacity: 0.95,
            combine_mode: "subtract".to_owned(),
            precision: "standard".to_owned(),
        }
    }
}

impl ImageProcessProbe {
    pub(crate) fn build_style_json(&self) -> String {
        let roads = serde_json::json!({
            "type": "FeatureCollection",
            "features": [
                { "type": "Feature", "geometry": { "type": "LineString", "coordinates": [[4.86, 52.35], [4.895, 52.37], [4.93, 52.385]] }, "properties": {} },
                { "type": "Feature", "geometry": { "type": "LineString", "coordinates": [[4.87, 52.385], [4.895, 52.37], [4.925, 52.352]] }, "properties": {} },
                { "type": "Feature", "geometry": { "type": "LineString", "coordinates": [[4.855, 52.37], [4.935, 52.37]] }, "properties": {} }
            ]
        });
        let blobs = serde_json::json!({
            "type": "FeatureCollection",
            "features": [
                { "type": "Feature", "geometry": { "type": "Point", "coordinates": [4.888, 52.372] }, "properties": {} },
                { "type": "Feature", "geometry": { "type": "Point", "coordinates": [4.896, 52.371] }, "properties": {} },
                { "type": "Feature", "geometry": { "type": "Point", "coordinates": [4.892, 52.366] }, "properties": {} },
                { "type": "Feature", "geometry": { "type": "Point", "coordinates": [4.904, 52.369] }, "properties": {} },
                { "type": "Feature", "geometry": { "type": "Point", "coordinates": [4.900, 52.376] }, "properties": {} }
            ]
        });
        let mask_box = serde_json::json!({
            "type": "FeatureCollection",
            "features": [
                {
                    "type": "Feature",
                    "geometry": {
                        "type": "Polygon",
                        "coordinates": [[[4.885, 52.364], [4.908, 52.364], [4.908, 52.377], [4.885, 52.377], [4.885, 52.364]]]
                    },
                    "properties": {}
                }
            ]
        });

        let (targets, layers) = match self.preset.as_str() {
            "metaballs" => (
                serde_json::json!([{ "id": "blobs", "precision": self.precision }]),
                serde_json::json!([
                    { "id": "bg", "type": "background", "paint": { "background-color": "#0f172a" } },
                    {
                        "id": "blobs-src",
                        "type": "circle",
                        "source": "blobs",
                        "org.maplibre:destination-target": "blobs",
                        "paint": { "circle-radius": 28, "circle-color": "#ffffff" }
                    },
                    {
                        "id": "blobs-fx",
                        "type": LAYER_TYPE,
                        "org.maplibre:source-target": "blobs",
                        "org.maplibre:operations": [
                            { "type": "blur", "size": self.blur_size },
                            { "type": "threshold", "cutoff": self.threshold_cutoff },
                            { "type": "color", "value": "#38bdf8" },
                            { "type": "opacity", "value": self.opacity }
                        ]
                    },
                    {
                        "id": "blobs-centers",
                        "type": "circle",
                        "source": "blobs",
                        "paint": { "circle-radius": 4, "circle-color": "#0f172a" }
                    }
                ]),
            ),
            "combine" => (
                serde_json::json!([
                    { "id": "a", "precision": self.precision },
                    { "id": "b", "precision": self.precision }
                ]),
                serde_json::json!([
                    { "id": "bg", "type": "background", "paint": { "background-color": "#0f172a" } },
                    {
                        "id": "a-src",
                        "type": "circle",
                        "source": "blobs",
                        "org.maplibre:destination-target": "a",
                        "paint": { "circle-radius": 42, "circle-color": "#f43f5e" }
                    },
                    {
                        "id": "b-src",
                        "type": "fill",
                        "source": "mask",
                        "org.maplibre:destination-target": "b",
                        "paint": { "fill-color": "#38bdf8" }
                    },
                    {
                        "id": "combined",
                        "type": LAYER_TYPE,
                        "org.maplibre:source-target": "a",
                        "org.maplibre:operations": [
                            { "type": "blur", "size": self.blur_size },
                            { "type": "combine", "target": "b", "mode": self.combine_mode },
                            { "type": "opacity", "value": self.opacity }
                        ]
                    },
                    {
                        "id": "mask-outline",
                        "type": "line",
                        "source": "mask",
                        "paint": { "line-color": "#94a3b8", "line-width": 1.5, "line-dasharray": [4, 3] }
                    }
                ]),
            ),
            _ => (
                serde_json::json!([{ "id": "roads", "precision": self.precision }]),
                serde_json::json!([
                    { "id": "bg", "type": "background", "paint": { "background-color": "#0b1120" } },
                    {
                        "id": "roads-glow-src",
                        "type": "line",
                        "source": "roads",
                        "org.maplibre:destination-target": "roads",
                        "layout": { "line-cap": "round", "line-join": "round" },
                        "paint": { "line-width": 10, "line-color": "#ffffff" }
                    },
                    {
                        "id": "roads-glow",
                        "type": LAYER_TYPE,
                        "org.maplibre:source-target": "roads",
                        "org.maplibre:operations": [
                            { "type": "blur", "size": self.blur_size },
                            { "type": "color", "value": "#f59e0b" },
                            { "type": "opacity", "value": self.opacity }
                        ]
                    },
                    {
                        "id": "roads-core",
                        "type": "line",
                        "source": "roads",
                        "layout": { "line-cap": "round", "line-join": "round" },
                        "paint": { "line-width": 3, "line-color": "#fef3c7" }
                    }
                ]),
            ),
        };

        serde_json::json!({
            "version": 8,
            "name": "Image Process Lab",
            "org.maplibre:targets": targets,
            "sources": {
                "roads": { "type": "geojson", "data": roads },
                "blobs": { "type": "geojson", "data": blobs },
                "mask": { "type": "geojson", "data": mask_box }
            },
            "layers": layers
        })
        .to_string()
    }

    fn reload(&self, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::LoadStyleJson { json: self.build_style_json(), dark: true });
    }
}

impl Probe for ImageProcessProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "image-process",
            title: "Image Process",
            category: ProbeCategory::Layers,
            summary: "Offscreen render targets routed through Gaussian blur, threshold, color, opacity, and target-combine passes.",
            checklist: &[
                "Compare Road Glow, Metaball Threshold, and Combine Mask presets",
                "Sweep blur size and threshold cutoff to inspect antialiased edges",
                "Toggle standard vs high (half-float) target precision",
            ],
            needs_tap: false,
            owns_style: true,
            requires_network_and_cache: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let mut controls = vec![
            Control::choice(
                "preset",
                "Effect preset",
                &self.preset,
                vec![
                    ChoiceOption::new("road-glow", "Road glow"),
                    ChoiceOption::new("metaballs", "Metaball threshold"),
                    ChoiceOption::new("combine", "Target combine"),
                ],
            ),
            Control::slider("blur", "Blur size", self.blur_size, 0.0, 32.0, 1.0, " px"),
        ];
        if self.preset == "metaballs" {
            controls.push(Control::slider("cutoff", "Threshold cutoff", self.threshold_cutoff, 1.0, 254.0, 2.0, ""));
        }
        if self.preset == "combine" {
            controls.push(Control::choice(
                "combine-mode",
                "Combine mode",
                &self.combine_mode,
                vec![
                    ChoiceOption::new("multiply", "Multiply"),
                    ChoiceOption::new("subtract", "Subtract"),
                    ChoiceOption::new("over", "Over"),
                    ChoiceOption::new("under", "Under"),
                    ChoiceOption::new("max", "Max"),
                    ChoiceOption::new("min", "Min"),
                ],
            ));
        }
        controls.push(Control::slider("opacity", "Opacity", self.opacity, 0.0, 1.0, 0.05, ""));
        controls.push(Control::choice(
            "precision",
            "Target precision",
            &self.precision,
            vec![ChoiceOption::new("standard", "Standard (8-bit)"), ChoiceOption::new("high", "High (half-float)")],
        ));
        controls
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.reload(cx);
        if let Ok(center) = LatLng::new(52.3702, 4.8952) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Jump,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(12.8),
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
            ("preset", ControlValue::String(v)) => {
                self.preset = v;
                self.reload(cx);
            }
            ("blur", ControlValue::Number(v)) => {
                self.blur_size = v;
                self.reload(cx);
            }
            ("cutoff", ControlValue::Number(v)) => {
                self.threshold_cutoff = v;
                self.reload(cx);
            }
            ("combine-mode", ControlValue::String(v)) => {
                self.combine_mode = v;
                self.reload(cx);
            }
            ("opacity", ControlValue::Number(v)) => {
                self.opacity = v;
                self.reload(cx);
            }
            ("precision", ControlValue::String(v)) => {
                self.precision = v;
                self.reload(cx);
            }
            _ => {}
        }
    }
}
