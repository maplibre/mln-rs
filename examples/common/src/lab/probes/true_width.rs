//! Showcase: "True-width streets" (`mln-rs-camera-scale`).
//!
//! Barcelona's Eixample avenues drawn at their real curb-to-curb widths in
//! meters so road corridors stay locked to buildings as you zoom.

use std::time::Duration;

use mln_camera_scale::CAMERA_SCALE_EXPRESSION;
use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_style::geo::LatLng;

use crate::lab::{Control, ControlValue, HostState, Probe, ProbeCx, ProbeMeta, SegmentOption};

const SOURCE_ID: &str = "lab-true-width-streets";
const CORRIDOR_LAYER: &str = "lab-true-width-corridors";
const LABEL_LAYER: &str = "lab-true-width-labels";

pub(crate) struct TrueWidthProbe {
    mode: String,
    scale_factor: f64,
}

impl Default for TrueWidthProbe {
    fn default() -> Self {
        Self { mode: "real".to_owned(), scale_factor: 1.0 }
    }
}

impl TrueWidthProbe {
    fn source_json() -> String {
        // Real Barcelona Eixample boulevards & grid streets with physical widths (m).
        let streets: &[(&str, f64, &str, &[[f64; 2]])] = &[
            (
                "Avinguda Diagonal · 50 m",
                50.0,
                "#0F5C99",
                &[[2.1422, 41.3924], [2.1592, 41.3965], [2.1740, 41.4002], [2.1890, 41.4041]],
            ),
            (
                "Gran Via · 50 m",
                50.0,
                "#0F5C99",
                &[[2.1502, 41.3758], [2.1636, 41.3853], [2.1774, 41.3951], [2.1904, 41.4044]],
            ),
            (
                "Passeig de Gràcia · 42 m",
                42.0,
                "#0891b2",
                &[[2.1700, 41.3879], [2.1650, 41.3915], [2.1612, 41.3943], [2.1574, 41.3970]],
            ),
            (
                "Rambla de Catalunya · 30 m",
                30.0,
                "#0d9488",
                &[[2.1674, 41.3869], [2.1623, 41.3905], [2.1584, 41.3933], [2.1544, 41.3961]],
            ),
            ("Carrer d'Aragó · 20 m", 20.0, "#f59e0b", &[[2.1489, 41.3812], [2.1628, 41.3910], [2.1765, 41.4007]]),
            ("Carrer de Mallorca · 20 m", 20.0, "#f59e0b", &[[2.1466, 41.3845], [2.1605, 41.3943], [2.1743, 41.4040]]),
            ("Carrer de València · 20 m", 20.0, "#f59e0b", &[[2.1477, 41.3829], [2.1616, 41.3927], [2.1754, 41.4024]]),
            (
                "Carrer de Balmes · 20 m",
                20.0,
                "#6366f1",
                &[[2.1646, 41.3863], [2.1597, 41.3898], [2.1548, 41.3933], [2.1499, 41.3968]],
            ),
            (
                "Carrer de Pau Claris · 20 m",
                20.0,
                "#6366f1",
                &[[2.1725, 41.3897], [2.1675, 41.3932], [2.1626, 41.3967]],
            ),
            (
                "Consell de Cent Bikeway · 4 m",
                4.0,
                "#10b981",
                &[[2.1501, 41.3796], [2.1640, 41.3894], [2.1777, 41.3991]],
            ),
        ];

        let features: Vec<serde_json::Value> = streets
            .iter()
            .map(|(name, width_m, color, coords)| {
                serde_json::json!({
                    "type": "Feature",
                    "geometry": { "type": "LineString", "coordinates": coords },
                    "properties": {
                        "name": name,
                        "width_m": width_m,
                        "color": color
                    }
                })
            })
            .collect();

        serde_json::json!({
            "type": "geojson",
            "data": { "type": "FeatureCollection", "features": features }
        })
        .to_string()
    }

    fn width_expr(&self) -> serde_json::Value {
        if self.mode == "fixed" {
            serde_json::json!(6.0 * self.scale_factor)
        } else {
            serde_json::json!(["*", ["/", ["get", "width_m"], [CAMERA_SCALE_EXPRESSION]], self.scale_factor])
        }
    }

    fn attach(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(LABEL_LAYER);
        cx.remove_layer(CORRIDOR_LAYER);
        cx.remove_source(SOURCE_ID);

        cx.add_source_json(SOURCE_ID, &Self::source_json());

        let corridors = serde_json::json!({
            "id": CORRIDOR_LAYER,
            "type": "line",
            "source": SOURCE_ID,
            "layout": { "line-cap": "butt", "line-join": "round" },
            "paint": {
                "line-width": self.width_expr(),
                "line-color": ["get", "color"],
                "line-opacity": 0.62
            }
        })
        .to_string();
        cx.add_layer_json(&corridors, None);

        let labels = serde_json::json!({
            "id": LABEL_LAYER,
            "type": "symbol",
            "source": SOURCE_ID,
            "layout": {
                "symbol-placement": "line",
                "text-field": ["get", "name"],
                "text-size": 11,
                "text-max-angle": 30
            },
            "paint": {
                "text-color": "#0f172a",
                "text-halo-color": "#ffffff",
                "text-halo-width": 1.8
            }
        })
        .to_string();
        cx.add_layer_json(&labels, None);
    }

    fn meters_per_px(lat_deg: f64, zoom: f64) -> f64 {
        let circumference = 40_075_016.686;
        let cos_lat = lat_deg.to_radians().cos().abs().max(0.01);
        circumference * cos_lat / (512.0 * 2.0_f64.powf(zoom))
    }
}

impl Probe for TrueWidthProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "true-width",
            title: "True-width streets",
            icon: "ruler",
            description: "Barcelona avenues drawn at their real width as you zoom.",
            needs_tap: false,
            owns_style: false,
        }
    }

    fn controls(&self, host: &HostState) -> Vec<Control> {
        let mpp = Self::meters_per_px(host.camera.latitude, host.camera.zoom);
        let stat = if mpp >= 10.0 {
            format!("1 px = {:.0} m at zoom {:.1}", mpp, host.camera.zoom)
        } else {
            format!("1 px = {:.2} m at zoom {:.1}", mpp, host.camera.zoom)
        };
        vec![
            Control::segmented(
                "mode",
                "Sizing",
                &self.mode,
                vec![SegmentOption::new("real", "Real meters"), SegmentOption::new("fixed", "Fixed pixels")],
            ),
            Control::slider_display(
                "scale",
                "Width multiplier",
                self.scale_factor,
                0.5,
                2.0,
                0.1,
                format!("{:.1}×", self.scale_factor),
            ),
            Control::stat("scale-stat", stat),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
        if let Ok(center) = LatLng::new(41.3917, 2.1649) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(15.2),
                    pitch: Some(0.0),
                    bearing: Some(0.0),
                    ..Default::default()
                },
                animation: AnimationOptions::new(Duration::from_millis(600)),
                phase: GesturePhase::None,
            });
        }
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("mode", ControlValue::String(v)) => {
                self.mode = v;
                cx.set_layer_property(CORRIDOR_LAYER, "line-width", &self.width_expr().to_string());
            }
            ("scale", ControlValue::Number(v)) => {
                self.scale_factor = v;
                cx.set_layer_property(CORRIDOR_LAYER, "line-width", &self.width_expr().to_string());
            }
            _ => {}
        }
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.remove_layer(LABEL_LAYER);
        cx.remove_layer(CORRIDOR_LAYER);
        cx.remove_source(SOURCE_ID);
    }
}
