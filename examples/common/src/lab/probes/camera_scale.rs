//! Probe for `org.maplibre.camera-scale` (`mln-rs-camera-scale`).

use std::time::Duration;

use mln_camera_scale::CAMERA_SCALE_EXPRESSION;
use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_style::geo::LatLng;

use crate::lab::{Control, ControlValue, HostState, Probe, ProbeCategory, ProbeCx, ProbeMeta};

const SOURCE_ID: &str = "lab-camera-scale-point";
const GROUND_LAYER: &str = "lab-camera-scale-meters";
const PIXEL_LAYER: &str = "lab-camera-scale-pixels";

pub(crate) struct CameraScaleProbe {
    radius_meters: f64,
    pixel_radius: f64,
}

impl Default for CameraScaleProbe {
    fn default() -> Self {
        Self { radius_meters: 250.0, pixel_radius: 28.0 }
    }
}

impl CameraScaleProbe {
    fn attach(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(PIXEL_LAYER);
        cx.remove_layer(GROUND_LAYER);
        cx.remove_source(SOURCE_ID);

        let source = serde_json::json!({
            "type": "geojson",
            "data": {
                "type": "Feature",
                "geometry": { "type": "Point", "coordinates": [4.8936, 52.3731] },
                "properties": { "name": "Dam Square" }
            }
        })
        .to_string();
        cx.add_source_json(SOURCE_ID, &source);

        let ground = serde_json::json!({
            "id": GROUND_LAYER,
            "type": "circle",
            "source": SOURCE_ID,
            "paint": {
                "circle-radius": ["/", self.radius_meters, [CAMERA_SCALE_EXPRESSION]],
                "circle-color": "rgba(37, 99, 235, 0.24)",
                "circle-stroke-width": 2.5,
                "circle-stroke-color": "#2563eb",
                "circle-pitch-alignment": "map"
            }
        })
        .to_string();
        cx.add_layer_json(&ground, None);

        let pixel = serde_json::json!({
            "id": PIXEL_LAYER,
            "type": "circle",
            "source": SOURCE_ID,
            "paint": {
                "circle-radius": self.pixel_radius,
                "circle-color": "rgba(249, 115, 22, 0.18)",
                "circle-stroke-width": 2,
                "circle-stroke-color": "#f97316"
            }
        })
        .to_string();
        cx.add_layer_json(&pixel, None);
    }
}

impl Probe for CameraScaleProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "camera-scale",
            title: "Camera Scale",
            category: ProbeCategory::Expressions,
            summary: "CAMERA-dependent ground resolution (org.maplibre.camera-scale) for real-world-meter sizing across zooms.",
            checklist: &[
                "Zoom in and out: the blue circle stays locked to real ground meters",
                "Compare against the orange circle, which stays fixed in screen pixels",
                "Pan toward higher/lower latitudes and watch ground scale adapt",
            ],
            needs_tap: false,
            owns_style: false,
            requires_network_and_cache: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let info = format!(
            "Blue circle: [\"/\", {:.0}, [\"{CAMERA_SCALE_EXPRESSION}\"]]\nOrange circle: fixed {:.0} px screen radius",
            self.radius_meters, self.pixel_radius
        );
        vec![
            Control::slider("meters", "Ground radius", self.radius_meters, 25.0, 1000.0, 25.0, " m"),
            Control::slider("pixels", "Fixed screen radius", self.pixel_radius, 8.0, 80.0, 2.0, " px"),
            Control::readout("expr", "Active Expression", info),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
        if let Ok(center) = LatLng::new(52.3731, 4.8936) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(14.5),
                    pitch: Some(0.0),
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
            ("meters", ControlValue::Number(v)) => {
                self.radius_meters = v;
                let expr = serde_json::json!(["/", v, [CAMERA_SCALE_EXPRESSION]]).to_string();
                cx.set_layer_property(GROUND_LAYER, "circle-radius", &expr);
            }
            ("pixels", ControlValue::Number(v)) => {
                self.pixel_radius = v;
                cx.set_layer_property(PIXEL_LAYER, "circle-radius", &v.to_string());
            }
            _ => {}
        }
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.remove_layer(PIXEL_LAYER);
        cx.remove_layer(GROUND_LAYER);
        cx.remove_source(SOURCE_ID);
    }
}
