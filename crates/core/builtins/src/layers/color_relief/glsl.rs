//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the color reliefs'
//! program.

use mln_gfx::shaders::source::GlslEsDeclarations;

/// The DEM and the color relief's elevations, which GL ES samples at
/// `highp`.
const COLOR_RELIEF_DECLARATIONS: GlslEsDeclarations =
    GlslEsDeclarations { highp_samplers: &["image", "elevation_stops"], ..GlslEsDeclarations::DEFAULT };

mln_gfx::glsl_es_pair! {
    COLOR_RELIEF, COLOR_RELIEF_ES,
    vertex: r"
MLN_LOC(0) out vec2 v_p;
void main() {
#ifndef MLN_GL
    const ColorReliefDrawableUBO drawable = MLN_ELEM(drawableVector);
#endif
    vec2 p = vec2(a_pos), d = MLN_ELEM(tilePropsVector).dimension;
    gl_Position = projectTile(p, p);
    v_p = p / 8192.0 * ((d.x - 2.0) / d.x) + 1.0 / d;
    if (p.y < -32767.5) { v_p.y = 0.0; }
    if (p.y > 32766.5) { v_p.y = 1.0; }
}
",
    fragment: r"#ifdef GL_ES
precision highp float;
#endif
MLN_LOC(0) in vec2 v_p;
float es(int i, int n) { return texture(u_elevation_stops, vec2((float(i) + 0.5) / float(n), 0.5)).r; }
vec4 cs(int i, int n) { return texture(u_color_stops, vec2((float(i) + 0.5) / float(n), 0.5)); }
void main() {
    float e = texture(u_image, v_p).r, el = 0.0, er = 0.0;
    int n = MLN_ELEM(tilePropsVector).color_ramp_size, r = n - 1, l = 0;
    while (r - l > 1) {
        int m = (r + l) / 2;
        float em = es(m, n);
        if (e < em) { r = m; er = em; } else { l = m; el = em; }
    }
    if (l == 0) { el = es(0, n); }
    if (r == n - 1) { er = es(r, n); }
    float d = er - el, t = abs(d) < 0.0001 ? 0.0 : clamp((e - el) / d, 0.0, 1.0);
    fragColor = props.opacity * mix(cs(l, n), cs(r, n), t);
}
",
    declarations: &COLOR_RELIEF_DECLARATIONS,
}
