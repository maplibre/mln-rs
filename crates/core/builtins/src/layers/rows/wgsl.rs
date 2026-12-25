macro_rules! texture {
    () => {
        r"
fn row_quad(i: u32) -> vec4<f32> {
    return textureLoad(feature_rows, vec2<u32>(i & 1023u, i >> 10u), 0);
}
"
    };
}

macro_rules! buffer {
    () => {
        r"
fn row_quad(i: u32) -> vec4<f32> {
    return vec4<f32>(featureRows[4u*i], featureRows[4u*i+1u], featureRows[4u*i+2u], featureRows[4u*i+3u]);
}
"
    };
}

macro_rules! fields {
    () => {
        r"
fn row_block(feature: u32, packed_layout: u32, shift: u32) -> vec4<f32> {
    let offset = (packed_layout >> shift) & 15u;
#ifdef SOURCE_ROWS
    return row_quad(feature * (packed_layout & 15u) + (offset >> 2u));
#else
    return row_quad(feature * (packed_layout & 15u) + (offset >> 1u));
#endif
}

fn row_stops(feature: u32, packed_layout: u32, shift: u32) -> vec2<f32> {
    let quad = row_block(feature, packed_layout, shift);
#ifdef SOURCE_ROWS
    return vec2<f32>(quad[(packed_layout >> shift) & 3u]);
#else
    return select(quad.xy, quad.zw, ((packed_layout >> shift) & 1u) != 0u);
#endif
}

fn row_color_stops(feature: u32, packed_layout: u32, shift: u32) -> vec4<f32> {
    let quad = row_block(feature, packed_layout, shift);
#ifdef SOURCE_ROWS
    return select(quad.xyxy, quad.zwzw, ((packed_layout >> shift) & 2u) != 0u);
#else
    return quad;
#endif
}

fn row_color(feature: u32, packed_layout: u32, shift: u32, t: f32) -> vec4<f32> {
    let quad = row_block(feature, packed_layout, shift);
#ifdef SOURCE_ROWS
    return decode_color(select(quad.xy, quad.zw, ((packed_layout >> shift) & 2u) != 0u));
#else
    return unpack_mix_color(quad, t);
#endif
}

fn row_number(feature: u32, packed_layout: u32, shift: u32, t: f32) -> f32 {
    let quad = row_block(feature, packed_layout, shift);
#ifdef SOURCE_ROWS
    return quad[(packed_layout >> shift) & 3u];
#else
    return unpack_mix_float(select(quad.xy, quad.zw, ((packed_layout >> shift) & 1u) != 0u), t);
#endif
}
"
    };
}

pub(super) const FIXED_TEXTURE: &str = concat!("#ifdef MLN_PER_VERTEX\n", texture!(), "#endif\n");
pub(super) const TEXTURE: &str = concat!("#ifdef MLN_PER_VERTEX\n", texture!(), fields!(), "#endif\n");
pub(super) const FIXED_BUFFER: &str = concat!("#ifdef MLN_PER_VERTEX\n", buffer!(), "#endif\n");
pub(super) const BUFFER: &str = concat!("#ifdef MLN_PER_VERTEX\n", buffer!(), fields!(), "#endif\n");
