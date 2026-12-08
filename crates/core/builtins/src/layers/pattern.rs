//! The pattern snippets that the background, fill and fill extrusion
//! MSL programs share.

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
