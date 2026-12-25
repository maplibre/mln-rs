macro_rules! texture {
    () => {
        r"
#define ROW_QUAD(i) texelFetch(u_feature_rows, ivec2((i) & 1023u, (i) >> 10u), 0)
"
    };
}

macro_rules! buffer {
    () => { r"
#define ROW_QUAD(i) vec4(featureRows.words[4u*(i)], featureRows.words[4u*(i)+1u], featureRows.words[4u*(i)+2u], featureRows.words[4u*(i)+3u])
" };
}

macro_rules! fields {
    () => {
        r"

highp uint row_index(highp uint feature, highp uint packed_layout, highp uint shift) {
    highp uint offset = (packed_layout >> shift) & 15u;
#ifdef SOURCE_ROWS
    return feature * (packed_layout & 15u) + (offset >> 2u);
#else
    return feature * (packed_layout & 15u) + (offset >> 1u);
#endif
}

highp vec2 row_half(highp vec4 quad, highp uint pair_index) {
    return (pair_index & 1u) == 0u ? quad.xy : quad.zw;
}

#define row_block(f, l, s) ROW_QUAD(row_index(f, l, s))
#ifdef SOURCE_ROWS
#define row_stops(f, l, s) vec2(row_number(f, l, s, 0.0))
#define row_color_stops(f, l, s) row_half(row_block(f, l, s), (l) >> ((s) + 1u)).xyxy
#define row_color(f, l, s, t) decode_color(row_half(row_block(f, l, s), (l) >> ((s) + 1u)))
#define row_number(f, l, s, t) row_block(f, l, s)[((l) >> (s)) & 3u]
#else
#define row_stops(f, l, s) row_half(row_block(f, l, s), (l) >> (s))
#define row_color_stops(f, l, s) row_block(f, l, s)
#define row_color(f, l, s, t) unpack_mix_color(row_block(f, l, s), t)
#define row_number(f, l, s, t) unpack_mix_float(row_half(row_block(f, l, s), (l) >> (s)), t)
#endif

"
    };
}

pub(super) const FIXED_TEXTURE: &str = texture!();
pub(super) const TEXTURE: &str = concat!(texture!(), fields!());
pub(super) const FIXED_BUFFER: &str = buffer!();
pub(super) const BUFFER: &str = concat!(buffer!(), fields!());
