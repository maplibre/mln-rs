//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the heatmaps'
//! programs.

use mln_gfx::shaders::block::UniformBlock;
use mln_gfx::shaders::source::GlslEsDeclarations;
use mln_gfx::shaders::source::Precision::{Low, Medium};

use super::ubo::HeatmapDrawableUBO;

/// The precisions of the heatmaps' values.
const HEATMAP_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[(HeatmapDrawableUBO::BLOCK, Low, &["weight_t", "radius_t"])],
    attributes: &[(Medium, &["radius"])],
    ..GlslEsDeclarations::DEFAULT
};

/// The heatmaps' kernel vertex stage, with `$extrude` the expression of a
/// vertex's corner of its kernel's unit square: decoded from the low bits of
/// `a_pos` for a quad, or the grid template's `a_extrude` for an instanced
/// grid.
macro_rules! heatmap_vertex {
    ($extrude:literal) => {
        concat!(
            r"
const highp float Z0 = 1.0 / 255.0 / 16.0;
#ifndef HAS_UNIFORM_u_weight
MLN_LOC(0) out highp float v_w;
#endif
MLN_LOC(1) out vec2 v_e;
void main() {
#ifdef HAS_UNIFORM_u_weight
    highp float w = props.weight;
#else
    highp float w = unpack_mix_float(a_weight, MLN_ELEM(drawableVector).weight_t);
#endif
#ifdef HAS_UNIFORM_u_radius
    mediump float r = props.radius;
#else
    mediump float r = unpack_mix_float(a_radius, MLN_ELEM(drawableVector).radius_t);
#endif
    vec2 p = vec2(a_pos), ue = ",
            $extrude,
            r";
    float s = sqrt(-2.0 * log(Z0 / (max(w, Z0) * max(props.intensity, Z0) * 0.3989422804014327))) / 3.0;
    vec2 ex = s * ue, se = ex * r * MLN_ELEM(drawableVector).extrude_scale, cc = floor(p * 0.5);
#ifdef TERRAIN
    highp float el = a_ground_height;
#else
    highp float el = 0.0;
#endif
#ifdef PROJECTION_GLOBE
    vec3 cv = projectToSphere(cc, vec2(0.0));
    gl_Position = interpolateProjection(cc + se, globeRotateVector(cv, ex * r * MLN_ELEM(drawableVector).globe_extrude_scale), el);
#else
    gl_Position = MLN_ELEM(drawableVector).matrix * vec4(cc + se, el, 1.0);
#endif
#ifndef HAS_UNIFORM_u_weight
    v_w = w;
#endif
    v_e = ex;
}
",
        )
    };
}

mln_gfx::glsl_es_pair! {
    HEATMAP, HEATMAP_ES,
    vertex: heatmap_vertex!("mod(p, 2.0) * 2.0 - 1.0"),
    fragment: r"
#ifndef HAS_UNIFORM_u_weight
MLN_LOC(0) in highp float v_w;
#endif
MLN_LOC(1) in vec2 v_e;
void main() {
#ifdef HAS_UNIFORM_u_weight
    highp float w = props.weight;
#else
    highp float w = v_w;
#endif
    fragColor = vec4(w * props.intensity * 0.3989422804014327 * exp(-4.5 * dot(v_e, v_e)), 1.0, 1.0, 1.0);
}
",
    declarations: &HEATMAP_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    HEATMAP_GRID, HEATMAP_GRID_ES,
    vertex_helpers: "",
    vertex: heatmap_vertex!("a_extrude"),
    fragment_const: HEATMAP.fragment,
    fragment_es_const: HEATMAP_ES.fragment,
    declarations: &HEATMAP_DECLARATIONS,
}

mln_gfx::glsl_es_pair! {
    HEATMAP_TEXTURE, HEATMAP_TEXTURE_ES,
    vertex: r"
MLN_LOC(0) out highp vec2 v_p;
void main() {
    vec2 p = vec2(a_pos);
    gl_Position = ubo.matrix * vec4(p * paintParams.world_size, 0.0, 1.0);
#ifdef MLN_GL
    v_p = vec2(p.x, 1.0 - p.y);
#else
    v_p = p;
#endif
}
",
    fragment: r"
MLN_LOC(0) in highp vec2 v_p;
void main() {
    fragColor = texture(u_color_ramp, vec2(texture(u_image, v_p).r, 0.5)) * ubo.opacity;
}
",
    declarations: &GlslEsDeclarations::DEFAULT,
}
