//! Showcase: "Earthquakes" (`mln-rs-color-expressions`).
//!
//! Pacific Ring of Fire earthquakes colored continuously by depth with
//! automatic contrast-safe magnitude labels.

use std::time::Duration;

use mln_color_expressions::{CONTRAST_COLOR_EXPRESSION, MIX_COLOR_EXPRESSION};
use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_style::geo::LatLng;

use crate::lab::{
    Control, ControlValue, HostState, LabEffect, MapPopup, Probe, ProbeCx, ProbeMeta, QueryHit, TapEvent,
};

const SOURCE_ID: &str = "lab-earthquakes-source";
const CIRCLE_LAYER: &str = "lab-earthquakes-circles";
const LABEL_LAYER: &str = "lab-earthquakes-labels";

const SHALLOW_PRESETS: &[&str] = &["#f59e0b", "#ef4444", "#fde047", "#38bdf8", "#22c55e"];
const DEEP_PRESETS: &[&str] = &["#1e1b4b", "#0f172a", "#701a75", "#14532d", "#f8fafc"];

struct Quake {
    place: &'static str,
    lon: f64,
    lat: f64,
    mag: f64,
    depth_km: f64,
}

/// Frozen Pacific seismic sample modeled on USGS M4.5+ catalog (public domain).
const QUAKES: &[Quake] = &[
    Quake { place: "Off east coast of Honshu, Japan", lon: 142.37, lat: 38.32, mag: 6.4, depth_km: 24.0 },
    Quake { place: "Izu Islands, Japan", lon: 140.12, lat: 31.45, mag: 5.8, depth_km: 390.0 },
    Quake { place: "Bonin Islands, Japan", lon: 141.60, lat: 27.80, mag: 6.1, depth_km: 485.0 },
    Quake { place: "Hokkaido Trench, Japan", lon: 144.82, lat: 42.18, mag: 5.5, depth_km: 42.0 },
    Quake { place: "Kuril Islands", lon: 151.35, lat: 46.20, mag: 5.9, depth_km: 68.0 },
    Quake { place: "Kamchatka Peninsula", lon: 160.45, lat: 53.12, mag: 6.2, depth_km: 31.0 },
    Quake { place: "Rat Islands, Aleutians", lon: 178.10, lat: 51.40, mag: 5.3, depth_km: 35.0 },
    Quake { place: "Fox Islands, Aleutians", lon: -168.40, lat: 52.85, mag: 5.7, depth_km: 29.0 },
    Quake { place: "Alaska Peninsula", lon: -157.80, lat: 55.30, mag: 6.5, depth_km: 22.0 },
    Quake { place: "Cook Inlet, Alaska", lon: -151.90, lat: 60.15, mag: 5.0, depth_km: 95.0 },
    Quake { place: "Haida Gwaii, Canada", lon: -132.45, lat: 52.78, mag: 5.4, depth_km: 14.0 },
    Quake { place: "Mendocino Ridge, California", lon: -125.10, lat: 40.35, mag: 5.2, depth_km: 10.0 },
    Quake { place: "Ridgecrest, California", lon: -117.59, lat: 35.77, mag: 5.6, depth_km: 11.0 },
    Quake { place: "Gulf of California, Mexico", lon: -109.90, lat: 25.40, mag: 5.1, depth_km: 12.0 },
    Quake { place: "Off coast of Michoacán, Mexico", lon: -103.25, lat: 18.35, mag: 6.3, depth_km: 20.0 },
    Quake { place: "Oaxaca, Mexico", lon: -96.40, lat: 16.12, mag: 5.8, depth_km: 48.0 },
    Quake { place: "Guatemala Trench", lon: -91.85, lat: 13.70, mag: 5.4, depth_km: 55.0 },
    Quake { place: "Nicoya Peninsula, Costa Rica", lon: -85.60, lat: 9.85, mag: 5.6, depth_km: 28.0 },
    Quake { place: "Off coast of Ecuador", lon: -80.45, lat: 0.35, mag: 6.0, depth_km: 21.0 },
    Quake { place: "Northern Peru", lon: -76.10, lat: -5.80, mag: 6.7, depth_km: 135.0 },
    Quake { place: "Southern Peru", lon: -73.40, lat: -15.95, mag: 5.7, depth_km: 64.0 },
    Quake { place: "Tarapacá, Chile", lon: -69.50, lat: -20.10, mag: 6.2, depth_km: 112.0 },
    Quake { place: "Antofagasta, Chile", lon: -68.90, lat: -23.70, mag: 6.8, depth_km: 195.0 },
    Quake { place: "Valparaíso, Chile", lon: -71.95, lat: -33.05, mag: 5.9, depth_km: 34.0 },
    Quake { place: "Maule, Chile", lon: -72.80, lat: -35.90, mag: 6.4, depth_km: 26.0 },
    Quake { place: "South Sandwich Trench", lon: -26.40, lat: -56.20, mag: 6.1, depth_km: 120.0 },
    Quake { place: "Kermadec Islands", lon: -177.20, lat: -29.60, mag: 6.6, depth_km: 44.0 },
    Quake { place: "Tonga Trench", lon: -174.80, lat: -21.15, mag: 6.3, depth_km: 520.0 },
    Quake { place: "Fiji Deep Zone", lon: 179.40, lat: -18.20, mag: 6.5, depth_km: 605.0 },
    Quake { place: "Vanuatu Arc", lon: 167.20, lat: -15.40, mag: 6.0, depth_km: 145.0 },
    Quake { place: "Solomon Islands", lon: 160.80, lat: -9.90, mag: 6.1, depth_km: 42.0 },
    Quake { place: "New Britain, Papua New Guinea", lon: 151.60, lat: -5.60, mag: 6.4, depth_km: 52.0 },
    Quake { place: "Banda Sea, Indonesia", lon: 129.40, lat: -6.30, mag: 6.5, depth_km: 340.0 },
    Quake { place: "Molucca Sea, Indonesia", lon: 126.40, lat: 1.50, mag: 5.8, depth_km: 48.0 },
    Quake { place: "Mindanao, Philippines", lon: 126.50, lat: 7.40, mag: 6.3, depth_km: 56.0 },
    Quake { place: "Luzon Strait, Philippines", lon: 121.80, lat: 19.20, mag: 5.4, depth_km: 32.0 },
    Quake { place: "Hualien, Taiwan", lon: 121.65, lat: 23.95, mag: 6.6, depth_km: 18.0 },
    Quake { place: "Ryukyu Islands, Japan", lon: 128.40, lat: 26.80, mag: 5.3, depth_km: 41.0 },
    Quake { place: "Java Trench, Indonesia", lon: 107.20, lat: -8.40, mag: 5.9, depth_km: 38.0 },
    Quake { place: "Sumatra, Indonesia", lon: 97.40, lat: 1.60, mag: 6.2, depth_km: 27.0 },
    Quake { place: "North Island, New Zealand", lon: 177.90, lat: -37.80, mag: 5.6, depth_km: 32.0 },
    Quake { place: "Fiordland, New Zealand", lon: 166.90, lat: -45.50, mag: 5.8, depth_km: 19.0 },
    Quake { place: "Mariana Trench", lon: 145.60, lat: 16.40, mag: 5.7, depth_km: 280.0 },
    Quake { place: "Hawaii Big Island", lon: -155.28, lat: 19.35, mag: 5.1, depth_km: 9.0 },
];

pub(crate) struct EarthquakesProbe {
    shallow_color: String,
    deep_color: String,
    min_mag: f64,
}

impl Default for EarthquakesProbe {
    fn default() -> Self {
        Self { shallow_color: "#f59e0b".to_owned(), deep_color: "#1e1b4b".to_owned(), min_mag: 5.0 }
    }
}

impl EarthquakesProbe {
    fn source_json(&self) -> String {
        let features: Vec<serde_json::Value> = QUAKES
            .iter()
            .filter(|q| q.mag >= self.min_mag)
            .enumerate()
            .map(|(idx, q)| {
                let depth_t = (q.depth_km / 600.0).clamp(0.0, 1.0);
                serde_json::json!({
                    "type": "Feature",
                    "id": idx + 1,
                    "geometry": { "type": "Point", "coordinates": [q.lon, q.lat] },
                    "properties": {
                        "place": q.place,
                        "mag": q.mag,
                        "mag_label": format!("{:.1}", q.mag),
                        "depth_km": q.depth_km,
                        "depth_t": depth_t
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

    fn mix_expr(&self) -> serde_json::Value {
        serde_json::json!([MIX_COLOR_EXPRESSION, self.shallow_color, self.deep_color, ["get", "depth_t"]])
    }

    fn contrast_expr(&self) -> serde_json::Value {
        serde_json::json!([CONTRAST_COLOR_EXPRESSION, self.mix_expr(), "#ffffff", "#0f172a"])
    }

    fn attach(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(LABEL_LAYER);
        cx.remove_layer(CIRCLE_LAYER);
        cx.remove_source(SOURCE_ID);

        cx.add_source_json(SOURCE_ID, &self.source_json());

        let circles = serde_json::json!({
            "id": CIRCLE_LAYER,
            "type": "circle",
            "source": SOURCE_ID,
            "paint": {
                "circle-radius": [
                    "interpolate", ["linear"], ["get", "mag"],
                    4.5, 9,
                    6.0, 15,
                    7.0, 22
                ],
                "circle-color": self.mix_expr(),
                "circle-stroke-width": 1.6,
                "circle-stroke-color": "rgba(255,255,255,0.85)"
            }
        })
        .to_string();
        cx.add_layer_json(&circles, None);

        let labels = serde_json::json!({
            "id": LABEL_LAYER,
            "type": "symbol",
            "source": SOURCE_ID,
            "layout": {
                "text-field": ["get", "mag_label"],
                "text-font": ["Noto Sans Bold"],
                "text-size": 10.5,
                "text-allow-overlap": true
            },
            "paint": {
                "text-color": self.contrast_expr()
            }
        })
        .to_string();
        cx.add_layer_json(&labels, None);
    }

    fn update_colors(&self, cx: &ProbeCx<'_>) {
        cx.set_layer_property(CIRCLE_LAYER, "circle-color", &self.mix_expr().to_string());
        cx.set_layer_property(LABEL_LAYER, "text-color", &self.contrast_expr().to_string());
    }
}

impl Probe for EarthquakesProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "earthquakes",
            title: "Earthquakes",
            icon: "activity",
            description: "Pacific quakes colored by depth with auto-contrast labels.",
            needs_tap: true,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let count = QUAKES.iter().filter(|q| q.mag >= self.min_mag).count();
        vec![
            Control::swatches("shallow", "Shallow (0 km)", &self.shallow_color, SHALLOW_PRESETS),
            Control::swatches("deep", "Deep (600 km)", &self.deep_color, DEEP_PRESETS),
            Control::slider_display(
                "min-mag",
                "Min magnitude",
                self.min_mag,
                4.5,
                6.5,
                0.2,
                format!("M{:.1}+", self.min_mag),
            ),
            Control::stat("count", format!("Sample catalog (modeled on USGS) · {count} shown")),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
        if let Ok(center) = LatLng::new(15.0, 170.0) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(2.1),
                    pitch: Some(0.0),
                    bearing: Some(0.0),
                    ..Default::default()
                },
                animation: AnimationOptions::new(Duration::from_millis(650)),
                phase: GesturePhase::None,
            });
        }
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("shallow", ControlValue::String(v)) => {
                self.shallow_color = v;
                self.update_colors(cx);
            }
            ("deep", ControlValue::String(v)) => {
                self.deep_color = v;
                self.update_colors(cx);
            }
            ("min-mag", ControlValue::Number(v)) => {
                self.min_mag = v;
                cx.set_geojson(SOURCE_ID, &self.source_json());
            }
            _ => {}
        }
    }

    fn on_tap(&mut self, tap: TapEvent, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::QueryRenderedFeatures {
            screen: tap.screen,
            layers: Some(vec![CIRCLE_LAYER.to_owned(), LABEL_LAYER.to_owned()]),
        });
    }

    fn on_query_result(&mut self, tap: TapEvent, hits: &[QueryHit], cx: &mut ProbeCx<'_>) {
        let Some(hit) = hits.iter().find(|h| h.layer == CIRCLE_LAYER || h.layer == LABEL_LAYER) else {
            cx.set_popup(None);
            return;
        };
        let title = hit.prop("place").unwrap_or("Earthquake").to_owned();
        let mag = hit.prop("mag_label").unwrap_or("?");
        let depth = hit.prop("depth_km").unwrap_or("?");
        cx.set_popup(Some(MapPopup {
            screen_x: tap.screen.x,
            screen_y: tap.screen.y,
            title,
            subtitle: format!("Magnitude {mag}"),
            rows: vec![("Depth".to_owned(), format!("{depth} km"))],
        }));
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.remove_layer(LABEL_LAYER);
        cx.remove_layer(CIRCLE_LAYER);
        cx.remove_source(SOURCE_ID);
    }
}
