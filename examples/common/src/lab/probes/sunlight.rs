//! Showcase: "Sunlight & shadows" (3D terrain & ground lighting, ambient-tinted
//! cast shadows, building ambient occlusion, per-layer lighting mix, and
//! time-of-day sky/fog over hilly cities with rich OSM 3D buildings).

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_style::geo::LatLng;
use serde_json::json;

use crate::lab::{Control, ControlValue, HostState, LabEffect, PlaceItem, Probe, ProbeCx, ProbeMeta, SegmentOption};
use crate::style::TERRAIN_HILLSHADE;

const BASE_STYLE: &str = "liberty-3d";
const BUILDING_3D_LAYER: &str = "building-3d";
const GROUND_LIGHTING_MIX: &str = "org.maplibre.mlnrs:ground-lighting-mix";
const SYMBOL_LIGHTING_MIX: &str = "org.maplibre.mlnrs:symbol-lighting-mix";

const MIN_HOUR: f64 = 5.5;
const MAX_HOUR: f64 = 20.0;
/// Full daylight cycle (05:30 -> 20:00) takes ~18 seconds when animated.
const HOURS_PER_SECOND: f64 = 0.8;
const PRESET_TRANSITION_MS: u32 = 350;

const AO_WALL_INTENSITY: f64 = 0.55;
const AO_WALL_RADIUS: f64 = 4.5;
const AO_GROUND_INTENSITY: f64 = 0.65;
const AO_GROUND_RADIUS: f64 = 5.0;

struct CityPreset {
    id: &'static str,
    name: &'static str,
    subtitle: &'static str,
    lat: f64,
    lon: f64,
    zoom: f64,
    pitch: f64,
    bearing: f64,
}

const CITIES: &[CityPreset] = &[
    CityPreset {
        id: "san-francisco",
        name: "San Francisco",
        subtitle: "Nob Hill & Financial District",
        lat: 37.7930,
        lon: -122.4060,
        zoom: 15.1,
        pitch: 65.0,
        bearing: 12.0,
    },
    CityPreset {
        id: "hong-kong",
        name: "Hong Kong",
        subtitle: "Central & Victoria Peak",
        lat: 22.2785,
        lon: 114.1565,
        zoom: 15.1,
        pitch: 64.0,
        bearing: 195.0,
    },
    CityPreset {
        id: "innsbruck",
        name: "Innsbruck",
        subtitle: "Old Town & Nordkette",
        lat: 47.2692,
        lon: 11.3940,
        zoom: 14.8,
        pitch: 66.0,
        bearing: 10.0,
    },
    CityPreset {
        id: "seattle",
        name: "Seattle",
        subtitle: "Downtown & First Hill",
        lat: 47.6075,
        lon: -122.3335,
        zoom: 15.2,
        pitch: 62.0,
        bearing: 35.0,
    },
];

/// Atmospheric and lighting keyframe for a solar hour of day.
#[derive(Clone, Copy)]
struct DayKeyframe {
    hour: f64,
    azimuth: f64,
    polar: f64,
    sun_rgb: [f64; 3],
    sun_intensity: f64,
    ambient_rgb: [f64; 3],
    ambient_intensity: f64,
    sky_rgb: [f64; 3],
    horizon_rgb: [f64; 3],
    fog_rgb: [f64; 3],
}

/// Ordered keyframes spanning early dawn through blue-hour twilight.
/// Polar angles stay within `26°..=78°` so cast shadows stay crisp and
/// unbroken inside the shadow frustum's grazing limit.
const KEYFRAMES: &[DayKeyframe] = &[
    DayKeyframe {
        hour: 5.5,
        azimuth: 84.0,
        polar: 78.0,
        sun_rgb: [232.0, 128.0, 104.0],
        sun_intensity: 0.72,
        ambient_rgb: [88.0, 114.0, 174.0],
        ambient_intensity: 0.66,
        sky_rgb: [36.0, 56.0, 102.0],
        horizon_rgb: [224.0, 146.0, 128.0],
        fog_rgb: [158.0, 134.0, 152.0],
    },
    DayKeyframe {
        hour: 6.5,
        azimuth: 96.0,
        polar: 72.0,
        sun_rgb: [255.0, 176.0, 136.0],
        sun_intensity: 0.92,
        ambient_rgb: [138.0, 166.0, 212.0],
        ambient_intensity: 0.68,
        sky_rgb: [90.0, 130.0, 186.0],
        horizon_rgb: [244.0, 188.0, 154.0],
        fog_rgb: [234.0, 198.0, 178.0],
    },
    DayKeyframe {
        hour: 9.5,
        azimuth: 132.0,
        polar: 46.0,
        sun_rgb: [255.0, 244.0, 228.0],
        sun_intensity: 0.82,
        ambient_rgb: [176.0, 206.0, 242.0],
        ambient_intensity: 0.56,
        sky_rgb: [104.0, 172.0, 244.0],
        horizon_rgb: [220.0, 238.0, 255.0],
        fog_rgb: [228.0, 240.0, 252.0],
    },
    DayKeyframe {
        hour: 12.5,
        azimuth: 178.0,
        polar: 26.0,
        sun_rgb: [255.0, 253.0, 248.0],
        sun_intensity: 0.72,
        ambient_rgb: [184.0, 212.0, 245.0],
        ambient_intensity: 0.52,
        sky_rgb: [92.0, 166.0, 242.0],
        horizon_rgb: [230.0, 243.0, 255.0],
        fog_rgb: [238.0, 246.0, 255.0],
    },
    DayKeyframe {
        hour: 16.75,
        azimuth: 248.0,
        polar: 68.0,
        sun_rgb: [255.0, 184.0, 108.0],
        sun_intensity: 0.95,
        ambient_rgb: [126.0, 163.0, 216.0],
        ambient_intensity: 0.72,
        sky_rgb: [74.0, 115.0, 178.0],
        horizon_rgb: [245.0, 176.0, 118.0],
        fog_rgb: [232.0, 190.0, 158.0],
    },
    DayKeyframe {
        hour: 19.25,
        azimuth: 276.0,
        polar: 77.0,
        sun_rgb: [232.0, 122.0, 94.0],
        sun_intensity: 0.75,
        ambient_rgb: [77.0, 108.0, 168.0],
        ambient_intensity: 0.68,
        sky_rgb: [27.0, 44.0, 82.0],
        horizon_rgb: [134.0, 94.0, 122.0],
        fog_rgb: [82.0, 82.0, 122.0],
    },
    DayKeyframe {
        hour: 20.0,
        azimuth: 284.0,
        polar: 78.0,
        sun_rgb: [204.0, 98.0, 92.0],
        sun_intensity: 0.55,
        ambient_rgb: [58.0, 84.0, 144.0],
        ambient_intensity: 0.64,
        sky_rgb: [18.0, 30.0, 62.0],
        horizon_rgb: [96.0, 74.0, 110.0],
        fog_rgb: [58.0, 62.0, 98.0],
    },
];

#[derive(Clone, Copy)]
struct SolarSample {
    azimuth: f64,
    polar: f64,
    sun_rgb: [f64; 3],
    sun_intensity: f64,
    ambient_rgb: [f64; 3],
    ambient_intensity: f64,
    sky_rgb: [f64; 3],
    horizon_rgb: [f64; 3],
    fog_rgb: [f64; 3],
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn lerp_rgb(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

fn rgb_hex(rgb: [f64; 3]) -> String {
    let r = rgb[0].round().clamp(0.0, 255.0) as u8;
    let g = rgb[1].round().clamp(0.0, 255.0) as u8;
    let b = rgb[2].round().clamp(0.0, 255.0) as u8;
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn sample_day(hour: f64) -> SolarSample {
    let h = hour.clamp(MIN_HOUR, MAX_HOUR);
    let mut a = KEYFRAMES[0];
    let mut b = KEYFRAMES[KEYFRAMES.len() - 1];
    for pair in KEYFRAMES.windows(2) {
        if h >= pair[0].hour && h <= pair[1].hour {
            a = pair[0];
            b = pair[1];
            break;
        }
    }
    let span = (b.hour - a.hour).max(1e-6);
    let t = ((h - a.hour) / span).clamp(0.0, 1.0);
    SolarSample {
        azimuth: lerp(a.azimuth, b.azimuth, t),
        polar: lerp(a.polar, b.polar, t),
        sun_rgb: lerp_rgb(a.sun_rgb, b.sun_rgb, t),
        sun_intensity: lerp(a.sun_intensity, b.sun_intensity, t),
        ambient_rgb: lerp_rgb(a.ambient_rgb, b.ambient_rgb, t),
        ambient_intensity: lerp(a.ambient_intensity, b.ambient_intensity, t),
        sky_rgb: lerp_rgb(a.sky_rgb, b.sky_rgb, t),
        horizon_rgb: lerp_rgb(a.horizon_rgb, b.horizon_rgb, t),
        fog_rgb: lerp_rgb(a.fog_rgb, b.fog_rgb, t),
    }
}

fn format_clock(hours: f64) -> String {
    let total_minutes = (hours.clamp(0.0, 24.0) * 60.0).round() as u32;
    let h = (total_minutes / 60) % 24;
    let m = total_minutes % 60;
    format!("{h:02}:{m:02}")
}

/// Snapshot of style state captured before patching so [`Probe::deactivate`]
/// restores the host catalog style cleanly.
#[derive(Default)]
struct SavedStyle {
    captured: bool,
    sky: Option<String>,
    building_color: Option<String>,
    building_opacity: Option<String>,
    hillshade_visibility: Option<String>,
}

pub(crate) struct SunlightProbe {
    active_city: String,
    time_hours: f64,
    animate: bool,
    ground_mix: f64,
    shadow_intensity: f64,
    ambient_occlusion: bool,
    shade_labels: bool,
    last_ui_minute_bucket: i32,
    saved: SavedStyle,
}

impl Default for SunlightProbe {
    fn default() -> Self {
        Self {
            active_city: "san-francisco".to_owned(),
            time_hours: 16.75,
            animate: false,
            ground_mix: 1.0,
            shadow_intensity: 0.85,
            ambient_occlusion: true,
            shade_labels: false,
            last_ui_minute_bucket: (16.75 * 12.0) as i32,
            saved: SavedStyle::default(),
        }
    }
}

impl SunlightProbe {
    fn preset_key(&self) -> &'static str {
        if self.time_hours < 9.0 {
            "dawn"
        } else if self.time_hours < 15.0 {
            "noon"
        } else if self.time_hours < 18.25 {
            "golden"
        } else {
            "twilight"
        }
    }

    pub(crate) fn light_json(&self, transition_ms: u32) -> String {
        let s = sample_day(self.time_hours);
        let tr = json!({ "duration": transition_ms, "delay": 0 });
        json!({
            "anchor": "map",
            "position": [1.5, s.azimuth, s.polar],
            "position-transition": tr,
            "color": rgb_hex(s.sun_rgb),
            "color-transition": tr,
            "intensity": s.sun_intensity,
            "intensity-transition": tr,
            "ambient-color": rgb_hex(s.ambient_rgb),
            "ambient-color-transition": tr,
            "ambient-intensity": s.ambient_intensity,
            "ambient-intensity-transition": tr,
            "shadow-intensity": self.shadow_intensity,
            "shadow-intensity-transition": tr,
            GROUND_LIGHTING_MIX: self.ground_mix,
            format!("{GROUND_LIGHTING_MIX}-transition"): tr,
        })
        .to_string()
    }

    pub(crate) fn sky_json(&self, transition_ms: u32) -> String {
        let s = sample_day(self.time_hours);
        let tr = json!({ "duration": transition_ms, "delay": 0 });
        json!({
            "sky-color": rgb_hex(s.sky_rgb),
            "sky-color-transition": tr,
            "horizon-color": rgb_hex(s.horizon_rgb),
            "horizon-color-transition": tr,
            "fog-color": rgb_hex(s.fog_rgb),
            "fog-color-transition": tr,
            "sky-horizon-blend": 0.65,
            "horizon-fog-blend": 0.75,
            "fog-ground-blend": 0.6,
            "atmosphere-blend": ["interpolate", ["linear"], ["zoom"], 0, 1, 5, 1, 7, 0],
        })
        .to_string()
    }

    fn apply_atmosphere(&self, cx: &mut ProbeCx<'_>, transition_ms: u32) {
        let light = self.light_json(transition_ms);
        let sky = self.sky_json(transition_ms);
        cx.edit_style(|style| {
            style.set_root_property_json("light", &light)?;
            style.set_root_property_json("sky", &sky)
        });
    }

    fn apply_buildings(&self, cx: &mut ProbeCx<'_>) {
        let ao = self.ambient_occlusion;
        cx.edit_style(|style| {
            if style.layer(BUILDING_3D_LAYER).is_none() {
                return Ok(());
            }
            style.set_layer_property_json(BUILDING_3D_LAYER, "fill-extrusion-opacity", "1")?;
            style.set_layer_property_json(
                BUILDING_3D_LAYER,
                "fill-extrusion-color",
                r##"["coalesce",["get","colour"],"#e2dcd2"]"##,
            )?;
            style.set_layer_property_json(BUILDING_3D_LAYER, "fill-extrusion-vertical-gradient", "true")?;
            let (wall_i, ground_i) = if ao { (AO_WALL_INTENSITY, AO_GROUND_INTENSITY) } else { (0.0, 0.0) };
            style.set_layer_property_json(
                BUILDING_3D_LAYER,
                "fill-extrusion-ambient-occlusion-wall-intensity",
                &format!("{wall_i:.2}"),
            )?;
            style.set_layer_property_json(
                BUILDING_3D_LAYER,
                "fill-extrusion-ambient-occlusion-wall-radius",
                &format!("{AO_WALL_RADIUS:.1}"),
            )?;
            style.set_layer_property_json(
                BUILDING_3D_LAYER,
                "fill-extrusion-ambient-occlusion-ground-intensity",
                &format!("{ground_i:.2}"),
            )?;
            style.set_layer_property_json(
                BUILDING_3D_LAYER,
                "fill-extrusion-ambient-occlusion-ground-radius",
                &format!("{AO_GROUND_RADIUS:.1}"),
            )
        });
    }

    fn hide_hillshade(cx: &mut ProbeCx<'_>) {
        cx.edit_style(|style| {
            if style.layer(TERRAIN_HILLSHADE).is_some() {
                // Hide the catalog's baked NW hillshade so 3D terrain relief is
                // lit solely by the dynamic sun and cast shadows.
                style.set_layer_property_json(TERRAIN_HILLSHADE, "visibility", r#""none""#)?;
            }
            Ok(())
        });
    }

    fn apply_label_mix(&self, cx: &mut ProbeCx<'_>) {
        let mix = if self.shade_labels { self.ground_mix } else { 0.0 };
        let value_json = format!("{mix:.2}");
        cx.edit_style(|style| {
            let symbol_ids: Vec<String> = style
                .layers()
                .filter(|layer| layer.info().name() == "symbol")
                .map(|layer| layer.id().to_owned())
                .collect();
            for id in symbol_ids {
                style.set_layer_property_json(&id, SYMBOL_LIGHTING_MIX, &value_json)?;
            }
            Ok(())
        });
    }

    fn capture_and_apply_all(&mut self, cx: &mut ProbeCx<'_>, transition_ms: u32) {
        if !self.saved.captured {
            let mut captured = SavedStyle::default();
            cx.edit_style(|style| {
                captured.sky = style.root_property_json("sky").ok().flatten();
                if style.layer(BUILDING_3D_LAYER).is_some() {
                    captured.building_color =
                        style.layer_property_json(BUILDING_3D_LAYER, "fill-extrusion-color").ok().flatten();
                    captured.building_opacity =
                        style.layer_property_json(BUILDING_3D_LAYER, "fill-extrusion-opacity").ok().flatten();
                }
                if style.layer(TERRAIN_HILLSHADE).is_some() {
                    captured.hillshade_visibility =
                        style.layer_property_json(TERRAIN_HILLSHADE, "visibility").ok().flatten();
                }
                captured.captured = true;
                Ok(())
            });
            self.saved = captured;
        }
        self.apply_atmosphere(cx, transition_ms);
        Self::hide_hillshade(cx);
        self.apply_buildings(cx);
        self.apply_label_mix(cx);
    }

    fn restore_style(&mut self, cx: &mut ProbeCx<'_>) {
        let saved = std::mem::take(&mut self.saved);
        cx.edit_style(|style| {
            style.set_root_property_json("light", "null")?;
            let sky = saved.sky.as_deref().unwrap_or("null");
            style.set_root_property_json("sky", sky)?;
            if style.layer(TERRAIN_HILLSHADE).is_some() {
                let vis = saved.hillshade_visibility.as_deref().unwrap_or(r#""visible""#);
                style.set_layer_property_json(TERRAIN_HILLSHADE, "visibility", vis)?;
            }
            if style.layer(BUILDING_3D_LAYER).is_some() {
                let opacity = saved.building_opacity.as_deref().unwrap_or("null");
                let color = saved.building_color.as_deref().unwrap_or("null");
                style.set_layer_property_json(BUILDING_3D_LAYER, "fill-extrusion-opacity", opacity)?;
                style.set_layer_property_json(BUILDING_3D_LAYER, "fill-extrusion-color", color)?;
                style.set_layer_property_json(
                    BUILDING_3D_LAYER,
                    "fill-extrusion-ambient-occlusion-wall-intensity",
                    "null",
                )?;
                style.set_layer_property_json(
                    BUILDING_3D_LAYER,
                    "fill-extrusion-ambient-occlusion-wall-radius",
                    "null",
                )?;
                style.set_layer_property_json(
                    BUILDING_3D_LAYER,
                    "fill-extrusion-ambient-occlusion-ground-intensity",
                    "null",
                )?;
                style.set_layer_property_json(
                    BUILDING_3D_LAYER,
                    "fill-extrusion-ambient-occlusion-ground-radius",
                    "null",
                )?;
            }
            let symbol_ids: Vec<String> = style
                .layers()
                .filter(|layer| layer.info().name() == "symbol")
                .map(|layer| layer.id().to_owned())
                .collect();
            for id in symbol_ids {
                style.set_layer_property_json(&id, SYMBOL_LIGHTING_MIX, "null")?;
            }
            Ok(())
        });
    }

    fn fly_to_city(city: &CityPreset, cx: &mut ProbeCx<'_>) {
        if let Ok(center) = LatLng::new(city.lat, city.lon) {
            cx.camera(CameraUpdate {
                mode: CameraUpdateMode::Ease,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(city.zoom),
                    pitch: Some(city.pitch),
                    bearing: Some(city.bearing),
                    roll: Some(0.0),
                    ..Default::default()
                },
                animation: AnimationOptions::new(Duration::from_millis(800)),
                phase: GesturePhase::None,
            });
        }
    }
}

impl Probe for SunlightProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "sunlight",
            title: "Sunlight & shadows",
            icon: "sun",
            description: "Sunlit hills, cast shadows, and ambient occlusion over 3D cities.",
            needs_tap: false,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let items = CITIES.iter().map(|c| PlaceItem::new(c.id, c.name, c.subtitle)).collect();
        let ground_display = if self.ground_mix <= 0.005 {
            "Off".to_owned()
        } else {
            format!("{}%", (self.ground_mix * 100.0).round() as i32)
        };
        let shadow_display = if self.shadow_intensity <= 0.005 {
            "Off".to_owned()
        } else {
            format!("{}%", (self.shadow_intensity * 100.0).round() as i32)
        };
        let sample = sample_day(self.time_hours);
        let altitude = (90.0 - sample.polar).round() as i32;
        let azimuth = sample.azimuth.round() as i32;

        vec![
            Control::places("places", "Hilly cities", items, Some(self.active_city.clone())),
            Control::segmented_compact(
                "preset",
                "Time preset",
                self.preset_key(),
                vec![
                    SegmentOption::new("dawn", "Dawn"),
                    SegmentOption::new("noon", "Noon"),
                    SegmentOption::new("golden", "Golden"),
                    SegmentOption::new("twilight", "Twilight"),
                ],
            ),
            Control::slider_display(
                "time",
                "Time of day",
                self.time_hours,
                MIN_HOUR,
                MAX_HOUR,
                0.25,
                format_clock(self.time_hours),
            ),
            Control::switch("animate", "Animate day", self.animate),
            Control::slider_display("ground_mix", "Ground lighting", self.ground_mix, 0.0, 1.0, 0.05, ground_display),
            Control::slider_display(
                "shadow_intensity",
                "Cast shadows",
                self.shadow_intensity,
                0.0,
                1.0,
                0.05,
                shadow_display,
            ),
            Control::switch("ambient_occlusion", "Ambient occlusion", self.ambient_occlusion),
            Control::switch("shade_labels", "Shade map labels", self.shade_labels),
            Control::stat("sun_info", format!("Sun {azimuth}° · {altitude}° high · Try Globe for Earth curvature")),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.saved = SavedStyle::default();
        cx.emit(LabEffect::LoadCatalogStyle(BASE_STYLE));
        self.capture_and_apply_all(cx, 0);
        let city = CITIES.iter().find(|c| c.id == self.active_city).unwrap_or(&CITIES[0]);
        Self::fly_to_city(city, cx);
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.saved = SavedStyle::default();
        self.capture_and_apply_all(cx, 0);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("places", ControlValue::String(place)) => {
                if let Some(city) = CITIES.iter().find(|c| c.id == place) {
                    self.active_city = place;
                    Self::fly_to_city(city, cx);
                }
            }
            ("preset", ControlValue::String(preset)) => {
                self.animate = false;
                self.time_hours = match preset.as_str() {
                    "dawn" => 6.5,
                    "noon" => 12.5,
                    "twilight" => 19.25,
                    _ => 16.75,
                };
                self.last_ui_minute_bucket = (self.time_hours * 12.0).round() as i32;
                self.apply_atmosphere(cx, PRESET_TRANSITION_MS);
            }
            ("time", ControlValue::Number(hour)) => {
                self.animate = false;
                self.time_hours = hour.clamp(MIN_HOUR, MAX_HOUR);
                self.last_ui_minute_bucket = (self.time_hours * 12.0).round() as i32;
                self.apply_atmosphere(cx, 0);
            }
            ("animate", ControlValue::Bool(on)) => {
                self.animate = on;
            }
            ("ground_mix", ControlValue::Number(v)) => {
                self.ground_mix = v.clamp(0.0, 1.0);
                self.apply_atmosphere(cx, 0);
                if self.shade_labels {
                    self.apply_label_mix(cx);
                }
            }
            ("shadow_intensity", ControlValue::Number(v)) => {
                self.shadow_intensity = v.clamp(0.0, 1.0);
                self.apply_atmosphere(cx, 0);
            }
            ("ambient_occlusion", ControlValue::Bool(on)) => {
                self.ambient_occlusion = on;
                self.apply_buildings(cx);
            }
            ("shade_labels", ControlValue::Bool(on)) => {
                self.shade_labels = on;
                self.apply_label_mix(cx);
            }
            _ => {}
        }
    }

    fn needs_tick(&self) -> bool {
        self.animate
    }

    fn tick(&mut self, dt_ms: f64, cx: &mut ProbeCx<'_>) -> bool {
        if !self.animate {
            return false;
        }
        let span = MAX_HOUR - MIN_HOUR;
        let next = self.time_hours + dt_ms.max(0.0) * 1e-3 * HOURS_PER_SECOND;
        self.time_hours = MIN_HOUR + (next - MIN_HOUR).rem_euclid(span);
        self.apply_atmosphere(cx, 0);
        let bucket = (self.time_hours * 12.0).round() as i32;
        if bucket == self.last_ui_minute_bucket {
            false
        } else {
            self.last_ui_minute_bucket = bucket;
            true
        }
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        self.animate = false;
        self.restore_style(cx);
    }
}

#[cfg(test)]
mod tests {
    use mln_engine::{Context, ContextOptions, MapOptions};

    use super::*;
    use crate::lab::Lab;

    fn test_map_with_liberty_like_layers() -> mln_engine::Map {
        let context = Context::with_registry(&ContextOptions::default(), crate::registry()).unwrap();
        let mut map = context.create_map(MapOptions::default()).unwrap();
        map.set_style_json(
            r##"{
                "version": 8,
                "sources": {
                    "vec": { "type": "geojson", "data": { "type": "FeatureCollection", "features": [] } },
                    "terrain": { "type": "raster-dem", "tiles": ["https://example.com/{z}/{x}/{y}.png"] }
                },
                "sky": { "sky-color": "#88c6fc", "horizon-color": "#ffffff", "fog-color": "#ffffff" },
                "layers": [
                    { "id": "bg", "type": "background", "paint": { "background-color": "#f4f2ec" } },
                    { "id": "terrain-hillshade", "type": "hillshade", "source": "terrain" },
                    {
                        "id": "building-3d",
                        "type": "fill-extrusion",
                        "source": "vec",
                        "paint": { "fill-extrusion-color": "#d8d3cb", "fill-extrusion-opacity": 0.8 }
                    },
                    { "id": "place-labels", "type": "symbol", "source": "vec" }
                ]
            }"##,
        )
        .unwrap();
        map
    }

    #[test]
    fn daylight_keyframes_parse_into_light_and_sky_properties() {
        let mut map = test_map_with_liberty_like_layers();
        let mut probe = SunlightProbe::default();
        for hour in [5.5, 6.5, 9.5, 12.5, 16.75, 19.25, 20.0] {
            probe.time_hours = hour;
            map.set_style_root_property("light", &probe.light_json(0)).unwrap_or_else(|e| {
                panic!("light JSON at {hour}h should parse: {e}");
            });
            map.set_style_root_property("sky", &probe.sky_json(0)).unwrap_or_else(|e| {
                panic!("sky JSON at {hour}h should parse: {e}");
            });
        }
    }

    #[test]
    fn sunlight_applies_ground_lighting_ao_label_mix_animation_and_restores_on_deactivate() {
        let mut map = test_map_with_liberty_like_layers();
        let mut lab = Lab::new();

        let effects = lab.select_probe(Some("sunlight"), &mut map);
        assert!(effects.iter().any(|e| matches!(e, LabEffect::LoadCatalogStyle("liberty-3d"))));

        // Lighting, ground-lighting-mix, shadows, sky, hidden hillshade, opaque AO buildings.
        let light: serde_json::Value =
            serde_json::from_str(&map.style().root_property_json("light").unwrap().unwrap()).unwrap();
        assert_eq!(light["anchor"], "map");
        assert_eq!(light[GROUND_LIGHTING_MIX].as_f64().unwrap(), 1.0);
        assert!((light["shadow-intensity"].as_f64().unwrap() - 0.85).abs() < 1e-4);
        assert_eq!(
            map.style().layer_property_json(TERRAIN_HILLSHADE, "visibility").unwrap().as_deref(),
            Some(r#""none""#)
        );
        assert_eq!(
            map.style()
                .layer_property_json(BUILDING_3D_LAYER, "fill-extrusion-opacity")
                .unwrap()
                .unwrap()
                .parse::<f32>()
                .unwrap(),
            1.0
        );
        assert!(
            map.style()
                .layer_property_json(BUILDING_3D_LAYER, "fill-extrusion-ambient-occlusion-wall-intensity")
                .unwrap()
                .unwrap()
                .parse::<f32>()
                .unwrap()
                > 0.5
        );
        assert_eq!(
            map.style()
                .layer_property_json("place-labels", SYMBOL_LIGHTING_MIX)
                .unwrap()
                .unwrap()
                .parse::<f32>()
                .unwrap(),
            0.0
        );

        // Opting labels into scene lighting tracks ground_mix.
        lab.set_control("shade_labels", ControlValue::Bool(true), &mut map);
        lab.set_control("ground_mix", ControlValue::Number(0.5), &mut map);
        assert_eq!(
            map.style()
                .layer_property_json("place-labels", SYMBOL_LIGHTING_MIX)
                .unwrap()
                .unwrap()
                .parse::<f32>()
                .unwrap(),
            0.5
        );

        // Turning AO off zeros both wall and ground AO intensities.
        lab.set_control("ambient_occlusion", ControlValue::Bool(false), &mut map);
        assert_eq!(
            map.style()
                .layer_property_json(BUILDING_3D_LAYER, "fill-extrusion-ambient-occlusion-ground-intensity")
                .unwrap()
                .unwrap()
                .parse::<f32>()
                .unwrap(),
            0.0
        );

        // Animating advances the sun across ticks.
        assert!(!lab.needs_tick());
        lab.set_control("animate", ControlValue::Bool(true), &mut map);
        assert!(lab.needs_tick());
        let before_light = map.style().root_property_json("light").unwrap().unwrap();
        let _ = lab.tick(1000.0, &mut map);
        let after_light = map.style().root_property_json("light").unwrap().unwrap();
        assert_ne!(before_light, after_light);

        // Deactivating restores hillshade visibility, sky, building opacity, and default light.
        let _ = lab.select_probe(None, &mut map);
        assert!(!lab.needs_tick());
        assert_eq!(map.style().layer_property_json(TERRAIN_HILLSHADE, "visibility").unwrap(), None);
        let reset_sky: serde_json::Value =
            serde_json::from_str(&map.style().root_property_json("sky").unwrap().unwrap()).unwrap();
        assert_eq!(reset_sky["sky-color"], "rgba(136,198,252,1)");
        assert!(
            (map.style()
                .layer_property_json(BUILDING_3D_LAYER, "fill-extrusion-opacity")
                .unwrap()
                .unwrap()
                .parse::<f32>()
                .unwrap()
                - 0.8)
                .abs()
                < 1e-4
        );
        assert_eq!(map.style().root_property_json("light").unwrap(), None);
    }
}
