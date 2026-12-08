//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the hillshades'
//! programs.

use mln_engine::draw::ground::glsl::hillshade_shading;
use mln_gfx::shaders::source::GlslEsDeclarations;

/// The DEM, which GL ES samples at `highp`.
const HILLSHADE_PREPARE_DECLARATIONS: GlslEsDeclarations =
    GlslEsDeclarations { highp_samplers: &["image"], ..GlslEsDeclarations::DEFAULT };

mln_gfx::glsl_es_pair! {
    HILLSHADE, HILLSHADE_ES,
    vertex: r"
MLN_LOC(0) out vec2 v_p;
MLN_LOC(1) out float v_c;
void main() {
#ifndef MLN_GL
    const HillshadeDrawableUBO drawable = MLN_ELEM(drawableVector);
#endif
    vec2 p = vec2(a_pos);
    gl_Position = projectTile(p, p);
    v_p = vec2(a_texture_pos) / 8192.0;
#ifndef MLN_GL
    v_p.y = 1.0 - v_p.y;
#endif
    v_c = p.y < GLOBE_POLE_NORTH_Y || p.y > GLOBE_POLE_SOUTH_Y ? 1.0 : 0.0;
}
",
    fragment: concat!(
        r"
MLN_LOC(0) in vec2 v_p;
MLN_LOC(1) in float v_c;
",
        hillshade_shading!(),
        r"
void main() {
    vec4 px = texture(u_image, v_p);
    int nl = MLN_ELEM(tilePropsVector).num_lights;
    if (nl == 0) { fragColor = px; return; }
    vec2 lr = MLN_ELEM(tilePropsVector).latrange;
#ifdef MLN_GL
    float lt = 1.0 - v_p.y;
#else
    float lt = v_p.y;
#endif
    vec2 d = v_c > 0.0 ? vec2(0.0) : ((px.rg - 128.0 / 255.0) * 8.0) / cos(radians((lr.x - lr.y) * lt + lr.y));
    hillshade(d, MLN_ELEM(tilePropsVector).exaggeration, nl, MLN_ELEM(tilePropsVector).method);
}
"
    ),
    declarations: &GlslEsDeclarations::DEFAULT,
}

mln_gfx::glsl_es_pair! {
    HILLSHADE_PREPARE, HILLSHADE_PREPARE_ES,
    vertex: r"
MLN_LOC(0) out vec2 v_p;
void main() {
    gl_Position = drawable.matrix * vec4(vec2(a_pos), 0.0, 1.0);
    v_p = vec2(a_texture_pos) / 8192.0 * ((tileProps.dimension.x - 2.0) / tileProps.dimension.x) + 1.0 / tileProps.dimension;
}
",
    fragment: r"#ifdef GL_ES
precision highp float;
#endif
MLN_LOC(0) in vec2 v_p;
float el(vec2 c) {
    vec3 r = texture(u_image, c).rgb * 255.0;
    vec4 u = tileProps.unpack;
    return (r.r * u.x + r.g * u.y + r.b * u.z + u.w) * tileProps.unpack_scale;
}
void main() {
    vec2 e = 1.0 / tileProps.dimension;
    float a = el(v_p - e), b = el(v_p + vec2(0.0, -e.y)), c = el(v_p + vec2(e.x, -e.y));
    float d = el(v_p + vec2(-e.x, 0.0)), f = el(v_p + vec2(e.x, 0.0));
    float g = el(v_p + vec2(-e.x, e.y)), h = el(v_p + vec2(0.0, e.y)), i = el(v_p + e);
    float z = tileProps.zoom, ef = z < 2.0 ? 0.4 : z < 4.5 ? 0.35 : 0.3;
    float ex = z < 15.0 ? (z - 15.0) * ef : 0.0;
    vec2 dv = vec2((c + f + f + i) - (a + d + d + g), (g + h + h + i) - (a + b + b + c)) * (tileProps.dimension.x - 2.0) / pow(2.0, ex + (3.0 + tileProps.log2_world_width - z));
    fragColor = clamp(vec4(dv / 8.0 + 128.0 / 255.0, 1.0, 1.0), 0.0, 1.0);
}
",
    declarations: &HILLSHADE_PREPARE_DECLARATIONS,
}
