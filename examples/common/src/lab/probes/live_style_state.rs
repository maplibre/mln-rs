//! Probe for core programmatic style APIs: live GeoJSON updates, feature state,
//! global state, runtime style images (`set_style_image`), and dynamic
//! add/remove layers.

use std::collections::BTreeSet;
use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_runtime::{FeatureState, FeatureStateSelector};
use mln_style::bitmap::PremultipliedImage;
use mln_style::feature::{Identifier, Value};
use mln_style::geo::LatLng;
use mln_style::image::StyleImage;
use mln_style::size::Size;

use crate::lab::{
    ButtonStyle, Control, ControlValue, HostState, LabEffect, Probe, ProbeCategory, ProbeCx, ProbeMeta, QueryHit,
    TapEvent,
};

const SOURCE_ID: &str = "lab-live-points";
const CIRCLE_LAYER: &str = "lab-live-circles";
const HALO_LAYER: &str = "lab-live-halo";
const ICON_LAYER: &str = "lab-live-icons";
const RUNTIME_IMAGE_ID: &str = "lab-runtime-badge";

const ACCENT_PRESETS: [&str; 5] = ["#2563eb", "#16a34a", "#f59e0b", "#e11d48", "#7c3aed"];

pub(crate) struct LiveStyleStateProbe {
    point_count: usize,
    animate: bool,
    phase: f64,
    accent: String,
    show_halo: bool,
    show_runtime_icon: bool,
    selected: BTreeSet<String>,
    readout: String,
}

impl Default for LiveStyleStateProbe {
    fn default() -> Self {
        Self {
            point_count: 14,
            animate: false,
            phase: 0.0,
            accent: "#2563eb".to_owned(),
            show_halo: true,
            show_runtime_icon: true,
            selected: BTreeSet::new(),
            readout: "Tap any point to toggle its `selected` feature-state.".to_owned(),
        }
    }
}

impl LiveStyleStateProbe {
    fn geojson_data(&self) -> String {
        let center_lon = 4.8952;
        let center_lat = 52.3702;
        let features: Vec<serde_json::Value> = (1..=self.point_count)
            .map(|i| {
                let frac = (i - 1) as f64 / (self.point_count.max(1) as f64);
                let angle = frac * std::f64::consts::TAU + self.phase;
                let ring = if i % 2 == 0 { 0.011 } else { 0.006 };
                let lon = center_lon + ring * angle.cos();
                let lat = center_lat + ring * 0.65 * angle.sin();
                serde_json::json!({
                    "type": "Feature",
                    "id": i,
                    "geometry": { "type": "Point", "coordinates": [lon, lat] },
                    "properties": { "label": format!("#{i}") }
                })
            })
            .collect();
        serde_json::json!({
            "type": "FeatureCollection",
            "features": features
        })
        .to_string()
    }

    fn runtime_badge_image() -> Option<StyleImage> {
        let dim = 28u32;
        let mut rgba = vec![0u8; (dim * dim * 4) as usize];
        let half = (dim as f32 - 1.0) * 0.5;
        for y in 0..dim {
            for x in 0..dim {
                let dx = (x as f32 - half).abs();
                let dy = (y as f32 - half).abs();
                let manhattan = dx + dy;
                let idx = ((y * dim + x) * 4) as usize;
                if manhattan <= half - 3.0 {
                    // Bright amber diamond interior
                    rgba[idx] = 250;
                    rgba[idx + 1] = 204;
                    rgba[idx + 2] = 21;
                    rgba[idx + 3] = 255;
                } else if manhattan <= half {
                    // Crisp dark border
                    rgba[idx] = 15;
                    rgba[idx + 1] = 23;
                    rgba[idx + 2] = 42;
                    rgba[idx + 3] = 255;
                }
            }
        }
        let image = PremultipliedImage::from_vec(Size::new(dim, dim), rgba);
        StyleImage::new(RUNTIME_IMAGE_ID.to_owned(), image, 2.0, false, Vec::new(), Vec::new(), None, None, None).ok()
    }

    fn attach(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(ICON_LAYER);
        cx.remove_layer(CIRCLE_LAYER);
        cx.remove_layer(HALO_LAYER);
        cx.remove_source(SOURCE_ID);

        cx.set_global_state("labAccent", &serde_json::json!(self.accent).to_string());
        if let Some(badge) = Self::runtime_badge_image() {
            cx.set_style_image(badge);
        }

        let source = serde_json::json!({
            "type": "geojson",
            "data": serde_json::from_str::<serde_json::Value>(&self.geojson_data()).unwrap_or_default()
        })
        .to_string();
        cx.add_source_json(SOURCE_ID, &source);

        if self.show_halo {
            Self::add_halo_layer(cx);
        }

        let circles = serde_json::json!({
            "id": CIRCLE_LAYER,
            "type": "circle",
            "source": SOURCE_ID,
            "paint": {
                "circle-radius": ["case", ["boolean", ["feature-state", "selected"], false], 16, 10],
                "circle-color": ["case", ["boolean", ["feature-state", "selected"], false], "#facc15", ["coalesce", ["global-state", "labAccent"], "#2563eb"]],
                "circle-stroke-width": 2.5,
                "circle-stroke-color": "#ffffff"
            }
        })
        .to_string();
        cx.add_layer_json(&circles, None);

        if self.show_runtime_icon {
            Self::add_icon_layer(cx);
        }

        for id in &self.selected {
            let mut state = FeatureState::new();
            state.insert("selected".to_owned(), Value::Bool(true));
            cx.set_feature_state(&FeatureStateSelector::feature(SOURCE_ID, Identifier::String(id.clone())), state);
        }
    }

    fn add_halo_layer(cx: &ProbeCx<'_>) {
        let halo = serde_json::json!({
            "id": HALO_LAYER,
            "type": "circle",
            "source": SOURCE_ID,
            "paint": {
                "circle-radius": ["case", ["boolean", ["feature-state", "selected"], false], 24, 15],
                "circle-color": ["coalesce", ["global-state", "labAccent"], "#2563eb"],
                "circle-opacity": 0.25
            }
        })
        .to_string();
        cx.add_layer_json(&halo, Some(CIRCLE_LAYER));
    }

    fn add_icon_layer(cx: &ProbeCx<'_>) {
        let icons = serde_json::json!({
            "id": ICON_LAYER,
            "type": "symbol",
            "source": SOURCE_ID,
            "layout": {
                "icon-image": RUNTIME_IMAGE_ID,
                "icon-allow-overlap": true,
                "icon-offset": [0, -18]
            }
        })
        .to_string();
        cx.add_layer_json(&icons, None);
    }

    fn refresh_readout(&mut self) {
        if self.selected.is_empty() {
            self.readout = "No features selected. Tap any circle to toggle feature-state.".to_owned();
        } else {
            let ids: Vec<&str> = self.selected.iter().map(String::as_str).collect();
            self.readout = format!("Selected feature IDs (via feature-state): {}", ids.join(", "));
        }
    }
}

impl Probe for LiveStyleStateProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "live-style-state",
            title: "Live Style, GeoJSON & State",
            category: ProbeCategory::Programmatic,
            summary: "Exercises set_geojson_source_data, set_feature_state, set_global_state_property, set_style_image, and dynamic layer add/remove.",
            checklist: &[
                "Tap circles to toggle selected feature-state (size & color update live)",
                "Enable Animate points to stream GeoJSON updates without dropping feature-state",
                "Switch Global accent color and toggle Runtime icon / Extra halo layer",
            ],
            needs_tap: true,
            owns_style: false,
            requires_network_and_cache: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        vec![
            Control::slider("count", "Point count", self.point_count as f64, 4.0, 40.0, 1.0, ""),
            Control::toggle("animate", "Animate GeoJSON points", self.animate),
            Control::color("accent", "Global-state accent", &self.accent, &ACCENT_PRESETS),
            Control::toggle("halo", "Show extra halo layer", self.show_halo),
            Control::toggle("icon", "Show runtime badge image", self.show_runtime_icon),
            Control::button("clear-selection", "Clear feature-state selection", ButtonStyle::Secondary),
            Control::readout("selected", "Feature State", &self.readout),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
        if let Ok(center) = LatLng::new(52.3702, 4.8952) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(13.4),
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
            ("count", ControlValue::Number(v)) => {
                self.point_count = (v.round() as usize).clamp(4, 40);
                cx.set_geojson(SOURCE_ID, &self.geojson_data());
            }
            ("animate", ControlValue::Bool(on)) => {
                self.animate = on;
            }
            ("accent", ControlValue::String(color)) => {
                self.accent = color;
                cx.set_global_state("labAccent", &serde_json::json!(self.accent).to_string());
            }
            ("halo", ControlValue::Bool(on)) => {
                self.show_halo = on;
                if on {
                    Self::add_halo_layer(cx);
                } else {
                    cx.remove_layer(HALO_LAYER);
                }
            }
            ("icon", ControlValue::Bool(on)) => {
                self.show_runtime_icon = on;
                if on {
                    Self::add_icon_layer(cx);
                } else {
                    cx.remove_layer(ICON_LAYER);
                }
            }
            ("clear-selection", ControlValue::Trigger) => {
                self.selected.clear();
                cx.remove_feature_state(&FeatureStateSelector {
                    source_id: SOURCE_ID.to_owned(),
                    source_layer_id: None,
                    feature_id: None,
                    state_key: None,
                });
                self.refresh_readout();
            }
            _ => {}
        }
    }

    fn on_tap(&mut self, tap: TapEvent, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::QueryRenderedFeatures { screen: tap.screen, layers: Some(vec![CIRCLE_LAYER.to_owned()]) });
    }

    fn on_query_result(&mut self, _tap: TapEvent, hits: &[QueryHit], cx: &mut ProbeCx<'_>) {
        let Some(id) = hits.iter().find_map(|hit| hit.id.clone()) else {
            return;
        };
        let now_selected = if self.selected.remove(&id) {
            false
        } else {
            self.selected.insert(id.clone());
            true
        };
        let mut state = FeatureState::new();
        state.insert("selected".to_owned(), Value::Bool(now_selected));
        cx.set_feature_state(&FeatureStateSelector::feature(SOURCE_ID, Identifier::String(id)), state);
        self.refresh_readout();
    }

    fn needs_tick(&self) -> bool {
        self.animate
    }

    fn tick(&mut self, dt_ms: f64, cx: &mut ProbeCx<'_>) {
        self.phase = (self.phase + dt_ms * 0.0008).rem_euclid(std::f64::consts::TAU);
        cx.set_geojson(SOURCE_ID, &self.geojson_data());
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        self.animate = false;
        cx.remove_layer(ICON_LAYER);
        cx.remove_layer(CIRCLE_LAYER);
        cx.remove_layer(HALO_LAYER);
        cx.remove_source(SOURCE_ID);
        cx.remove_style_image(RUNTIME_IMAGE_ID);
    }
}
