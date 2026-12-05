//! Showcase: "True-width streets" (`mln-rs-camera-scale`).
//!
//! Sampled Barcelona Eixample avenues drawn at physical meter widths using
//! pure camera expressions (`["/", width_m, ["org.maplibre.camera-scale"]]`),
//! grouped into one layer per width tier so road corridors stay locked to
//! buildings as you zoom.

use mln_camera_scale::CAMERA_SCALE_EXPRESSION;
use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_style::geo::LatLng;

use crate::lab::{Control, ControlValue, HostState, Probe, ProbeCx, ProbeMeta, SegmentOption};

const SOURCE_ID: &str = "lab-true-width-streets";
const LABEL_LAYER: &str = "lab-true-width-labels";

struct WidthTier {
    layer_id: &'static str,
    width_m: f64,
    color: &'static str,
}

/// Separate layers per physical width keep each `line-width` a pure camera
/// expression (`["org.maplibre.camera-scale"]` without data `["get", ...]`).
const TIERS: &[WidthTier] = &[
    WidthTier { layer_id: "lab-true-width-50m", width_m: 50.0, color: "#0F5C99" },
    WidthTier { layer_id: "lab-true-width-42m", width_m: 42.0, color: "#0891b2" },
    WidthTier { layer_id: "lab-true-width-30m", width_m: 30.0, color: "#0d9488" },
    WidthTier { layer_id: "lab-true-width-20m", width_m: 20.0, color: "#f59e0b" },
    WidthTier { layer_id: "lab-true-width-4m", width_m: 4.0, color: "#10b981" },
];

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
    pub(crate) fn source_json() -> String {
        let streets: &[(&str, f64, &[[f64; 2]])] = &[
            (
                "Avinguda Diagonal · 50 m",
                50.0,
                &[[2.1422, 41.3924], [2.1592, 41.3965], [2.1740, 41.4002], [2.1890, 41.4041]],
            ),
            ("Gran Via · 50 m", 50.0, &[[2.1502, 41.3758], [2.1636, 41.3853], [2.1774, 41.3951], [2.1904, 41.4044]]),
            (
                "Passeig de Gràcia · 42 m",
                42.0,
                &[[2.1700, 41.3879], [2.1650, 41.3915], [2.1612, 41.3943], [2.1574, 41.3970]],
            ),
            (
                "Rambla de Catalunya · 30 m",
                30.0,
                &[[2.1674, 41.3869], [2.1623, 41.3905], [2.1584, 41.3933], [2.1544, 41.3961]],
            ),
            ("Carrer d'Aragó · 20 m", 20.0, &[[2.1489, 41.3812], [2.1628, 41.3910], [2.1765, 41.4007]]),
            ("Carrer de Mallorca · 20 m", 20.0, &[[2.1466, 41.3845], [2.1605, 41.3943], [2.1743, 41.4040]]),
            ("Carrer de València · 20 m", 20.0, &[[2.1477, 41.3829], [2.1616, 41.3927], [2.1754, 41.4024]]),
            (
                "Carrer de Balmes · 20 m",
                20.0,
                &[[2.1646, 41.3863], [2.1597, 41.3898], [2.1548, 41.3933], [2.1499, 41.3968]],
            ),
            ("Carrer de Pau Claris · 20 m", 20.0, &[[2.1725, 41.3897], [2.1675, 41.3932], [2.1626, 41.3967]]),
            ("Consell de Cent Bikeway · 4 m", 4.0, &[[2.1501, 41.3796], [2.1640, 41.3894], [2.1777, 41.3991]]),
        ];

        let features: Vec<serde_json::Value> = streets
            .iter()
            .map(|(name, width_m, coords)| {
                serde_json::json!({
                    "type": "Feature",
                    "geometry": { "type": "LineString", "coordinates": coords },
                    "properties": {
                        "name": name,
                        "width_m": width_m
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

    fn width_expr(&self, width_m: f64) -> serde_json::Value {
        if self.mode == "fixed" {
            serde_json::json!(6.0 * self.scale_factor)
        } else {
            serde_json::json!(["/", width_m * self.scale_factor, [CAMERA_SCALE_EXPRESSION]])
        }
    }

    pub(crate) fn corridor_layer_jsons(&self) -> Vec<String> {
        TIERS
            .iter()
            .map(|tier| {
                serde_json::json!({
                    "id": tier.layer_id,
                    "type": "line",
                    "source": SOURCE_ID,
                    "filter": ["==", ["get", "width_m"], tier.width_m],
                    "layout": { "line-cap": "butt", "line-join": "round" },
                    "paint": {
                        "line-width": self.width_expr(tier.width_m),
                        "line-color": tier.color,
                        "line-opacity": 0.58
                    }
                })
                .to_string()
            })
            .collect()
    }

    fn attach(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(LABEL_LAYER);
        for tier in TIERS {
            cx.remove_layer(tier.layer_id);
        }
        cx.remove_source(SOURCE_ID);

        cx.add_source_json(SOURCE_ID, &Self::source_json());
        for layer in self.corridor_layer_jsons() {
            cx.add_layer_json(&layer, None);
        }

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

    fn sync_widths(&self, cx: &ProbeCx<'_>) {
        for tier in TIERS {
            cx.set_layer_property(tier.layer_id, "line-width", &self.width_expr(tier.width_m).to_string());
        }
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
            description: "Sampled Barcelona avenues scaled to physical meters.",
            needs_tap: false,
            owns_style: false,
        }
    }

    fn controls(&self, host: &HostState) -> Vec<Control> {
        let mpp = Self::meters_per_px(host.camera.latitude, host.camera.zoom);
        let scale_text = if mpp >= 10.0 {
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
            Control::stat("scale-stat", format!("Sampled Eixample widths · {scale_text}")),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
        if let Ok(center) = LatLng::new(41.3917, 2.1649) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Fly,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(15.2),
                    pitch: Some(0.0),
                    bearing: Some(0.0),
                    ..Default::default()
                },
                animation: AnimationOptions::default(),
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
                self.sync_widths(cx);
            }
            ("scale", ControlValue::Number(v)) => {
                self.scale_factor = v;
                self.sync_widths(cx);
            }
            _ => {}
        }
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.remove_layer(LABEL_LAYER);
        for tier in TIERS {
            cx.remove_layer(tier.layer_id);
        }
        cx.remove_source(SOURCE_ID);
    }
}
