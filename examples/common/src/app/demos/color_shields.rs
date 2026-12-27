//! Showcase: "Vector color fonts".
//!
//! Renders multi-color highway shields across the San Francisco Bay Area from a
//! single 3 KB embedded `COLRv1` font face (`shields.ttf`). Each shield shares
//! one GPU vector glyph blob while dynamically recoloring its body (`text-color`)
//! and `CPAL` palette entries (`org.maplibre.mlnrs:text-palette-overrides`) per
//! feature, over smooth animated cycles, and on tap (`feature-state`)—staying
//! analytically crisp at any scale or camera pitch without re-rasterization.

use mln_engine::text::glyph::{FontData, FontFace};
use mln_style::feature::{Value as FeatureValue, ValueObject};
use serde_json::{Value, json};

use crate::app::{Base, Demo, DemoInfo, MapPopup, QueryHit, Scene, TapEvent, Ui};

const SHIELDS_TTF: &[u8] = include_bytes!("color_shields/shields.ttf");
const FONT_NAME: &str = "ColorShields";
const SOURCE_ID: &str = "color-shields-source";
const LAYER_ID: &str = "color-shields-layer";

struct Shield {
    id: u64,
    route: &'static str,
    name: &'static str,
    corridor: &'static str,
    traffic: &'static str,
    lng: f64,
    lat: f64,
    body: &'static str,
    cap: &'static str,
    border: &'static str,
    ring: &'static str,
}

const SHIELDS: &[Shield] = &[
    Shield {
        id: 1,
        route: "#12",
        name: "Interstate 12",
        corridor: "Bay Bridge",
        traffic: "heavy",
        lng: -122.373,
        lat: 37.798,
        body: "#1854ad",
        cap: "#db3244",
        border: "#162f50",
        ring: "#ffffff",
    },
    Shield {
        id: 2,
        route: "#34",
        name: "Express 34",
        corridor: "Golden Gate",
        traffic: "clear",
        lng: -122.478,
        lat: 37.819,
        body: "#007f5f",
        cap: "#f4a261",
        border: "#153e36",
        ring: "#fefae0",
    },
    Shield {
        id: 3,
        route: "#23",
        name: "Route 23",
        corridor: "Mission Bay",
        traffic: "moderate",
        lng: -122.391,
        lat: 37.771,
        body: "#3a0ca3",
        cap: "#f72585",
        border: "#240046",
        ring: "#ffffff",
    },
    Shield {
        id: 4,
        route: "#41",
        name: "Highway 41",
        corridor: "East Bay",
        traffic: "clear",
        lng: -122.295,
        lat: 37.812,
        body: "#2b2d42",
        cap: "#ef233c",
        border: "#8d99ae",
        ring: "#edf2f4",
    },
    Shield {
        id: 5,
        route: "#14",
        name: "Corridor 14",
        corridor: "Sunset",
        traffic: "moderate",
        lng: -122.482,
        lat: 37.756,
        body: "#1d3557",
        cap: "#e63946",
        border: "#457b9d",
        ring: "#f1faee",
    },
    Shield {
        id: 6,
        route: "#32",
        name: "Loop 32",
        corridor: "Alameda",
        traffic: "incident",
        lng: -122.265,
        lat: 37.768,
        body: "#9b2226",
        cap: "#ee9b00",
        border: "#370617",
        ring: "#fff3b0",
    },
    Shield {
        id: 7,
        route: "#21",
        name: "Coast 21",
        corridor: "Daly City",
        traffic: "clear",
        lng: -122.465,
        lat: 37.706,
        body: "#005f73",
        cap: "#0a9396",
        border: "#001219",
        ring: "#e9d8a6",
    },
    Shield {
        id: 8,
        route: "#43",
        name: "Link 43",
        corridor: "South SF",
        traffic: "heavy",
        lng: -122.405,
        lat: 37.721,
        body: "#5f0f40",
        cap: "#fb8b24",
        border: "#2d0a1f",
        ring: "#ffffff",
    },
    Shield {
        id: 9,
        route: "#13",
        name: "Marin 13",
        corridor: "Sausalito",
        traffic: "clear",
        lng: -122.485,
        lat: 37.858,
        body: "#2d6a4f",
        cap: "#74c69d",
        border: "#1b4332",
        ring: "#f8f9fa",
    },
    Shield {
        id: 10,
        route: "#24",
        name: "Bridge 24",
        corridor: "Emeryville",
        traffic: "moderate",
        lng: -122.299,
        lat: 37.840,
        body: "#1e6091",
        cap: "#52b69a",
        border: "#184e77",
        ring: "#ffffff",
    },
    Shield {
        id: 11,
        route: "#14",
        name: "Embarcadero 14",
        corridor: "North Beach",
        traffic: "clear",
        lng: -122.410,
        lat: 37.804,
        body: "#0f766e",
        cap: "#f97316",
        border: "#134e4a",
        ring: "#ffffff",
    },
    Shield {
        id: 12,
        route: "#32",
        name: "Presidio 32",
        corridor: "Marina",
        traffic: "incident",
        lng: -122.442,
        lat: 37.792,
        body: "#7c2d12",
        cap: "#facc15",
        border: "#431407",
        ring: "#fef9c3",
    },
];

pub(crate) struct ColorShields {
    theme: &'static str,
    size_px: f64,
    animate: bool,
    step: usize,
    elapsed_ms: f64,
    selected: Option<String>,
}

impl Default for ColorShields {
    fn default() -> Self {
        Self { theme: "routes", size_px: 72.0, animate: true, step: 0, elapsed_ms: 0.0, selected: None }
    }
}

/// Animated palette keyframes cycled smoothly on the GPU via
/// `text-color-transition` and `org.maplibre.mlnrs:text-palette-overrides-transition`.
const ANIMATION_MS: f64 = 1400.0;

/// Converts HSL (`h` in degrees, `s` and `l` in `0..=1`) to a `#rrggbb` string.
fn hsl_hex(h: f64, s: f64, l: f64) -> String {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    let byte = |v: f64| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r1), byte(g1), byte(b1))
}

impl ColorShields {
    fn features_json() -> Value {
        let features: Vec<Value> = SHIELDS
            .iter()
            .map(|s| {
                json!({
                    "type": "Feature",
                    "id": s.id,
                    "properties": {
                        "route": s.route,
                        "name": s.name,
                        "corridor": s.corridor,
                        "traffic": s.traffic,
                        "body": s.body,
                        "cap": s.cap,
                        "border": s.border,
                        "ring": s.ring
                    },
                    "geometry": { "type": "Point", "coordinates": [s.lng, s.lat] }
                })
            })
            .collect();
        json!({ "type": "FeatureCollection", "features": features })
    }

    fn text_color_expr(&self) -> Value {
        if self.animate {
            let deg = (self.step as f64) * 90.0;
            return json!([
                "case",
                ["boolean", ["feature-state", "selected"], false],
                "#3a0ca3",
                [
                    "match",
                    ["get", "traffic"],
                    "clear",
                    hsl_hex(160.0 + deg, 0.72, 0.28),
                    "moderate",
                    hsl_hex(220.0 + deg, 0.68, 0.34),
                    "heavy",
                    hsl_hex(285.0 + deg, 0.62, 0.32),
                    hsl_hex(350.0 + deg, 0.78, 0.34)
                ]
            ]);
        }
        match self.theme {
            "traffic" => json!([
                "match",
                ["get", "traffic"],
                "clear",
                "#007f5f",
                "moderate",
                "#b45309",
                "heavy",
                "#b91c1c",
                "#831843"
            ]),
            "night" => json!("#0f172a"),
            _ => json!(["get", "body"]),
        }
    }

    fn palette_overrides_expr(&self) -> Value {
        let selected = json!(["boolean", ["feature-state", "selected"], false]);
        if self.animate {
            let deg = (self.step as f64) * 90.0;
            let cap_a = hsl_hex(deg + 10.0, 0.88, 0.52);
            let cap_b = hsl_hex(deg + 130.0, 0.85, 0.52);
            let cap_c = hsl_hex(deg + 250.0, 0.88, 0.55);
            let border_a = hsl_hex(deg + 190.0, 0.75, 0.28);
            let border_b = hsl_hex(deg + 310.0, 0.78, 0.32);
            let ring_tint = hsl_hex(deg + 60.0, 0.32, 0.96);
            return json!({
                "0": ["case", selected, "#fff3b0", ring_tint],
                "1": [
                    "case",
                    selected,
                    "#ff006e",
                    ["match", ["get", "traffic"], "clear", cap_b, "moderate", cap_a, cap_c]
                ],
                "2": [
                    "case",
                    selected,
                    "#00f5d4",
                    ["match", ["get", "traffic"], "clear", border_a, border_b]
                ]
            });
        }
        match self.theme {
            "traffic" => json!({
                "0": ["case", selected, "#fff3b0", "#ffffff"],
                "1": [
                    "case",
                    selected,
                    "#ff006e",
                    ["match", ["get", "traffic"], "clear", "#2ec4b6", "moderate", "#f59e0b", "heavy", "#ef4444", "#ec4899"]
                ],
                "2": [
                    "case",
                    selected,
                    "#00f5d4",
                    ["match", ["get", "traffic"], "clear", "#064e3b", "moderate", "#78350f", "heavy", "#7f1d1d", "#500724"]
                ]
            }),
            "night" => json!({
                "0": ["case", selected, "#fff3b0", "#f8fafc"],
                "1": [
                    "case",
                    selected,
                    "#ff006e",
                    ["match", ["get", "traffic"], "clear", "#22d3ee", "moderate", "#facc15", "heavy", "#fb7185", "#e879f9"]
                ],
                "2": ["case", selected, "#00f5d4", "#38bdf8"]
            }),
            _ => json!({
                "0": ["case", selected, "#fff3b0", ["get", "ring"]],
                "1": ["case", selected, "#ff006e", ["get", "cap"]],
                "2": ["case", selected, "#00f5d4", ["get", "border"]]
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
            (base * 0.55).round(),
            12,
            base.round(),
            15,
            (base * 1.65).min(240.0).round()
        ])
    }

    fn is_dark(&self) -> bool {
        self.theme == "night"
    }

    pub(super) fn build_style_json(&self) -> String {
        let (bg, water, park, road, road_casing, building) = if self.is_dark() {
            ("#0b1120", "#172554", "#132a1e", "#334155", "#1e293b", "#1e293b")
        } else {
            ("#f4f5f7", "#cfe2f3", "#dcecd8", "#ffffff", "#cbd5e1", "#e5e9f0")
        };
        let transition = json!({ "duration": if self.animate { ANIMATION_MS as u64 } else { 500 }, "delay": 0 });

        json!({
            "version": 8,
            "name": "OpenFreeMap · Vector color fonts",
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
                    "id": LAYER_ID,
                    "type": "symbol",
                    "source": SOURCE_ID,
                    "layout": {
                        "text-field": ["get", "route"],
                        "text-font": [FONT_NAME],
                        "text-size": self.text_size_expr(),
                        "text-allow-overlap": true,
                        "text-ignore-placement": true
                    },
                    "paint": {
                        "text-color": self.text_color_expr(),
                        "text-color-transition": transition,
                        "org.maplibre.mlnrs:text-palette-overrides": self.palette_overrides_expr(),
                        "org.maplibre.mlnrs:text-palette-overrides-transition": transition
                    }
                }
            ]
        })
        .to_string()
    }

    fn sync_paint(&self, cx: &mut Scene<'_>) {
        let transition =
            json!({ "duration": if self.animate { ANIMATION_MS as u64 } else { 500 }, "delay": 0 }).to_string();
        cx.set_layer_property(LAYER_ID, "text-color-transition", &transition);
        cx.set_layer_property(LAYER_ID, "org.maplibre.mlnrs:text-palette-overrides-transition", &transition);
        cx.set_layer_property(LAYER_ID, "text-color", &self.text_color_expr().to_string());
        cx.set_layer_property(
            LAYER_ID,
            "org.maplibre.mlnrs:text-palette-overrides",
            &self.palette_overrides_expr().to_string(),
        );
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
        let face = FontFace::new(FONT_NAME, "embedded://color-shields.ttf", vec![(0, u32::from(char::MAX))])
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
            title: "Vector color fonts",
            icon: "palette",
            description: "Recolor and scale vector highway shields without re-rasterizing.",
            base: Base::Standalone,
        }
    }

    fn open(&mut self, cx: &mut Scene<'_>) {
        Self::install_font_face(cx);
        cx.load_json(self.build_style_json(), self.is_dark());
        cx.ease_to(37.782, -122.390, 11.4, 42.0, -18.0);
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
            self.step = (self.step + 1) % 4;
            self.sync_paint(cx);
        }
        false
    }

    fn pick_layers(&self) -> &'static [&'static str] {
        &[LAYER_ID]
    }

    fn on_tap(&mut self, tap: TapEvent, cx: &mut Scene<'_>) {
        let prev = self.selected.take();
        if let Some(id) = prev.as_deref() {
            cx.remove_feature_state(SOURCE_ID, id, "selected");
        }
        let hits = cx.query_layer_at(tap.screen, LAYER_ID);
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
        let title = prop("name").unwrap_or("Route shield").to_owned();
        let subtitle = prop("corridor").unwrap_or_default().to_owned();
        let rows = vec![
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
                cx.load_json(self.build_style_json(), self.is_dark());
            }
        }
        if let Some(cx) = ui.switch("animate", "Animate colors", &mut self.animate) {
            self.sync_paint(cx);
        }
        if let Some((size, cx)) =
            ui.slider_display("size", "Shield size", self.size_px, 24.0..=180.0, 4.0, format!("{:.0} px", self.size_px))
        {
            self.size_px = size;
            cx.set_layer_property(LAYER_ID, "text-size", &self.text_size_expr().to_string());
        }
        ui.stat("hint", "Tap any shield to highlight it, or zoom in to inspect sharp curves.");
    }
}
