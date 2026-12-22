//! The color reliefs' blocks.

use mln_gfx::shaders::block::uniform_block;

/// Maximum number of ramp stops stored directly in
/// [`ColorReliefEvaluatedPropsUBO`].
pub(crate) const UBO_MAX_STOPS: usize = 64;

/// Ramp lookup modes stored in [`ColorReliefEvaluatedPropsUBO::ramp_mode`].
pub(crate) const RAMP_MODE_UBO: u32 = 0;
pub(crate) const RAMP_MODE_UNIFORM_TEXTURE: u32 = 1;
pub(crate) const RAMP_MODE_TEXTURE_SEARCH: u32 = 2;

uniform_block! {
    /// The color relief shader's per-tile uniform block.
    pub struct ColorReliefTilePropsUBO {
        pub dimension: [f32; 2], // Texture dimensions
        pub pad_tile0: f32,
        pub pad_tile1: f32,
    }
}

uniform_block! {
    /// The color relief shader's evaluated properties uniform block.
    pub struct ColorReliefEvaluatedPropsUBO {
        pub opacity: f32,
        /// Lookup mode: 0 = inline UBO stops, 1 = uniform-grid color texture,
        /// 2 = binary-searched elevation and color textures.
        pub ramp_mode: u32,
        pub stop_count: u32,
        pub min_elevation: f32,
        pub inv_step: f32,
        pub lighting_mix: f32,
        pub pad_eval1: f32,
        pub pad_eval2: f32,
        /// Stop elevations packed 4 per vec4 (`i / 4`, component `i % 4`),
        /// read in mode 0.
        pub elevations: [[f32; 4]; 16],
        /// Premultiplied RGBA stop colors, read in mode 0.
        pub colors: [[f32; 4]; UBO_MAX_STOPS],
    }
}
