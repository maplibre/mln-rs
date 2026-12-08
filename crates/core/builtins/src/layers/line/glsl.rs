//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the lines'
//! programs.

use mln_gfx::shaders::block::{Block, UniformBlock};
use mln_gfx::shaders::source::GlslEsDeclarations;
use mln_gfx::shaders::source::Precision::{self, Low, Medium};

use super::ubo::{
    LineDrawableUBO, LineEvaluatedPropsUBO, LineGradientDrawableUBO, LinePatternDrawableUBO, LinePatternTilePropsUBO,
    LineSDFDrawableUBO,
};

/// The precisions of the lines' evaluated properties.
const LINE_PROPS: [(&Block, Precision, &[&str]); 2] = [
    (LineEvaluatedPropsUBO::BLOCK, Medium, &["gapwidth", "width"]),
    (LineEvaluatedPropsUBO::BLOCK, Low, &["blur", "opacity", "offset", "floorwidth"]),
];

/// The precisions of the plain lines' values.
const LINE_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[
        (LineDrawableUBO::BLOCK, Medium, &["ratio"]),
        (LineDrawableUBO::BLOCK, Low, &["color_t", "blur_t", "opacity_t", "gapwidth_t", "offset_t", "width_t"]),
        LINE_PROPS[0],
        LINE_PROPS[1],
    ],
    attributes: &[(Medium, &["gapwidth", "width"]), (Low, &["blur", "offset", "opacity"])],
    ..GlslEsDeclarations::DEFAULT
};

/// The precisions of the gradient lines' values.
const LINE_GRADIENT_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[
        (LineGradientDrawableUBO::BLOCK, Medium, &["ratio"]),
        (LineGradientDrawableUBO::BLOCK, Low, &["blur_t", "opacity_t", "gapwidth_t", "offset_t", "width_t"]),
        LINE_PROPS[0],
        LINE_PROPS[1],
    ],
    attributes: &[(Medium, &["gapwidth", "width"]), (Low, &["blur", "offset", "opacity"])],
    ..GlslEsDeclarations::DEFAULT
};

/// The precisions of the pattern lines' values.
const LINE_PATTERN_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[
        (LinePatternDrawableUBO::BLOCK, Medium, &["ratio"]),
        (
            LinePatternDrawableUBO::BLOCK,
            Low,
            &[
                "blur_t",
                "opacity_t",
                "gapwidth_t",
                "offset_t",
                "width_t",
                "pattern_from_t",
                "pattern_to_t",
                "floorwidth_t",
            ],
        ),
        (LinePatternTilePropsUBO::BLOCK, Medium, &["scale"]),
        LINE_PROPS[0],
        LINE_PROPS[1],
    ],
    attributes: &[(Medium, &["gapwidth", "width"]), (Low, &["blur", "offset", "opacity"])],
    ..GlslEsDeclarations::DEFAULT
};

/// The precisions of the members of the dashed lines' draws.
const LINE_SDF_DRAWABLE: [(&Block, Precision, &[&str]); 2] = [
    (LineSDFDrawableUBO::BLOCK, Medium, &["ratio"]),
    (
        LineSDFDrawableUBO::BLOCK,
        Low,
        &["color_t", "blur_t", "opacity_t", "gapwidth_t", "offset_t", "width_t", "floorwidth_t"],
    ),
];

/// The precisions of the dashed lines' values.
const LINE_SDF_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[LINE_SDF_DRAWABLE[0], LINE_SDF_DRAWABLE[1], LINE_PROPS[0], LINE_PROPS[1]],
    attributes: &[(Medium, &["gapwidth", "width"]), (Low, &["blur", "floorwidth", "offset", "opacity"])],
    ..GlslEsDeclarations::DEFAULT
};

/// The precisions of the dashed gradient lines' values.
const LINE_GRADIENT_SDF_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[LINE_SDF_DRAWABLE[0], LINE_SDF_DRAWABLE[1], LINE_PROPS[0], LINE_PROPS[1]],
    attributes: &[(Medium, &["gapwidth", "offset", "width"]), (Low, &["blur", "floorwidth", "opacity"])],
    ..GlslEsDeclarations::DEFAULT
};

macro_rules! line_vertex_common {
    () => {
        r"
#ifndef HAS_UNIFORM_u_blur
    v_b = unpack_mix_float(a_blur, MLN_ELEM(drawableVector).blur_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    v_o = unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t);
#endif
#ifndef HAS_UNIFORM_u_gapwidth
    mediump float gw = unpack_mix_float(a_gapwidth, MLN_ELEM(drawableVector).gapwidth_t) * 0.5;
#else
    mediump float gw = props.gapwidth * 0.5;
#endif
#ifndef HAS_UNIFORM_u_offset
    mediump float of = -unpack_mix_float(a_offset, MLN_ELEM(drawableVector).offset_t);
#else
    lowp float of = -props.offset;
#endif
#ifndef HAS_UNIFORM_u_width
    mediump float wi = unpack_mix_float(a_width, MLN_ELEM(drawableVector).width_t);
#else
    mediump float wi = props.width;
#endif
    vec4 da = vec4(a_data);
    highp float tx;
    gl_Position = LN_GEOM(gw, of, wi, tx);
#ifdef PROJECTION_GLOBE
    v_x = tx;
#endif
"
    };
}

macro_rules! line_sdf_tex_coords {
    () => {
        r"
    float ls = line_dist(da);
#ifdef HAS_UNIFORM_u_dasharray
    highp vec2 sa = MLN_ELEM(drawableVector).patternscale_a, sb = MLN_ELEM(drawableVector).patternscale_b;
    highp float ya = MLN_ELEM(drawableVector).tex_y_a, yb = MLN_ELEM(drawableVector).tex_y_b;
#else
    highp float ah = MLN_ELEM(drawableVector).atlas_height;
    highp vec2 sa = vec2(MLN_ELEM(drawableVector).patternscale_a.x / a_dasharray.z, -a_dasharray.y * 0.5 / ah);
    highp vec2 sb = vec2(MLN_ELEM(drawableVector).patternscale_b.x / a_dasharray.z, sa.y);
    highp float ya = (a_dasharray.x + 0.5) / ah, yb = ya;
    v_dw = a_dasharray.z;
#endif
    line_sdf_uv(ls, v_n.y, fw, sa, sb, ya, yb, v_ta, v_tb);
"
    };
}

mln_gfx::glsl_es_pair! {
    LINE, LINE_ES,
    vertex_helpers: mln_gfx::glsl_line_vertex!(),
    vertex: concat!(
        r"
MLN_LOC(0) out vec2 v_n;
MLN_LOC(1) out vec2 v_w;
MLN_LOC(2) out float v_g;
#ifndef HAS_UNIFORM_u_color
MLN_LOC(3) out highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_blur
MLN_LOC(4) out lowp float v_b;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(5) out lowp float v_o;
#endif
#ifdef PROJECTION_GLOBE
MLN_LOC(6) out highp float v_x;
#endif
void main() {
#ifndef HAS_UNIFORM_u_color
    v_c = unpack_mix_color(a_color, MLN_ELEM(drawableVector).color_t);
#endif
",
        line_vertex_common!(),
        "}\n"
    ),
    fragment_helpers: mln_gfx::glsl_line_fragment!(),
    fragment: r"
MLN_LOC(0) in vec2 v_n;
MLN_LOC(1) in vec2 v_w;
MLN_LOC(2) in float v_g;
#ifndef HAS_UNIFORM_u_color
MLN_LOC(3) in highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_blur
MLN_LOC(4) in lowp float v_b;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(5) in lowp float v_o;
#endif
#ifdef PROJECTION_GLOBE
MLN_LOC(6) in highp float v_x;
#endif
void main() {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(v_x)) { discard; }
#endif
#ifdef HAS_UNIFORM_u_color
    highp vec4 c = props.color;
#else
    highp vec4 c = v_c;
#endif
#ifdef HAS_UNIFORM_u_blur
    lowp float b = props.blur;
#else
    lowp float b = v_b;
#endif
#ifdef HAS_UNIFORM_u_opacity
    lowp float o = props.opacity;
#else
    lowp float o = v_o;
#endif
    fragColor = c * (line_alpha(v_n, v_w, v_g, b, DEVICE_PIXEL_RATIO) * o);
}
",
    declarations: &LINE_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    LINE_GRADIENT, LINE_GRADIENT_ES,
    vertex_helpers: mln_gfx::glsl_line_vertex!(),
    vertex: concat!(
        r"
MLN_LOC(0) out vec2 v_n;
MLN_LOC(1) out vec2 v_w;
MLN_LOC(2) out float v_g;
MLN_LOC(3) out highp vec2 v_uv;
#ifndef HAS_UNIFORM_u_blur
MLN_LOC(4) out lowp float v_b;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(5) out lowp float v_o;
#endif
#ifdef PROJECTION_GLOBE
MLN_LOC(6) out highp float v_x;
#endif
void main() {
",
        line_vertex_common!(),
        "v_uv = vec2(a_progress.x, (a_progress.y + 0.5) / MLN_ELEM(drawableVector).ramp_height); }\n"
    ),
    fragment_helpers: mln_gfx::glsl_line_fragment!(),
    fragment: r"
MLN_LOC(0) in vec2 v_n;
MLN_LOC(1) in vec2 v_w;
MLN_LOC(2) in float v_g;
MLN_LOC(3) in highp vec2 v_uv;
#ifndef HAS_UNIFORM_u_blur
MLN_LOC(4) in lowp float v_b;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(5) in lowp float v_o;
#endif
#ifdef PROJECTION_GLOBE
MLN_LOC(6) in highp float v_x;
#endif
void main() {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(v_x)) { discard; }
#endif
#ifdef HAS_UNIFORM_u_blur
    lowp float b = props.blur;
#else
    lowp float b = v_b;
#endif
#ifdef HAS_UNIFORM_u_opacity
    lowp float o = props.opacity;
#else
    lowp float o = v_o;
#endif
    fragColor = texture(u_image, v_uv) * (line_alpha(v_n, v_w, v_g, b, DEVICE_PIXEL_RATIO) * o);
}
",
    declarations: &LINE_GRADIENT_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    LINE_PATTERN, LINE_PATTERN_ES,
    vertex_helpers: mln_gfx::glsl_line_vertex!(),
    vertex: concat!(
        r"
MLN_LOC(0) out vec2 v_n;
MLN_LOC(1) out vec2 v_w;
MLN_LOC(2) out float v_g;
MLN_LOC(3) out float v_ls;
#ifndef HAS_UNIFORM_u_blur
MLN_LOC(4) out lowp float v_b;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(5) out lowp float v_o;
#endif
#ifndef HAS_UNIFORM_u_pattern_from
MLN_LOC(6) flat out highp vec4 v_pf;
#endif
#ifndef HAS_UNIFORM_u_pattern_to
MLN_LOC(7) flat out highp vec4 v_pt;
#endif
#ifndef HAS_UNIFORM_u_width
MLN_LOC(8) out float v_fw;
#endif
#ifdef PROJECTION_GLOBE
MLN_LOC(9) out highp float v_x;
#endif
void main() {
#ifndef HAS_UNIFORM_u_pattern_from
    v_pf = vec4(a_pattern_from);
#endif
#ifndef HAS_UNIFORM_u_pattern_to
    v_pt = vec4(a_pattern_to);
#endif
#ifndef HAS_UNIFORM_u_width
    v_fw = unpack_mix_float(a_width, MLN_ELEM(drawableVector).floorwidth_t);
#endif
",
        line_vertex_common!(),
        "v_ls = line_dist(da); }\n"
    ),
    fragment_helpers: mln_gfx::glsl_line_fragment!(),
    fragment: r"#ifdef GL_ES
precision highp float;
#endif
MLN_LOC(0) in vec2 v_n;
MLN_LOC(1) in vec2 v_w;
MLN_LOC(2) in float v_g;
MLN_LOC(3) in float v_ls;
#ifndef HAS_UNIFORM_u_blur
MLN_LOC(4) in lowp float v_b;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(5) in lowp float v_o;
#endif
#ifndef HAS_UNIFORM_u_pattern_from
MLN_LOC(6) flat in highp vec4 v_pf;
#endif
#ifndef HAS_UNIFORM_u_pattern_to
MLN_LOC(7) flat in highp vec4 v_pt;
#endif
#ifndef HAS_UNIFORM_u_width
MLN_LOC(8) in float v_fw;
#endif
#ifdef PROJECTION_GLOBE
MLN_LOC(9) in highp float v_x;
#endif
void main() {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(v_x)) { discard; }
#endif
#ifdef HAS_UNIFORM_u_blur
    lowp float b = props.blur;
#else
    lowp float b = v_b;
#endif
#ifdef HAS_UNIFORM_u_opacity
    lowp float o = props.opacity;
#else
    lowp float o = v_o;
#endif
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
#ifdef HAS_UNIFORM_u_width
    float fw = props.floorwidth;
#else
    float fw = v_fw;
#endif
    vec4 sc = MLN_ELEM(tilePropsVector).scale;
    float y = 0.5 * v_n.y + 0.5, f = MLN_ELEM(tilePropsVector).fade;
    vec2 ts = 1.0 / MLN_ELEM(tilePropsVector).texsize;
    vec4 ca = vec4(0.0), cb = vec4(0.0);
    if (f < 1.0) { ca = texture(u_image, line_pat_uv(v_ls, pf, y, sc.x, sc.y, sc.z, fw, ts)); }
    if (f > 0.0) { cb = texture(u_image, line_pat_uv(v_ls, pt, y, sc.x, sc.y, sc.w, fw, ts)); }
    fragColor = mix(ca, cb, f) * (line_alpha(v_n, v_w, v_g, b, DEVICE_PIXEL_RATIO) * o);
}
",
    declarations: &LINE_PATTERN_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    LINE_SDF, LINE_SDF_ES,
    vertex_helpers: mln_gfx::glsl_line_vertex!(),
    vertex: concat!(
        r"
MLN_LOC(0) out vec2 v_n;
MLN_LOC(1) out vec2 v_w;
MLN_LOC(2) out float v_g;
MLN_LOC(3) out highp vec2 v_ta;
MLN_LOC(4) out highp vec2 v_tb;
#ifndef HAS_UNIFORM_u_color
MLN_LOC(5) out highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_blur
MLN_LOC(6) out lowp float v_b;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(7) out lowp float v_o;
#endif
#ifndef HAS_UNIFORM_u_floorwidth
MLN_LOC(8) out lowp float v_fw;
#endif
#ifdef PROJECTION_GLOBE
MLN_LOC(9) out highp float v_x;
#endif
#ifndef HAS_UNIFORM_u_dasharray
MLN_LOC(10) flat out highp float v_dw;
#endif
void main() {
#ifndef HAS_UNIFORM_u_color
    v_c = unpack_mix_color(a_color, MLN_ELEM(drawableVector).color_t);
#endif
#ifndef HAS_UNIFORM_u_floorwidth
    lowp float fw = unpack_mix_float(a_floorwidth, MLN_ELEM(drawableVector).floorwidth_t);
    v_fw = fw;
#else
    lowp float fw = props.floorwidth;
#endif
",
        line_vertex_common!(),
        line_sdf_tex_coords!(),
        "}\n"
    ),
    fragment_helpers: mln_gfx::glsl_line_fragment!(),
    fragment: r"
MLN_LOC(0) in vec2 v_n;
MLN_LOC(1) in vec2 v_w;
MLN_LOC(2) in float v_g;
MLN_LOC(3) in highp vec2 v_ta;
MLN_LOC(4) in highp vec2 v_tb;
#ifndef HAS_UNIFORM_u_color
MLN_LOC(5) in highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_blur
MLN_LOC(6) in lowp float v_b;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(7) in lowp float v_o;
#endif
#ifndef HAS_UNIFORM_u_floorwidth
MLN_LOC(8) in lowp float v_fw;
#endif
#ifdef PROJECTION_GLOBE
MLN_LOC(9) in highp float v_x;
#endif
#ifndef HAS_UNIFORM_u_dasharray
MLN_LOC(10) flat in highp float v_dw;
#endif
void main() {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(v_x)) { discard; }
#endif
#ifdef HAS_UNIFORM_u_color
    highp vec4 c = props.color;
#else
    highp vec4 c = v_c;
#endif
#ifdef HAS_UNIFORM_u_blur
    lowp float b = props.blur;
#else
    lowp float b = v_b;
#endif
#ifdef HAS_UNIFORM_u_opacity
    lowp float o = props.opacity;
#else
    lowp float o = v_o;
#endif
#ifdef HAS_UNIFORM_u_floorwidth
    lowp float fw = props.floorwidth;
#else
    lowp float fw = v_fw;
#endif
#ifdef HAS_UNIFORM_u_dasharray
    highp float sg = MLN_ELEM(tilePropsVector).sdfgamma;
#else
    highp float sg = MLN_ELEM(tilePropsVector).sdfgamma / v_dw;
#endif
    float a = line_sdf_a(v_n, v_w, v_g, b, DEVICE_PIXEL_RATIO, texture(u_image, v_ta).a, texture(u_image, v_tb).a, MLN_ELEM(tilePropsVector).mix, sg, fw);
    fragColor = c * (a * o);
}
",
    declarations: &LINE_SDF_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    LINE_GRADIENT_SDF, LINE_GRADIENT_SDF_ES,
    vertex_helpers: mln_gfx::glsl_line_vertex!(),
    vertex: concat!(
        r"
MLN_LOC(0) out vec2 v_n;
MLN_LOC(1) out vec2 v_w;
MLN_LOC(2) out float v_g;
MLN_LOC(3) out highp vec2 v_ta;
MLN_LOC(4) out highp vec2 v_tb;
MLN_LOC(5) out highp vec2 v_uv;
#ifndef HAS_UNIFORM_u_blur
MLN_LOC(6) out lowp float v_b;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(7) out lowp float v_o;
#endif
#ifndef HAS_UNIFORM_u_floorwidth
MLN_LOC(8) out lowp float v_fw;
#endif
#ifdef PROJECTION_GLOBE
MLN_LOC(9) out highp float v_x;
#endif
#ifndef HAS_UNIFORM_u_dasharray
MLN_LOC(10) flat out highp float v_dw;
#endif
void main() {
#ifndef HAS_UNIFORM_u_floorwidth
    lowp float fw = unpack_mix_float(a_floorwidth, MLN_ELEM(drawableVector).floorwidth_t);
    v_fw = fw;
#else
    lowp float fw = props.floorwidth;
#endif
",
        line_vertex_common!(),
        line_sdf_tex_coords!(),
        "v_uv = vec2(a_progress.x, (a_progress.y + 0.5) / MLN_ELEM(drawableVector).ramp_height); }\n"
    ),
    fragment_helpers: mln_gfx::glsl_line_fragment!(),
    fragment: r"
MLN_LOC(0) in vec2 v_n;
MLN_LOC(1) in vec2 v_w;
MLN_LOC(2) in float v_g;
MLN_LOC(3) in highp vec2 v_ta;
MLN_LOC(4) in highp vec2 v_tb;
MLN_LOC(5) in highp vec2 v_uv;
#ifndef HAS_UNIFORM_u_blur
MLN_LOC(6) in lowp float v_b;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(7) in lowp float v_o;
#endif
#ifndef HAS_UNIFORM_u_floorwidth
MLN_LOC(8) in lowp float v_fw;
#endif
#ifdef PROJECTION_GLOBE
MLN_LOC(9) in highp float v_x;
#endif
#ifndef HAS_UNIFORM_u_dasharray
MLN_LOC(10) flat in highp float v_dw;
#endif
void main() {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(v_x)) { discard; }
#endif
#ifdef HAS_UNIFORM_u_blur
    lowp float b = props.blur;
#else
    lowp float b = v_b;
#endif
#ifdef HAS_UNIFORM_u_opacity
    lowp float o = props.opacity;
#else
    lowp float o = v_o;
#endif
#ifdef HAS_UNIFORM_u_floorwidth
    lowp float fw = props.floorwidth;
#else
    lowp float fw = v_fw;
#endif
#ifdef HAS_UNIFORM_u_dasharray
    highp float sg = MLN_ELEM(tilePropsVector).sdfgamma;
#else
    highp float sg = MLN_ELEM(tilePropsVector).sdfgamma / v_dw;
#endif
    float a = line_sdf_a(v_n, v_w, v_g, b, DEVICE_PIXEL_RATIO, texture(u_image_dash, v_ta).a, texture(u_image_dash, v_tb).a, MLN_ELEM(tilePropsVector).mix, sg, fw);
    fragColor = texture(u_image, v_uv) * (a * o);
}
",
    declarations: &LINE_GRADIENT_SDF_DECLARATIONS,
}
