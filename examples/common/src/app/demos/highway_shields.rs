//! Showcase: "Highway shields" on OpenStreetMap Americana.
//!
//! Fetches Americana's live style and replaces its `highway-shield` layer's
//! `["image", ...]` calls with a single OpenType COLR/GSUB/GPOS color font
//! (`americana-shields.woff2`) that turns Americana's route tokens directly into
//! multi-color highway shields worldwide without `styleimagemissing`.

use mln_engine::camera::{CameraOptions, CameraUpdate, CameraUpdateMode};
use mln_style::geo::LatLng;
use serde_json::{Value, json};

use crate::app::{Base, Demo, DemoInfo, Scene, Ui};
use crate::catalog::{StyleSource, style_for};

const FONT_NAME: &str = "Americana-Shields";
const FONT_ASSET: &str = "highway-shields/americana-shields.woff2";
const SHIELD_LAYER: &str = "highway-shield";
const FIELD_SEP: &str = "\u{E001}";
const ROUTE_SEP: &str = "\u{E000}";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Region {
    #[default]
    WashingtonDc,
    LosAngeles,
    Toronto,
    Brussels,
    Tokyo,
}

impl Region {
    fn camera(self) -> CameraOptions {
        let (lat, lon, zoom) = match self {
            Self::WashingtonDc => (38.905, -77.04, 10.6),
            Self::LosAngeles => (34.04, -118.24, 10.5),
            Self::Toronto => (43.69, -79.42, 10.2),
            Self::Brussels => (50.85, 4.36, 9.2),
            Self::Tokyo => (35.68, 139.75, 10.5),
        };
        CameraOptions {
            center: LatLng::new(lat, lon).ok(),
            zoom: Some(zoom),
            bearing: Some(0.0),
            pitch: Some(0.0),
            roll: Some(0.0),
            ..Default::default()
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Self::WashingtonDc => "Interstates, US Highways & MD/VA state routes",
            Self::LosAngeles => "California spades, 3-digit Interstates & US-101",
            Self::Toronto => "Ontario King's Highways, QEW & Trans-Canada",
            Self::Brussels => "European E-roads, Belgian & Benelux motorways",
            Self::Tokyo => "Japanese Expressways, National & Prefectural routes",
        }
    }
}

pub(crate) struct HighwayShields {
    region: Region,
    shields: bool,
    size: f64,
    request: Option<u64>,
    americana: Option<Value>,
}

impl Default for HighwayShields {
    fn default() -> Self {
        Self { region: Region::WashingtonDc, shields: true, size: 22.0, request: None, americana: None }
    }
}

/// Mechanically unwraps Americana's `["image", ["concat", "shield", "\n", net, "\n", ref, ...]]`
/// entries into plain text tokens separated by PUA delimiters so the color font's
/// OpenType ligature and contextual lookups turn them into multi-color shields.
fn unwrap_shield_images(expr: &mut Value) {
    let Some(arr) = expr.as_array_mut() else {
        return;
    };
    if arr.len() == 2
        && arr[0] == "image"
        && let Some(concat) = arr[1].as_array()
        && concat.len() >= 6
        && concat[0] == "concat"
        && concat[1] == "shield"
    {
        let network = concat[3].clone();
        let route_ref = concat[5].clone();
        *expr = json!([
            "concat",
            format!("shield{FIELD_SEP}"),
            network,
            FIELD_SEP,
            route_ref,
            format!("{FIELD_SEP}{ROUTE_SEP}")
        ]);
        return;
    }
    for item in arr.iter_mut() {
        unwrap_shield_images(item);
    }
}

impl HighwayShields {
    fn patch_style(&self, mut style: Value, font_url: &str) -> Option<Value> {
        if !self.shields {
            return Some(style);
        }
        let root = style.as_object_mut()?;
        let font_faces =
            root.entry("font-faces").or_insert_with(|| Value::Object(serde_json::Map::new())).as_object_mut()?;
        font_faces.insert(FONT_NAME.to_owned(), json!(font_url));

        let layers = root.get_mut("layers")?.as_array_mut()?;
        if let Some(layer) = layers.iter_mut().find(|l| l.get("id").and_then(Value::as_str) == Some(SHIELD_LAYER))
            && let Some(layout) = layer.get_mut("layout").and_then(Value::as_object_mut)
        {
            if let Some(text_field) = layout.get_mut("text-field") {
                unwrap_shield_images(text_field);
            }
            layout.insert("text-font".to_owned(), json!([FONT_NAME]));
            layout.insert("text-size".to_owned(), json!(self.size));
            layout.insert("text-letter-spacing".to_owned(), json!(0));
            layout.insert("text-rotation-alignment".to_owned(), json!("viewport"));
        }
        Some(style)
    }

    fn load(&mut self, cx: &mut Scene<'_>, move_camera: bool) {
        let font_url = cx.asset_url(FONT_ASSET);
        let Some(style) = self.americana.clone().and_then(|s| self.patch_style(s, &font_url)) else {
            self.americana = None;
            return;
        };
        cx.load_json(style.to_string(), false);
        if move_camera {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Jump,
                camera: self.region.camera(),
                ..Default::default()
            });
        }
    }
}

impl Demo for HighwayShields {
    fn info() -> DemoInfo {
        DemoInfo {
            id: "highway-shields",
            title: "Highway shields",
            icon: "shield",
            description: "Worldwide route shields drawn by one color font on Americana.",
            base: Base::Standalone,
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        if self.request.is_some() {
            ui.stat("status", "Loading Americana…");
            return;
        }
        if self.americana.is_none() {
            ui.stat("status", "Could not load Americana. Reopen this scene to try again.");
            return;
        }

        if let Some(cx) = ui.select(
            "region",
            "Region",
            &mut self.region,
            &[
                (Region::WashingtonDc, "dc", "Washington, D.C."),
                (Region::LosAngeles, "la", "Los Angeles"),
                (Region::Toronto, "toronto", "Toronto"),
                (Region::Brussels, "brussels", "Brussels"),
                (Region::Tokyo, "tokyo", "Tokyo"),
            ],
        ) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Jump,
                camera: self.region.camera(),
                ..Default::default()
            });
        }
        if let Some(cx) = ui.switch("shields", "Color font shields", &mut self.shields) {
            self.load(cx, false);
        }
        if self.shields
            && let Some(cx) = ui.slider("size", "Shield size", &mut self.size, 16.0..=36.0, 2.0, " px")
        {
            cx.set_layer_property(SHIELD_LAYER, "text-size", &json!(self.size).to_string());
        }
        ui.stat("region-info", self.region.summary());
    }

    fn open(&mut self, cx: &mut Scene<'_>) {
        if let StyleSource::Url(url) = style_for("americana").source {
            self.request = Some(cx.fetch_json(url));
        }
    }

    fn on_fetch_result(&mut self, id: u64, result: Result<String, String>, cx: &mut Scene<'_>) -> bool {
        if self.request != Some(id) {
            return false;
        }
        self.request = None;
        self.americana = result.ok().and_then(|s| serde_json::from_str(&s).ok());
        self.load(cx, true);
        true
    }
}

#[cfg(test)]
mod tests {
    use mln_engine::{Context, ContextOptions, MapOptions};
    use mln_style::Style;

    use super::*;
    use crate::app::{App, ControlValue, HostRequest, StyleLoad};

    fn sample_americana() -> String {
        json!({
            "version": 8,
            "sources": {
                "openmaptiles": { "type": "vector", "tiles": ["https://example.org/{z}/{x}/{y}.pbf"] }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "#f6f0e6" } },
                {
                    "id": "highway-shield",
                    "type": "symbol",
                    "source": "openmaptiles",
                    "source-layer": "transportation_name",
                    "layout": {
                        "text-font": ["Americana-Regular"],
                        "text-rotation-alignment": "viewport-glyph",
                        "text-letter-spacing": 0.7,
                        "symbol-placement": "line",
                        "text-field": [
                            "format",
                            [
                                "case",
                                ["has", "route_1_network"],
                                [
                                    "image",
                                    [
                                        "concat",
                                        "shield",
                                        "\n",
                                        ["coalesce", ["get", "route_1_network"], ""],
                                        "\n",
                                        ["coalesce", ["get", "route_1_ref"], ""],
                                        "\n",
                                        ["coalesce", ["get", "route_1_name"], ""],
                                        "\n",
                                        ["coalesce", ["get", "route_1_color"], ""]
                                    ]
                                ],
                                ["literal", ""]
                            ]
                        ]
                    }
                }
            ]
        })
        .to_string()
    }

    #[test]
    fn patches_americana_highway_shield_layer_with_color_font() {
        let context = Context::with_registry(&ContextOptions::default(), crate::registry()).unwrap();
        let mut map = context.create_map(MapOptions::default()).unwrap();
        let mut app = App::new();

        let open_effects = app.select_demo(Some("highway-shields"), &mut map);
        let req_id = open_effects
            .iter()
            .find_map(|e| match e {
                HostRequest::FetchJson { request_id, .. } => Some(*request_id),
                _ => None,
            })
            .expect("requests Americana style JSON");

        let effects = app.on_fetch_result(req_id, Ok(sample_americana()), &mut map);
        let style_json = effects
            .iter()
            .find_map(|e| match e {
                HostRequest::LoadStyle(StyleLoad::Demo { json, .. }) => Some(json.as_str()),
                _ => None,
            })
            .expect("loads patched Americana style");

        let parsed: Value = serde_json::from_str(style_json).unwrap();
        assert_eq!(parsed["font-faces"][FONT_NAME], json!("asset://highway-shields/americana-shields.woff2"));
        let shield = &parsed["layers"][1]["layout"];
        assert_eq!(shield["text-font"], json!([FONT_NAME]));
        assert_eq!(shield["text-letter-spacing"], json!(0));
        assert_eq!(shield["text-rotation-alignment"], json!("viewport"));
        assert!(!shield["text-field"].to_string().contains("\"image\""));
        assert!(shield["text-field"].to_string().contains("route_1_network"));
        assert!(shield["text-field"].to_string().contains("route_1_ref"));
        assert!(!shield["text-field"].to_string().contains("route_1_name"));

        // Must parse cleanly against the app registry.
        let reg = crate::registry();
        Style::from_json(reg.style(), style_json).expect("patched Americana style parses");

        // Disabling the toggle restores raw Americana without font-faces.
        let off_effects = app.set_control("shields", ControlValue::Bool(false), &mut map);
        let off_json = off_effects
            .iter()
            .find_map(|e| match e {
                HostRequest::LoadStyle(StyleLoad::Demo { json, .. }) => Some(json.as_str()),
                _ => None,
            })
            .expect("reloads unpatched Americana");
        let off_parsed: Value = serde_json::from_str(off_json).unwrap();
        assert!(off_parsed.get("font-faces").is_none());
        assert!(off_parsed["layers"][1]["layout"]["text-field"].to_string().contains("\"image\""));
    }
}
