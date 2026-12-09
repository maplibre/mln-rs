//! The pattern snippets that the background, fill and fill extrusion
//! programs share, in each language, and where their patterns start.

use mln_engine::tile::UnwrappedTileID;

/// Where the top left corner of a tile lies in the pixels of the world at
/// the integer zoom `int_zoom`, over which a pattern repeats: the shaders'
/// `get_pattern_pos` takes it as `upper · 2^16 + lower`, with `lower` in
/// `[0, 2^16)`, since a GPU's float holds each part exactly where it can't
/// hold the whole. Each part is exact within 2^40 pixels of the origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PatternOrigin {
    pub(crate) upper: [f32; 2],
    pub(crate) lower: [f32; 2],
}

impl PatternOrigin {
    pub(crate) fn of(tile: &UnwrappedTileID, int_zoom: u8) -> PatternOrigin {
        let canonical = tile.canonical;
        // A tile's zoom is at most 32; the bound keeps the shift defined for
        // any id.
        let column = i64::from(canonical.x) + i64::from(tile.wrap) * (1i64 << canonical.z.min(32));
        let [x, y] = [column, i64::from(canonical.y)].map(|tiles| split(pixels(tiles, canonical.z, int_zoom)));
        PatternOrigin { upper: [x.0, y.0], lower: [x.1, y.1] }
    }
}

/// `tiles` tiles of zoom `z` in the pixels of zoom `int_zoom`: a tile is
/// 2^9 pixels at its own zoom and twice as many at each zoom past it, and
/// less than a pixel counts as none. Saturates past `i64`.
fn pixels(tiles: i64, z: u8, int_zoom: u8) -> i64 {
    let tile_size = match u32::try_from(i32::from(int_zoom) + 9 - i32::from(z)) {
        Ok(shift) if shift < 63 => 1i64 << shift,
        Ok(_) => i64::MAX,
        Err(_) => 0,
    };
    tiles.saturating_mul(tile_size)
}

/// `pixels` as `(upper, lower)`: `upper · 2^16 + lower`, with `lower` in
/// `[0, 2^16)`.
fn split(pixels: i64) -> (f32, f32) {
    ((pixels >> 16) as f32, (pixels & 0xFFFF) as f32)
}

/// The WGSL snippets.
pub(crate) mod wgsl {
    /// `get_pattern_pos`, the position in a pattern of a point in a tile, for
    /// the programs that draw a pattern.
    macro_rules! pattern_pos {
        () => {
            r"
// Get pattern position for texture atlas lookups
fn get_pattern_pos(pixel_coord_upper: vec2<f32>, pixel_coord_lower: vec2<f32>,
                   pattern_size: vec2<f32>, tile_units_to_pixels: f32, pos: vec2<f32>) -> vec2<f32> {
    let offset_a = gl_mod(pixel_coord_upper, pattern_size) * 256.0;
    let offset_b = gl_mod(offset_a, pattern_size) * 256.0 + pixel_coord_lower;
    let offset = gl_mod(offset_b, pattern_size);
    return (tile_units_to_pixels * pos + offset) / pattern_size;
}
"
        };
    }
    pub(crate) use pattern_pos;
}

/// The MSL snippets.
#[rustfmt::skip]
pub(crate) mod msl {
/// `get_pattern_pos`, the position in a pattern of a point in a tile, for
/// the programs that draw a pattern.
macro_rules! pattern_pos {
    () => {
        r"
// Unpack pattern position
inline float2 get_pattern_pos(const float2 pixel_coord_upper, const float2 pixel_coord_lower,
                     const float2 pattern_size, const float tile_units_to_pixels, const float2 pos) {
    const float2 offset = glMod(glMod(glMod(pixel_coord_upper, pattern_size) * 256.0, pattern_size) * 256.0 + pixel_coord_lower, pattern_size);
    return (tile_units_to_pixels * pos + offset) / pattern_size;
}
"
    };
}
pub(crate) use pattern_pos;
}

/// The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) snippets.
#[rustfmt::skip]
pub(crate) mod glsl {
/// `get_pattern_pos`, the position in a pattern of a point in a tile, for
/// the programs that draw a pattern.
macro_rules! pattern_pos {
    () => {
        r"
// The offset depends on how many pixels are between the world origin and the edge of the tile:
// vec2 offset = mod(pixel_coord, size)
//
// At high zoom levels there are a ton of pixels between the world origin and the edge of the tile.
// The glsl spec only guarantees 16 bits of precision for highp floats. We need more than that.
//
// The pixel_coord is passed in as two 16 bit values:
// pixel_coord_upper = floor(pixel_coord / 2^16)
// pixel_coord_lower = mod(pixel_coord, 2^16)
//
// The offset is calculated in a series of steps that should preserve this precision:
vec2 get_pattern_pos(const vec2 pixel_coord_upper, const vec2 pixel_coord_lower,
                     const vec2 pattern_size, const float tile_units_to_pixels, const vec2 pos) {
    vec2 offset = mod(mod(mod(pixel_coord_upper, pattern_size) * 256.0, pattern_size) * 256.0 + pixel_coord_lower, pattern_size);
    return (tile_units_to_pixels * pos + offset) / pattern_size;
}
"
    };
}
pub(crate) use pattern_pos;
}

#[cfg(kani)]
#[path = "pattern_proof.rs"]
mod proofs;
