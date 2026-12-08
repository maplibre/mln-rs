//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the circles'
//! program.

use mln_gfx::shaders::block::UniformBlock;
use mln_gfx::shaders::source::GlslEsDeclarations;
use mln_gfx::shaders::source::Precision::{Low, Medium};

use super::ubo::{CircleDrawableUBO, CircleEvaluatedPropsUBO};

/// The precisions of the circles' values.
const CIRCLE_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[
        (
            CircleDrawableUBO::BLOCK,
            Low,
            &["color_t", "radius_t", "blur_t", "opacity_t", "stroke_color_t", "stroke_width_t", "stroke_opacity_t"],
        ),
        (CircleEvaluatedPropsUBO::BLOCK, Medium, &["radius", "stroke_width"]),
        (CircleEvaluatedPropsUBO::BLOCK, Low, &["blur", "opacity", "stroke_opacity"]),
    ],
    attributes: &[(Medium, &["radius", "stroke_width"]), (Low, &["blur", "opacity", "stroke_opacity"])],
    highp_samplers: &["ground_depth"],
};

/// The circles' vertex stage, with `$extrude` the expression of a vertex's
/// corner of its circle's unit square: decoded from the low bits of `a_pos`
/// for a quad, or the grid template's `a_extrude` for an instanced grid.
macro_rules! circle_vertex {
    ($extrude:literal) => {
        concat!(
            r"
MLN_LOC(0) out mediump vec2 v_e;
MLN_LOC(1) out lowp float v_ab;
#ifndef HAS_UNIFORM_u_color
MLN_LOC(2) out highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_radius
MLN_LOC(3) out mediump float v_r;
#endif
#ifndef HAS_UNIFORM_u_blur
MLN_LOC(4) out lowp float v_b;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(5) out lowp float v_o;
#endif
#ifndef HAS_UNIFORM_u_stroke_color
MLN_LOC(6) out highp vec4 v_sc;
#endif
#ifndef HAS_UNIFORM_u_stroke_width
MLN_LOC(7) out mediump float v_sw;
#endif
#ifndef HAS_UNIFORM_u_stroke_opacity
MLN_LOC(8) out lowp float v_so;
#endif
#ifdef TERRAIN
MLN_LOC(9) out highp float v_vi;
#endif
void main() {
#ifdef HAS_UNIFORM_u_radius
    mediump float ra = props.radius;
#else
    mediump float ra = unpack_mix_float(a_radius, MLN_ELEM(drawableVector).radius_t);
#endif
#ifdef HAS_UNIFORM_u_stroke_width
    mediump float sw = props.stroke_width;
#else
    mediump float sw = unpack_mix_float(a_stroke_width, MLN_ELEM(drawableVector).stroke_width_t);
#endif
    vec2 p = vec2(a_pos), ex = ",
            $extrude,
            r", se = ex * MLN_ELEM(drawableVector).extrude_scale, cc = floor(p * 0.5);
    float rs = ra + sw;
#ifdef TERRAIN
    highp float el = a_ground_height, vh = paintParams.world_size.y / paintParams.pixel_ratio;
#ifdef PROJECTION_GLOBE
    v_vi = ground_visibility(projectTileWithElevation(cc, el), vh);
#else
    v_vi = ground_visibility(MLN_ELEM(drawableVector).matrix * vec4(cc, el, 1.0), vh);
#endif
#else
    highp float el = 0.0;
#endif
    if (props.pitch_with_map != 0) {
#ifdef PROJECTION_GLOBE
        vec3 cv = projectToSphere(cc + MLN_PROJECTION.translate, vec2(0.0));
        float as = MLN_ELEM(drawableVector).globe_extrude_scale;
#endif
        vec2 cp = cc;
        if (props.scale_with_map != 0) {
            cp += se * rs;
#ifdef PROJECTION_GLOBE
            as *= rs;
#endif
        } else {
#ifdef PROJECTION_GLOBE
            vec4 pc = interpolateProjection(cc, cv, el);
            as *= rs * (pc.w / paintParams.camera_to_center_distance);
#else
            vec4 pc = MLN_ELEM(drawableVector).matrix * vec4(cc, el, 1.0);
#endif
            cp += se * rs * (pc.w / paintParams.camera_to_center_distance);
        }
#ifdef PROJECTION_GLOBE
        gl_Position = interpolateProjection(cp, globeRotateVector(cv, ex * as), el);
#else
        gl_Position = MLN_ELEM(drawableVector).matrix * vec4(cp, el, 1.0);
#endif
    } else {
#ifdef PROJECTION_GLOBE
        gl_Position = projectTileWithElevation(cc, el);
        if (gl_Position.z / gl_Position.w > 1.0) { gl_Position.xy = vec2(10000.0); }
#else
        gl_Position = MLN_ELEM(drawableVector).matrix * vec4(cc, el, 1.0);
#endif
        gl_Position.xy += se * rs * (props.scale_with_map != 0 ? paintParams.camera_to_center_distance : gl_Position.w);
    }
#ifdef MLN_GL
    if (props.pitch_with_map != 0 || (gl_Position.z >= -gl_Position.w && gl_Position.z <= gl_Position.w)) { gl_Position = applyLayerDepth(gl_Position); }
#else
    if (props.pitch_with_map != 0 || (gl_Position.z >= 0.0 && gl_Position.z <= gl_Position.w)) { gl_Position = applyLayerDepth(gl_Position); }
#endif
    v_ab = 1.0 / DEVICE_PIXEL_RATIO / rs;
    v_e = ex;
#ifndef HAS_UNIFORM_u_color
    v_c = unpack_mix_color(a_color, MLN_ELEM(drawableVector).color_t);
#endif
#ifndef HAS_UNIFORM_u_radius
    v_r = ra;
#endif
#ifndef HAS_UNIFORM_u_blur
    v_b = unpack_mix_float(a_blur, MLN_ELEM(drawableVector).blur_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    v_o = unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t);
#endif
#ifndef HAS_UNIFORM_u_stroke_color
    v_sc = unpack_mix_color(a_stroke_color, MLN_ELEM(drawableVector).stroke_color_t);
#endif
#ifndef HAS_UNIFORM_u_stroke_width
    v_sw = sw;
#endif
#ifndef HAS_UNIFORM_u_stroke_opacity
    v_so = unpack_mix_float(a_stroke_opacity, MLN_ELEM(drawableVector).stroke_opacity_t);
#endif
}
",
        )
    };
}

mln_gfx::glsl_es_pair! {
    CIRCLE, CIRCLE_ES,
    vertex_helpers: mln_engine::draw::ground::glsl::ground_visibility!(),
    vertex: circle_vertex!("mod(p, 2.0) * 2.0 - 1.0"),
    fragment_helpers: "",
    fragment: r"
MLN_LOC(0) in mediump vec2 v_e;
MLN_LOC(1) in lowp float v_ab;
#ifndef HAS_UNIFORM_u_color
MLN_LOC(2) in highp vec4 v_c;
#endif
#ifndef HAS_UNIFORM_u_radius
MLN_LOC(3) in mediump float v_r;
#endif
#ifndef HAS_UNIFORM_u_blur
MLN_LOC(4) in lowp float v_b;
#endif
#ifndef HAS_UNIFORM_u_opacity
MLN_LOC(5) in lowp float v_o;
#endif
#ifndef HAS_UNIFORM_u_stroke_color
MLN_LOC(6) in highp vec4 v_sc;
#endif
#ifndef HAS_UNIFORM_u_stroke_width
MLN_LOC(7) in mediump float v_sw;
#endif
#ifndef HAS_UNIFORM_u_stroke_opacity
MLN_LOC(8) in lowp float v_so;
#endif
#ifdef TERRAIN
MLN_LOC(9) in highp float v_vi;
#endif
void main() {
#ifdef HAS_UNIFORM_u_color
    highp vec4 c = props.color;
#else
    highp vec4 c = v_c;
#endif
#ifdef HAS_UNIFORM_u_radius
    mediump float ra = props.radius;
#else
    mediump float ra = v_r;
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
#ifdef HAS_UNIFORM_u_stroke_color
    highp vec4 sc = props.stroke_color;
#else
    highp vec4 sc = v_sc;
#endif
#ifdef HAS_UNIFORM_u_stroke_width
    mediump float sw = props.stroke_width;
#else
    mediump float sw = v_sw;
#endif
#ifdef HAS_UNIFORM_u_stroke_opacity
    lowp float so = props.stroke_opacity;
#else
    lowp float so = v_so;
#endif
    float l = length(v_e), ab = -max(b, v_ab);
    float ot = smoothstep(0.0, ab, l - 1.0);
    float ct = sw < 0.01 ? 0.0 : smoothstep(ab, 0.0, l - ra / (ra + sw));
    fragColor = ot * mix(c * o, sc * so, ct);
#ifdef TERRAIN
    fragColor *= v_vi;
#endif
}
",
    declarations: &CIRCLE_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    CIRCLE_GRID, CIRCLE_GRID_ES,
    vertex_helpers: mln_engine::draw::ground::glsl::ground_visibility!(),
    vertex: circle_vertex!("a_extrude"),
    fragment_const: CIRCLE.fragment,
    fragment_es_const: CIRCLE_ES.fragment,
    declarations: &CIRCLE_DECLARATIONS,
}
