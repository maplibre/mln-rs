//! Showcase: "Street names" (`mln-rs-regex`).
//!
//! Real San Francisco downtown streets with live abbreviation rewriting and
//! live search highlighting.

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_regex::{REGEX_MATCH_EXPRESSION, REGEX_REPLACE_EXPRESSION};
use mln_style::geo::LatLng;

use crate::lab::{Control, ControlValue, HostState, Probe, ProbeCx, ProbeMeta, SegmentOption};

const SOURCE_ID: &str = "lab-street-names-source";
const LINE_LAYER: &str = "lab-street-names-lines";
const LABEL_LAYER: &str = "lab-street-names-labels";

struct Street {
    name: &'static str,
    coords: &'static [[f64; 2]],
}

const STREETS: &[Street] = &[
    Street { name: "Market Street", coords: &[[-122.4215, 37.7726], [-122.4080, 37.7834], [-122.3935, 37.7946]] },
    Street { name: "Mission Street", coords: &[[-122.4198, 37.7705], [-122.4061, 37.7815], [-122.3917, 37.7928]] },
    Street { name: "Howard Street", coords: &[[-122.4170, 37.7695], [-122.4038, 37.7801], [-122.3902, 37.7911]] },
    Street { name: "Folsom Street", coords: &[[-122.4153, 37.7676], [-122.4017, 37.7785], [-122.3886, 37.7892]] },
    Street { name: "Harrison Street", coords: &[[-122.4131, 37.7662], [-122.3996, 37.7771], [-122.3870, 37.7875]] },
    Street { name: "California Street", coords: &[[-122.4232, 37.7894], [-122.4085, 37.7912], [-122.3959, 37.7929]] },
    Street { name: "Sacramento Street", coords: &[[-122.4229, 37.7909], [-122.4081, 37.7928], [-122.3968, 37.7942]] },
    Street { name: "Bush Street", coords: &[[-122.4222, 37.7875], [-122.4079, 37.7894], [-122.3988, 37.7905]] },
    Street { name: "Sutter Street", coords: &[[-122.4218, 37.7863], [-122.4074, 37.7881], [-122.4005, 37.7890]] },
    Street { name: "Geary Boulevard", coords: &[[-122.4330, 37.7836], [-122.4209, 37.7851], [-122.4070, 37.7869]] },
    Street { name: "Van Ness Avenue", coords: &[[-122.4193, 37.7730], [-122.4218, 37.7886], [-122.4241, 37.8020]] },
    Street { name: "Columbus Avenue", coords: &[[-122.4036, 37.7959], [-122.4094, 37.8005], [-122.4167, 37.8058]] },
    Street { name: "Grant Avenue", coords: &[[-122.4050, 37.7880], [-122.4068, 37.7966], [-122.4082, 37.8045]] },
    Street { name: "Montgomery Street", coords: &[[-122.4017, 37.7887], [-122.4033, 37.7964], [-122.4044, 37.8025]] },
    Street {
        name: "Embarcadero Boulevard",
        coords: &[[-122.3879, 37.7841], [-122.3929, 37.7955], [-122.4016, 37.8065]],
    },
    Street { name: "Polk Street", coords: &[[-122.4178, 37.7775], [-122.4202, 37.7918], [-122.4222, 37.8034]] },
];

pub(crate) struct StreetNamesProbe {
    naming: String,
    query: String,
}

impl Default for StreetNamesProbe {
    fn default() -> Self {
        Self { naming: "short".to_owned(), query: "Avenue|Boulevard".to_owned() }
    }
}

impl StreetNamesProbe {
    fn source_json() -> String {
        let features: Vec<serde_json::Value> = STREETS
            .iter()
            .enumerate()
            .map(|(idx, s)| {
                serde_json::json!({
                    "type": "Feature",
                    "id": idx + 1,
                    "geometry": { "type": "LineString", "coordinates": s.coords },
                    "properties": { "name": s.name }
                })
            })
            .collect();
        serde_json::json!({
            "type": "geojson",
            "data": { "type": "FeatureCollection", "features": features }
        })
        .to_string()
    }

    fn active_pattern(&self) -> String {
        let trimmed = self.query.trim();
        if trimmed.is_empty() { "^$".to_owned() } else { format!("(?i){trimmed}") }
    }

    fn label_expr(&self) -> serde_json::Value {
        if self.naming == "short" {
            serde_json::json!([
                REGEX_REPLACE_EXPRESSION,
                [
                    REGEX_REPLACE_EXPRESSION,
                    [REGEX_REPLACE_EXPRESSION, ["get", "name"], "\\bStreet$", "St"],
                    "\\bAvenue$",
                    "Ave"
                ],
                "\\bBoulevard$",
                "Blvd"
            ])
        } else {
            serde_json::json!(["get", "name"])
        }
    }

    fn line_color_expr(&self) -> serde_json::Value {
        let pat = self.active_pattern();
        serde_json::json!([
            "case",
            [REGEX_MATCH_EXPRESSION, ["get", "name"], pat],
            "#0F5C99",
            "rgba(100, 116, 139, 0.35)"
        ])
    }

    fn line_width_expr(&self) -> serde_json::Value {
        let pat = self.active_pattern();
        serde_json::json!(["case", [REGEX_MATCH_EXPRESSION, ["get", "name"], pat], 5.5, 2.2])
    }

    fn text_color_expr(&self) -> serde_json::Value {
        let pat = self.active_pattern();
        serde_json::json!(["case", [REGEX_MATCH_EXPRESSION, ["get", "name"], pat], "#0F5C99", "#475569"])
    }

    fn attach(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(LABEL_LAYER);
        cx.remove_layer(LINE_LAYER);
        cx.remove_source(SOURCE_ID);

        cx.add_source_json(SOURCE_ID, &Self::source_json());

        let lines = serde_json::json!({
            "id": LINE_LAYER,
            "type": "line",
            "source": SOURCE_ID,
            "layout": { "line-cap": "round", "line-join": "round" },
            "paint": {
                "line-color": self.line_color_expr(),
                "line-width": self.line_width_expr()
            }
        })
        .to_string();
        cx.add_layer_json(&lines, None);

        let labels = serde_json::json!({
            "id": LABEL_LAYER,
            "type": "symbol",
            "source": SOURCE_ID,
            "layout": {
                "symbol-placement": "line",
                "text-field": self.label_expr(),
                "text-size": 12,
                "text-max-angle": 30
            },
            "paint": {
                "text-color": self.text_color_expr(),
                "text-halo-color": "#ffffff",
                "text-halo-width": 1.8
            }
        })
        .to_string();
        cx.add_layer_json(&labels, None);
    }

    fn update_styles(&self, cx: &ProbeCx<'_>) {
        cx.set_layer_property(LINE_LAYER, "line-color", &self.line_color_expr().to_string());
        cx.set_layer_property(LINE_LAYER, "line-width", &self.line_width_expr().to_string());
        cx.set_layer_property(LABEL_LAYER, "text-field", &self.label_expr().to_string());
        cx.set_layer_property(LABEL_LAYER, "text-color", &self.text_color_expr().to_string());
    }
}

impl Probe for StreetNamesProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "street-names",
            title: "Street names",
            icon: "search",
            description: "Shorten San Francisco street names or highlight by search.",
            needs_tap: false,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let stat = if self.query.trim().is_empty() {
            format!("Sampled SF streets · {} shown", STREETS.len())
        } else {
            format!("Sampled SF streets · matching \"{}\"", self.query.trim())
        };
        vec![
            Control::segmented(
                "naming",
                "Label style",
                &self.naming,
                vec![SegmentOption::new("full", "Market Street"), SegmentOption::new("short", "Market St")],
            ),
            Control::search("query", "Find streets", &self.query, "e.g. Avenue|Boulevard or ^M"),
            Control::stat("status", stat),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
        if let Ok(center) = LatLng::new(37.7885, -122.4085) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(13.5),
                    pitch: Some(0.0),
                    bearing: Some(0.0),
                    ..Default::default()
                },
                animation: AnimationOptions::new(Duration::from_millis(550)),
                phase: GesturePhase::None,
            });
        }
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("naming", ControlValue::String(v)) => {
                self.naming = v;
                self.update_styles(cx);
            }
            ("query", ControlValue::String(v)) => {
                self.query = v;
                self.update_styles(cx);
            }
            _ => {}
        }
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.remove_layer(LABEL_LAYER);
        cx.remove_layer(LINE_LAYER);
        cx.remove_source(SOURCE_ID);
    }
}
