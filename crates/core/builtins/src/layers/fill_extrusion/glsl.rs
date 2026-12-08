//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the fill extrusions'
//! programs.

use mln_gfx::shaders::source::{GlslEsDeclarations, GlslSource};

/// Plain vertex outputs and `sc` color setter.
macro_rules! plain_vertex_decls {
    () => {
        r"
invariant gl_Position;
MLN_LOC(0) out vec4 v_c;
#ifdef ELEVATION_COLOR
MLN_LOC(1) out highp float v_e;
MLN_LOC(2) flat out highp vec3 v_r;
MLN_LOC(3) out highp vec3 v_l;
#endif
void sc(vec4 c, vec2 l, float o, float el, float ct) {
#ifdef ELEVATION_COLOR
    v_c = vec4(0.0); v_e = el; v_r = vec3(c.xy, ct); v_l = vec3(l, o);
#else
    v_c = fe_shade(c, l, o, props.light_intensity, props.light_color);
#endif
}
"
    };
}

macro_rules! plain_fragment_body {
    () => {
        r"
MLN_LOC(0) in vec4 v_c;
#ifdef ELEVATION_COLOR
MLN_LOC(1) in highp float v_e;
MLN_LOC(2) flat in highp vec3 v_r;
MLN_LOC(3) in highp vec3 v_l;
highp vec4 et(highp uint i) {
    highp uint w = uint(textureSize(u_elevation_colors, 0).x);
    return texelFetch(u_elevation_colors, ivec2(i % w, i / w), 0);
}
highp vec4 es(highp vec4 h, highp vec4 n, highp float f) {
    return h.a < 1.0 ? (f >= h.a * (255.0 / 254.0) ? n : h) : mix(h, n, f);
}
highp vec4 ec(highp float el, highp vec3 r) {
    highp float la = r.y - 1.0, st = clamp(el * 4.0, 0.0, la), bl = floor(st), f = st - bl;
    highp uint s = uint(r.x), i = s + 2u * uint(bl), j = s + 2u * uint(min(bl + 1.0, la));
    return mix(es(et(i), et(j), f), es(et(i + 1u), et(j + 1u), f), r.z);
}
#endif
void main() {
#ifdef ELEVATION_COLOR
    fragColor = fe_shade(ec(v_e, v_r), v_l.xy, v_l.z, props.light_intensity, props.light_color);
#else
    fragColor = v_c;
#endif
}
"
    };
}

const PLAIN_FRAGMENT: &str = mln_gfx::shader!(mln_gfx::glsl_fill_extrusion_shade!(), plain_fragment_body!());
const PLAIN_FRAGMENT_ES: &str = mln_gfx::shader_es!(plain_fragment_body!());

macro_rules! pattern_fragment_body {
    () => {
        r"#ifdef GL_ES
precision highp float;
#endif
MLN_LOC(0) in vec4 v_l;
MLN_LOC(1) in vec2 v_a;
MLN_LOC(2) in vec2 v_b;
#ifndef HAS_UNIFORM_u_pattern_from
MLN_LOC(3) flat in highp vec4 v_pf;
#endif
#ifndef HAS_UNIFORM_u_pattern_to
MLN_LOC(4) flat in highp vec4 v_pt;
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
    vec2 ts = MLN_ELEM(tilePropsVector).texsize;
    vec4 a = vec4(0.0), b = vec4(0.0);
    if (props.fade < 1.0) { a = texture(u_image, pat_uv(v_a, pf, ts)); }
    if (props.fade > 0.0) { b = texture(u_image, pat_uv(v_b, pt, ts)); }
    fragColor = mix(a, b, props.fade) * v_l;
}
"
    };
}

const PATTERN_FRAGMENT: &str = mln_gfx::shader!(mln_gfx::glsl_pattern_fragment!(), pattern_fragment_body!());
const PATTERN_FRAGMENT_ES: &str = mln_gfx::shader_es!(pattern_fragment_body!());

macro_rules! fill_extrusion_base_height_opacity {
    () => {
        r"
#ifdef HAS_UNIFORM_u_base
    highp float b = max(props.base, 0.0);
#else
    highp float b = max(unpack_mix_float(a_base, MLN_ELEM(drawableVector).base_t), 0.0);
#endif
#ifdef HAS_UNIFORM_u_height
    highp float h = max(props.height, 0.0);
#else
    highp float h = max(unpack_mix_float(a_height, MLN_ELEM(drawableVector).height_t), 0.0);
#endif
#ifdef HAS_UNIFORM_u_opacity
    highp float o = props.opacity;
#else
    highp float o = clamp(unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t), 0.0, 1.0) * props.opacity;
    if (o <= 0.0) { gl_Position = vec4(0.0); return; }
#endif
"
    };
}

macro_rules! fill_extrusion_wall_main {
    () => {
        concat!(
            fill_extrusion_base_height_opacity!(),
            r"
#if defined(ELEVATION_COLOR)
    highp vec4 c = a_color;
#elif defined(HAS_UNIFORM_u_color)
    highp vec4 c = props.color;
#else
    highp vec4 c = unpack_mix_color(a_color, MLN_ELEM(drawableVector).color_t);
#endif
    if (mod(float(a_decimals_ed.x), 2.0) > 0.0) { gl_Position = vec4(0.0); v_c = vec4(0.0); return; }
    vec2 px = vec2(a_pos), at; vec3 nm;
    fe_wall_geom(vec2(a_outline_pos), vec2(a_next_outline_pos), uint(a_decimals_ed.x), uint(a_next_decimals_ed.x), px.x, at, nm);
    float t = px.y;
#ifdef TERRAIN
    float el = a_ground_height, z = t > 0.0 ? h + el : b + el - (b > 0.0 ? 0.0 : 10.0);
#else
    float el = 0.0, z = t > 0.0 ? h : b;
#endif
    gl_Position = projectTileFor3D(at, z);
#ifdef PROJECTION_GLOBE
    vec3 l = fe_light_at(at, props.light_position, props.globe_light_position);
#else
    vec3 l = props.light_position;
#endif
    sc(c, fe_light_of(nm, l, t, b, h, props.light_intensity, props.vertical_gradient), o, z - el, MLN_ELEM(drawableVector).color_t);
"
        )
    };
}

mln_gfx::glsl_es_pair! {
    FILL_EXTRUSION, FILL_EXTRUSION_ES,
    vertex_helpers: concat!(mln_gfx::glsl_fill_extrusion_shade!(), mln_gfx::glsl_fill_extrusion_vertex!()),
    vertex: concat!(
        plain_vertex_decls!(),
        "void main() {\n",
        fill_extrusion_base_height_opacity!(),
        r"
#if defined(ELEVATION_COLOR)
    highp vec4 c = a_color;
#elif defined(HAS_UNIFORM_u_color)
    highp vec4 c = props.color;
#else
    highp vec4 c = unpack_mix_color(a_color, MLN_ELEM(drawableVector).color_t);
#endif
#ifdef TERRAIN
    float el = a_ground_height, z = h + el;
#else
    float el = 0.0, z = h;
#endif
    vec2 p = vec2(a_pos);
    gl_Position = projectTileFor3D(p, z);
#ifdef PROJECTION_GLOBE
    vec3 l = fe_light_at(p, props.light_position, props.globe_light_position);
#else
    vec3 l = props.light_position;
#endif
    sc(c, fe_light_of(vec3(0.0, 0.0, 1.0), l, 1.0, b, h, props.light_intensity, props.vertical_gradient), o, z - el, MLN_ELEM(drawableVector).color_t);
}
"
    ),
    fragment_const: PLAIN_FRAGMENT,
    fragment_es_const: PLAIN_FRAGMENT_ES,
    declarations: &GlslEsDeclarations::DEFAULT,
}

mln_gfx::glsl_es_pair! {
    FILL_EXTRUSION_INSTANCED, FILL_EXTRUSION_INSTANCED_ES,
    vertex_helpers: concat!(mln_gfx::glsl_fill_extrusion_shade!(), mln_gfx::glsl_fill_extrusion_vertex!()),
    vertex: concat!(
        plain_vertex_decls!(),
        "void main() {\n",
        fill_extrusion_wall_main!(),
        "}\n"
    ),
    fragment_const: PLAIN_FRAGMENT,
    fragment_es_const: PLAIN_FRAGMENT_ES,
    declarations: &GlslEsDeclarations::DEFAULT,
}

/// Pulled fill extrusion walls (Vulkan and D3D12 only).
pub(crate) const FILL_EXTRUSION_PULLED: GlslSource = GlslSource {
    vertex: mln_gfx::shader!(
        mln_gfx::glsl_fill_extrusion_shade!(),
        mln_gfx::glsl_fill_extrusion_vertex!(),
        plain_vertex_decls!(),
        r"
void main() {
    const uint wl = uint(gl_InstanceIndex) + uint(gl_VertexIndex) / 4u, cn = uint(gl_VertexIndex) % 4u;
    const uint p0 = wallVertices.words[2u * wl], d0 = wallVertices.words[2u * wl + 1u], p1 = wallVertices.words[2u * wl + 2u], d1 = wallVertices.words[2u * wl + 3u];
    const ivec2 a_pos = ivec2(cn < 2u ? 1 : 0, int(cn & 1u)), a_outline_pos = ivec2(int(p0 << 16u) >> 16, int(p0) >> 16), a_next_outline_pos = ivec2(int(p1 << 16u) >> 16, int(p1) >> 16);
    const uvec2 a_decimals_ed = uvec2(d0 & 0xffffu, d0 >> 16u), a_next_decimals_ed = uvec2(d1 & 0xffffu, d1 >> 16u);
#ifdef TERRAIN
    const float a_ground_height = wallHeights.words[wl];
#endif
    const uint pl = MLN_ELEM(drawableVector).paint_layout, pt = wl * (pl & 0x3fu);
#ifndef HAS_UNIFORM_u_base
    const uint ba = pt + ((pl >> 6u) & 0x3fu);
    const vec2 a_base = vec2(wallPaint.words[ba], wallPaint.words[ba + 1u]);
#endif
#ifndef HAS_UNIFORM_u_height
    const uint ha = pt + ((pl >> 12u) & 0x3fu);
    const vec2 a_height = vec2(wallPaint.words[ha], wallPaint.words[ha + 1u]);
#endif
#ifndef HAS_UNIFORM_u_color
    const uint ca = pt + ((pl >> 18u) & 0x3fu);
    const vec4 a_color = vec4(wallPaint.words[ca], wallPaint.words[ca + 1u], wallPaint.words[ca + 2u], wallPaint.words[ca + 3u]);
#endif
#ifndef HAS_UNIFORM_u_opacity
    const uint oa = pt + ((pl >> 24u) & 0x3fu);
    const vec2 a_opacity = vec2(wallPaint.words[oa], wallPaint.words[oa + 1u]);
#endif
",
        fill_extrusion_wall_main!(),
        "}\n"
    ),
    fragment: PLAIN_FRAGMENT,
};

macro_rules! pattern_vertex_outputs {
    () => {
        r"
invariant gl_Position;
MLN_LOC(0) out vec4 v_l;
MLN_LOC(1) out vec2 v_a;
MLN_LOC(2) out vec2 v_b;
#ifndef HAS_UNIFORM_u_pattern_from
MLN_LOC(3) flat out highp vec4 v_pf;
#endif
#ifndef HAS_UNIFORM_u_pattern_to
MLN_LOC(4) flat out highp vec4 v_pt;
#endif
"
    };
}

macro_rules! pattern_vertex_tail {
    ($pos:expr) => {
        concat!(
            r"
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
#ifdef HAS_UNIFORM_u_pattern_pixel_ratio
    float ra = MLN_ELEM(tilePropsVector).pixel_ratio_from, rb = MLN_ELEM(tilePropsVector).pixel_ratio_to;
#else
    float ra = a_pattern_pixel_ratio.x, rb = ra;
#endif
    vec2 pp = ",
            $pos,
            r", u = MLN_ELEM(drawableVector).pixel_coord_upper, lw = MLN_ELEM(drawableVector).pixel_coord_lower;
    float tr = MLN_ELEM(drawableVector).tile_ratio;
    v_a = get_pattern_pos(u, lw, props.from_scale * (pf.zw - pf.xy) / ra, tr, pp);
    v_b = get_pattern_pos(u, lw, props.to_scale * (pt.zw - pt.xy) / rb, tr, pp);
"
        )
    };
}

mln_gfx::glsl_es_pair! {
    FILL_EXTRUSION_PATTERN, FILL_EXTRUSION_PATTERN_ES,
    vertex_helpers: concat!(mln_gfx::glsl_pattern_pos!(), mln_gfx::glsl_fill_extrusion_vertex!()),
    vertex: concat!(
        pattern_vertex_outputs!(),
        "void main() {\n",
        fill_extrusion_base_height_opacity!(),
        r"
#ifdef TERRAIN
    float z = h + a_ground_height;
#else
    float z = h;
#endif
    vec2 p = vec2(a_pos);
    gl_Position = projectTileFor3D(p, z);
#ifdef PROJECTION_GLOBE
    vec3 l = fe_light_at(p, props.light_position, props.globe_light_position);
#else
    vec3 l = props.light_position;
#endif
    v_l = fe_lighting_of(vec3(0.0, 0.0, 1.0), l, 1.0, b, h, o, props.light_intensity, props.vertical_gradient, props.light_color);
",
        pattern_vertex_tail!("p"),
        "}\n"
    ),
    fragment_const: PATTERN_FRAGMENT,
    fragment_es_const: PATTERN_FRAGMENT_ES,
    declarations: &GlslEsDeclarations::DEFAULT,
}

mln_gfx::glsl_es_pair! {
    FILL_EXTRUSION_PATTERN_INSTANCED, FILL_EXTRUSION_PATTERN_INSTANCED_ES,
    vertex_helpers: concat!(mln_gfx::glsl_pattern_pos!(), mln_gfx::glsl_fill_extrusion_vertex!()),
    vertex: concat!(
        pattern_vertex_outputs!(),
        "void main() {\n",
        fill_extrusion_base_height_opacity!(),
        r"
    if (mod(float(a_decimals_ed.x), 2.0) > 0.0) { gl_Position = vec4(0.0); return; }
    vec2 px = vec2(a_pos), at; vec3 nm;
    fe_wall_geom(vec2(a_outline_pos), vec2(a_next_outline_pos), uint(a_decimals_ed.x), uint(a_next_decimals_ed.x), px.x, at, nm);
    float ed = px.x == 0.0 ? float(a_next_decimals_ed.y) : float(a_decimals_ed.y), t = px.y;
#ifdef TERRAIN
    float el = a_ground_height, z = t > 0.0 ? h + el : b + el - (b > 0.0 ? 0.0 : 10.0);
#else
    float z = t > 0.0 ? h : b;
#endif
    gl_Position = projectTileFor3D(at, z);
#ifdef PROJECTION_GLOBE
    vec3 l = fe_light_at(at, props.light_position, props.globe_light_position);
#else
    vec3 l = props.light_position;
#endif
    v_l = fe_lighting_of(nm, l, t, b, h, o, props.light_intensity, props.vertical_gradient, props.light_color);
",
        pattern_vertex_tail!("vec2(ed, z * MLN_ELEM(drawableVector).height_factor)"),
        "}\n"
    ),
    fragment_const: PATTERN_FRAGMENT,
    fragment_es_const: PATTERN_FRAGMENT_ES,
    declarations: &GlslEsDeclarations::DEFAULT,
}
