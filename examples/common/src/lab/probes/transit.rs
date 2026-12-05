//! Showcase: "Transit" (`mln-rs-ngon` + live GeoJSON).
//!
//! Amsterdam transit hubs coded by polygon shape alongside live IJ River
//! ferries gliding along real harbor crossings.

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_ngon::LAYER_TYPE;
use mln_style::geo::LatLng;

use crate::lab::{
    Control, ControlValue, HostState, LabEffect, MapPopup, Probe, ProbeCx, ProbeMeta, QueryHit, SegmentOption, TapEvent,
};

const HUBS_SOURCE: &str = "lab-transit-hubs";
const HUBS_LAYER: &str = "lab-transit-hubs-ngon";
const HUB_LABELS_LAYER: &str = "lab-transit-hub-labels";
const ROUTES_SOURCE: &str = "lab-transit-routes";
const ROUTES_LAYER: &str = "lab-transit-routes-line";
const FERRIES_SOURCE: &str = "lab-transit-ferries";
const FERRIES_LAYER: &str = "lab-transit-ferries-ngon";

struct Hub {
    name: &'static str,
    mode: &'static str,
    mode_label: &'static str,
    sides: u32,
    rotation: f64,
    color: &'static str,
    lon: f64,
    lat: f64,
}

const HUBS: &[Hub] = &[
    Hub {
        name: "Amsterdam Centraal",
        mode: "rail",
        mode_label: "Rail",
        sides: 6,
        rotation: 0.0,
        color: "#0F5C99",
        lon: 4.9003,
        lat: 52.3791,
    },
    Hub {
        name: "Muiderpoort",
        mode: "rail",
        mode_label: "Rail",
        sides: 6,
        rotation: 0.0,
        color: "#0F5C99",
        lon: 4.9317,
        lat: 52.3605,
    },
    Hub {
        name: "Amstel Station",
        mode: "rail",
        mode_label: "Rail",
        sides: 6,
        rotation: 0.0,
        color: "#0F5C99",
        lon: 4.9178,
        lat: 52.3467,
    },
    Hub {
        name: "Nieuwmarkt",
        mode: "metro",
        mode_label: "Metro",
        sides: 4,
        rotation: 45.0,
        color: "#f59e0b",
        lon: 4.9006,
        lat: 52.3722,
    },
    Hub {
        name: "Rokin",
        mode: "metro",
        mode_label: "Metro",
        sides: 4,
        rotation: 45.0,
        color: "#f59e0b",
        lon: 4.8927,
        lat: 52.3702,
    },
    Hub {
        name: "Waterlooplein",
        mode: "metro",
        mode_label: "Metro",
        sides: 4,
        rotation: 45.0,
        color: "#f59e0b",
        lon: 4.9018,
        lat: 52.3674,
    },
    Hub {
        name: "Vijzelgracht",
        mode: "metro",
        mode_label: "Metro",
        sides: 4,
        rotation: 45.0,
        color: "#f59e0b",
        lon: 4.8913,
        lat: 52.3604,
    },
    Hub {
        name: "Weesperplein",
        mode: "metro",
        mode_label: "Metro",
        sides: 4,
        rotation: 45.0,
        color: "#f59e0b",
        lon: 4.9078,
        lat: 52.3614,
    },
    Hub {
        name: "Noorderpark",
        mode: "metro",
        mode_label: "Metro",
        sides: 4,
        rotation: 45.0,
        color: "#f59e0b",
        lon: 4.9189,
        lat: 52.3887,
    },
    Hub {
        name: "CS Ferry Pier",
        mode: "ferry",
        mode_label: "Ferry pier",
        sides: 3,
        rotation: 0.0,
        color: "#0d9488",
        lon: 4.9008,
        lat: 52.3806,
    },
    Hub {
        name: "Buiksloterweg",
        mode: "ferry",
        mode_label: "Ferry pier",
        sides: 3,
        rotation: 180.0,
        color: "#0d9488",
        lon: 4.9018,
        lat: 52.3840,
    },
    Hub {
        name: "NDSM Wharf",
        mode: "ferry",
        mode_label: "Ferry pier",
        sides: 3,
        rotation: 180.0,
        color: "#0d9488",
        lon: 4.8935,
        lat: 52.3999,
    },
    Hub {
        name: "IJplein",
        mode: "ferry",
        mode_label: "Ferry pier",
        sides: 3,
        rotation: 180.0,
        color: "#0d9488",
        lon: 4.9128,
        lat: 52.3821,
    },
    Hub {
        name: "Pontsteiger",
        mode: "ferry",
        mode_label: "Ferry pier",
        sides: 3,
        rotation: 0.0,
        color: "#0d9488",
        lon: 4.8886,
        lat: 52.3910,
    },
    Hub {
        name: "Rijksmuseum",
        mode: "civic",
        mode_label: "Cultural hub",
        sides: 5,
        rotation: 0.0,
        color: "#8b5cf6",
        lon: 4.8852,
        lat: 52.3600,
    },
    Hub {
        name: "NEMO",
        mode: "civic",
        mode_label: "Cultural hub",
        sides: 5,
        rotation: 0.0,
        color: "#8b5cf6",
        lon: 4.9123,
        lat: 52.3742,
    },
    Hub {
        name: "Eye Filmmuseum",
        mode: "civic",
        mode_label: "Cultural hub",
        sides: 5,
        rotation: 0.0,
        color: "#8b5cf6",
        lon: 4.9009,
        lat: 52.3843,
    },
    Hub {
        name: "OBA Library",
        mode: "civic",
        mode_label: "Cultural hub",
        sides: 5,
        rotation: 0.0,
        color: "#8b5cf6",
        lon: 4.9078,
        lat: 52.3758,
    },
];

struct FerryRoute {
    name: &'static str,
    from: [f64; 2],
    to: [f64; 2],
    phase: f64,
    speed: f64,
}

const FERRY_ROUTES: &[FerryRoute] = &[
    FerryRoute { name: "F3 Buiksloterweg", from: [4.9008, 52.3806], to: [4.9018, 52.3840], phase: 0.15, speed: 0.22 },
    FerryRoute { name: "F4 NDSM Wharf", from: [4.8986, 52.3805], to: [4.8935, 52.3999], phase: 0.55, speed: 0.11 },
    FerryRoute { name: "F2 IJplein", from: [4.9022, 52.3804], to: [4.9128, 52.3821], phase: 0.35, speed: 0.16 },
    FerryRoute { name: "F7 Pontsteiger", from: [4.8886, 52.3910], to: [4.8935, 52.3999], phase: 0.80, speed: 0.14 },
];

pub(crate) struct TransitProbe {
    modes: Vec<String>,
    playing: bool,
    sim_time_s: f64,
    elapsed_ms: f64,
}

impl Default for TransitProbe {
    fn default() -> Self {
        Self {
            modes: vec!["rail".to_owned(), "metro".to_owned(), "ferry".to_owned(), "civic".to_owned()],
            playing: true,
            sim_time_s: 0.0,
            elapsed_ms: 0.0,
        }
    }
}

impl TransitProbe {
    fn hubs_geojson(&self) -> String {
        let features: Vec<serde_json::Value> = HUBS
            .iter()
            .filter(|h| self.modes.iter().any(|m| m == h.mode))
            .enumerate()
            .map(|(idx, h)| {
                serde_json::json!({
                    "type": "Feature",
                    "id": idx + 1,
                    "geometry": { "type": "Point", "coordinates": [h.lon, h.lat] },
                    "properties": {
                        "name": h.name,
                        "mode": h.mode_label,
                        "sides": h.sides,
                        "rotation": h.rotation,
                        "color": h.color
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

    fn routes_geojson(&self) -> String {
        let show = self.modes.iter().any(|m| m == "ferry");
        let features: Vec<serde_json::Value> = if show {
            FERRY_ROUTES
                .iter()
                .map(|r| {
                    serde_json::json!({
                        "type": "Feature",
                        "geometry": { "type": "LineString", "coordinates": [r.from, r.to] },
                        "properties": { "name": r.name }
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        serde_json::json!({ "type": "FeatureCollection", "features": features }).to_string()
    }

    fn ferries_geojson(&self) -> String {
        let show = self.modes.iter().any(|m| m == "ferry");
        let features: Vec<serde_json::Value> = if show {
            FERRY_ROUTES
                .iter()
                .enumerate()
                .map(|(idx, r)| {
                    let cycle = (self.sim_time_s * r.speed + r.phase).rem_euclid(2.0);
                    let (t, forward) = if cycle <= 1.0 { (cycle, true) } else { (2.0 - cycle, false) };
                    let lon = r.from[0] + (r.to[0] - r.from[0]) * t;
                    let lat = r.from[1] + (r.to[1] - r.from[1]) * t;
                    let dx = if forward { r.to[0] - r.from[0] } else { r.from[0] - r.to[0] };
                    let dy = if forward { r.to[1] - r.from[1] } else { r.from[1] - r.to[1] };
                    let heading = dx.atan2(dy).to_degrees().rem_euclid(360.0);
                    serde_json::json!({
                        "type": "Feature",
                        "id": 100 + idx,
                        "geometry": { "type": "Point", "coordinates": [lon, lat] },
                        "properties": {
                            "name": r.name,
                            "mode": "Simulated ferry",
                            "heading": heading
                        }
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        serde_json::json!({ "type": "FeatureCollection", "features": features }).to_string()
    }

    pub(crate) fn hubs_layer_json() -> String {
        serde_json::json!({
            "id": HUBS_LAYER,
            "type": LAYER_TYPE,
            "source": HUBS_SOURCE,
            "paint": {
                "ngon-corners": ["get", "sides"],
                "ngon-radius": 10.5,
                "ngon-rotate": ["get", "rotation"],
                "ngon-color": ["get", "color"],
                "ngon-stroke-width": 2.0,
                "ngon-stroke-color": "#ffffff"
            }
        })
        .to_string()
    }

    pub(crate) fn ferries_layer_json() -> String {
        serde_json::json!({
            "id": FERRIES_LAYER,
            "type": LAYER_TYPE,
            "source": FERRIES_SOURCE,
            "paint": {
                "ngon-corners": 3,
                "ngon-radius": 11.5,
                "ngon-rotate": ["get", "heading"],
                "ngon-color": "#0F5C99",
                "ngon-stroke-width": 2.2,
                "ngon-stroke-color": "#ffffff"
            }
        })
        .to_string()
    }

    fn attach(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(FERRIES_LAYER);
        cx.remove_layer(HUB_LABELS_LAYER);
        cx.remove_layer(HUBS_LAYER);
        cx.remove_layer(ROUTES_LAYER);
        cx.remove_source(FERRIES_SOURCE);
        cx.remove_source(HUBS_SOURCE);
        cx.remove_source(ROUTES_SOURCE);

        cx.add_source_json(
            ROUTES_SOURCE,
            &serde_json::json!({ "type": "geojson", "data": serde_json::from_str::<serde_json::Value>(&self.routes_geojson()).unwrap_or_default() }).to_string(),
        );
        cx.add_source_json(
            HUBS_SOURCE,
            &serde_json::json!({ "type": "geojson", "data": serde_json::from_str::<serde_json::Value>(&self.hubs_geojson()).unwrap_or_default() }).to_string(),
        );
        cx.add_source_json(
            FERRIES_SOURCE,
            &serde_json::json!({ "type": "geojson", "data": serde_json::from_str::<serde_json::Value>(&self.ferries_geojson()).unwrap_or_default() }).to_string(),
        );

        let routes = serde_json::json!({
            "id": ROUTES_LAYER,
            "type": "line",
            "source": ROUTES_SOURCE,
            "paint": {
                "line-color": "#0d9488",
                "line-width": 2.0,
                "line-opacity": 0.55,
                "line-dasharray": [3, 3]
            }
        })
        .to_string();
        cx.add_layer_json(&routes, None);
        cx.add_layer_json(&Self::hubs_layer_json(), None);
        cx.add_layer_json(&Self::ferries_layer_json(), None);

        let labels = serde_json::json!({
            "id": HUB_LABELS_LAYER,
            "type": "symbol",
            "source": HUBS_SOURCE,
            "layout": {
                "text-field": ["get", "name"],
                "text-font": ["Noto Sans Regular"],
                "text-size": 11,
                "text-offset": [0, 1.4],
                "text-anchor": "top",
                "text-optional": true
            },
            "paint": {
                "text-color": "#141B24",
                "text-halo-color": "#ffffff",
                "text-halo-width": 1.6
            }
        })
        .to_string();
        cx.add_layer_json(&labels, None);
    }

    fn refresh_sources(&self, cx: &ProbeCx<'_>) {
        cx.set_geojson(HUBS_SOURCE, &self.hubs_geojson());
        cx.set_geojson(ROUTES_SOURCE, &self.routes_geojson());
        cx.set_geojson(FERRIES_SOURCE, &self.ferries_geojson());
    }
}

impl Probe for TransitProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "transit",
            title: "Transit",
            icon: "train-front",
            description: "Sample Amsterdam transit hubs and simulated IJ ferries.",
            needs_tap: true,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let hub_count = HUBS.iter().filter(|h| self.modes.iter().any(|m| m == h.mode)).count();
        vec![
            Control::segmented_multi(
                "modes",
                "Modes",
                self.modes.clone(),
                vec![
                    SegmentOption::new("rail", "Rail").with_icon("train-front"),
                    SegmentOption::new("metro", "Metro").with_icon("tram-front"),
                    SegmentOption::new("ferry", "Ferry").with_icon("ship"),
                    SegmentOption::new("civic", "Civic").with_icon("landmark"),
                ],
            ),
            Control::play("play", "Resume ferries", "Pause ferries", self.playing),
            Control::stat("count", format!("Simulated ferries · {hub_count} sample hubs")),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
        if let Ok(center) = LatLng::new(52.3785, 4.9010) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(13.0),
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
            ("modes", ControlValue::String(mode)) => {
                if let Some(pos) = self.modes.iter().position(|m| m == &mode) {
                    if self.modes.len() > 1 {
                        self.modes.remove(pos);
                    }
                } else {
                    self.modes.push(mode);
                }
                self.refresh_sources(cx);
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
            layers: Some(vec![FERRIES_LAYER.to_owned(), HUBS_LAYER.to_owned(), HUB_LABELS_LAYER.to_owned()]),
        });
    }

    fn on_query_result(&mut self, tap: TapEvent, hits: &[QueryHit], cx: &mut ProbeCx<'_>) {
        let Some(hit) =
            hits.iter().find(|h| h.layer == FERRIES_LAYER || h.layer == HUBS_LAYER || h.layer == HUB_LABELS_LAYER)
        else {
            cx.set_popup(None);
            return;
        };
        let title = hit.prop("name").unwrap_or("Stop").to_owned();
        let subtitle = hit.prop("mode").unwrap_or("Transit").to_owned();
        let mut rows = Vec::new();
        if let Some(heading) = hit.prop("heading") {
            rows.push(("Heading".to_owned(), format!("{heading}°")));
        }
        if let Some(sides) = hit.prop("sides") {
            let shape = match sides {
                "3" => "Triangle",
                "4" => "Diamond",
                "5" => "Pentagon",
                "6" => "Hexagon",
                _ => "Polygon",
            };
            rows.push(("Marker".to_owned(), shape.to_owned()));
        }
        cx.set_popup(Some(MapPopup { screen_x: tap.screen.x, screen_y: tap.screen.y, title, subtitle, rows }));
    }

    fn needs_tick(&self) -> bool {
        self.playing && self.modes.iter().any(|m| m == "ferry")
    }

    fn tick(&mut self, dt_ms: f64, cx: &mut ProbeCx<'_>) -> bool {
        self.elapsed_ms += dt_ms;
        if self.elapsed_ms >= 180.0 {
            self.sim_time_s += self.elapsed_ms / 1000.0;
            self.elapsed_ms = 0.0;
            cx.set_geojson(FERRIES_SOURCE, &self.ferries_geojson());
        }
        false
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        self.playing = false;
        cx.remove_layer(FERRIES_LAYER);
        cx.remove_layer(HUB_LABELS_LAYER);
        cx.remove_layer(HUBS_LAYER);
        cx.remove_layer(ROUTES_LAYER);
        cx.remove_source(FERRIES_SOURCE);
        cx.remove_source(HUBS_SOURCE);
        cx.remove_source(ROUTES_SOURCE);
    }
}
