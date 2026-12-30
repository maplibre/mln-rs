//! The renderer and each frame: its update, its passes and targets, and what
//! the frame draws beyond the layers (clip masks, sky, light, the globe and
//! terrain).

pub(crate) mod clip_masks;
pub(crate) mod events;
mod fog;
pub(crate) mod frame;
pub(crate) mod frame_transform;
#[cfg(feature = "globe")]
pub(crate) mod globe;
#[cfg(not(feature = "globe"))]
#[path = "no_globe.rs"]
pub(crate) mod globe;
pub(crate) mod layer_composite;
pub(crate) mod light;
pub(crate) mod orchestrator;
pub(crate) mod paint_parameters;
pub(crate) mod pass;
pub(crate) mod renderer;
pub(crate) mod shader_compiles;
#[cfg(feature = "shadows")]
pub(crate) mod shadow;
#[cfg(not(feature = "shadows"))]
#[path = "no_shadow.rs"]
pub(crate) mod shadow;
pub(crate) mod shared_targets;
#[cfg(feature = "sky")]
pub(crate) mod sky;
#[cfg(not(feature = "sky"))]
#[path = "no_sky.rs"]
pub(crate) mod sky;
#[cfg(feature = "sky")]
pub(crate) mod sky_pass;
#[cfg(not(feature = "sky"))]
pub(crate) mod sky_pass {
    pub(crate) use super::sky::SkyPass;
}
pub(crate) mod static_data;
#[cfg(feature = "terrain")]
pub(crate) mod terrain;
#[cfg(not(feature = "terrain"))]
#[path = "no_terrain.rs"]
pub(crate) mod terrain;
pub(crate) mod tile;
pub(crate) mod update_parameters;
pub(crate) mod update_slot;

#[cfg(test)]
mod tests;
