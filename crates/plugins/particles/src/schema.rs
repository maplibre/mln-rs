//! Property schema, slot constants, enums, and evaluated parameter extraction
//! shared by `org.maplibre.particles` and `org.maplibre.particle-volume`.

use mln_plugin::{Color, EvaluatedLayer, PropertyDefault, PropertyDesc, Vec2};

/// Default birth color: warm luminous cream (`rgba(255, 230, 153, 1)`).
pub(crate) const DEFAULT_COLOR: Color = Color::rgba(1.0, 0.9, 0.6, 1.0);

/// Maximum per-octave particle slots for `org.maplibre.particle-volume`.
pub(crate) const MAX_VOLUME_COUNT: f32 = 32_768.0;

/// Maximum per-feature density for `org.maplibre.particles`.
pub(crate) const MAX_FEATURE_DENSITY: f32 = 256.0;

/// Clock wrap period in seconds (`4096.0`, exact power of two in f32).
pub(crate) const CLOCK_WRAP_SECS: f64 = 4096.0;

/// Coordinate spaces for particle motion and sizing (`particle-space`).
pub(crate) const PARTICLE_SPACE_VARIANTS: &[&str] = &["screen", "ground", "world"];

/// Quad pitch orientation modes (`particle-pitch-alignment`).
pub(crate) const PARTICLE_PITCH_ALIGNMENT_VARIANTS: &[&str] = &["viewport", "map"];

/// Particle coordinate space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum ParticleSpace {
    Screen = 0,
    Ground = 1,
    World = 2,
}

impl ParticleSpace {
    #[must_use]
    pub(crate) const fn from_index(index: u32) -> Self {
        match index {
            0 => Self::Screen,
            2 => Self::World,
            _ => Self::Ground,
        }
    }
}

/// Particle quad pitch orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum PitchAlignment {
    Viewport = 0,
    Map = 1,
}

impl PitchAlignment {
    #[must_use]
    pub(crate) const fn from_index(index: u32) -> Self {
        match index {
            1 => Self::Map,
            _ => Self::Viewport,
        }
    }
}

// ---------------------------------------------------------------------------
// Shared paint property slots (identical 0..30 on both layer types)
// ---------------------------------------------------------------------------

pub(crate) const SLOT_SCALE: u32 = 0;
pub(crate) const SLOT_SPACE: u32 = 1;
pub(crate) const SLOT_HEIGHT: u32 = 2;
pub(crate) const SLOT_LIFETIME: u32 = 3;
pub(crate) const SLOT_EXPLOSIVENESS: u32 = 4;
pub(crate) const SLOT_BURST_INTERVAL: u32 = 5;
pub(crate) const SLOT_SEED: u32 = 6;
pub(crate) const SLOT_TIME: u32 = 7;
pub(crate) const SLOT_SPEED: u32 = 8;
pub(crate) const SLOT_DIRECTION: u32 = 9;
pub(crate) const SLOT_SPREAD: u32 = 10;
pub(crate) const SLOT_GRAVITY: u32 = 11;
pub(crate) const SLOT_DRAG: u32 = 12;
pub(crate) const SLOT_WIND: u32 = 13;
pub(crate) const SLOT_WANDER: u32 = 14;
pub(crate) const SLOT_SPIN: u32 = 15;
pub(crate) const SLOT_BLUR: u32 = 16;
pub(crate) const SLOT_PITCH_ALIGNMENT: u32 = 17;
pub(crate) const SLOT_IMAGE: u32 = 18;
pub(crate) const SLOT_SIZE: u32 = 19;
pub(crate) const SLOT_GROWTH: u32 = 20;
pub(crate) const SLOT_SIZE_CLAMP: u32 = 21;
pub(crate) const SLOT_STRETCH: u32 = 22;
pub(crate) const SLOT_COLOR: u32 = 23;
pub(crate) const SLOT_COLOR_END: u32 = 24;
pub(crate) const SLOT_COLOR_VARIATION: u32 = 25;
pub(crate) const SLOT_OPACITY: u32 = 26;
pub(crate) const SLOT_FADE: u32 = 27;
pub(crate) const SLOT_ADDITIVE: u32 = 28;
pub(crate) const SLOT_TWINKLE: u32 = 29;

// Volume-only paint property slots (30..32)
pub(crate) const SLOT_VOLUME_COUNT: u32 = 30;
pub(crate) const SLOT_VOLUME_CENTER_THINNING: u32 = 31;

// Feature-particles-only paint property slots (30..32)
pub(crate) const SLOT_PARTICLES_DENSITY: u32 = 30;
pub(crate) const SLOT_PARTICLES_EMIT_RADIUS: u32 = 31;

/// Paint property table for `org.maplibre.particle-volume`.
pub(crate) const VOLUME_PROPERTIES: &[PropertyDesc<'static>] = &[
    PropertyDesc::paint("particle-scale", PropertyDefault::Float(1.0)),
    PropertyDesc::paint(
        "particle-space",
        PropertyDefault::Enum { variants: PARTICLE_SPACE_VARIANTS, default_index: 1 },
    )
    .with_transitions(false),
    PropertyDesc::paint("particle-height", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))),
    PropertyDesc::paint("particle-lifetime", PropertyDefault::Vec2(Vec2::new(1.0, 2.0))).with_transitions(false),
    PropertyDesc::paint("particle-explosiveness", PropertyDefault::Float(0.0)).with_transitions(false),
    PropertyDesc::paint("particle-burst-interval", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))).with_transitions(false),
    PropertyDesc::paint("particle-seed", PropertyDefault::Float(0.0)).with_transitions(false),
    PropertyDesc::paint("particle-time", PropertyDefault::Float(-1.0)).with_transitions(false),
    PropertyDesc::paint("particle-speed", PropertyDefault::Vec2(Vec2::new(20.0, 40.0))),
    PropertyDesc::paint("particle-direction", PropertyDefault::Vec2(Vec2::new(0.0, 90.0))),
    PropertyDesc::paint("particle-spread", PropertyDefault::Vec2(Vec2::new(15.0, 0.0))),
    PropertyDesc::paint("particle-gravity", PropertyDefault::Float(0.0)),
    PropertyDesc::paint("particle-drag", PropertyDefault::Float(0.0)),
    PropertyDesc::paint("particle-wind", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))),
    PropertyDesc::paint("particle-wander", PropertyDefault::Vec2(Vec2::new(0.0, 0.5))),
    PropertyDesc::paint("particle-spin", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))),
    PropertyDesc::paint("particle-blur", PropertyDefault::Float(0.0)),
    PropertyDesc::paint(
        "particle-pitch-alignment",
        PropertyDefault::Enum { variants: PARTICLE_PITCH_ALIGNMENT_VARIANTS, default_index: 0 },
    )
    .with_transitions(false),
    PropertyDesc::paint("particle-image", PropertyDefault::String("")).with_transitions(false),
    PropertyDesc::paint("particle-size", PropertyDefault::Vec2(Vec2::new(6.0, 10.0))),
    PropertyDesc::paint("particle-growth", PropertyDefault::Float(1.0)),
    PropertyDesc::paint("particle-size-clamp", PropertyDefault::Vec2(Vec2::new(0.5, 128.0))),
    PropertyDesc::paint("particle-stretch", PropertyDefault::Float(0.0)),
    PropertyDesc::paint("particle-color", PropertyDefault::Color(DEFAULT_COLOR)),
    PropertyDesc::paint("particle-color-end", PropertyDefault::Color(Color::TRANSPARENT)),
    PropertyDesc::paint("particle-color-variation", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))),
    PropertyDesc::paint("particle-opacity", PropertyDefault::Float(1.0)),
    PropertyDesc::paint("particle-fade", PropertyDefault::Vec2(Vec2::new(0.1, 0.3))),
    PropertyDesc::paint("particle-additive", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))),
    PropertyDesc::paint("particle-twinkle", PropertyDefault::Vec2(Vec2::new(0.0, 2.0))),
    // Volume-specific (30..32)
    PropertyDesc::paint("particle-count", PropertyDefault::Float(256.0)),
    PropertyDesc::paint("particle-center-thinning", PropertyDefault::Float(0.0)),
];

/// Paint property table for `org.maplibre.particles`.
pub(crate) const PARTICLES_PROPERTIES: &[PropertyDesc<'static>] = &[
    PropertyDesc::paint("particle-scale", PropertyDefault::Float(1.0)),
    PropertyDesc::paint(
        "particle-space",
        PropertyDefault::Enum { variants: PARTICLE_SPACE_VARIANTS, default_index: 1 },
    )
    .with_transitions(false),
    PropertyDesc::paint("particle-height", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))),
    PropertyDesc::paint("particle-lifetime", PropertyDefault::Vec2(Vec2::new(1.0, 2.0))).with_transitions(false),
    PropertyDesc::paint("particle-explosiveness", PropertyDefault::Float(0.0)).with_transitions(false),
    PropertyDesc::paint("particle-burst-interval", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))).with_transitions(false),
    PropertyDesc::paint("particle-seed", PropertyDefault::Float(0.0)).with_transitions(false),
    PropertyDesc::paint("particle-time", PropertyDefault::Float(-1.0)).with_transitions(false),
    PropertyDesc::paint("particle-speed", PropertyDefault::Vec2(Vec2::new(20.0, 40.0))),
    PropertyDesc::paint("particle-direction", PropertyDefault::Vec2(Vec2::new(0.0, 90.0))),
    PropertyDesc::paint("particle-spread", PropertyDefault::Vec2(Vec2::new(15.0, 0.0))),
    PropertyDesc::paint("particle-gravity", PropertyDefault::Float(0.0)),
    PropertyDesc::paint("particle-drag", PropertyDefault::Float(0.0)),
    PropertyDesc::paint("particle-wind", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))),
    PropertyDesc::paint("particle-wander", PropertyDefault::Vec2(Vec2::new(0.0, 0.5))),
    PropertyDesc::paint("particle-spin", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))),
    PropertyDesc::paint_data_driven("particle-blur", "blur", PropertyDefault::Float(0.0)),
    PropertyDesc::paint(
        "particle-pitch-alignment",
        PropertyDefault::Enum { variants: PARTICLE_PITCH_ALIGNMENT_VARIANTS, default_index: 0 },
    )
    .with_transitions(false),
    PropertyDesc::paint("particle-image", PropertyDefault::String("")).with_transitions(false),
    PropertyDesc::paint_data_driven("particle-size", "size", PropertyDefault::Vec2(Vec2::new(6.0, 10.0))),
    PropertyDesc::paint("particle-growth", PropertyDefault::Float(1.0)),
    PropertyDesc::paint("particle-size-clamp", PropertyDefault::Vec2(Vec2::new(0.5, 128.0))),
    PropertyDesc::paint("particle-stretch", PropertyDefault::Float(0.0)),
    PropertyDesc::paint_data_driven("particle-color", "color", PropertyDefault::Color(DEFAULT_COLOR)),
    PropertyDesc::paint("particle-color-end", PropertyDefault::Color(Color::TRANSPARENT)),
    PropertyDesc::paint("particle-color-variation", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))),
    PropertyDesc::paint("particle-opacity", PropertyDefault::Float(1.0)),
    PropertyDesc::paint("particle-fade", PropertyDefault::Vec2(Vec2::new(0.1, 0.3))),
    PropertyDesc::paint("particle-additive", PropertyDefault::Vec2(Vec2::new(0.0, 0.0))),
    PropertyDesc::paint("particle-twinkle", PropertyDefault::Vec2(Vec2::new(0.0, 2.0))),
    // Feature-specific (30..32)
    PropertyDesc::paint_data_driven("particle-density", "density", PropertyDefault::Float(8.0)),
    PropertyDesc::paint("particle-emit-radius", PropertyDefault::Float(0.0)),
];

/// Sprite sampling mode packed into `ParticlePropsUbo::sprite.x`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum SpriteMode {
    /// No image bound: render blurred circle/capsule coverage from `particle-blur`.
    Procedural = 0,
    /// Premultiplied RGBA style image tinted by the particle color.
    Rgba = 1,
    /// Signed-distance-field style image tinted by the particle color.
    Sdf = 2,
}

/// Evaluates the simulation clock time in `[0, CLOCK_WRAP_SECS)` from
/// `particle-time` and the host frame clock (`time_point_ns`).
#[must_use]
pub(crate) fn simulation_time_secs(particle_time: f32, time_point_ns: Option<i64>) -> f32 {
    if particle_time.is_finite() && particle_time >= 0.0 {
        return (f64::from(particle_time).rem_euclid(CLOCK_WRAP_SECS)) as f32;
    }
    match time_point_ns {
        Some(ns) => ((ns as f64 * 1e-9).rem_euclid(CLOCK_WRAP_SECS)) as f32,
        None => 0.0,
    }
}

/// Shared evaluated paint properties common to both particle layer types.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SharedProps {
    pub(crate) scale: f32,
    pub(crate) space: ParticleSpace,
    pub(crate) height: [f32; 2],
    pub(crate) lifetime: [f32; 2],
    pub(crate) explosiveness: f32,
    pub(crate) burst_interval: [f32; 2],
    pub(crate) seed: f32,
    pub(crate) time_s: f32,
    pub(crate) speed: [f32; 2],
    pub(crate) direction: [f32; 2],
    pub(crate) spread: [f32; 2],
    pub(crate) gravity: f32,
    pub(crate) drag: f32,
    pub(crate) wind: [f32; 2],
    pub(crate) wander: [f32; 2],
    pub(crate) spin: [f32; 2],
    pub(crate) blur: f32,
    pub(crate) pitch_alignment: PitchAlignment,
    pub(crate) size: [f32; 2],
    pub(crate) growth: f32,
    pub(crate) size_clamp: [f32; 2],
    pub(crate) stretch: f32,
    pub(crate) color: Color,
    pub(crate) color_end: Color,
    pub(crate) color_variation: [f32; 2],
    pub(crate) opacity: f32,
    pub(crate) fade: [f32; 2],
    pub(crate) additive: [f32; 2],
    pub(crate) twinkle: [f32; 2],
}

impl SharedProps {
    /// Reads and clamps the shared paint properties from `evaluated`.
    #[must_use]
    pub(crate) fn read(evaluated: EvaluatedLayer<'_>, time_point_ns: Option<i64>) -> Self {
        let scale = evaluated.paint_f32(SLOT_SCALE).unwrap_or(1.0).max(0.0);
        let space = ParticleSpace::from_index(evaluated.paint_enum(SLOT_SPACE).unwrap_or(1));
        let height_v = evaluated.paint_vec2(SLOT_HEIGHT).unwrap_or_default();
        let lifetime_v = evaluated.paint_vec2(SLOT_LIFETIME).unwrap_or(Vec2::new(1.0, 2.0));
        let explosiveness = evaluated.paint_f32(SLOT_EXPLOSIVENESS).unwrap_or(0.0).clamp(0.0, 1.0);
        let burst_v = evaluated.paint_vec2(SLOT_BURST_INTERVAL).unwrap_or_default();
        let seed = evaluated.paint_f32(SLOT_SEED).unwrap_or(0.0).clamp(0.0, 65_535.0).floor();
        let particle_time = evaluated.paint_f32(SLOT_TIME).unwrap_or(-1.0);
        let time_s = simulation_time_secs(particle_time, time_point_ns);
        let speed_v = evaluated.paint_vec2(SLOT_SPEED).unwrap_or(Vec2::new(20.0, 40.0));
        let dir_v = evaluated.paint_vec2(SLOT_DIRECTION).unwrap_or(Vec2::new(0.0, 90.0));
        let spread_v = evaluated.paint_vec2(SLOT_SPREAD).unwrap_or(Vec2::new(15.0, 0.0));
        let gravity = evaluated.paint_f32(SLOT_GRAVITY).unwrap_or(0.0);
        let drag = evaluated.paint_f32(SLOT_DRAG).unwrap_or(0.0).clamp(0.0, 50.0);
        let wind_v = evaluated.paint_vec2(SLOT_WIND).unwrap_or_default();
        let wander_v = evaluated.paint_vec2(SLOT_WANDER).unwrap_or(Vec2::new(0.0, 0.5));
        let spin_v = evaluated.paint_vec2(SLOT_SPIN).unwrap_or_default();
        let blur = evaluated.paint_f32_constant_or(SLOT_BLUR, 0.0).unwrap_or(0.0).clamp(0.0, 1.0);
        let pitch_alignment = PitchAlignment::from_index(evaluated.paint_enum(SLOT_PITCH_ALIGNMENT).unwrap_or(0));
        let size_v = evaluated.paint_vec2(SLOT_SIZE).unwrap_or(Vec2::new(6.0, 10.0));
        let growth = evaluated.paint_f32(SLOT_GROWTH).unwrap_or(1.0).clamp(0.0, 16.0);
        let size_clamp_v = evaluated.paint_vec2(SLOT_SIZE_CLAMP).unwrap_or(Vec2::new(0.5, 128.0));
        let stretch = evaluated.paint_f32(SLOT_STRETCH).unwrap_or(0.0).clamp(0.0, 2.0);
        let color = evaluated.paint_color_constant_or(SLOT_COLOR, DEFAULT_COLOR).unwrap_or(DEFAULT_COLOR);
        let color_end = evaluated.paint_color(SLOT_COLOR_END).unwrap_or(Color::TRANSPARENT);
        let color_var_v = evaluated.paint_vec2(SLOT_COLOR_VARIATION).unwrap_or_default();
        let opacity = evaluated.paint_f32(SLOT_OPACITY).unwrap_or(1.0).clamp(0.0, 1.0);
        let fade_v = evaluated.paint_vec2(SLOT_FADE).unwrap_or(Vec2::new(0.1, 0.3));
        let additive_v = evaluated.paint_vec2(SLOT_ADDITIVE).unwrap_or_default();
        let twinkle_v = evaluated.paint_vec2(SLOT_TWINKLE).unwrap_or(Vec2::new(0.0, 2.0));

        Self {
            scale,
            space,
            height: [height_v.x.clamp(-10_000.0, 10_000.0), height_v.y.clamp(-10_000.0, 10_000.0)],
            lifetime: [lifetime_v.x.clamp(0.05, 600.0), lifetime_v.y.clamp(0.05, 600.0)],
            explosiveness,
            burst_interval: [burst_v.x.clamp(0.0, 600.0), burst_v.y.clamp(0.0, 1.0)],
            seed,
            time_s,
            speed: [speed_v.x.clamp(0.0, 100_000.0), speed_v.y.clamp(0.0, 100_000.0)],
            direction: [dir_v.x, dir_v.y.clamp(-90.0, 90.0)],
            spread: [spread_v.x.clamp(0.0, 180.0), spread_v.y.clamp(0.0, 1.0)],
            gravity,
            drag,
            wind: [wind_v.x, wind_v.y],
            wander: [wander_v.x.clamp(0.0, 100_000.0), wander_v.y.clamp(0.0, 30.0)],
            spin: [spin_v.x.clamp(-3600.0, 3600.0), spin_v.y.clamp(-3600.0, 3600.0)],
            blur,
            pitch_alignment,
            size: [size_v.x.clamp(0.0, 10_000.0), size_v.y.clamp(0.0, 10_000.0)],
            growth,
            size_clamp: [size_clamp_v.x.clamp(0.0, 4096.0), size_clamp_v.y.clamp(0.0, 4096.0)],
            stretch,
            color,
            color_end,
            color_variation: [color_var_v.x.clamp(0.0, 180.0), color_var_v.y.clamp(0.0, 180.0)],
            opacity,
            fade: [fade_v.x.clamp(0.0, 1.0), fade_v.y.clamp(0.0, 1.0)],
            additive: [additive_v.x.clamp(0.0, 1.0), additive_v.y.clamp(0.0, 1.0)],
            twinkle: [twinkle_v.x.clamp(0.0, 1.0), twinkle_v.y.clamp(0.0, 60.0)],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_slots_align_between_particles_and_volume() {
        assert_eq!(VOLUME_PROPERTIES.len(), 32);
        assert_eq!(PARTICLES_PROPERTIES.len(), 32);
        for slot in 0..30 {
            assert_eq!(
                VOLUME_PROPERTIES[slot].name, PARTICLES_PROPERTIES[slot].name,
                "shared property slot {slot} diverged"
            );
            assert_eq!(
                VOLUME_PROPERTIES[slot].transitions, PARTICLES_PROPERTIES[slot].transitions,
                "transition flag diverged at slot {slot}"
            );
        }
        for prop in VOLUME_PROPERTIES.iter().chain(PARTICLES_PROPERTIES.iter()) {
            assert!(prop.name.starts_with("particle-"), "property '{}' must use particle-* naming", prop.name);
        }
    }

    #[test]
    fn structural_and_timing_properties_disable_transitions() {
        for prop in VOLUME_PROPERTIES.iter().chain(PARTICLES_PROPERTIES.iter()) {
            let structural = matches!(
                prop.name,
                "particle-space"
                    | "particle-lifetime"
                    | "particle-explosiveness"
                    | "particle-burst-interval"
                    | "particle-seed"
                    | "particle-time"
                    | "particle-pitch-alignment"
                    | "particle-image"
            );
            assert_eq!(
                prop.transitions, !structural,
                "property '{}' transitions={}, expected {}",
                prop.name, prop.transitions, !structural
            );
        }
    }

    #[test]
    fn simulation_time_uses_override_then_host_clock_then_zero() {
        assert_eq!(simulation_time_secs(-1.0, None), 0.0);
        assert!((simulation_time_secs(-1.0, Some(2_500_000_000)) - 2.5).abs() < 1e-5);
        // Wraps cleanly at CLOCK_WRAP_SECS, including negative host timestamps.
        assert!((simulation_time_secs(-1.0, Some(-1_000_000_000)) - 4095.0).abs() < 1e-4);
        assert!((simulation_time_secs(12.25, Some(999_000_000_000)) - 12.25).abs() < 1e-5);
        assert!((simulation_time_secs(4098.5, None) - 2.5).abs() < 1e-4);
    }
}
