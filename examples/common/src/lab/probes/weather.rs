//! Showcase: "Weather" (`mln-rs-particles`).
//!
//! GPU-instanced volumetric particles overlaid directly on whichever style,
//! 3D terrain, or projection the user currently has loaded: rain streaks,
//! fluttering snow, glowing embers, and spinning autumn leaves using a
//! procedural SDF style image.
//!
//! Embers stack three layers that share particle positions: a `multiply` soot
//! halo, then a soft `plus-lighter` glow and a small hot core. Light only adds,
//! so on a light map the glow and core alone would wash out to white; the soot
//! darkens the map under each ember so the light has somewhere to go. On a dark
//! map the soot barely changes anything and the embers glow as pure light.

use mln_particles::LAYER_TYPE;
use mln_style::bitmap::PremultipliedImage;
use mln_style::image::StyleImage;
use mln_style::size::Size;
use serde_json::json;

use crate::lab::{Control, ControlValue, HostState, Probe, ProbeCx, ProbeMeta, SegmentOption};

/// One layer id per [`Pass`], bottom to top. Every pass leaves
/// `particle-seed` at its default, so a preset's layers place the same
/// particles at the same positions.
const WEATHER_LAYERS: [&str; 3] = ["lab-weather-particles", "lab-weather-particles-1", "lab-weather-particles-2"];
const LEAF_IMAGE_ID: &str = "lab-weather-leaf";
const FROZEN_TIME_S: f64 = 12.5;

/// How one layer of a preset draws its particles.
#[derive(Clone, Copy)]
struct Pass {
    color: &'static str,
    opacity: f64,
    layer_blend: &'static str,
    size: f64,
    blur: f64,
}

#[derive(Clone, Copy)]
struct PresetSpec {
    /// At most `WEATHER_LAYERS.len()` passes, bottom to top.
    passes: &'static [Pass],
    image: &'static str,
    base_elevation: f64,
    wind_elevation_shift: f64,
    spread: f64,
    base_speed: f64,
    wind_speed_boost: f64,
    stretch: f64,
    base_turbulence: f64,
    wind_turbulence_boost: f64,
    spin: f64,
}

const RAIN: PresetSpec = PresetSpec {
    passes: &[Pass { color: "rgba(195, 222, 255, 0.72)", opacity: 1.0, layer_blend: "normal", size: 2.2, blur: 0.25 }],
    image: "",
    base_elevation: -86.0,
    wind_elevation_shift: 28.0,
    spread: 5.0,
    base_speed: 480.0,
    wind_speed_boost: 260.0,
    stretch: 0.048,
    base_turbulence: 4.0,
    wind_turbulence_boost: 16.0,
    spin: 0.0,
};

const SNOW: PresetSpec = PresetSpec {
    passes: &[Pass { color: "rgba(248, 252, 255, 0.92)", opacity: 1.0, layer_blend: "normal", size: 5.5, blur: 0.65 }],
    image: "",
    base_elevation: -84.0,
    wind_elevation_shift: 42.0,
    spread: 18.0,
    base_speed: 52.0,
    wind_speed_boost: 75.0,
    stretch: 0.0,
    base_turbulence: 22.0,
    wind_turbulence_boost: 44.0,
    spin: 75.0,
};

const EMBERS: PresetSpec = PresetSpec {
    passes: &[
        // A `particle-blur` of 1 fades from the center out, so the soot and
        // glow have no solid disc or hard rim.
        Pass { color: "#5a200c", opacity: 0.55, layer_blend: "multiply", size: 12.0, blur: 1.0 },
        Pass { color: "#ff4a0a", opacity: 0.5, layer_blend: "plus-lighter", size: 9.0, blur: 1.0 },
        Pass { color: "#ffd48a", opacity: 1.0, layer_blend: "plus-lighter", size: 2.5, blur: 0.6 },
    ],
    image: "",
    base_elevation: 72.0,
    wind_elevation_shift: -36.0,
    spread: 24.0,
    base_speed: 90.0,
    wind_speed_boost: 120.0,
    stretch: 0.016,
    base_turbulence: 28.0,
    wind_turbulence_boost: 52.0,
    spin: 0.0,
};

const LEAVES: PresetSpec = PresetSpec {
    passes: &[Pass { color: "#e06a2b", opacity: 0.92, layer_blend: "normal", size: 14.0, blur: 0.0 }],
    image: LEAF_IMAGE_ID,
    base_elevation: -70.0,
    wind_elevation_shift: 42.0,
    spread: 24.0,
    base_speed: 65.0,
    wind_speed_boost: 95.0,
    stretch: 0.0,
    base_turbulence: 30.0,
    wind_turbulence_boost: 60.0,
    spin: 135.0,
};

const _: () = {
    let presets = [RAIN, SNOW, EMBERS, LEAVES];
    let mut i = 0;
    while i < presets.len() {
        assert!(!presets[i].passes.is_empty() && presets[i].passes.len() <= WEATHER_LAYERS.len());
        i += 1;
    }
};

/// Generates a crisp 32×32 analytical SDF silhouette of a pointed leaf with a
/// short stem, using MapLibre's `0.75` SDF contour convention.
fn leaf_sdf_image() -> StyleImage {
    const DIM: u32 = 32;
    let half = DIM as f32 * 0.5;
    let mut data = Vec::with_capacity((DIM * DIM * 4) as usize);
    for y in 0..DIM {
        let v = (y as f32 + 0.5) / half - 1.0;
        let v_body = v + 0.08;
        let stem_dy = v - v.clamp(0.56, 0.84);
        for x in 0..DIM {
            let u = (x as f32 + 0.5) / half - 1.0;
            // Pointed leaf body: intersection of two symmetric circles.
            let d_body = ((u - 0.48).hypot(v_body) - 0.84).max((u + 0.48).hypot(v_body) - 0.84);
            let d_stem = u.hypot(stem_dy) - 0.055;
            let dist_px = d_body.min(d_stem) * half;
            let alpha = (0.75 - dist_px / 6.0).clamp(0.0, 1.0);
            let a = (alpha * 255.0).round() as u8;
            data.extend_from_slice(&[a, a, a, a]);
        }
    }
    let bitmap = PremultipliedImage::from_vec(Size::new(DIM, DIM), data);
    StyleImage::new(LEAF_IMAGE_ID.to_owned(), bitmap, 2.0, true, Vec::new(), Vec::new(), None, None, None)
        .expect("leaf SDF image dimensions and ratio are valid")
}

pub(crate) struct WeatherProbe {
    pub(crate) effect: String,
    intensity: f64,
    wind_dir: f64,
    wind: f64,
    frozen: bool,
}

impl Default for WeatherProbe {
    fn default() -> Self {
        Self { effect: "rain".to_owned(), intensity: 12.0, wind_dir: 135.0, wind: 35.0, frozen: false }
    }
}

impl WeatherProbe {
    fn spec(&self) -> PresetSpec {
        match self.effect.as_str() {
            "snow" => SNOW,
            "embers" => EMBERS,
            "leaves" => LEAVES,
            _ => RAIN,
        }
    }

    fn wind_factor(&self) -> f64 {
        (self.wind / 100.0).clamp(0.0, 1.0)
    }

    fn elevation(&self) -> f64 {
        let s = self.spec();
        (s.base_elevation + s.wind_elevation_shift * self.wind_factor()).clamp(-90.0, 90.0)
    }

    fn speed(&self) -> f64 {
        let s = self.spec();
        s.base_speed + s.wind_speed_boost * self.wind_factor()
    }

    fn turbulence(&self) -> f64 {
        let s = self.spec();
        s.base_turbulence + s.wind_turbulence_boost * self.wind_factor()
    }

    fn time_value(&self) -> f64 {
        if self.frozen { FROZEN_TIME_S } else { -1.0 }
    }

    /// The current preset's layers, bottom to top.
    pub(crate) fn layers_json(&self) -> Vec<String> {
        let s = self.spec();
        WEATHER_LAYERS.iter().zip(s.passes).map(|(id, pass)| self.layer_json(id, pass)).collect()
    }

    fn layer_json(&self, id: &str, pass: &Pass) -> String {
        let s = self.spec();
        json!({
            "id": id,
            "type": LAYER_TYPE,
            "paint": {
                "particle-density": self.intensity,
                "particle-color": pass.color,
                "particle-opacity": pass.opacity,
                "particle-layer-blend": pass.layer_blend,
                "particle-size": pass.size,
                "particle-blur": pass.blur,
                "particle-image": s.image,
                "particle-direction": self.wind_dir,
                "particle-elevation": self.elevation(),
                "particle-spread": s.spread,
                "particle-speed": self.speed(),
                "particle-stretch": s.stretch,
                "particle-turbulence": self.turbulence(),
                "particle-spin": s.spin,
                "particle-time": self.time_value(),
            }
        })
        .to_string()
    }

    fn attach(&self, cx: &mut ProbeCx<'_>) {
        cx.set_style_image(leaf_sdf_image());
        Self::remove_layers(cx);
        for json in self.layers_json() {
            cx.add_layer_json(&json, None);
        }
    }

    fn remove_layers(cx: &mut ProbeCx<'_>) {
        for id in WEATHER_LAYERS {
            cx.remove_layer(id);
        }
    }

    /// Sets a property that every pass of the current preset shares.
    fn set_all(&self, cx: &mut ProbeCx<'_>, property: &str, value_json: &str) {
        for id in &WEATHER_LAYERS[..self.spec().passes.len()] {
            cx.set_layer_property(id, property, value_json);
        }
    }
}

impl Probe for WeatherProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "weather",
            title: "Weather",
            icon: "cloud-rain",
            description: "Rain, snow, embers, and falling leaves over any map.",
            needs_tap: false,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let intensity_display =
            if self.intensity <= 0.0 { "Off".to_owned() } else { format!("{}", self.intensity.round() as u32) };
        vec![
            Control::segmented_compact(
                "effect",
                "Effect",
                &self.effect,
                vec![
                    SegmentOption::new("rain", "Rain"),
                    SegmentOption::new("snow", "Snow"),
                    SegmentOption::new("embers", "Embers"),
                    SegmentOption::new("leaves", "Leaves"),
                ],
            ),
            Control::slider_display("intensity", "Intensity", self.intensity, 0.0, 24.0, 1.0, intensity_display),
            Control::slider("wind_dir", "Wind direction", self.wind_dir, 0.0, 360.0, 5.0, "°"),
            Control::slider("wind", "Wind", self.wind, 0.0, 100.0, 5.0, "%"),
            Control::switch("frozen", "Freeze in mid-air", self.frozen),
            Control::stat("hint", "Works over any map style, 3D terrain, or globe"),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("effect", ControlValue::String(v)) => {
                self.effect = v;
                self.attach(cx);
            }
            ("intensity", ControlValue::Number(n)) => {
                self.intensity = n.clamp(0.0, 24.0);
                self.set_all(cx, "particle-density", &format!("{:.2}", self.intensity));
            }
            ("wind_dir", ControlValue::Number(n)) => {
                self.wind_dir = n.clamp(0.0, 360.0);
                self.set_all(cx, "particle-direction", &format!("{:.1}", self.wind_dir));
            }
            ("wind", ControlValue::Number(n)) => {
                self.wind = n.clamp(0.0, 100.0);
                self.set_all(cx, "particle-elevation", &format!("{:.1}", self.elevation()));
                self.set_all(cx, "particle-speed", &format!("{:.1}", self.speed()));
                self.set_all(cx, "particle-turbulence", &format!("{:.1}", self.turbulence()));
            }
            ("frozen", ControlValue::Bool(b)) => {
                self.frozen = b;
                self.set_all(cx, "particle-time", &format!("{:.1}", self.time_value()));
            }
            _ => {}
        }
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        Self::remove_layers(cx);
        cx.remove_style_image(LEAF_IMAGE_ID);
    }
}
