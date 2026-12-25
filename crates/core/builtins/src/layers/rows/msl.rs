macro_rules! texture {
    () => {
        r"
#define ROWS texture2d<float, access::read>
#define ROW_DATA feature_rows
float4 row_quad(ROWS rows, uint i) {
    return rows.read(uint2(i & 1023u, i >> 10u));
}
"
    };
}

macro_rules! buffer {
    () => {
        r"
#define ROWS device const float*
#define ROW_DATA featureRows
float4 row_quad(ROWS rows, uint i) {
    return float4(rows[4*i], rows[4*i+1], rows[4*i+2], rows[4*i+3]);
}
"
    };
}

macro_rules! fields {
    () => {
        r"
float4 row_block(ROWS rows, uint feature, uint packed_layout, uint shift) {
    uint offset = (packed_layout >> shift) & 15u;
#ifdef SOURCE_ROWS
    return row_quad(rows, feature * (packed_layout & 15u) + (offset >> 2u));
#else
    return row_quad(rows, feature * (packed_layout & 15u) + (offset >> 1u));
#endif
}

float2 row_stops(ROWS rows, uint feature, uint packed_layout, uint shift) {
    float4 quad = row_block(rows, feature, packed_layout, shift);
#ifdef SOURCE_ROWS
    return float2(quad[(packed_layout >> shift) & 3u], quad[(packed_layout >> shift) & 3u]);
#else
    return ((packed_layout >> shift) & 1u) == 0u ? quad.xy : quad.zw;
#endif
}

float4 row_color_stops(ROWS rows, uint feature, uint packed_layout, uint shift) {
    float4 quad = row_block(rows, feature, packed_layout, shift);
#ifdef SOURCE_ROWS
    return ((packed_layout >> shift) & 2u) == 0u ? quad.xyxy : quad.zwzw;
#else
    return quad;
#endif
}

float4 row_color(ROWS rows, uint feature, uint packed_layout, uint shift, float t) {
    float4 quad = row_block(rows, feature, packed_layout, shift);
#ifdef SOURCE_ROWS
    return decode_color(((packed_layout >> shift) & 2u) == 0u ? quad.xy : quad.zw);
#else
    return unpack_mix_color(quad, t);
#endif
}

float row_number(ROWS rows, uint feature, uint packed_layout, uint shift, float t) {
    float4 quad = row_block(rows, feature, packed_layout, shift);
#ifdef SOURCE_ROWS
    return quad[(packed_layout >> shift) & 3u];
#else
    return unpack_mix_float(((packed_layout >> shift) & 1u) == 0u ? quad.xy : quad.zw, t);
#endif
}

"
    };
}

pub(super) const FIXED_TEXTURE: &str = texture!();
pub(super) const TEXTURE: &str = concat!(texture!(), fields!());
pub(super) const FIXED_BUFFER: &str = buffer!();
pub(super) const BUFFER: &str = concat!(buffer!(), fields!());
