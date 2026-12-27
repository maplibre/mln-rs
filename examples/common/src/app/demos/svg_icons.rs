//! Showcase: "SVG icons" (`org.maplibre.mlnrs:type: "svg"`).
//!
//! Demonstrates multi-color SVG icons (`data:image/svg+xml` URIs) rasterized on
//! demand into power-of-two scale buckets (`1x`–`8x`) alongside monochrome
//! `sdf: true` SVG icons tinted and haloed dynamically at draw time, placed
//! over a real OpenFreeMap Seattle basemap.

use serde_json::json;

use crate::app::{Base, Demo, DemoInfo, Scene, Ui};

const MULTICOLOR_LAYER: &str = "svg-multicolor-icons";
const SDF_LAYER: &str = "svg-sdf-icons";

const COMPASS_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="28" viewBox="0 0 28 28"><defs><linearGradient id="ring" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#334155"/><stop offset="100%" stop-color="#0f172a"/></linearGradient></defs><circle cx="14" cy="14" r="12" fill="url(#ring)" stroke="#f8fafc" stroke-width="1.6"/><polygon points="14,3.5 17.5,14 14,12.5 10.5,14" fill="#ef4444"/><polygon points="14,24.5 10.5,14 14,15.5 17.5,14" fill="#f1f5f9"/><circle cx="14" cy="14" r="2" fill="#fbbf24"/></svg>"##;

const SHIELD_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="28" viewBox="0 0 28 28"><defs><linearGradient id="shield" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#38bdf8"/><stop offset="100%" stop-color="#1d4ed8"/></linearGradient></defs><path d="M4 5h20v10c0 6-10 10-10 10S4 21 4 15V5z" fill="url(#shield)" stroke="#0f172a" stroke-width="1.6"/><rect x="4.8" y="5.8" width="18.4" height="4.6" fill="#dc2626"/><circle cx="14" cy="16.5" r="3.4" fill="#ffffff"/></svg>"##;

const PEAK_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="28" viewBox="0 0 28 28"><defs><linearGradient id="mtn" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#047857"/><stop offset="100%" stop-color="#064e3b"/></linearGradient></defs><circle cx="14" cy="14" r="12" fill="#ecfdf5" stroke="#065f46" stroke-width="1.5"/><polygon points="5,20 12.5,7.5 16.5,14 19,10.5 23,20" fill="url(#mtn)"/><polygon points="12.5,7.5 14.7,11.2 12.6,10.4 10.3,11.2" fill="#ffffff"/></svg>"##;

const PIN_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="28" viewBox="0 0 28 28"><path d="M14 2C8.5 2 4 6.5 4 12c0 6.8 10 14 10 14s10-7.2 10-14c0-5.5-4.5-10-10-10z" fill="#e11d48" stroke="#ffffff" stroke-width="1.6"/><circle cx="14" cy="11.5" r="3.8" fill="#ffffff"/></svg>"##;

const STAR_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="28" viewBox="0 0 28 28"><polygon points="14,2.5 17.6,9.8 25.5,11 19.7,16.6 21.1,24.5 14,20.8 6.9,24.5 8.3,16.6 2.5,11 10.4,9.8" fill="#f59e0b" stroke="#78350f" stroke-width="1.5" stroke-linejoin="round"/></svg>"##;

const ARROW_SDF_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="28" viewBox="0 0 28 28"><polygon points="14,2 25,25 14,19 3,25" fill="#000000"/></svg>"##;

const DIAMOND_SDF_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="28" viewBox="0 0 28 28"><polygon points="14,2 26,14 14,26 2,14" fill="#000000"/></svg>"##;

/// Encodes an SVG document as a readable `data:image/svg+xml;utf8,...` URI.
fn svg_data_url(svg: &str) -> String {
    let mut out = String::with_capacity(svg.len() + 48);
    out.push_str("data:image/svg+xml;utf8,");
    for byte in svg.bytes() {
        match byte {
            b'%' => out.push_str("%25"),
            b'#' => out.push_str("%23"),
            b'<' => out.push_str("%3C"),
            b'>' => out.push_str("%3E"),
            b'"' => out.push_str("%22"),
            b' ' => out.push_str("%20"),
            _ => out.push(char::from(byte)),
        }
    }
    out
}

pub(crate) struct SvgIcons {
    scale: f64,
    tint: &'static str,
    halo_width: f64,
}

impl Default for SvgIcons {
    fn default() -> Self {
        Self { scale: 2.0, tint: "#4f46e5", halo_width: 1.5 }
    }
}

impl SvgIcons {
    pub(crate) fn build_style_json(&self) -> String {
        json!({
            "version": 8,
            "name": "OpenFreeMap · SVG icons",
            "glyphs": "https://tiles.openfreemap.org/fonts/{fontstack}/{range}.pbf",
            "sprite": [
                {
                    "id": "svg",
                    "org.maplibre.mlnrs:type": "svg",
                    "org.maplibre.mlnrs:assets": {
                        "compass": svg_data_url(COMPASS_SVG),
                        "shield": svg_data_url(SHIELD_SVG),
                        "peak": svg_data_url(PEAK_SVG),
                        "pin": svg_data_url(PIN_SVG),
                        "star": svg_data_url(STAR_SVG),
                        "arrow": { "url": svg_data_url(ARROW_SDF_SVG), "sdf": true },
                        "diamond": { "url": svg_data_url(DIAMOND_SDF_SVG), "sdf": true }
                    }
                }
            ],
            "sources": {
                "openmaptiles": {
                    "type": "vector",
                    "url": "https://tiles.openfreemap.org/planet"
                },
                "multicolor": {
                    "type": "geojson",
                    "data": {
                        "type": "FeatureCollection",
                        "features": [
                            { "type": "Feature", "geometry": { "type": "Point", "coordinates": [-122.3344, 47.6456] }, "properties": { "icon": "svg:compass" } },
                            { "type": "Feature", "geometry": { "type": "Point", "coordinates": [-122.3493, 47.6205] }, "properties": { "icon": "svg:star" } },
                            { "type": "Feature", "geometry": { "type": "Point", "coordinates": [-122.3260, 47.6190] }, "properties": { "icon": "svg:shield" } },
                            { "type": "Feature", "geometry": { "type": "Point", "coordinates": [-122.2960, 47.6340] }, "properties": { "icon": "svg:peak" } },
                            { "type": "Feature", "geometry": { "type": "Point", "coordinates": [-122.3422, 47.6097] }, "properties": { "icon": "svg:pin" } }
                        ]
                    }
                },
                "tintable": {
                    "type": "geojson",
                    "data": {
                        "type": "FeatureCollection",
                        "features": [
                            { "type": "Feature", "geometry": { "type": "Point", "coordinates": [-122.3660, 47.6040] }, "properties": { "icon": "svg:arrow", "rotate": -55 } },
                            { "type": "Feature", "geometry": { "type": "Point", "coordinates": [-122.3316, 47.5952] }, "properties": { "icon": "svg:diamond", "rotate": 0 } },
                            { "type": "Feature", "geometry": { "type": "Point", "coordinates": [-122.2980, 47.5930] }, "properties": { "icon": "svg:arrow", "rotate": 80 } }
                        ]
                    }
                }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "#f3f1ec" } },
                {
                    "id": "landcover-wood",
                    "type": "fill",
                    "source": "openmaptiles",
                    "source-layer": "landcover",
                    "filter": ["in", "class", "wood", "grass"],
                    "paint": { "fill-color": "#dcead4", "fill-opacity": 0.7 }
                },
                {
                    "id": "parks",
                    "type": "fill",
                    "source": "openmaptiles",
                    "source-layer": "park",
                    "paint": { "fill-color": "#d5e7cb" }
                },
                {
                    "id": "water",
                    "type": "fill",
                    "source": "openmaptiles",
                    "source-layer": "water",
                    "paint": { "fill-color": "#bdd9ec" }
                },
                {
                    "id": "buildings",
                    "type": "fill",
                    "source": "openmaptiles",
                    "source-layer": "building",
                    "paint": { "fill-color": "#e4e0d8", "fill-outline-color": "#d6d1c7" }
                },
                {
                    "id": "roads-minor",
                    "type": "line",
                    "source": "openmaptiles",
                    "source-layer": "transportation",
                    "filter": ["!in", "class", "motorway", "trunk", "primary", "secondary"],
                    "layout": { "line-cap": "round", "line-join": "round" },
                    "paint": {
                        "line-color": "#ffffff",
                        "line-width": ["interpolate", ["linear"], ["zoom"], 11, 0.8, 15, 4.0]
                    }
                },
                {
                    "id": "roads-major-casing",
                    "type": "line",
                    "source": "openmaptiles",
                    "source-layer": "transportation",
                    "filter": ["in", "class", "primary", "secondary"],
                    "layout": { "line-cap": "round", "line-join": "round" },
                    "paint": {
                        "line-color": "#d5cdc0",
                        "line-width": ["interpolate", ["linear"], ["zoom"], 11, 2.5, 15, 8.0]
                    }
                },
                {
                    "id": "roads-major",
                    "type": "line",
                    "source": "openmaptiles",
                    "source-layer": "transportation",
                    "filter": ["in", "class", "primary", "secondary"],
                    "layout": { "line-cap": "round", "line-join": "round" },
                    "paint": {
                        "line-color": "#ffffff",
                        "line-width": ["interpolate", ["linear"], ["zoom"], 11, 1.5, 15, 6.0]
                    }
                },
                {
                    "id": "roads-highway-casing",
                    "type": "line",
                    "source": "openmaptiles",
                    "source-layer": "transportation",
                    "filter": ["in", "class", "motorway", "trunk"],
                    "layout": { "line-cap": "round", "line-join": "round" },
                    "paint": {
                        "line-color": "#d49a5a",
                        "line-width": ["interpolate", ["linear"], ["zoom"], 10, 2.5, 15, 10.5]
                    }
                },
                {
                    "id": "roads-highway",
                    "type": "line",
                    "source": "openmaptiles",
                    "source-layer": "transportation",
                    "filter": ["in", "class", "motorway", "trunk"],
                    "layout": { "line-cap": "round", "line-join": "round" },
                    "paint": {
                        "line-color": "#f9d689",
                        "line-width": ["interpolate", ["linear"], ["zoom"], 10, 1.5, 15, 8.0]
                    }
                },
                {
                    "id": "place-labels",
                    "type": "symbol",
                    "source": "openmaptiles",
                    "source-layer": "place",
                    "filter": ["in", "class", "neighbourhood", "suburb", "quarter"],
                    "layout": {
                        "text-field": ["get", "name"],
                        "text-font": ["Noto Sans Regular"],
                        "text-size": 11.5,
                        "text-transform": "uppercase",
                        "text-letter-spacing": 0.08
                    },
                    "paint": {
                        "text-color": "#64748b",
                        "text-halo-color": "#f3f1ec",
                        "text-halo-width": 1.5
                    }
                },
                {
                    "id": MULTICOLOR_LAYER,
                    "type": "symbol",
                    "source": "multicolor",
                    "layout": {
                        "icon-image": ["get", "icon"],
                        "icon-size": self.scale,
                        "icon-allow-overlap": true
                    }
                },
                {
                    "id": SDF_LAYER,
                    "type": "symbol",
                    "source": "tintable",
                    "layout": {
                        "icon-image": ["get", "icon"],
                        "icon-size": self.scale,
                        "icon-rotate": ["get", "rotate"],
                        "icon-allow-overlap": true
                    },
                    "paint": {
                        "icon-color": self.tint,
                        "icon-halo-color": "#ffffff",
                        "icon-halo-width": self.halo_width
                    }
                }
            ]
        })
        .to_string()
    }

    fn update_layers(&self, cx: &mut Scene<'_>) {
        let scale = json!(self.scale).to_string();
        cx.set_layer_property(MULTICOLOR_LAYER, "icon-size", &scale);
        cx.set_layer_property(SDF_LAYER, "icon-size", &scale);
        cx.set_layer_property(SDF_LAYER, "icon-color", &json!(self.tint).to_string());
        cx.set_layer_property(SDF_LAYER, "icon-halo-width", &json!(self.halo_width).to_string());
    }
}

impl Demo for SvgIcons {
    fn info() -> DemoInfo {
        DemoInfo {
            id: "svg-icons",
            title: "SVG icons",
            icon: "sparkles",
            description: "Multi-color vector pins and tintable icons at any scale.",
            base: Base::Standalone,
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        if let Some(cx) = ui.slider("scale", "Icon scale", &mut self.scale, 1.0..=4.0, 0.25, "x") {
            self.update_layers(cx);
        }
        if let Some(cx) = ui.choice(
            "tint",
            "Tint color",
            &mut self.tint,
            [("#4f46e5", "Indigo"), ("#dc2626", "Crimson"), ("#059669", "Emerald"), ("#d97706", "Amber")],
        ) {
            self.update_layers(cx);
        }
        if let Some(cx) = ui.slider("halo", "Halo width", &mut self.halo_width, 0.0..=3.0, 0.25, " px") {
            self.update_layers(cx);
        }
        ui.stat("status", format!("Scale {:.2}x · Multi-color raster + tintable icons", self.scale));
    }

    fn open(&mut self, cx: &mut Scene<'_>) {
        cx.load_json(self.build_style_json(), false);
        cx.top_down(47.620, -122.354, 12.5);
    }
}
