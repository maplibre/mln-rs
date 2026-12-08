//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the rasters'
//! program.

use mln_gfx::shaders::source::GlslEsDeclarations;

mln_gfx::glsl_es_pair! {
    RASTER, RASTER_ES,
    vertex: r"
MLN_LOC(0) out highp vec3 v_p0;
MLN_LOC(1) out highp vec3 v_p1;
MLN_LOC(2) out vec2 v_f;
void main() {
    vec2 f = vec2(a_pos) / 8192.0, tl = props.coords_top.xy, tr = props.coords_top.zw, bl = props.coords_bottom.xy, br = props.coords_bottom.zw;
    vec2 bi = mix(mix(tl, tr, f.x), mix(bl, br, f.x), f.y);
    float dn = dot(props.image_warp.xy, f) + 1.0;
    vec2 pr = ((tr - tl + props.image_warp.x * tr) * f.x + (bl - tl + props.image_warp.y * bl) * f.y + tl) / dn;
    vec2 p = mix(pr, bi, props.image_warp.z);
    gl_Position = projectTile(p, p);
    vec2 p0 = (vec2(a_texture_pos) / 8192.0 - 0.5) / props.buffer_scale + 0.5;
    vec2 p1 = p0 * MLN_ELEM(drawableVector).scale_parent + MLN_ELEM(drawableVector).tl_parent;
    float w = mix(1.0 / dn, 1.0, props.image_warp.z);
    v_p0 = vec3(p0 * w, w); v_p1 = vec3(p1 * w, w);
    v_f = vec2(MLN_ELEM(drawableVector).fade_t, MLN_ELEM(drawableVector).fade_opacity);
}
",
    fragment: r"
MLN_LOC(0) in highp vec3 v_p0;
MLN_LOC(1) in highp vec3 v_p1;
MLN_LOC(2) in vec2 v_f;
void main() {
    vec4 c = mix(texture(u_image0, v_p0.xy / v_p0.z), texture(u_image1, v_p1.xy / v_p1.z), v_f.x);
    if (c.a > 0.0) { c.rgb /= c.a; }
    c.a *= props.opacity * v_f.y;
    vec3 r = c.rgb, sw = props.spin_weights.xyz;
    r = vec3(dot(r, sw), dot(r, sw.zxy), dot(r, sw.yzx));
    r += ((c.r + c.g + c.b) / 3.0 - r) * props.saturation_factor;
    r = (r - 0.5) * props.contrast_factor + 0.5;
    fragColor = vec4(mix(vec3(props.brightness_low), vec3(props.brightness_high), r) * c.a, c.a);
}
",
    declarations: &GlslEsDeclarations::DEFAULT,
}
