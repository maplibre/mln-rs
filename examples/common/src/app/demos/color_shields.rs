//! Showcase: "Dynamic fonts".
//!
//! Renders real OpenFreeMap place and road labels alongside Bay Area highway
//! corridor callouts using just two font files: an embedded 3 KB `COLRv1`
//! route-shield font (`shields.ttf`) and a single variable `Noto Sans` face
//! (`wght` + `wdth` + OpenType features).
//!
//! Exercises all three override layers together:
//! - Layer-level `org.maplibre.mlnrs:text-font-variation-settings` and
//!   `org.maplibre.mlnrs:text-font-feature-settings` on OpenFreeMap place and
//!   road labels (driving weight by place rank / road class without duplicating
//!   font faces).
//! - Layer-level `org.maplibre.mlnrs:text-override-colors` (and `-transition`)
//!   recoloring all four shield slots per feature, on tap (`feature-state`),
//!   and across smooth GPU palette transitions.
//! - Multi-section `["format", ...]` corridor callouts combining a vector color
//!   shield with per-section variation axes and OpenType features.

use mln_engine::text::glyph::{FontData, FontFace};
use mln_style::feature::{Value as FeatureValue, ValueObject};
use serde_json::{Value, json};

use crate::app::{Base, Demo, DemoInfo, MapPopup, QueryHit, Scene, TapEvent, Ui};

const SHIELDS_TTF: &[u8] = include_bytes!("color_shields/shields.ttf");
const SHIELDS_FONT: &str = "ColorShields";
const TEXT_FONT: &str = "NotoSans";
const NOTO_SANS_VAR_URL: &str =
    "https://cdn.jsdelivr.net/npm/@fontsource-variable/noto-sans@6.0.1/files/noto-sans-latin-wdth-normal.woff2";

const SOURCE_ID: &str = "color-shields-source";
const SHIELD_LAYER: &str = "color-shields-layer";
const PLACE_LAYER: &str = "dynamic-place-labels";
const ROAD_LAYER: &str = "dynamic-road-labels";

struct Corridor {
    id: u64,
    route: &'static str,
    name: &'static str,
    highway: &'static str,
    eta: &'static str,
    traffic: &'static str,
    lng: f64,
    lat: f64,
    body: &'static str,
    cap: &'static str,
    border: &'static str,
    ring: &'static str,
}

const CORRIDORS: &[Corridor] = &[
    Corridor {
        id: 1,
        route: "#12",
        name: "Bay Bridge",
        highway: "I-80",
        eta: "I-80 · 09 min",
        traffic: "heavy",
        lng: -122.371,
        lat: 37.798,
        body: "#1854ad",
        cap: "#c8323c",
        border: "#162f50",
        ring: "#ffffff",
    },
    Corridor {
        id: 2,
        route: "#34",
        name: "Golden Gate",
        highway: "US-101",
        eta: "US-101 · 05 min",
        traffic: "clear",
        lng: -122.478,
        lat: 37.819,
        body: "#0f766e",
        cap: "#d97706",
        border: "#134e4a",
        ring: "#fefce8",
    },
    Corridor {
        id: 3,
        route: "#23",
        name: "Mission Bay",
        highway: "I-280",
        eta: "I-280 · 06 min",
        traffic: "moderate",
        lng: -122.391,
        lat: 37.768,
        body: "#3730a3",
        cap: "#e11d48",
        border: "#1e1b4b",
        ring: "#ffffff",
    },
    Corridor {
        id: 4,
        route: "#41",
        name: "East Bay",
        highway: "I-880",
        eta: "I-880 · 04 min",
        traffic: "clear",
        lng: -122.310,
        lat: 37.816,
        body: "#1e3a5f",
        cap: "#2563eb",
        border: "#0f172a",
        ring: "#f1f5f9",
    },
    Corridor {
        id: 5,
        route: "#14",
        name: "Sunset",
        highway: "CA-1",
        eta: "CA-1 · 07 min",
        traffic: "moderate",
        lng: -122.482,
        lat: 37.756,
        body: "#1d4ed8",
        cap: "#dc2626",
        border: "#1e3a8a",
        ring: "#f8fafc",
    },
    Corridor {
        id: 6,
        route: "#32",
        name: "Alameda",
        highway: "CA-260",
        eta: "CA-260 · 14 min",
        traffic: "incident",
        lng: -122.298,
        lat: 37.762,
        body: "#991b1b",
        cap: "#d97706",
        border: "#450a0a",
        ring: "#fef3c7",
    },
    Corridor {
        id: 7,
        route: "#21",
        name: "Daly City",
        highway: "I-280",
        eta: "I-280 · 04 min",
        traffic: "clear",
        lng: -122.448,
        lat: 37.722,
        body: "#0e7490",
        cap: "#14b8a6",
        border: "#164e63",
        ring: "#f0fdfa",
    },
    Corridor {
        id: 8,
        route: "#13",
        name: "Sausalito",
        highway: "US-101",
        eta: "US-101 · 03 min",
        traffic: "clear",
        lng: -122.482,
        lat: 37.852,
        body: "#166534",
        cap: "#65a30d",
        border: "#14532d",
        ring: "#f7fee7",
    },
];

/// Curated palette keyframes for smooth GPU color cycling (no neon rainbow).
struct CyclePalette {
    body_clear: &'static str,
    body_mod: &'static str,
    body_heavy: &'static str,
    body_inc: &'static str,
    ring: &'static str,
    cap_clear: &'static str,
    cap_mod: &'static str,
    cap_heavy: &'static str,
    border: &'static str,
}

const CYCLE_PALETTES: &[CyclePalette] = &[
    CyclePalette {
        body_clear: "#155e75",
        body_mod: "#1d4ed8",
        body_heavy: "#6d28d9",
        body_inc: "#9f1239",
        ring: "#ffffff",
        cap_clear: "#0d9488",
        cap_mod: "#dc2626",
        cap_heavy: "#d97706",
        border: "#0f172a",
    },
    CyclePalette {
        body_clear: "#166534",
        body_mod: "#b45309",
        body_heavy: "#9a3412",
        body_inc: "#881337",
        ring: "#fefce8",
        cap_clear: "#22c55e",
        cap_mod: "#f59e0b",
        cap_heavy: "#ef4444",
        border: "#1c1917",
    },
    CyclePalette {
        body_clear: "#1e3a8a",
        body_mod: "#312e81",
        body_heavy: "#581c87",
        body_inc: "#831843",
        ring: "#f1f5f9",
        cap_clear: "#38bdf8",
        cap_mod: "#a78bfa",
        cap_heavy: "#f472b6",
        border: "#020617",
    },
    CyclePalette {
        body_clear: "#0f766e",
        body_mod: "#0369a1",
        body_heavy: "#4338ca",
        body_inc: "#b91c1c",
        ring: "#f8fafc",
        cap_clear: "#2dd4bf",
        cap_mod: "#fb923c",
        cap_heavy: "#f43f5e",
        border: "#1e293b",
    },
];

const ANIMATION_MS: f64 = 1600.0;

pub(crate) struct ColorShields {
    theme: &'static str,
    size_px: f64,
    weight: f64,
    width: f64,
    small_caps: bool,
    animate: bool,
    step: usize,
    elapsed_ms: f64,
    selected: Option<String>,
}

impl Default for ColorShields {
    fn default() -> Self {
        Self {
            theme: "routes",
            size_px: 56.0,
            weight: 500.0,
            width: 90.0,
            small_caps: false,
            animate: false,
            step: 0,
            elapsed_ms: 0.0,
            selected: None,
        }
    }
}

impl ColorShields {
    fn features_json() -> Value {
        let features: Vec<Value> = CORRIDORS
            .iter()
            .map(|c| {
                json!({
                    "type": "Feature",
                    "id": c.id,
                    "properties": {
                        "route": c.route,
                        "name": c.name,
                        "highway": c.highway,
                        "eta": c.eta,
                        "traffic": c.traffic,
                        "body": c.body,
                        "cap": c.cap,
                        "border": c.border,
                        "ring": c.ring
                    },
                    "geometry": { "type": "Point", "coordinates": [c.lng, c.lat] }
                })
            })
            .collect();
        json!({ "type": "FeatureCollection", "features": features })
    }

    fn is_dark(&self) -> bool {
        self.theme == "night"
    }

    fn shield_body_expr(&self) -> Value {
        let selected = json!(["boolean", ["feature-state", "selected"], false]);
        if self.animate {
            let p = &CYCLE_PALETTES[self.step % CYCLE_PALETTES.len()];
            return json!([
                "case",
                selected,
                "#312e81",
                [
                    "match",
                    ["get", "traffic"],
                    "clear",
                    p.body_clear,
                    "moderate",
                    p.body_mod,
                    "heavy",
                    p.body_heavy,
                    p.body_inc
                ]
            ]);
        }
        match self.theme {
            "traffic" => json!([
                "case",
                selected,
                "#1e1b4b",
                ["match", ["get", "traffic"], "clear", "#0f766e", "moderate", "#b45309", "heavy", "#b91c1c", "#831843"]
            ]),
            "night" => json!(["case", selected, "#1e3a8a", "#0f172a"]),
            _ => json!(["case", selected, "#1e1b4b", ["get", "body"]]),
        }
    }

    fn override_colors_expr(&self) -> Value {
        let selected = json!(["boolean", ["feature-state", "selected"], false]);
        if self.animate {
            let p = &CYCLE_PALETTES[self.step % CYCLE_PALETTES.len()];
            return json!({
                "0": ["case", selected, "#fef08a", p.ring],
                "1": [
                    "case",
                    selected,
                    "#f43f5e",
                    [
                        "match",
                        ["get", "traffic"],
                        "clear",
                        p.cap_clear,
                        "moderate",
                        p.cap_mod,
                        p.cap_heavy
                    ]
                ],
                "2": ["case", selected, "#38bdf8", p.border]
            });
        }
        match self.theme {
            "traffic" => json!({
                "0": ["case", selected, "#fef08a", "#ffffff"],
                "1": [
                    "case",
                    selected,
                    "#f43f5e",
                    [
                        "match",
                        ["get", "traffic"],
                        "clear",
                        "#14b8a6",
                        "moderate",
                        "#f59e0b",
                        "heavy",
                        "#ef4444",
                        "#ec4899"
                    ]
                ],
                "2": [
                    "case",
                    selected,
                    "#38bdf8",
                    [
                        "match",
                        ["get", "traffic"],
                        "clear",
                        "#134e4a",
                        "moderate",
                        "#78350f",
                        "heavy",
                        "#7f1d1d",
                        "#500724"
                    ]
                ]
            }),
            "night" => json!({
                "0": ["case", selected, "#fef08a", "#f8fafc"],
                "1": [
                    "case",
                    selected,
                    "#f43f5e",
                    [
                        "match",
                        ["get", "traffic"],
                        "clear",
                        "#22d3ee",
                        "moderate",
                        "#facc15",
                        "heavy",
                        "#fb7185",
                        "#e879f9"
                    ]
                ],
                "2": ["case", selected, "#38bdf8", "#475569"]
            }),
            _ => json!({
                "0": ["case", selected, "#fef08a", ["get", "ring"]],
                "1": ["case", selected, "#f43f5e", ["get", "cap"]],
                "2": ["case", selected, "#38bdf8", ["get", "border"]]
            }),
        }
    }

    fn text_size_expr(&self) -> Value {
        let base = self.size_px;
        json!([
            "interpolate",
            ["linear"],
            ["zoom"],
            10,
            (base * 0.65).round(),
            12,
            base.round(),
            15,
            (base * 1.5).min(200.0).round()
        ])
    }

    fn corridor_text_field_expr(&self) -> Value {
        let (title_color, eta_color) = if self.is_dark() { ("#f1f5f9", "#94a3b8") } else { ("#0f172a", "#475569") };
        let title_scale = (14.5 / self.size_px).clamp(0.14, 0.45);
        let eta_scale = (11.5 / self.size_px).clamp(0.11, 0.36);
        let title_wght = (self.weight + 200.0).clamp(100.0, 900.0);
        let eta_wght = (self.weight - 100.0).clamp(100.0, 900.0);
        let eta_wdth = (self.width - 16.0).clamp(62.5, 100.0);
        let smcp = i32::from(self.small_caps);
        let zero = i32::from(self.small_caps);

        json!([
            "format",
            ["get", "route"],
            { "text-font": ["literal", [SHIELDS_FONT]] },
            "\n",
            {},
            ["get", "name"],
            {
                "text-font": ["literal", [TEXT_FONT]],
                "font-scale": title_scale,
                "text-color": title_color,
                "org.maplibre.mlnrs:text-font-variation-settings": {
                    "wght": title_wght,
                    "wdth": self.width
                },
                "org.maplibre.mlnrs:text-font-feature-settings": {
                    "smcp": smcp
                }
            },
            "\n",
            {},
            ["get", "eta"],
            {
                "text-font": ["literal", [TEXT_FONT]],
                "font-scale": eta_scale,
                "text-color": eta_color,
                "org.maplibre.mlnrs:text-font-variation-settings": {
                    "wght": eta_wght,
                    "wdth": eta_wdth
                },
                "org.maplibre.mlnrs:text-font-feature-settings": {
                    "tnum": 1,
                    "zero": zero,
                    "smcp": smcp
                }
            }
        ])
    }

    fn place_variations_expr(&self) -> Value {
        let heavy = (self.weight + 250.0).clamp(200.0, 900.0);
        let light = (self.weight - 150.0).clamp(100.0, 800.0);
        json!({
            "wght": ["interpolate", ["linear"], ["coalesce", ["get", "rank"], 10], 1, heavy, 12, light],
            "wdth": self.width
        })
    }

    fn road_variations_expr(&self) -> Value {
        let major = (self.weight + 150.0).clamp(200.0, 900.0);
        let minor = (self.weight - 100.0).clamp(100.0, 800.0);
        let road_wdth = (self.width - 12.0).clamp(62.5, 100.0);
        json!({
            "wght": ["match", ["get", "class"], ["motorway", "trunk", "primary"], major, minor],
            "wdth": road_wdth
        })
    }

    fn label_features_expr(&self) -> Value {
        let on = i32::from(self.small_caps);
        json!({ "smcp": on, "tnum": 1, "zero": on })
    }

    pub(super) fn build_style_json(&self) -> String {
        let (bg, water, park, road, road_casing, building, place_color, road_label, halo) = if self.is_dark() {
            ("#0b1120", "#172554", "#132a1e", "#334155", "#1e293b", "#1e293b", "#cbd5e1", "#94a3b8", "#0b1120")
        } else {
            ("#f4f5f7", "#cfe2f3", "#dcecd8", "#ffffff", "#cbd5e1", "#e5e9f0", "#334155", "#64748b", "#ffffff")
        };
        let transition = json!({ "duration": if self.animate { ANIMATION_MS as u64 } else { 450 }, "delay": 0 });

        json!({
            "version": 8,
            "name": "OpenFreeMap · Dynamic fonts",
            "font-faces": {
                TEXT_FONT: NOTO_SANS_VAR_URL
            },
            "sources": {
                "openmaptiles": { "type": "vector", "url": "https://tiles.openfreemap.org/planet" },
                SOURCE_ID: { "type": "geojson", "data": Self::features_json() }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": bg } },
                {
                    "id": "water", "type": "fill", "source": "openmaptiles", "source-layer": "water",
                    "paint": { "fill-color": water }
                },
                {
                    "id": "parks", "type": "fill", "source": "openmaptiles", "source-layer": "park",
                    "paint": { "fill-color": park }
                },
                {
                    "id": "buildings", "type": "fill", "source": "openmaptiles", "source-layer": "building",
                    "minzoom": 13,
                    "paint": { "fill-color": building }
                },
                {
                    "id": "roads-casing", "type": "line", "source": "openmaptiles", "source-layer": "transportation",
                    "layout": { "line-cap": "round", "line-join": "round" },
                    "paint": {
                        "line-color": road_casing,
                        "line-width": ["interpolate", ["linear"], ["zoom"], 10, 2.0, 14, 8.0]
                    }
                },
                {
                    "id": "roads", "type": "line", "source": "openmaptiles", "source-layer": "transportation",
                    "layout": { "line-cap": "round", "line-join": "round" },
                    "paint": {
                        "line-color": road,
                        "line-width": ["interpolate", ["linear"], ["zoom"], 10, 1.0, 14, 6.0]
                    }
                },
                {
                    "id": ROAD_LAYER,
                    "type": "symbol",
                    "source": "openmaptiles",
                    "source-layer": "transportation_name",
                    "minzoom": 11,
                    "layout": {
                        "symbol-placement": "line",
                        "text-field": ["coalesce", ["get", "name:en"], ["get", "name"]],
                        "text-font": [TEXT_FONT],
                        "text-size": ["interpolate", ["linear"], ["zoom"], 11, 10.0, 15, 13.0],
                        "org.maplibre.mlnrs:text-font-variation-settings": self.road_variations_expr(),
                        "org.maplibre.mlnrs:text-font-feature-settings": self.label_features_expr()
                    },
                    "paint": {
                        "text-color": road_label,
                        "text-halo-color": halo,
                        "text-halo-width": 1.4
                    }
                },
                {
                    "id": PLACE_LAYER,
                    "type": "symbol",
                    "source": "openmaptiles",
                    "source-layer": "place",
                    "filter": ["in", ["get", "class"], ["literal", ["city", "town", "suburb", "neighbourhood"]]],
                    "layout": {
                        "text-field": ["coalesce", ["get", "name:en"], ["get", "name"]],
                        "text-font": [TEXT_FONT],
                        "text-size": [
                            "interpolate", ["linear"], ["coalesce", ["get", "rank"], 10],
                            1, 18.0,
                            6, 14.0,
                            12, 11.5
                        ],
                        "org.maplibre.mlnrs:text-font-variation-settings": self.place_variations_expr(),
                        "org.maplibre.mlnrs:text-font-feature-settings": self.label_features_expr()
                    },
                    "paint": {
                        "text-color": place_color,
                        "text-halo-color": halo,
                        "text-halo-width": 1.6
                    }
                },
                {
                    "id": SHIELD_LAYER,
                    "type": "symbol",
                    "source": SOURCE_ID,
                    "layout": {
                        "text-field": self.corridor_text_field_expr(),
                        "text-font": [SHIELDS_FONT, TEXT_FONT],
                        "text-size": self.text_size_expr(),
                        "text-line-height": 1.15,
                        "text-allow-overlap": true
                    },
                    "paint": {
                        "text-color": self.shield_body_expr(),
                        "text-color-transition": transition,
                        "text-halo-color": halo,
                        "text-halo-width": 1.6,
                        "org.maplibre.mlnrs:text-override-colors": self.override_colors_expr(),
                        "org.maplibre.mlnrs:text-override-colors-transition": transition
                    }
                }
            ]
        })
        .to_string()
    }

    fn sync_paint(&self, cx: &mut Scene<'_>) {
        let transition =
            json!({ "duration": if self.animate { ANIMATION_MS as u64 } else { 450 }, "delay": 0 }).to_string();
        cx.set_layer_property(SHIELD_LAYER, "text-color-transition", &transition);
        cx.set_layer_property(SHIELD_LAYER, "org.maplibre.mlnrs:text-override-colors-transition", &transition);
        cx.set_layer_property(SHIELD_LAYER, "text-color", &self.shield_body_expr().to_string());
        cx.set_layer_property(
            SHIELD_LAYER,
            "org.maplibre.mlnrs:text-override-colors",
            &self.override_colors_expr().to_string(),
        );
    }

    fn sync_typography(&self, cx: &mut Scene<'_>) {
        cx.set_layer_property(
            PLACE_LAYER,
            "org.maplibre.mlnrs:text-font-variation-settings",
            &self.place_variations_expr().to_string(),
        );
        cx.set_layer_property(
            PLACE_LAYER,
            "org.maplibre.mlnrs:text-font-feature-settings",
            &self.label_features_expr().to_string(),
        );
        cx.set_layer_property(
            ROAD_LAYER,
            "org.maplibre.mlnrs:text-font-variation-settings",
            &self.road_variations_expr().to_string(),
        );
        cx.set_layer_property(
            ROAD_LAYER,
            "org.maplibre.mlnrs:text-font-feature-settings",
            &self.label_features_expr().to_string(),
        );
        cx.set_layer_property(SHIELD_LAYER, "text-field", &self.corridor_text_field_expr().to_string());
        cx.set_layer_property(SHIELD_LAYER, "text-size", &self.text_size_expr().to_string());
    }

    fn default_fallback_faces() -> Vec<FontFace> {
        #[cfg(not(target_family = "wasm"))]
        {
            vec![FontFace::system(vec![(0, u32::from(char::MAX))])]
        }
        #[cfg(target_family = "wasm")]
        {
            Vec::new()
        }
    }

    fn install_font_face(cx: &mut Scene<'_>) {
        let face = FontFace::new(SHIELDS_FONT, "embedded://color-shields.ttf", vec![(0, u32::from(char::MAX))])
            .with_data(FontData::from(SHIELDS_TTF.to_vec()));
        let mut faces = vec![face];
        faces.extend(Self::default_fallback_faces());
        cx.set_fallback_font_faces(faces);
    }
}

impl Demo for ColorShields {
    fn info() -> DemoInfo {
        DemoInfo {
            id: "color-shields",
            title: "Dynamic fonts",
            icon: "palette",
            description: "Vary weight, width, features, and color shields from two fonts.",
            base: Base::Standalone,
        }
    }

    fn open(&mut self, cx: &mut Scene<'_>) {
        Self::install_font_face(cx);
        cx.load_json(self.build_style_json(), self.is_dark());
        cx.ease_to(37.785, -122.385, 11.35, 36.0, -14.0);
    }

    fn close(&mut self, cx: &mut Scene<'_>) {
        self.selected = None;
        cx.set_fallback_font_faces(Self::default_fallback_faces());
    }

    fn needs_tick(&self) -> bool {
        self.animate
    }

    fn tick(&mut self, dt_ms: f64, cx: &mut Scene<'_>) -> bool {
        if !self.animate {
            return false;
        }
        self.elapsed_ms += dt_ms;
        if self.elapsed_ms >= ANIMATION_MS {
            self.elapsed_ms %= ANIMATION_MS;
            self.step = (self.step + 1) % CYCLE_PALETTES.len();
            self.sync_paint(cx);
        }
        false
    }

    fn pick_layers(&self) -> &'static [&'static str] {
        &[SHIELD_LAYER]
    }

    fn on_tap(&mut self, tap: TapEvent, cx: &mut Scene<'_>) {
        let prev = self.selected.take();
        if let Some(id) = prev.as_deref() {
            cx.remove_feature_state(SOURCE_ID, id, "selected");
        }
        let hits = cx.query_layer_at(tap.screen, SHIELD_LAYER);
        let Some(hit) = hits.first() else {
            return;
        };
        let Some(id) = hit.id.clone() else {
            return;
        };
        if prev.as_deref() == Some(id.as_str()) {
            return;
        }
        let mut state = ValueObject::new();
        state.insert("selected".to_owned(), FeatureValue::Bool(true));
        cx.set_feature_state(SOURCE_ID, &id, state);
        self.selected = Some(id);
    }

    fn popup(&self, tap: TapEvent, hit: &QueryHit) -> Option<MapPopup> {
        let prop = |key: &str| hit.properties.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        let title = prop("name").unwrap_or("Corridor").to_owned();
        let subtitle = prop("highway").unwrap_or_default().to_owned();
        let rows = vec![
            ("Travel time".to_owned(), prop("eta").unwrap_or("—").to_owned()),
            ("Traffic".to_owned(), prop("traffic").unwrap_or("—").to_owned()),
            ("Selected".to_owned(), if self.selected == hit.id { "Yes".to_owned() } else { "No".to_owned() }),
        ];
        Some(MapPopup { screen_x: tap.screen.x, screen_y: tap.screen.y, title, subtitle, rows })
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        let prev_dark = self.is_dark();
        if let Some(cx) = ui.choice(
            "theme",
            "Palette",
            &mut self.theme,
            [("routes", "By route"), ("traffic", "Live traffic"), ("night", "Night")],
        ) {
            self.animate = false;
            if self.is_dark() == prev_dark {
                self.sync_paint(cx);
            } else {
                self.selected = None;
                cx.load_json(self.build_style_json(), self.is_dark());
            }
        }
        if let Some(cx) = ui.switch("animate", "Cycle palettes", &mut self.animate) {
            self.sync_paint(cx);
        }
        if let Some((size, cx)) =
            ui.slider_display("size", "Shield size", self.size_px, 32.0..=160.0, 4.0, format!("{:.0} px", self.size_px))
        {
            self.size_px = size;
            self.sync_typography(cx);
        }
        if let Some((w, cx)) =
            ui.slider_display("weight", "Label weight", self.weight, 200.0..=800.0, 50.0, format!("{:.0}", self.weight))
        {
            self.weight = w;
            self.sync_typography(cx);
        }
        if let Some((wdth, cx)) =
            ui.slider_display("width", "Label width", self.width, 65.0..=100.0, 5.0, format!("{:.0}%", self.width))
        {
            self.width = wdth;
            self.sync_typography(cx);
        }
        if let Some(cx) = ui.switch("small-caps", "Small caps & slashed zero", &mut self.small_caps) {
            self.sync_typography(cx);
        }
        ui.stat("hint", "Tap any shield to highlight it; zoom in to inspect sharp curves.");
    }
}
