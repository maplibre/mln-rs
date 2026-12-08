//! The fill extrusions' WGSL: the roofs, and the instanced and pulled walls.

use mln_gfx::shaders::source::WgslSource;

/// Shared varying struct and helper for plain roofs and walls.
const PLAIN_PRELUDE: &str = mln_gfx::shader_wgsl!(
    r"
struct V {
    @builtin(position) @invariant position: vec4f,
    @location(0) c: vec4f,
#ifdef ELEVATION_COLOR
    @location(1) e: f32,
    @location(2) @interpolate(flat) r: vec3f,
    @location(3) l: vec3f,
#endif
};
fn sc(o: ptr<function, V>, c: vec4f, n: vec3f, lp: vec3f, t: f32, b: f32, h: f32, op: f32, el: f32, ct: f32) {
    let l = fe_light_of(n, lp, t, b, h, props.light_intensity, props.vertical_gradient);
#ifdef ELEVATION_COLOR
    (*o).c = vec4f(0.0); (*o).e = el; (*o).r = vec3f(c.xy, ct); (*o).l = vec3f(l, op);
#else
    (*o).c = fe_shade(c, l, op, props.light_intensity, props.light_color);
#endif
}
"
);

/// The plain roofs' and walls' fragment stage.
const FILL_EXTRUSION_FRAGMENT: &str = mln_gfx::shader_wgsl!(
    r"
#ifdef ELEVATION_COLOR
fn et(i: u32) -> vec4f {
    let w = textureDimensions(elevation_colors).x;
    return textureLoad(elevation_colors, vec2u(i % w, i / w), 0);
}
fn es(h: vec4f, n: vec4f, f: f32) -> vec4f {
    if (h.a < 1.0) { return select(h, n, f >= h.a * (255.0 / 254.0)); }
    return mix(h, n, f);
}
fn ec(el: f32, r: vec3f) -> vec4f {
    let la = r.y - 1.0; let st = clamp(el * 4.0, 0.0, la); let bl = floor(st); let f = st - bl;
    let s = u32(r.x); let i = s + 2u * u32(bl); let j = s + 2u * u32(min(bl + 1.0, la));
    return mix(es(et(i), et(j), f), es(et(i + 1u), et(j + 1u), f), r.z);
}
#endif
@fragment
fn main(in: V) -> @location(0) vec4f {
#ifdef ELEVATION_COLOR
    return fe_shade(ec(in.e, in.r), in.l.xy, in.l.z, props.light_intensity, props.light_color);
#else
    return in.c;
#endif
}
"
);

/// Shared varying struct and pattern helper for pattern roofs and walls.
const PATTERN_PRELUDE: &str = mln_gfx::shader_wgsl!(
    r"
struct V {
    @builtin(position) @invariant position: vec4f,
    @location(0) l: vec4f,
    @location(1) a: vec2f,
    @location(2) b: vec2f,
#ifndef HAS_UNIFORM_u_pattern_from
    @location(3) @interpolate(flat) pf: vec4f,
#endif
#ifndef HAS_UNIFORM_u_pattern_to
    @location(4) @interpolate(flat) pt: vec4f,
#endif
};
fn sp(o: ptr<function, V>, d: FillExtrusionDrawableUBO, pf: vec4f, pt: vec4f, pr: vec2f, pp: vec2f) {
#ifndef HAS_UNIFORM_u_pattern_from
    (*o).pf = pf;
#endif
#ifndef HAS_UNIFORM_u_pattern_to
    (*o).pt = pt;
#endif
    (*o).a = get_pattern_pos(d.pixel_coord_upper, d.pixel_coord_lower, props.from_scale * (pf.zw - pf.xy) / pr.x, d.tile_ratio, pp);
    (*o).b = get_pattern_pos(d.pixel_coord_upper, d.pixel_coord_lower, props.to_scale * (pt.zw - pt.xy) / pr.y, d.tile_ratio, pp);
}
"
);

/// The pattern roofs' and walls' fragment stage.
const FILL_EXTRUSION_PATTERN_FRAGMENT: &str = mln_gfx::shader_wgsl!(
    r"
@fragment
fn main(in: V) -> @location(0) vec4f {
    let tp = tilePropsVector[globalIndex.value];
#ifdef HAS_UNIFORM_u_pattern_from
    let pf = tp.pattern_from;
#else
    let pf = in.pf;
#endif
#ifdef HAS_UNIFORM_u_pattern_to
    let pt = tp.pattern_to;
#else
    let pt = in.pt;
#endif
    var a = vec4f(0.0); var b = vec4f(0.0);
    if (props.fade < 1.0) { a = textureSample(image, image_sampler, pat_uv(in.a, pf, tp.texsize)); }
    if (props.fade > 0.0) { b = textureSample(image, image_sampler, pat_uv(in.b, pt, tp.texsize)); }
    return mix(a, b, props.fade) * in.l;
}
"
);

macro_rules! base_height_opacity_stand {
    () => {
        r"
#ifndef HAS_UNIFORM_u_base
    let b = max(unpack_mix_float(in.base, d.base_t), 0.0);
#else
    let b = max(props.base, 0.0);
#endif
#ifndef HAS_UNIFORM_u_height
    let h = max(unpack_mix_float(in.height, d.height_t), 0.0);
#else
    let h = max(props.height, 0.0);
#endif
#ifndef HAS_UNIFORM_u_opacity
    let op = clamp(unpack_mix_float(in.opacity, d.opacity_t), 0.0, 1.0) * props.opacity;
    if (op <= 0.0) { return o; }
#else
    let op = props.opacity;
#endif
#ifdef TERRAIN
    let el = in.ground_height;
    let bz = b + el - select(10.0, 0.0, b > 0.0);
    let hz = h + el;
#else
    let el = 0.0; let bz = b; let hz = h;
#endif
"
    };
}

macro_rules! light_pos {
    ($at:expr) => {
        concat!(
            "#ifdef PROJECTION_GLOBE\nlet lp = fe_light_at(",
            $at,
            ", props.light_position, props.globe_light_position, pj);\n#else\nlet lp = props.light_position;\n#endif\n"
        )
    };
}

macro_rules! patterns {
    () => {
        r"
    let tp = tilePropsVector[globalIndex.value];
#ifdef HAS_UNIFORM_u_pattern_from
    let pf = tp.pattern_from;
#else
    let pf = vec4f(in.pattern_from);
#endif
#ifdef HAS_UNIFORM_u_pattern_to
    let pt = tp.pattern_to;
#else
    let pt = vec4f(in.pattern_to);
#endif
#ifdef HAS_UNIFORM_u_pattern_pixel_ratio
    let pr = vec2f(tp.pixel_ratio_from, tp.pixel_ratio_to);
#else
    let pr = vec2f(in.pattern_pixel_ratio.x);
#endif
"
    };
}

macro_rules! wall {
    () => {
        r"
    if (glMod(f32(in.decimals_ed.x), 2.0) > 0.0) { return o; }
    let w = fe_wall(vec2f(in.outline_pos), vec2f(in.next_outline_pos), in.decimals_ed.x, in.next_decimals_ed.x, in.pos.x);
    let t = f32(in.pos.y); let z = select(bz, hz, t > 0.0);
    o.position = projectTileFor3D(w.at, z, pj);
"
    };
}

macro_rules! plain_color {
    () => {
        r"
#ifdef ELEVATION_COLOR
    let c = in.color;
#else
#ifndef HAS_UNIFORM_u_color
    let c = unpack_mix_color(in.color, d.color_t);
#else
    let c = props.color;
#endif
#endif
"
    };
}

/// The fill extrusion roofs.
pub(crate) const FILL_EXTRUSION: WgslSource = WgslSource {
    prelude: Some(PLAIN_PRELUDE),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
",
        base_height_opacity_stand!(),
        "let p = vec2f(in.pos); o.position = projectTileFor3D(p, hz, pj);\n",
        plain_color!(),
        light_pos!("p"),
        "sc(&o, c, vec3f(0.0, 0.0, 1.0), lp, 1.0, b, h, op, h, d.color_t); return o; }\n"
    )),
    fragment: Some(FILL_EXTRUSION_FRAGMENT),
};

/// The instanced fill extrusion walls.
pub(crate) const FILL_EXTRUSION_INSTANCED: WgslSource = WgslSource {
    prelude: Some(PLAIN_PRELUDE),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
",
        base_height_opacity_stand!(),
        wall!(),
        plain_color!(),
        light_pos!("w.at"),
        "sc(&o, c, w.n, lp, t, b, h, op, z - el, d.color_t); return o; }\n"
    )),
    fragment: Some(FILL_EXTRUSION_FRAGMENT),
};

/// The pulled fill extrusion walls.
pub(crate) const FILL_EXTRUSION_PULLED: WgslSource = WgslSource {
    prelude: Some(PLAIN_PRELUDE),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
struct VertexInput {
    pos: vec2i, outline_pos: vec2i, decimals_ed: vec2u, next_outline_pos: vec2i, next_decimals_ed: vec2u,
#ifndef HAS_UNIFORM_u_color
    color: vec4f,
#endif
#ifndef HAS_UNIFORM_u_base
    base: vec2f,
#endif
#ifndef HAS_UNIFORM_u_height
    height: vec2f,
#endif
#ifndef HAS_UNIFORM_u_opacity
    opacity: vec2f,
#endif
#ifdef TERRAIN
    ground_height: f32,
#endif
};
@vertex
fn main(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
    let wl = ii + vi / 4u; let cn = vi % 4u; let vx = 2u * wl;
    let p0 = wallVertices[vx]; let d0 = wallVertices[vx + 1u]; let p1 = wallVertices[vx + 2u]; let d1 = wallVertices[vx + 3u];
    var in: VertexInput;
    in.pos = vec2i(i32(cn < 2u), i32(cn & 1u));
    in.outline_pos = vec2i(i32(p0 << 16u) >> 16u, i32(p0) >> 16u);
    in.decimals_ed = vec2u(d0 & 0xffffu, d0 >> 16u);
    in.next_outline_pos = vec2i(i32(p1 << 16u) >> 16u, i32(p1) >> 16u);
    in.next_decimals_ed = vec2u(d1 & 0xffffu, d1 >> 16u);
#ifdef TERRAIN
    in.ground_height = wallHeights[wl];
#endif
    let pl = d.paint_layout; let pt = wl * (pl & 0x3fu);
#ifndef HAS_UNIFORM_u_base
    let ba = pt + ((pl >> 6u) & 0x3fu); in.base = vec2f(wallPaint[ba], wallPaint[ba + 1u]);
#endif
#ifndef HAS_UNIFORM_u_height
    let ha = pt + ((pl >> 12u) & 0x3fu); in.height = vec2f(wallPaint[ha], wallPaint[ha + 1u]);
#endif
#ifndef HAS_UNIFORM_u_color
    let ca = pt + ((pl >> 18u) & 0x3fu); in.color = vec4f(wallPaint[ca], wallPaint[ca + 1u], wallPaint[ca + 2u], wallPaint[ca + 3u]);
#endif
#ifndef HAS_UNIFORM_u_opacity
    let oa = pt + ((pl >> 24u) & 0x3fu); in.opacity = vec2f(wallPaint[oa], wallPaint[oa + 1u]);
#endif
",
        base_height_opacity_stand!(),
        wall!(),
        plain_color!(),
        light_pos!("w.at"),
        "sc(&o, c, w.n, lp, t, b, h, op, z - el, d.color_t); return o; }\n"
    )),
    fragment: Some(FILL_EXTRUSION_FRAGMENT),
};

/// The fill extrusion pattern roofs.
pub(crate) const FILL_EXTRUSION_PATTERN: WgslSource = WgslSource {
    prelude: Some(PATTERN_PRELUDE),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
",
        base_height_opacity_stand!(),
        patterns!(),
        "let p = vec2f(in.pos); o.position = projectTileFor3D(p, hz, pj);\n",
        light_pos!("p"),
        "o.l = fe_lighting_of(vec3f(0.0, 0.0, 1.0), lp, 1.0, b, h, op, props.light_intensity, props.vertical_gradient, props.light_color); sp(&o, d, pf, pt, pr, p); return o; }\n"
    )),
    fragment: Some(FILL_EXTRUSION_PATTERN_FRAGMENT),
};

/// The instanced fill extrusion pattern walls.
pub(crate) const FILL_EXTRUSION_PATTERN_INSTANCED: WgslSource = WgslSource {
    prelude: Some(PATTERN_PRELUDE),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
",
        base_height_opacity_stand!(),
        patterns!(),
        wall!(),
        light_pos!("w.at"),
        r"
    let ed = f32(select(in.decimals_ed.y, in.next_decimals_ed.y, in.pos.x == 0));
    o.l = fe_lighting_of(w.n, lp, t, b, h, op, props.light_intensity, props.vertical_gradient, props.light_color);
    sp(&o, d, pf, pt, pr, vec2f(ed, z * d.height_factor));
    return o;
}
"
    )),
    fragment: Some(FILL_EXTRUSION_PATTERN_FRAGMENT),
};
