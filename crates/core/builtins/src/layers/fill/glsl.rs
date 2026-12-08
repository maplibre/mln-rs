//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the fills'
//! programs.

use mln_gfx::shaders::block::UniformBlock;
use mln_gfx::shaders::source::Precision::Low;
use mln_gfx::shaders::source::{GlslEsDeclarations, GlslSource};

use super::ubo::FillPatternTilePropsUBO;

/// The precisions of the fills' values.
const FILL_DECLARATIONS: GlslEsDeclarations =
    GlslEsDeclarations { attributes: &[(Low, &["opacity"])], ..GlslEsDeclarations::DEFAULT };

/// The precisions of the pattern fills' values.
const FILL_PATTERN_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[(FillPatternTilePropsUBO::BLOCK, Low, &["sdf"])],
    attributes: &[(Low, &["opacity"])],
    ..GlslEsDeclarations::DEFAULT
};

macro_rules! fill_outline_frag_body {
    () => {
        r"
#ifndef HAS_UNIFORM_u_outline_color
MLN_LOC(0) in highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(1) in lowp float v_o;
#endif
MLN_LOC(2) in highp vec2 v_p;
void main() {
#ifdef HAS_UNIFORM_u_outline_color
    highp vec4 c = props.outline_color;
#else
    highp vec4 c = v_c;
#endif
#ifdef HAS_UNIFORM_u_opacity
    lowp float o = props.opacity;
#else
    lowp float o = v_o;
#endif
    fragColor = c * ((1.0 - smoothstep(0.0, 1.0, length(v_p - gl_FragCoord.xy))) * o);
}
"
    };
}

const FILL_OUTLINE_FRAGMENT: &str = mln_gfx::shader!(fill_outline_frag_body!());
const FILL_OUTLINE_FRAGMENT_ES: &str = mln_gfx::shader_es!(fill_outline_frag_body!());

macro_rules! fill_outline_pat_frag_body {
    () => {
        r"#ifdef GL_ES
precision highp float;
#endif
MLN_LOC(0) in vec2 v_a;
MLN_LOC(1) in vec2 v_b;
MLN_LOC(2) in vec2 v_p;
#ifndef HAS_UNIFORM_u_color
MLN_LOC(3) in highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_pattern_from
MLN_LOC(4) flat in highp vec4 v_pf;
#endif
#ifndef HAS_UNIFORM_u_pattern_to
MLN_LOC(5) flat in highp vec4 v_pt;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(6) in lowp float v_o;
#endif
void main() {
#ifdef HAS_UNIFORM_u_pattern_from
    highp vec4 pf = MLN_ELEM(tilePropsVector).pattern_from;
#else
    highp vec4 pf = v_pf;
#endif
#ifdef HAS_UNIFORM_u_pattern_to
    highp vec4 pt = MLN_ELEM(tilePropsVector).pattern_to;
#else
    highp vec4 pt = v_pt;
#endif
#ifdef HAS_UNIFORM_u_opacity
    lowp float o = props.opacity;
#else
    lowp float o = v_o;
#endif
#ifdef HAS_UNIFORM_u_color
    highp vec4 c = props.color;
#else
    highp vec4 c = v_c;
#endif
    vec2 ts = MLN_ELEM(tilePropsVector).texsize;
    vec4 a = vec4(0.0), b = vec4(0.0);
    if (props.fade < 1.0) { a = texture(u_image, pat_uv(v_a, pf, ts)); }
    if (props.fade > 0.0) { b = texture(u_image, pat_uv(v_b, pt, ts)); }
    float al = 1.0 - smoothstep(0.0, 1.0, length(v_p - gl_FragCoord.xy));
    fragColor = fill_pat_mix(a, b, props.fade, MLN_ELEM(tilePropsVector).sdf, c, o, al);
}
"
    };
}

const FILL_OUTLINE_PATTERN_FRAGMENT: &str =
    mln_gfx::shader!(mln_gfx::glsl_pattern_fragment!(), fill_outline_pat_frag_body!());
const FILL_OUTLINE_PATTERN_FRAGMENT_ES: &str = mln_gfx::shader_es!(fill_outline_pat_frag_body!());

macro_rules! fill_pat_unpack {
    () => {
        r"
#ifndef HAS_UNIFORM_u_color
    v_c = unpack_mix_color(a_color, MLN_ELEM(drawableVector).color_t);
#endif
#ifdef HAS_UNIFORM_u_pattern_from
    highp vec4 pf = MLN_ELEM(tilePropsVector).pattern_from;
#else
    highp vec4 pf = vec4(a_pattern_from); v_pf = pf;
#endif
#ifdef HAS_UNIFORM_u_pattern_to
    highp vec4 pt = MLN_ELEM(tilePropsVector).pattern_to;
#else
    highp vec4 pt = vec4(a_pattern_to); v_pt = pt;
#endif
#ifndef HAS_UNIFORM_u_opacity
    v_o = unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t);
#endif
#ifdef HAS_UNIFORM_u_pattern_pixel_ratio
    float ra = MLN_ELEM(tilePropsVector).pixel_ratio_from, rb = MLN_ELEM(tilePropsVector).pixel_ratio_to;
#else
    float ra = a_pattern_pixel_ratio.x, rb = ra;
#endif
    vec2 da = (pf.zw - pf.xy) / ra, db = (pt.zw - pt.xy) / rb;
"
    };
}

mln_gfx::glsl_es_pair! {
    FILL, FILL_ES,
    vertex_helpers: mln_gfx::glsl_round_corner!(),
    vertex: r"
#ifndef HAS_UNIFORM_u_color
MLN_LOC(0) out highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(1) out lowp float v_o;
#endif
void main() {
#ifndef HAS_UNIFORM_u_color
    v_c = unpack_mix_color(a_color, MLN_ELEM(drawableVector).color_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    v_o = unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t);
#endif
#ifdef HAS_UNIFORM_u_arc
    highp vec2 p = vec2(a_pos);
#else
    highp vec2 p = round_corner(vec2(a_pos), vec4(a_arc), MLN_ELEM(drawableVector).corner_distance);
#endif
    gl_Position = projectTile(p, p);
}
",
    fragment_helpers: "",
    fragment: r"
#ifndef HAS_UNIFORM_u_color
MLN_LOC(0) in highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(1) in lowp float v_o;
#endif
void main() {
#ifdef HAS_UNIFORM_u_color
    highp vec4 c = props.color;
#else
    highp vec4 c = v_c;
#endif
#ifdef HAS_UNIFORM_u_opacity
    lowp float o = props.opacity;
#else
    lowp float o = v_o;
#endif
    fragColor = c * o;
}
",
    declarations: &FILL_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    FILL_OUTLINE, FILL_OUTLINE_ES,
    vertex_helpers: mln_gfx::glsl_round_corner!(),
    vertex: r"
#ifndef HAS_UNIFORM_u_outline_color
MLN_LOC(0) out highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(1) out lowp float v_o;
#endif
MLN_LOC(2) out highp vec2 v_p;
void main() {
#ifndef HAS_UNIFORM_u_outline_color
    v_c = unpack_mix_color(a_outline_color, MLN_ELEM(drawableVector).outline_color_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    v_o = unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t);
#endif
#ifdef HAS_UNIFORM_u_arc
    highp vec2 p = vec2(a_pos);
#else
    highp vec2 p = round_corner(vec2(a_pos), vec4(a_arc), MLN_ELEM(drawableVector).corner_distance);
#endif
    gl_Position = projectTile(p, p);
#ifdef MLN_GL
    v_p = (gl_Position.xy / gl_Position.w + 1.0) * 0.5 * paintParams.world_size;
#else
    v_p = (vec2(1.0, -1.0) * gl_Position.xy / gl_Position.w + 1.0) * 0.5 * paintParams.world_size;
#endif
}
",
    fragment_const: FILL_OUTLINE_FRAGMENT,
    fragment_es_const: FILL_OUTLINE_FRAGMENT_ES,
    declarations: &FILL_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    FILL_PATTERN, FILL_PATTERN_ES,
    vertex_helpers: concat!(mln_gfx::glsl_pattern_pos!(), mln_gfx::glsl_round_corner!()),
    vertex: concat!(
        r"
MLN_LOC(0) out vec2 v_a;
MLN_LOC(1) out vec2 v_b;
#ifndef HAS_UNIFORM_u_color
MLN_LOC(2) out highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_pattern_from
MLN_LOC(3) flat out highp vec4 v_pf;
#endif
#ifndef HAS_UNIFORM_u_pattern_to
MLN_LOC(4) flat out highp vec4 v_pt;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(5) out lowp float v_o;
#endif
void main() {
",
        fill_pat_unpack!(),
        r"
#ifdef HAS_UNIFORM_u_arc
    highp vec2 p = vec2(a_pos);
#else
    highp vec2 p = round_corner(vec2(a_pos), vec4(a_arc), MLN_ELEM(drawableVector).corner_distance);
#endif
    vec2 u = MLN_ELEM(drawableVector).pixel_coord_upper, l = MLN_ELEM(drawableVector).pixel_coord_lower;
    float tr = MLN_ELEM(drawableVector).tile_ratio;
    v_a = get_pattern_pos(u, l, props.from_scale * da, tr, p);
    v_b = get_pattern_pos(u, l, props.to_scale * db, tr, p);
    gl_Position = projectTile(p, p);
}
"
    ),
    fragment_helpers: mln_gfx::glsl_pattern_fragment!(),
    fragment: r"#ifdef GL_ES
precision highp float;
#endif
MLN_LOC(0) in vec2 v_a;
MLN_LOC(1) in vec2 v_b;
#ifndef HAS_UNIFORM_u_color
MLN_LOC(2) in highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_pattern_from
MLN_LOC(3) flat in highp vec4 v_pf;
#endif
#ifndef HAS_UNIFORM_u_pattern_to
MLN_LOC(4) flat in highp vec4 v_pt;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(5) in lowp float v_o;
#endif
void main() {
#ifdef HAS_UNIFORM_u_pattern_from
    highp vec4 pf = MLN_ELEM(tilePropsVector).pattern_from;
#else
    highp vec4 pf = v_pf;
#endif
#ifdef HAS_UNIFORM_u_pattern_to
    highp vec4 pt = MLN_ELEM(tilePropsVector).pattern_to;
#else
    highp vec4 pt = v_pt;
#endif
#ifdef HAS_UNIFORM_u_opacity
    lowp float o = props.opacity;
#else
    lowp float o = v_o;
#endif
#ifdef HAS_UNIFORM_u_color
    highp vec4 c = props.color;
#else
    highp vec4 c = v_c;
#endif
    vec2 ts = MLN_ELEM(tilePropsVector).texsize;
    vec4 a = vec4(0.0), b = vec4(0.0);
    if (props.fade < 1.0) { a = texture(u_image, pat_uv(v_a, pf, ts)); }
    if (props.fade > 0.0) { b = texture(u_image, pat_uv(v_b, pt, ts)); }
    fragColor = fill_pat_mix(a, b, props.fade, MLN_ELEM(tilePropsVector).sdf, c, o, 1.0);
}
",
    declarations: &FILL_PATTERN_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    FILL_OUTLINE_PATTERN, FILL_OUTLINE_PATTERN_ES,
    vertex_helpers: concat!(mln_gfx::glsl_pattern_pos!(), mln_gfx::glsl_round_corner!()),
    vertex: concat!(
        r"
MLN_LOC(0) out vec2 v_a;
MLN_LOC(1) out vec2 v_b;
MLN_LOC(2) out vec2 v_p;
#ifndef HAS_UNIFORM_u_color
MLN_LOC(3) out highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_pattern_from
MLN_LOC(4) flat out highp vec4 v_pf;
#endif
#ifndef HAS_UNIFORM_u_pattern_to
MLN_LOC(5) flat out highp vec4 v_pt;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(6) out lowp float v_o;
#endif
void main() {
",
        fill_pat_unpack!(),
        r"
#ifdef HAS_UNIFORM_u_arc
    highp vec2 p = vec2(a_pos);
#else
    highp vec2 p = round_corner(vec2(a_pos), vec4(a_arc), MLN_ELEM(drawableVector).corner_distance);
#endif
    gl_Position = projectTile(p, p);
    vec2 u = MLN_ELEM(drawableVector).pixel_coord_upper, l = MLN_ELEM(drawableVector).pixel_coord_lower;
    float tr = MLN_ELEM(drawableVector).tile_ratio;
    v_a = get_pattern_pos(u, l, props.from_scale * da, tr, p);
    v_b = get_pattern_pos(u, l, props.to_scale * db, tr, p);
#ifdef MLN_GL
    v_p = (gl_Position.xy / gl_Position.w + 1.0) * 0.5 * paintParams.world_size;
#else
    v_p = (vec2(1.0, -1.0) * gl_Position.xy / gl_Position.w + 1.0) * 0.5 * paintParams.world_size;
#endif
}
"
    ),
    fragment_const: FILL_OUTLINE_PATTERN_FRAGMENT,
    fragment_es_const: FILL_OUTLINE_PATTERN_FRAGMENT_ES,
    declarations: &FILL_PATTERN_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    FILL_OUTLINE_INSTANCED, FILL_OUTLINE_INSTANCED_ES,
    vertex_helpers: concat!(mln_gfx::glsl_outline_corner!(), mln_gfx::glsl_round_corner!()),
    vertex: r"
#ifndef HAS_UNIFORM_u_outline_color
MLN_LOC(0) out highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(1) out lowp float v_o;
#endif
MLN_LOC(2) out highp vec2 v_p;
void main() {
#ifndef HAS_UNIFORM_u_outline_color
    v_c = unpack_mix_color(a_outline_color, MLN_ELEM(drawableVector).outline_color_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    v_o = unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t);
#endif
#ifdef HAS_UNIFORM_u_outline_pos_arc
    highp vec2 s = vec2(a_outline_pos);
#else
    highp vec2 s = round_corner(vec2(a_outline_pos), vec4(a_outline_pos_arc), MLN_ELEM(drawableVector).corner_distance);
#endif
#ifdef HAS_UNIFORM_u_outline_end_arc
    highp vec2 e = vec2(a_outline_end);
#else
    highp vec2 e = round_corner(vec2(a_outline_end), vec4(a_outline_end_arc), MLN_ELEM(drawableVector).corner_distance);
#endif
    highp vec2 q; highp float t;
    gl_Position = outline_corner(projectTile(s, s), projectTile(e, e), vec2(a_pos), paintParams.world_size, q, t);
#ifdef MLN_GL
    v_p = q;
#else
    v_p = vec2(q.x, paintParams.world_size.y - q.y);
#endif
}
",
    fragment_const: FILL_OUTLINE_FRAGMENT,
    fragment_es_const: FILL_OUTLINE_FRAGMENT_ES,
    declarations: &FILL_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    FILL_OUTLINE_PATTERN_INSTANCED, FILL_OUTLINE_PATTERN_INSTANCED_ES,
    vertex_helpers: concat!(mln_gfx::glsl_pattern_pos!(), mln_gfx::glsl_outline_corner!(), mln_gfx::glsl_round_corner!()),
    vertex: concat!(
        r"
MLN_LOC(0) out vec2 v_a;
MLN_LOC(1) out vec2 v_b;
MLN_LOC(2) out vec2 v_p;
#ifndef HAS_UNIFORM_u_color
MLN_LOC(3) out highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_pattern_from
MLN_LOC(4) flat out highp vec4 v_pf;
#endif
#ifndef HAS_UNIFORM_u_pattern_to
MLN_LOC(5) flat out highp vec4 v_pt;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(6) out lowp float v_o;
#endif
void main() {
",
        fill_pat_unpack!(),
        r"
#ifdef HAS_UNIFORM_u_outline_pos_arc
    highp vec2 s = vec2(a_outline_pos);
#else
    highp vec2 s = round_corner(vec2(a_outline_pos), vec4(a_outline_pos_arc), MLN_ELEM(drawableVector).corner_distance);
#endif
#ifdef HAS_UNIFORM_u_outline_end_arc
    highp vec2 e = vec2(a_outline_end);
#else
    highp vec2 e = round_corner(vec2(a_outline_end), vec4(a_outline_end_arc), MLN_ELEM(drawableVector).corner_distance);
#endif
    highp vec2 q; highp float t;
    gl_Position = outline_corner(projectTile(s, s), projectTile(e, e), vec2(a_pos), paintParams.world_size, q, t);
    vec2 p = mix(s, e, t), u = MLN_ELEM(drawableVector).pixel_coord_upper, l = MLN_ELEM(drawableVector).pixel_coord_lower;
    float tr = MLN_ELEM(drawableVector).tile_ratio;
    v_a = get_pattern_pos(u, l, props.from_scale * da, tr, p);
    v_b = get_pattern_pos(u, l, props.to_scale * db, tr, p);
#ifdef MLN_GL
    v_p = q;
#else
    v_p = vec2(q.x, paintParams.world_size.y - q.y);
#endif
}
"
    ),
    fragment_const: FILL_OUTLINE_PATTERN_FRAGMENT,
    fragment_es_const: FILL_OUTLINE_PATTERN_FRAGMENT_ES,
    declarations: &FILL_PATTERN_DECLARATIONS,
}

/// The outlines of the instanced outlines as quads without vertex
/// inputs (Vulkan and D3D12 only; GL ES vertex stages read no storage buffers).
pub(crate) const FILL_OUTLINE_PULLED: GlslSource = GlslSource {
    vertex: mln_gfx::shader!(
        mln_gfx::glsl_outline_corner!(),
        r"
#ifndef HAS_UNIFORM_u_outline_color
MLN_LOC(0) out vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(1) out float v_o;
#endif
MLN_LOC(2) out vec2 v_p;
vec2 tp(const uint w) { return vec2(int(w << 16u) >> 16, int(w) >> 16); }
void main() {
    const FillOutlineDrawableUBO d = MLN_ELEM(drawableVector);
    const uint sg = uint(gl_InstanceIndex) + uint(gl_VertexIndex) / 4u, qc = uint(gl_VertexIndex) % 4u;
    const uint pl = d.paint_layout, pt = sg * (pl & 0xffu);
#ifndef HAS_UNIFORM_u_outline_color
    const uint ca = pt + ((pl >> 8u) & 0xffu);
    v_c = unpack_mix_color(vec4(outlinePaint.words[ca], outlinePaint.words[ca + 1u], outlinePaint.words[ca + 2u], outlinePaint.words[ca + 3u]), d.outline_color_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    const uint oa = pt + ((pl >> 16u) & 0xffu);
    v_o = unpack_mix_float(vec2(outlinePaint.words[oa], outlinePaint.words[oa + 1u]), d.opacity_t);
#endif
    const vec2 s = tp(outlineVertices.words[sg]), e = tp(outlineEnds.words[sg]), cn = vec2(float(qc >> 1u), float(qc & 1u));
    vec2 q; float t;
    gl_Position = outline_corner(projectTile(s, s), projectTile(e, e), cn, paintParams.world_size, q, t);
    v_p = vec2(q.x, paintParams.world_size.y - q.y);
}
"
    ),
    fragment: FILL_OUTLINE_FRAGMENT,
};
