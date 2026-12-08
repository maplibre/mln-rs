//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the backgrounds'
//! programs.

use mln_gfx::shaders::source::GlslEsDeclarations;

mln_gfx::glsl_es_pair! {
    BACKGROUND, BACKGROUND_ES,
    vertex: r"
void main() {
#ifndef MLN_GL
    const BackgroundDrawableUBO drawable = MLN_ELEM(drawableVector);
#endif
    gl_Position = projectTile(vec2(a_pos), vec2(a_pos));
}
",
    fragment: r"
void main() {
    fragColor = props.color * props.opacity;
}
",
    declarations: &GlslEsDeclarations::DEFAULT,
}

mln_gfx::glsl_es_pair! {
    BACKGROUND_PATTERN, BACKGROUND_PATTERN_ES,
    vertex_helpers: mln_gfx::glsl_pattern_pos!(),
    vertex: r"
MLN_LOC(0) out highp vec2 v_a;
MLN_LOC(1) out highp vec2 v_b;
void main() {
    vec2 p = vec2(a_pos), u = MLN_ELEM(drawableVector).pixel_coord_upper, l = MLN_ELEM(drawableVector).pixel_coord_lower;
    float r = MLN_ELEM(drawableVector).tile_units_to_pixels;
    v_a = get_pattern_pos(u, l, props.scale_a * props.pattern_size_a, r, p);
    v_b = get_pattern_pos(u, l, props.scale_b * props.pattern_size_b, r, p);
    gl_Position = projectTile(p, p);
}
",
    fragment_helpers: mln_gfx::glsl_pattern_fragment!(),
    fragment: r"
MLN_LOC(0) in highp vec2 v_a;
MLN_LOC(1) in highp vec2 v_b;
void main() {
    vec4 a = vec4(0.0), b = vec4(0.0);
    if (props.mix < 1.0) { a = texture(u_image, pat_uv(v_a, vec4(props.pattern_tl_a, props.pattern_br_a), props.texsize)); }
    if (props.mix > 0.0) { b = texture(u_image, pat_uv(v_b, vec4(props.pattern_tl_b, props.pattern_br_b), props.texsize)); }
    fragColor = mix(a, b, props.mix) * props.opacity;
}
",
    declarations: &GlslEsDeclarations::DEFAULT,
}
