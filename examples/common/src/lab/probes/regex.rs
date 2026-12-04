//! Probe for `org.maplibre.regex-match` and `org.maplibre.regex-replace`
//! (`mln-rs-regex`).

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_regex::{REGEX_MATCH_EXPRESSION, REGEX_REPLACE_EXPRESSION};
use mln_style::geo::LatLng;

use crate::lab::{ButtonStyle, Control, ControlValue, HostState, Probe, ProbeCategory, ProbeCx, ProbeMeta};

const SOURCE_ID: &str = "lab-regex-places";
const CIRCLE_LAYER: &str = "lab-regex-circles";
const LABEL_LAYER: &str = "lab-regex-labels";

pub(crate) struct RegexProbe {
    match_pattern: String,
    replace_pattern: String,
    replacement: String,
}

impl Default for RegexProbe {
    fn default() -> Self {
        Self {
            match_pattern: "(?i)canal|gracht".to_owned(),
            replace_pattern: r"(?i)\b(Street|Avenue|Canal|Square)\b".to_owned(),
            replacement: "[$1]".to_owned(),
        }
    }
}

impl RegexProbe {
    fn source_json() -> String {
        let places = [
            ("Prinsengracht Canal", 4.8835, 52.3715),
            ("Keizersgracht Canal", 4.8868, 52.3728),
            ("Herengracht Canal", 4.8902, 52.3740),
            ("Damrak Avenue", 4.8955, 52.3755),
            ("Kalverstraat Street", 4.8920, 52.3702),
            ("Leidseplein Square", 4.8825, 52.3641),
            ("Museumplein Square", 4.8812, 52.3585),
            ("Rijksmuseum", 4.8852, 52.3600),
            ("Vondelpark Garden", 4.8686, 52.3579),
            ("Centraal Station", 4.9003, 52.3791),
            ("Rokin Street", 4.8932, 52.3688),
            ("Amstel River", 4.9015, 52.3655),
        ];
        let features: Vec<serde_json::Value> = places
            .iter()
            .enumerate()
            .map(|(idx, (name, lon, lat))| {
                serde_json::json!({
                    "type": "Feature",
                    "id": idx + 1,
                    "geometry": { "type": "Point", "coordinates": [lon, lat] },
                    "properties": { "name": name }
                })
            })
            .collect();
        serde_json::json!({
            "type": "geojson",
            "data": { "type": "FeatureCollection", "features": features }
        })
        .to_string()
    }

    fn match_expr(&self) -> serde_json::Value {
        serde_json::json!([REGEX_MATCH_EXPRESSION, ["get", "name"], self.match_pattern])
    }

    fn replace_expr(&self) -> serde_json::Value {
        serde_json::json!([REGEX_REPLACE_EXPRESSION, ["get", "name"], self.replace_pattern, self.replacement])
    }

    fn attach(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(LABEL_LAYER);
        cx.remove_layer(CIRCLE_LAYER);
        cx.remove_source(SOURCE_ID);

        cx.add_source_json(SOURCE_ID, &Self::source_json());

        let matched = self.match_expr();
        let circles = serde_json::json!({
            "id": CIRCLE_LAYER,
            "type": "circle",
            "source": SOURCE_ID,
            "paint": {
                "circle-radius": ["case", matched, 10, 6],
                "circle-color": ["case", matched, "#7c3aed", "#64748b"],
                "circle-stroke-width": 2,
                "circle-stroke-color": "#ffffff"
            }
        })
        .to_string();
        cx.add_layer_json(&circles, None);

        let labels = serde_json::json!({
            "id": LABEL_LAYER,
            "type": "symbol",
            "source": SOURCE_ID,
            "layout": {
                "text-field": self.replace_expr(),
                "text-size": 12,
                "text-offset": [0, 1.5],
                "text-anchor": "top",
                "text-allow-overlap": true
            },
            "paint": {
                "text-color": ["case", matched, "#5b21b6", "#334155"],
                "text-halo-color": "#ffffff",
                "text-halo-width": 1.5
            }
        })
        .to_string();
        cx.add_layer_json(&labels, None);
    }

    fn update_expressions(&self, cx: &ProbeCx<'_>) {
        let matched = self.match_expr();
        cx.set_layer_property(CIRCLE_LAYER, "circle-radius", &serde_json::json!(["case", matched, 10, 6]).to_string());
        cx.set_layer_property(
            CIRCLE_LAYER,
            "circle-color",
            &serde_json::json!(["case", matched, "#7c3aed", "#64748b"]).to_string(),
        );
        cx.set_layer_property(
            LABEL_LAYER,
            "text-color",
            &serde_json::json!(["case", matched, "#5b21b6", "#334155"]).to_string(),
        );
        cx.set_layer_property(LABEL_LAYER, "text-field", &self.replace_expr().to_string());
    }
}

impl Probe for RegexProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "regex",
            title: "Regex Match & Replace",
            category: ProbeCategory::Expressions,
            summary: "Live regex matching (org.maplibre.regex-match) and capture-group replacement (org.maplibre.regex-replace) on labels.",
            checklist: &[
                "Edit the match pattern: matching landmarks turn purple and enlarge",
                "Edit the replace pattern & replacement using $1 capture groups",
                "Try an invalid regex like `[` to verify safe fallback without panicking",
            ],
            needs_tap: false,
            owns_style: false,
            requires_network_and_cache: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        vec![
            Control::text("match", "Match pattern", &self.match_pattern, "(?i)canal|gracht"),
            Control::text("replace-pat", "Replace pattern", &self.replace_pattern, r"(?i)\b(Street|Avenue)\b"),
            Control::text("replacement", "Replacement ($1 groups)", &self.replacement, "[$1]"),
            Control::button("preset-canals", "Preset: Highlight Canals", ButtonStyle::Secondary),
            Control::button("preset-abbrev", "Preset: Abbreviate Streets", ButtonStyle::Secondary),
            Control::button("preset-museums", "Preset: Museums & Parks", ButtonStyle::Secondary),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
        if let Ok(center) = LatLng::new(52.3685, 4.8880) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(13.2),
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
            ("match", ControlValue::String(v)) => {
                self.match_pattern = v;
                self.update_expressions(cx);
            }
            ("replace-pat", ControlValue::String(v)) => {
                self.replace_pattern = v;
                self.update_expressions(cx);
            }
            ("replacement", ControlValue::String(v)) => {
                self.replacement = v;
                self.update_expressions(cx);
            }
            ("preset-canals", ControlValue::Trigger) => {
                self.match_pattern = "(?i)canal|gracht".to_owned();
                self.replace_pattern = r"(?i)\s+Canal$".to_owned();
                self.replacement = " (Waterway)".to_owned();
                self.update_expressions(cx);
            }
            ("preset-abbrev", ControlValue::Trigger) => {
                self.match_pattern = "(?i)street|avenue".to_owned();
                self.replace_pattern = r"(?i)\bStreet\b".to_owned();
                self.replacement = "St.".to_owned();
                self.update_expressions(cx);
            }
            ("preset-museums", ControlValue::Trigger) => {
                self.match_pattern = "(?i)museum|park|garden".to_owned();
                self.replace_pattern = r"^(\w+)".to_owned();
                self.replacement = "★ $1".to_owned();
                self.update_expressions(cx);
            }
            _ => {}
        }
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.remove_layer(LABEL_LAYER);
        cx.remove_layer(CIRCLE_LAYER);
        cx.remove_source(SOURCE_ID);
    }
}
