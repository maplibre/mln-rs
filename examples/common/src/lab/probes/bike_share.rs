//! Showcase: "Bike share" (live data updates, feature state, global state,
//! and runtime style images).
//!
//! Real Paris Vélib' stations with simulated live bike & dock availability.

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_runtime::{FeatureState, FeatureStateSelector};
use mln_style::bitmap::PremultipliedImage;
use mln_style::feature::{Identifier, Value};
use mln_style::geo::LatLng;
use mln_style::image::StyleImage;
use mln_style::size::Size;

use crate::lab::{
    Control, ControlValue, HostState, LabEffect, MapPopup, Probe, ProbeCx, ProbeMeta, QueryHit, SegmentOption, TapEvent,
};

const SOURCE_ID: &str = "lab-bike-share-stations";
const CIRCLE_LAYER: &str = "lab-bike-share-circles";
const ICON_LAYER: &str = "lab-bike-share-icons";
const LABEL_LAYER: &str = "lab-bike-share-labels";
const BADGE_IMAGE_ID: &str = "lab-bike-share-badge";
const GLOBAL_VIEW_KEY: &str = "labBikeShareMode";

struct Station {
    id: u64,
    name: &'static str,
    lon: f64,
    lat: f64,
    capacity: u32,
    base_bikes: u32,
}

const STATIONS: &[Station] = &[
    Station { id: 1, name: "Louvre - Rivoli", lon: 2.3408, lat: 48.8606, capacity: 32, base_bikes: 18 },
    Station { id: 2, name: "Châtelet - Halles", lon: 2.3470, lat: 48.8586, capacity: 40, base_bikes: 24 },
    Station { id: 3, name: "Hôtel de Ville", lon: 2.3522, lat: 48.8566, capacity: 30, base_bikes: 12 },
    Station { id: 4, name: "Place de la Bastille", lon: 2.3692, lat: 48.8531, capacity: 38, base_bikes: 29 },
    Station { id: 5, name: "Place de la République", lon: 2.3638, lat: 48.8675, capacity: 44, base_bikes: 9 },
    Station { id: 6, name: "Le Marais - Archives", lon: 2.3578, lat: 48.8609, capacity: 24, base_bikes: 15 },
    Station { id: 7, name: "Saint-Germain-des-Prés", lon: 2.3333, lat: 48.8539, capacity: 28, base_bikes: 21 },
    Station { id: 8, name: "Odéon - Panthéon", lon: 2.3390, lat: 48.8515, capacity: 26, base_bikes: 6 },
    Station { id: 9, name: "Notre-Dame - Cité", lon: 2.3499, lat: 48.8530, capacity: 22, base_bikes: 16 },
    Station { id: 10, name: "Opéra Garnier", lon: 2.3319, lat: 48.8719, capacity: 36, base_bikes: 27 },
    Station { id: 11, name: "Concorde - Tuileries", lon: 2.3212, lat: 48.8656, capacity: 34, base_bikes: 11 },
    Station { id: 12, name: "Invalides", lon: 2.3127, lat: 48.8599, capacity: 28, base_bikes: 20 },
    Station { id: 13, name: "Tour Eiffel - Champ de Mars", lon: 2.2978, lat: 48.8561, capacity: 42, base_bikes: 33 },
    Station { id: 14, name: "Gare de Lyon", lon: 2.3735, lat: 48.8448, capacity: 46, base_bikes: 14 },
    Station { id: 15, name: "Gare du Nord", lon: 2.3553, lat: 48.8809, capacity: 48, base_bikes: 35 },
    Station { id: 16, name: "Canal Saint-Martin", lon: 2.3658, lat: 48.8726, capacity: 26, base_bikes: 8 },
    Station { id: 17, name: "Montmartre - Abbesses", lon: 2.3385, lat: 48.8845, capacity: 20, base_bikes: 4 },
    Station { id: 18, name: "Pigalle - Clichy", lon: 2.3374, lat: 48.8822, capacity: 30, base_bikes: 19 },
    Station { id: 19, name: "Saint-Lazare", lon: 2.3254, lat: 48.8764, capacity: 38, base_bikes: 26 },
    Station { id: 20, name: "Jardin du Luxembourg", lon: 2.3372, lat: 48.8462, capacity: 30, base_bikes: 17 },
];

pub(crate) struct BikeShareProbe {
    show: String,
    playing: bool,
    step: u32,
    elapsed_ms: f64,
    selected_id: Option<u64>,
}

impl Default for BikeShareProbe {
    fn default() -> Self {
        Self { show: "bikes".to_owned(), playing: true, step: 0, elapsed_ms: 0.0, selected_id: None }
    }
}

impl BikeShareProbe {
    fn counts(&self, station: &Station) -> (u32, u32) {
        let wave = ((f64::from(self.step) * 0.45 + (station.id as f64) * 0.9).sin() * 6.0).round() as i32;
        let bikes = (station.base_bikes as i32 + wave).clamp(0, station.capacity as i32) as u32;
        let docks = station.capacity.saturating_sub(bikes);
        (bikes, docks)
    }

    fn geojson(&self) -> String {
        let features: Vec<serde_json::Value> = STATIONS
            .iter()
            .map(|s| {
                let (bikes, docks) = self.counts(s);
                serde_json::json!({
                    "type": "Feature",
                    "id": s.id,
                    "geometry": { "type": "Point", "coordinates": [s.lon, s.lat] },
                    "properties": {
                        "name": s.name,
                        "bikes": bikes,
                        "docks": docks,
                        "capacity": s.capacity
                    }
                })
            })
            .collect();
        serde_json::json!({
            "type": "FeatureCollection",
            "features": features
        })
        .to_string()
    }

    fn badge_image() -> Option<StyleImage> {
        // 72 × 72 @2x (= 36 × 36 logical px): outer translucent halo ring at
        // 14.5..=16.5 logical px radius, cleanly outside the 13 px station
        // circle so digits inside the circle are never overlapped.
        let dim = 72u32;
        let mut rgba = vec![0u8; (dim * dim * 4) as usize];
        let center = (dim as f32 - 1.0) * 0.5;
        let inner = 29.5_f32;
        let outer = 33.5_f32;
        for y in 0..dim {
            for x in 0..dim {
                let dist = (x as f32 - center).hypot(y as f32 - center);
                let edge = (dist - inner).min(outer - dist);
                if edge > -1.0 {
                    let coverage = (edge + 1.0).clamp(0.0, 1.0);
                    let alpha = (coverage * 195.0).round() as u8;
                    let idx = ((y * dim + x) * 4) as usize;
                    // Premultiplied Prussian-blue-tinted outer ring.
                    rgba[idx] = ((15.0 / 255.0) * f32::from(alpha)).round() as u8;
                    rgba[idx + 1] = ((92.0 / 255.0) * f32::from(alpha)).round() as u8;
                    rgba[idx + 2] = ((153.0 / 255.0) * f32::from(alpha)).round() as u8;
                    rgba[idx + 3] = alpha;
                }
            }
        }
        let image = PremultipliedImage::from_vec(Size::new(dim, dim), rgba);
        StyleImage::new(BADGE_IMAGE_ID.to_owned(), image, 2.0, false, Vec::new(), Vec::new(), None, None, None).ok()
    }

    fn attach(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(LABEL_LAYER);
        cx.remove_layer(ICON_LAYER);
        cx.remove_layer(CIRCLE_LAYER);
        cx.remove_source(SOURCE_ID);

        if let Some(image) = Self::badge_image() {
            cx.set_style_image(image);
        }
        cx.set_global_state(GLOBAL_VIEW_KEY, &serde_json::json!(self.show).to_string());

        let source = serde_json::json!({
            "type": "geojson",
            "data": serde_json::from_str::<serde_json::Value>(&self.geojson()).unwrap_or_default()
        })
        .to_string();
        cx.add_source_json(SOURCE_ID, &source);

        let metric = serde_json::json!([
            "case",
            ["==", ["global-state", GLOBAL_VIEW_KEY], "docks"],
            ["get", "docks"],
            ["get", "bikes"]
        ]);

        let circles = serde_json::json!({
            "id": CIRCLE_LAYER,
            "type": "circle",
            "source": SOURCE_ID,
            "paint": {
                "circle-radius": [
                    "case",
                    ["boolean", ["feature-state", "selected"], false],
                    18,
                    13
                ],
                "circle-color": [
                    "interpolate", ["linear"], metric,
                    0, "#dc2626",
                    6, "#f59e0b",
                    16, "#0F5C99",
                    28, "#10b981"
                ],
                "circle-stroke-width": [
                    "case",
                    ["boolean", ["feature-state", "selected"], false],
                    3.5,
                    1.5
                ],
                "circle-stroke-color": "#ffffff"
            }
        })
        .to_string();
        cx.add_layer_json(&circles, None);

        let icons = serde_json::json!({
            "id": ICON_LAYER,
            "type": "symbol",
            "source": SOURCE_ID,
            "layout": {
                "icon-image": BADGE_IMAGE_ID,
                "icon-size": [
                    "case",
                    ["boolean", ["feature-state", "selected"], false],
                    1.32,
                    1.0
                ],
                "icon-allow-overlap": true
            },
            "paint": {
                "icon-opacity": [
                    "case",
                    ["boolean", ["feature-state", "selected"], false],
                    0.95,
                    0.45
                ]
            }
        })
        .to_string();
        cx.add_layer_json(&icons, None);

        let labels = serde_json::json!({
            "id": LABEL_LAYER,
            "type": "symbol",
            "source": SOURCE_ID,
            "layout": {
                "text-field": ["to-string", metric],
                "text-font": ["Noto Sans Bold"],
                "text-size": 11,
                "text-allow-overlap": true
            },
            "paint": {
                "text-color": "#ffffff"
            }
        })
        .to_string();
        cx.add_layer_json(&labels, None);

        if let Some(id) = self.selected_id {
            Self::set_selected_state(cx, id, true);
        }
    }

    fn set_selected_state(cx: &ProbeCx<'_>, id: u64, selected: bool) {
        let selector = FeatureStateSelector::feature(SOURCE_ID, Identifier::Uint(id));
        if selected {
            let mut state = FeatureState::new();
            state.insert("selected".to_owned(), Value::Bool(true));
            cx.set_feature_state(&selector, state);
        } else {
            cx.remove_feature_state(&selector);
        }
    }
}

impl Probe for BikeShareProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "bike-share",
            title: "Bike share",
            icon: "bike",
            description: "Simulated Paris bike stations with live updates and selection.",
            needs_tap: true,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let total: u32 = STATIONS
            .iter()
            .map(|s| {
                let (bikes, docks) = self.counts(s);
                if self.show == "docks" { docks } else { bikes }
            })
            .sum();
        let unit = if self.show == "docks" { "free docks" } else { "bikes available" };
        vec![
            Control::segmented(
                "show",
                "Show",
                &self.show,
                vec![SegmentOption::new("bikes", "Bikes"), SegmentOption::new("docks", "Docks")],
            ),
            Control::play("play", "Resume updates", "Pause updates", self.playing),
            Control::stat("total", format!("Simulated counts · {total} {unit} across {} stations", STATIONS.len())),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
        if let Ok(center) = LatLng::new(48.8625, 2.3450) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(12.6),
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
            ("show", ControlValue::String(v)) => {
                self.show = v;
                cx.set_global_state(GLOBAL_VIEW_KEY, &serde_json::json!(self.show).to_string());
            }
            ("play", ControlValue::Trigger | ControlValue::Bool(_)) => {
                self.playing = !self.playing;
                self.elapsed_ms = 0.0;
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
            if let Some(prev) = self.selected_id.take() {
                Self::set_selected_state(cx, prev, false);
            }
            cx.set_popup(None);
            return;
        };
        if let Some(prev) = self.selected_id.take() {
            Self::set_selected_state(cx, prev, false);
        }
        if let Some(id) = hit.id.as_deref().and_then(|s| s.parse::<u64>().ok()) {
            self.selected_id = Some(id);
            Self::set_selected_state(cx, id, true);
        }
        let title = hit.prop("name").unwrap_or("Station").to_owned();
        let bikes = hit.prop("bikes").unwrap_or("?");
        let docks = hit.prop("docks").unwrap_or("?");
        let capacity = hit.prop("capacity").unwrap_or("?");
        cx.set_popup(Some(MapPopup {
            screen_x: tap.screen.x,
            screen_y: tap.screen.y,
            title,
            subtitle: "Simulated Paris station".to_owned(),
            rows: vec![
                ("Bikes".to_owned(), bikes.to_owned()),
                ("Free docks".to_owned(), docks.to_owned()),
                ("Capacity".to_owned(), capacity.to_owned()),
            ],
        }));
    }

    fn needs_tick(&self) -> bool {
        self.playing
    }

    fn tick(&mut self, dt_ms: f64, cx: &mut ProbeCx<'_>) -> bool {
        self.elapsed_ms += dt_ms;
        if self.elapsed_ms >= 1200.0 {
            self.elapsed_ms = 0.0;
            self.step = self.step.wrapping_add(1);
            cx.set_geojson(SOURCE_ID, &self.geojson());
        }
        false
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        self.playing = false;
        self.selected_id = None;
        cx.remove_layer(LABEL_LAYER);
        cx.remove_layer(ICON_LAYER);
        cx.remove_layer(CIRCLE_LAYER);
        cx.remove_source(SOURCE_ID);
        cx.remove_style_image(BADGE_IMAGE_ID);
    }
}
