//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the symbols'
//! programs.

use mln_gfx::shaders::source::GlslEsDeclarations;
use mln_gfx::shaders::source::Precision::Low;

/// The precisions of the icons' values.
const SYMBOL_ICON_DECLARATIONS: GlslEsDeclarations =
    GlslEsDeclarations { members: &[], attributes: &[(Low, &["opacity"])], highp_samplers: &["ground_depth"] };

/// The precisions of the text's values.
const SYMBOL_SDF_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[],
    attributes: &[(Low, &["halo_blur", "halo_width", "opacity"])],
    highp_samplers: &["ground_depth"],
};

macro_rules! call_symbol_project {
    ($pixeloffset:expr, $mode:expr) => {
        concat!(
            "float fs, gs; bool cu;\n",
            "#ifdef PROJECTION_GLOBE\nfloat ps = MLN_ELEM(drawableVector).pitched_scale;\n#else\nfloat ps = 1.0;\n#endif\n",
            "gl_Position = SY_PROJ(",
            $pixeloffset,
            ", ps, ",
            $mode,
            ");\nif (cu) { return; }\n",
        )
    };
}

macro_rules! symbol_fade_preamble {
    () => {
        r"
    vec4 po = vec4(a_pos_offset);
    vec2 tr = MLN_ELEM(drawableVector).translation;
#ifdef TERRAIN
    highp float gv = ground_visibility(projectTileWithElevation(po.xy + tr, a_height_offset), paintParams.world_size.y / paintParams.pixel_ratio);
#else
    highp float gv = 1.0;
#endif
    float fo = symbol_fade_op(a_fade_opacity, paintParams.symbol_fade_change, gv);
"
    };
}

macro_rules! symbol_sdf_vertex_tail {
    () => {
        r"
#ifdef HAS_UNIFORM_u_opacity
    v_fo = fo;
#else
    v_fo = fo * op;
#endif
    int tx = MLN_ELEM(drawableVector).is_text_prop;
#ifdef HAS_UNIFORM_u_halo_width
    lowp float hw = tx != 0 ? props.text_halo_width : props.icon_halo_width;
#else
    lowp float hw = unpack_mix_float(a_halo_width, MLN_ELEM(drawableVector).halo_width_t);
#endif
#ifdef HAS_UNIFORM_u_halo_blur
    lowp float hb = tx != 0 ? props.text_halo_blur : props.icon_halo_blur;
#else
    lowp float hb = unpack_mix_float(a_halo_blur, MLN_ELEM(drawableVector).halo_blur_t);
#endif
#ifdef MLN_GL
    uint ins = uint(gl_InstanceID);
#else
    uint ins = uint(gl_InstanceIndex);
#endif
    v_ih = MLN_ELEM(drawableVector).draws_halo != 0 && ins == 0u ? 1 : 0;
    v_gs = ((v_ih != 0 ? hb * 1.19 / 8.0 : 0.0) + 0.105 / DEVICE_PIXEL_RATIO) / (fs * MLN_ELEM(drawableVector).gamma_scale) * gs;
    v_he = (6.0 - hw / fs) / 8.0;
#ifndef HAS_UNIFORM_u_fill_color
    v_fc = unpack_mix_color(a_fill_color, MLN_ELEM(drawableVector).fill_color_t);
#endif
#ifndef HAS_UNIFORM_u_halo_color
    v_hc = unpack_mix_color(a_halo_color, MLN_ELEM(drawableVector).halo_color_t);
#endif
"
    };
}

mln_gfx::glsl_es_pair! {
    SYMBOL_ICON, SYMBOL_ICON_ES,
    vertex_helpers: concat!(mln_gfx::glsl_unpack_opacity!(), mln_engine::draw::ground::glsl::ground_visibility!(), mln_gfx::glsl_symbol_vertex!()),
    vertex: concat!(
        r"
MLN_LOC(0) out highp vec2 v_t;
MLN_LOC(1) out float v_fo;
MLN_LOC(2) flat out highp vec2 v_to;
void main() {
",
        symbol_fade_preamble!(),
        r"
#ifdef HAS_UNIFORM_u_opacity
    float vi = fo;
#else
    float vi = unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t) * fo;
#endif
    if (vi == 0.0) { gl_Position = vec4(-2.0, -2.0, -2.0, 1.0); return; }
    vec4 da = vec4(a_data);
",
        call_symbol_project!("vec4(a_pixeloffset)", "0"),
        r"
    vec2 to = vec2(a_tex_origin), ts = MLN_ELEM(drawableVector).texsize;
    v_t = (da.xy - to) / ts; v_to = to / ts; v_fo = vi;
}
"
    ),
    fragment_helpers: "",
    fragment: r"
MLN_LOC(0) in highp vec2 v_t;
MLN_LOC(1) in float v_fo;
MLN_LOC(2) flat in highp vec2 v_to;
void main() {
#ifdef HAS_UNIFORM_u_opacity
    lowp float o = (MLN_ELEM(drawableVector).is_text_prop != 0 ? props.text_opacity : props.icon_opacity) * v_fo;
#else
    lowp float o = v_fo;
#endif
    fragColor = texture(u_texture, atlas_pos(v_to, v_t)) * o;
}
",
    declarations: &SYMBOL_ICON_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    SYMBOL_SDF, SYMBOL_SDF_ES,
    vertex_helpers: concat!(mln_gfx::glsl_unpack_opacity!(), mln_engine::draw::ground::glsl::ground_visibility!(), mln_gfx::glsl_symbol_vertex!()),
    vertex: concat!(
        r"
MLN_LOC(0) out highp vec2 v_t;
MLN_LOC(1) out float v_fo;
MLN_LOC(2) out float v_gs;
MLN_LOC(3) out float v_he;
MLN_LOC(7) flat out lowp int v_ih;
#ifndef HAS_UNIFORM_u_fill_color
MLN_LOC(4) out highp vec4 v_fc;
#endif
#ifndef HAS_UNIFORM_u_halo_color
MLN_LOC(5) out highp vec4 v_hc;
#endif
MLN_LOC(9) flat out highp vec2 v_to;
void main() {
",
        symbol_fade_preamble!(),
        r"
#ifdef HAS_UNIFORM_u_opacity
    float vi = fo;
#else
    lowp float op = unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t);
    float vi = min(fo, op);
#endif
    if (vi == 0.0) { gl_Position = vec4(-2.0, -2.0, -2.0, 1.0); return; }
    vec4 da = vec4(a_data);
",
        call_symbol_project!("vec4(a_pixeloffset)", "1"),
        r"
    vec2 to = vec2(a_tex_origin), ts = MLN_ELEM(drawableVector).texsize;
    v_t = (da.xy - to) / ts; v_to = to / ts;
",
        symbol_sdf_vertex_tail!(),
        "}\n"
    ),
    fragment_helpers: mln_gfx::glsl_symbol_sdf_fragment!(),
    fragment: r"
MLN_LOC(0) in highp vec2 v_t;
MLN_LOC(1) in float v_fo;
MLN_LOC(2) in float v_gs;
MLN_LOC(3) in float v_he;
MLN_LOC(7) flat in lowp int v_ih;
#ifndef HAS_UNIFORM_u_fill_color
MLN_LOC(4) in highp vec4 v_fc;
#endif
#ifndef HAS_UNIFORM_u_halo_color
MLN_LOC(5) in highp vec4 v_hc;
#endif
MLN_LOC(9) flat in highp vec2 v_to;
void main() {
    int tx = MLN_ELEM(drawableVector).is_text_prop;
#ifdef HAS_UNIFORM_u_fill_color
    highp vec4 fc = tx != 0 ? props.text_fill_color : props.icon_fill_color;
#else
    highp vec4 fc = v_fc;
#endif
#ifdef HAS_UNIFORM_u_halo_color
    highp vec4 hc = tx != 0 ? props.text_halo_color : props.icon_halo_color;
#else
    highp vec4 hc = v_hc;
#endif
#ifdef HAS_UNIFORM_u_opacity
    lowp float o = (tx != 0 ? props.text_opacity : props.icon_opacity) * v_fo;
#else
    lowp float o = v_fo;
#endif
    fragColor = symbol_sdf_shade(texture(u_texture, atlas_pos(v_to, v_t)).a, fc, hc, o, v_gs, v_he, v_ih);
}
",
    declarations: &SYMBOL_SDF_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    SYMBOL_TEXT_AND_ICON, SYMBOL_TEXT_AND_ICON_ES,
    vertex_helpers: concat!(mln_gfx::glsl_unpack_opacity!(), mln_engine::draw::ground::glsl::ground_visibility!(), mln_gfx::glsl_symbol_vertex!()),
    vertex: concat!(
        r"
MLN_LOC(0) out highp vec2 v_t;
MLN_LOC(1) out float v_fo;
MLN_LOC(2) out float v_gs;
MLN_LOC(3) out float v_he;
MLN_LOC(7) flat out lowp int v_ih;
#ifndef HAS_UNIFORM_u_fill_color
MLN_LOC(4) out highp vec4 v_fc;
#endif
#ifndef HAS_UNIFORM_u_halo_color
MLN_LOC(5) out highp vec4 v_hc;
#endif
MLN_LOC(9) flat out lowp int v_ic;
MLN_LOC(10) flat out highp vec2 v_to;
void main() {
",
        symbol_fade_preamble!(),
        r"
#ifdef HAS_UNIFORM_u_opacity
    float vi = fo;
#else
    lowp float op = unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t);
    float vi = min(fo, op);
#endif
    if (vi == 0.0) { gl_Position = vec4(-2.0, -2.0, -2.0, 1.0); return; }
    vec4 da = vec4(a_data);
    float sd = da.z - 2.0 * floor(da.z * 0.5);
",
        call_symbol_project!("vec4(0.0)", "2"),
        r"
    bool ic = (sd == 0.0); v_ic = int(ic);
    vec2 ts = ic ? MLN_ELEM(drawableVector).texsize_icon : MLN_ELEM(drawableVector).texsize, to = vec2(a_tex_origin);
    v_t = (da.xy - to) / ts; v_to = to / ts;
",
        symbol_sdf_vertex_tail!(),
        "}\n"
    ),
    fragment_helpers: mln_gfx::glsl_symbol_sdf_fragment!(),
    fragment: r"
MLN_LOC(0) in highp vec2 v_t;
MLN_LOC(1) in float v_fo;
MLN_LOC(2) in float v_gs;
MLN_LOC(3) in float v_he;
MLN_LOC(7) flat in lowp int v_ih;
#ifndef HAS_UNIFORM_u_fill_color
MLN_LOC(4) in highp vec4 v_fc;
#endif
#ifndef HAS_UNIFORM_u_halo_color
MLN_LOC(5) in highp vec4 v_hc;
#endif
MLN_LOC(9) flat in lowp int v_ic;
MLN_LOC(10) flat in highp vec2 v_to;
void main() {
    int tx = MLN_ELEM(drawableVector).is_text_prop;
#ifdef HAS_UNIFORM_u_fill_color
    highp vec4 fc = tx != 0 ? props.text_fill_color : props.icon_fill_color;
#else
    highp vec4 fc = v_fc;
#endif
#ifdef HAS_UNIFORM_u_halo_color
    highp vec4 hc = tx != 0 ? props.text_halo_color : props.icon_halo_color;
#else
    highp vec4 hc = v_hc;
#endif
#ifdef HAS_UNIFORM_u_opacity
    lowp float o = (tx != 0 ? props.text_opacity : props.icon_opacity) * v_fo;
#else
    lowp float o = v_fo;
#endif
    highp vec2 p = atlas_pos(v_to, v_t);
    if (v_ic != 0) { fragColor = texture(u_texture_icon, p) * o; return; }
    fragColor = symbol_sdf_shade(texture(u_texture, p).a, fc, hc, o, v_gs, v_he, v_ih);
}
",
    declarations: &SYMBOL_SDF_DECLARATIONS,
}
