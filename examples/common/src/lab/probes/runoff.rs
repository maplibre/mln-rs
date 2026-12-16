//! Showcase: "Runoff" (a layer plugin that reads the terrain).
//!
//! Tapping the map rains a burst on the mountains there, and the water runs
//! down the 3D terrain the map draws: [`crate::runoff`]'s layer keeps a grid
//! of water over the ground around the view and draws it on the terrain. A
//! tap outside the grid moves the grid there, dry.

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_style::geo::LatLng;
use serde_json::json;

use crate::lab::{Control, ControlValue, HostState, LabEffect, PlaceItem, Probe, ProbeCx, ProbeMeta, TapEvent};
use crate::runoff::LAYER_TYPE;

const BASE_STYLE: &str = "liberty-3d";
const WATER_LAYER: &str = "lab-runoff-water";
const RAIN_LAYER: &str = "lab-runoff-rain";
/// The layers of Liberty that the water draws under: the 3D buildings, or
/// else the first labels.
const ABOVE_WATER: &[&str] = &["building-3d", "waterway_line_label", "water_name_point_label", "poi_r20"];
/// How long the rain over the whole grid takes to set in and to let up.
const STORM_FADE_MS: u32 = 900;

struct Place {
    id: &'static str,
    name: &'static str,
    subtitle: &'static str,
    /// Longitude and latitude.
    center: [f64; 2],
    zoom: f64,
    pitch: f64,
    bearing: f64,
}

const PLACES: &[Place] = &[
    Place {
        id: "yosemite",
        name: "Yosemite Valley",
        subtitle: "California · Granite walls",
        center: [-119.5936, 37.7362],
        zoom: 12.6,
        pitch: 58.0,
        bearing: 70.0,
    },
    Place {
        id: "zermatt",
        name: "Zermatt",
        subtitle: "Switzerland · Alpine valley",
        center: [7.7491, 46.0107],
        zoom: 12.4,
        pitch: 60.0,
        bearing: 200.0,
    },
    Place {
        id: "fuji",
        name: "Mount Fuji",
        subtitle: "Japan · Volcano slopes",
        center: [138.7274, 35.3606],
        zoom: 11.9,
        pitch: 55.0,
        bearing: -20.0,
    },
    Place {
        id: "canyon",
        name: "Grand Canyon",
        subtitle: "Arizona · Side canyons",
        center: [-112.1129, 36.1069],
        zoom: 12.3,
        pitch: 60.0,
        bearing: 35.0,
    },
];

/// The meters across the grid for a view at `zoom` and `latitude`: about as
/// far as the view shows.
fn extent_for(zoom: f64, latitude: f64) -> f64 {
    let meters_per_pixel = 78_271.5 * latitude.to_radians().cos() / 2f64.powf(zoom);
    (900.0 * meters_per_pixel).clamp(1_000.0, 200_000.0)
}

pub(crate) struct RunoffProbe {
    place: Option<String>,
    /// The middle of the grid, as longitude and latitude, and the meters
    /// across it.
    center: [f64; 2],
    extent: f64,
    /// Where the last burst rained, and how many have.
    rain_center: [f64; 2],
    bursts: u32,
    drains: u32,
    /// The meters of water a burst drops at its middle.
    rain_depth: f64,
    storm: bool,
    speed: f64,
}

impl Default for RunoffProbe {
    fn default() -> Self {
        let place = &PLACES[0];
        Self {
            place: Some(place.id.to_owned()),
            center: place.center,
            extent: extent_for(place.zoom, place.center[1]),
            rain_center: place.center,
            bursts: 0,
            drains: 0,
            rain_depth: 1.5,
            storm: false,
            speed: 1.0,
        }
    }
}

impl RunoffProbe {
    pub(crate) fn water_layer_json(&self) -> String {
        json!({
            "id": WATER_LAYER,
            "type": LAYER_TYPE,
            "paint": {
                "runoff-center": self.center,
                "runoff-extent": self.extent,
                "runoff-rain-center": self.rain_center,
                "runoff-rain-radius": self.rain_radius(),
                "runoff-rain-depth": self.rain_depth,
                "runoff-burst": self.bursts,
                "runoff-storm": self.storm_value(),
                "runoff-storm-transition": { "duration": STORM_FADE_MS, "delay": 0 },
                "runoff-speed": self.speed,
                "runoff-drain": self.drains,
            }
        })
        .to_string()
    }

    pub(crate) fn rain_layer_json(&self) -> String {
        json!({
            "id": RAIN_LAYER,
            "type": mln_particles::LAYER_TYPE,
            "paint": {
                "particle-density": 6.0,
                "particle-color": "rgba(205, 226, 255, 0.7)",
                "particle-opacity": self.storm_value(),
                "particle-opacity-transition": { "duration": STORM_FADE_MS, "delay": 0 },
                "particle-size": 1.6,
                "particle-blur": 0.25,
                "particle-direction": 165.0,
                "particle-elevation": -82.0,
                "particle-spread": 5.0,
                "particle-speed": 520.0,
                "particle-stretch": 0.048,
                "particle-turbulence": 6.0,
            }
        })
        .to_string()
    }

    fn storm_value(&self) -> f64 {
        if self.storm { 1.0 } else { 0.0 }
    }

    /// A burst rains over a twelfth of the grid's width.
    fn rain_radius(&self) -> f64 {
        self.extent / 12.0
    }

    fn attach(&self, cx: &mut ProbeCx<'_>) {
        Self::detach(cx);
        cx.add_layer_json_before_first(&self.water_layer_json(), ABOVE_WATER);
        cx.add_layer_json(&self.rain_layer_json(), None);
    }

    fn detach(cx: &mut ProbeCx<'_>) {
        cx.remove_layer(WATER_LAYER);
        cx.remove_layer(RAIN_LAYER);
    }

    fn set_water(cx: &mut ProbeCx<'_>, property: &str, value: &serde_json::Value) {
        cx.set_layer_property(WATER_LAYER, property, &value.to_string());
    }

    /// Moves the grid to `center`, as wide as a view at `zoom` shows.
    fn move_grid(&mut self, cx: &mut ProbeCx<'_>, center: [f64; 2], zoom: f64) {
        self.center = center;
        self.extent = extent_for(zoom, center[1]);
        Self::set_water(cx, "runoff-center", &json!(self.center));
        Self::set_water(cx, "runoff-extent", &json!(self.extent));
        Self::set_water(cx, "runoff-rain-radius", &json!(self.rain_radius()));
    }

    /// Whether `at` is well inside the grid, where a burst's rain all lands
    /// on it.
    fn holds(&self, at: [f64; 2]) -> bool {
        let east = (at[0] - self.center[0]) * 111_320.0 * self.center[1].to_radians().cos();
        let north = (at[1] - self.center[1]) * 110_540.0;
        east.abs().max(north.abs()) < 0.5 * self.extent - self.rain_radius()
    }

    fn fly_to(&mut self, cx: &mut ProbeCx<'_>, place: &Place) {
        self.place = Some(place.id.to_owned());
        self.move_grid(cx, place.center, place.zoom);
        if let Ok(center) = LatLng::new(place.center[1], place.center[0]) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Fly,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(place.zoom),
                    pitch: Some(place.pitch),
                    bearing: Some(place.bearing),
                    roll: Some(0.0),
                    ..Default::default()
                },
                animation: AnimationOptions::default(),
                phase: GesturePhase::None,
            });
        }
    }
}

impl Probe for RunoffProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "runoff",
            title: "Runoff",
            icon: "droplets",
            description: "Tap to rain on the mountains and watch it run downhill.",
            needs_tap: true,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let places = PLACES.iter().map(|place| PlaceItem::new(place.id, place.name, place.subtitle)).collect();
        vec![
            Control::places("places", "Mountains", places, self.place.clone()),
            Control::slider("rain", "Rain per tap", self.rain_depth, 0.5, 4.0, 0.5, " m"),
            Control::switch("storm", "Steady rain everywhere", self.storm),
            Control::slider("speed", "Flow speed", self.speed, 0.25, 3.0, 0.25, "×"),
            Control::play("drain", "Drain the water", "Drain the water", false),
            Control::stat("hint", "Tap the map to rain there · Tap far away to move the water there"),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::LoadCatalogStyle(BASE_STYLE));
        self.attach(cx);
        let place = self.place.as_deref().and_then(|id| PLACES.iter().find(|place| place.id == id));
        if let Some(place) = place.or(PLACES.first()) {
            self.fly_to(cx, place);
        }
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("places", ControlValue::String(id)) => {
                if let Some(place) = PLACES.iter().find(|place| place.id == id) {
                    self.fly_to(cx, place);
                }
            }
            ("rain", ControlValue::Number(depth)) => {
                self.rain_depth = depth.clamp(0.5, 4.0);
                Self::set_water(cx, "runoff-rain-depth", &json!(self.rain_depth));
            }
            ("storm", ControlValue::Bool(on)) => {
                self.storm = on;
                Self::set_water(cx, "runoff-storm", &json!(self.storm_value()));
                cx.set_layer_property(RAIN_LAYER, "particle-opacity", &json!(self.storm_value()).to_string());
            }
            ("speed", ControlValue::Number(speed)) => {
                self.speed = speed.clamp(0.25, 3.0);
                Self::set_water(cx, "runoff-speed", &json!(self.speed));
            }
            ("drain", ControlValue::Trigger | ControlValue::Bool(_)) => {
                self.drains += 1;
                Self::set_water(cx, "runoff-drain", &json!(self.drains));
            }
            _ => {}
        }
    }

    fn on_tap(&mut self, tap: TapEvent, cx: &mut ProbeCx<'_>) {
        let Some(at) = tap.lng_lat else {
            return;
        };
        let at = [at.longitude(), at.latitude()];
        if !self.holds(at) {
            self.place = None;
            let zoom = cx.map.snapshot().view.camera.zoom;
            self.move_grid(cx, at, zoom);
        }
        self.rain_center = at;
        self.bursts += 1;
        Self::set_water(cx, "runoff-rain-center", &json!(self.rain_center));
        Self::set_water(cx, "runoff-burst", &json!(self.bursts));
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        Self::detach(cx);
    }
}
