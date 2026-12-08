//! The fills' WGSL, and the instanced and pulled fill outlines'.

use mln_gfx::shaders::source::WgslSource;

/// Shared varying struct for `FILL_OUTLINE`, `FILL_OUTLINE_INSTANCED`, and `FILL_OUTLINE_PULLED`.
const FILL_OUTLINE_V: &str = mln_gfx::shader_wgsl!(
    r"
struct V {
    @builtin(position) position: vec4f,
#ifndef HAS_UNIFORM_u_outline_color
    @location(0) c: vec4f,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(1) o: f32,
#endif
    @location(2) p: vec2f,
#ifdef TILE_CLIP
    @location(3) tc: vec4f,
#endif
};
"
);

/// Shared fragment stage for `FILL_OUTLINE`, `FILL_OUTLINE_INSTANCED`, and `FILL_OUTLINE_PULLED`.
const FILL_OUTLINE_FRAGMENT: &str = mln_gfx::shader_wgsl!(
    r"
@fragment
fn main(in: V) -> @location(0) vec4f {
#ifdef TILE_CLIP
    if (tile_clipped(in.tc)) { discard; }
#endif
#ifdef HAS_UNIFORM_u_outline_color
    let c = props.outline_color;
#else
    let c = in.c;
#endif
#ifdef HAS_UNIFORM_u_opacity
    let o = props.opacity;
#else
    let o = in.o;
#endif
    return c * ((1.0 - smoothstep(0.0, 1.0, length(in.p - in.position.xy))) * o);
}
"
);

/// Shared varying struct for `FILL_OUTLINE_PATTERN` and `FILL_OUTLINE_PATTERN_INSTANCED`.
const FILL_OUTLINE_PATTERN_V: &str = mln_gfx::shader_wgsl!(
    r"
struct V {
    @builtin(position) position: vec4f,
    @location(0) a: vec2f,
    @location(1) b: vec2f,
    @location(2) p: vec2f,
#ifndef HAS_UNIFORM_u_color
    @location(3) c: vec4f,
#endif
#ifndef HAS_UNIFORM_u_pattern_from
    @location(4) @interpolate(flat) pf: vec4f,
#endif
#ifndef HAS_UNIFORM_u_pattern_to
    @location(5) @interpolate(flat) pt: vec4f,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(6) o: f32,
#endif
#ifdef TILE_CLIP
    @location(7) tc: vec4f,
#endif
};
"
);

/// Shared fragment stage for `FILL_OUTLINE_PATTERN` and `FILL_OUTLINE_PATTERN_INSTANCED`.
const FILL_OUTLINE_PATTERN_FRAGMENT: &str = mln_gfx::shader_wgsl!(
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
#ifdef HAS_UNIFORM_u_opacity
    let o = props.opacity;
#else
    let o = in.o;
#endif
#ifdef HAS_UNIFORM_u_color
    let c = props.color;
#else
    let c = in.c;
#endif
    let al = 1.0 - smoothstep(0.0, 1.0, length(in.p - in.position.xy));
    let r = fill_pat_mix(a, b, props.fade, tp.sdf, c, o, al);
#ifdef TILE_CLIP
    if (tile_clipped(in.tc)) { discard; }
#endif
    return r;
}
"
);

macro_rules! fill_pat_unpack {
    () => {
        r"
#ifdef HAS_UNIFORM_u_pattern_from
    let pf = tp.pattern_from;
#else
    let pf = vec4f(in.pattern_from); o.pf = pf;
#endif
#ifdef HAS_UNIFORM_u_pattern_to
    let pt = tp.pattern_to;
#else
    let pt = vec4f(in.pattern_to); o.pt = pt;
#endif
#ifdef HAS_UNIFORM_u_pattern_pixel_ratio
    let ra = tp.pixel_ratio_from; let rb = tp.pixel_ratio_to;
#else
    let ra = in.pattern_pixel_ratio.x; let rb = ra;
#endif
    let da = (pf.zw - pf.xy) / ra; let db = (pt.zw - pt.xy) / rb;
"
    };
}

pub(crate) const FILL_OUTLINE_PATTERN: WgslSource = WgslSource {
    prelude: Some(FILL_OUTLINE_PATTERN_V),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let tp = tilePropsVector[i]; let pj = projectionVector[i];
",
        fill_pat_unpack!(),
        r"
#ifdef HAS_UNIFORM_u_arc
    let p = vec2f(in.pos);
#else
    let p = round_corner(vec2f(in.pos), in.arc, d.corner_distance);
#endif
    let cl = projectTileWithPoles(p, p, pj);
    o.position = cl;
#ifdef TILE_CLIP
    o.tc = tile_clip_rect(p, pj.translate);
#endif
    o.a = get_pattern_pos(d.pixel_coord_upper, d.pixel_coord_lower, props.from_scale * da, d.tile_ratio, p);
    o.b = get_pattern_pos(d.pixel_coord_upper, d.pixel_coord_lower, props.to_scale * db, d.tile_ratio, p);
    o.p = screen_pos(cl, paintParams.world_size);
#ifndef HAS_UNIFORM_u_color
    o.c = unpack_mix_color(in.color, d.color_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    o.o = unpack_mix_float(in.opacity, d.opacity_t);
#endif
    return o;
}
"
    )),
    fragment: Some(FILL_OUTLINE_PATTERN_FRAGMENT),
};

pub(crate) const FILL_OUTLINE: WgslSource = WgslSource {
    prelude: Some(FILL_OUTLINE_V),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
#ifdef HAS_UNIFORM_u_arc
    let p = vec2f(in.pos);
#else
    let p = round_corner(vec2f(in.pos), in.arc, d.corner_distance);
#endif
    let cl = projectTileWithPoles(p, p, pj);
    o.position = cl; o.p = screen_pos(cl, paintParams.world_size);
#ifdef TILE_CLIP
    o.tc = tile_clip_rect(p, pj.translate);
#endif
#ifndef HAS_UNIFORM_u_outline_color
    o.c = unpack_mix_color(in.outline_color, d.outline_color_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    o.o = unpack_mix_float(in.opacity, d.opacity_t);
#endif
    return o;
}
"
    )),
    fragment: Some(FILL_OUTLINE_FRAGMENT),
};

pub(crate) const FILL_PATTERN: WgslSource = WgslSource {
    prelude: Some(mln_gfx::shader_wgsl!(
        r"
struct V {
    @builtin(position) position: vec4f,
    @location(0) a: vec2f,
    @location(1) b: vec2f,
#ifndef HAS_UNIFORM_u_color
    @location(2) c: vec4f,
#endif
#ifndef HAS_UNIFORM_u_pattern_from
    @location(3) @interpolate(flat) pf: vec4f,
#endif
#ifndef HAS_UNIFORM_u_pattern_to
    @location(4) @interpolate(flat) pt: vec4f,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(5) o: f32,
#endif
#ifdef TILE_CLIP
    @location(6) tc: vec4f,
#endif
};
"
    )),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let tp = tilePropsVector[i]; let pj = projectionVector[i];
",
        fill_pat_unpack!(),
        r"
#ifdef HAS_UNIFORM_u_arc
    let p = vec2f(in.pos);
#else
    let p = round_corner(vec2f(in.pos), in.arc, d.corner_distance);
#endif
    o.position = projectTileWithPoles(p, p, pj);
#ifdef TILE_CLIP
    o.tc = tile_clip_rect(p, pj.translate);
#endif
    o.a = get_pattern_pos(d.pixel_coord_upper, d.pixel_coord_lower, props.from_scale * da, d.tile_ratio, p);
    o.b = get_pattern_pos(d.pixel_coord_upper, d.pixel_coord_lower, props.to_scale * db, d.tile_ratio, p);
#ifndef HAS_UNIFORM_u_color
    o.c = unpack_mix_color(in.color, d.color_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    o.o = unpack_mix_float(in.opacity, d.opacity_t);
#endif
    return o;
}
"
    )),
    fragment: Some(mln_gfx::shader_wgsl!(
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
#ifdef HAS_UNIFORM_u_opacity
    let o = props.opacity;
#else
    let o = in.o;
#endif
#ifdef HAS_UNIFORM_u_color
    let c = props.color;
#else
    let c = in.c;
#endif
    let r = fill_pat_mix(a, b, props.fade, tp.sdf, c, o, 1.0);
#ifdef TILE_CLIP
    if (tile_clipped(in.tc)) { discard; }
#endif
    return r;
}
"
    )),
};

pub(crate) const FILL: WgslSource = mln_gfx::wgsl_source! {
    prelude: Some(
        r"
struct V {
    @builtin(position) position: vec4f,
#ifndef HAS_UNIFORM_u_color
    @location(0) c: vec4f,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(1) o: f32,
#endif
#ifdef TILE_CLIP
    @location(2) tc: vec4f,
#endif
};
",
    ),
    vertex: Some(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
#ifdef HAS_UNIFORM_u_arc
    let p = vec2f(in.pos);
#else
    let p = round_corner(vec2f(in.pos), in.arc, d.corner_distance);
#endif
    o.position = projectTileWithPoles(p, p, pj);
#ifdef TILE_CLIP
    o.tc = tile_clip_rect(p, pj.translate);
#endif
#ifndef HAS_UNIFORM_u_color
    o.c = unpack_mix_color(in.color, d.color_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    o.o = unpack_mix_float(in.opacity, d.opacity_t);
#endif
    return o;
}
",
    ),
    fragment: Some(
        r"
@fragment
fn main(in: V) -> @location(0) vec4f {
#ifdef TILE_CLIP
    if (tile_clipped(in.tc)) { discard; }
#endif
#ifdef HAS_UNIFORM_u_color
    let c = props.color;
#else
    let c = in.c;
#endif
#ifdef HAS_UNIFORM_u_opacity
    let o = props.opacity;
#else
    let o = in.o;
#endif
    return c * o;
}
",
    ),
};

/// The instanced fill outlines.
pub(crate) const FILL_OUTLINE_INSTANCED: WgslSource = WgslSource {
    prelude: Some(FILL_OUTLINE_V),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
#ifdef HAS_UNIFORM_u_outline_pos_arc
    let s = vec2f(in.outline_pos);
#else
    let s = round_corner(vec2f(in.outline_pos), in.outline_pos_arc, d.corner_distance);
#endif
#ifdef HAS_UNIFORM_u_outline_end_arc
    let e = vec2f(in.outline_end);
#else
    let e = round_corner(vec2f(in.outline_end), in.outline_end_arc, d.corner_distance);
#endif
    let q = outline_corner(projectTileWithPoles(s, s, pj), projectTileWithPoles(e, e, pj), s, e, in.pos, paintParams.world_size, pj);
    o.position = q.position; o.p = q.pos;
#ifdef TILE_CLIP
    o.tc = q.tile_clip;
#endif
#ifndef HAS_UNIFORM_u_outline_color
    o.c = unpack_mix_color(in.outline_color, d.outline_color_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    o.o = unpack_mix_float(in.opacity, d.opacity_t);
#endif
    return o;
}
"
    )),
    fragment: Some(FILL_OUTLINE_FRAGMENT),
};

/// The pulled fill outlines.
pub(crate) const FILL_OUTLINE_PULLED: WgslSource = WgslSource {
    prelude: Some(FILL_OUTLINE_V),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
fn tp(w: u32) -> vec2f { return vec2f(vec2i(i32(w << 16u) >> 16u, i32(w) >> 16u)); }
@vertex
fn main(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
    let sg = ii + vi / 4u; let qc = vi % 4u;
    let s = tp(outlineVertices[sg]); let e = tp(outlineEnds[sg]);
    let q = outline_corner(projectTileWithPoles(s, s, pj), projectTileWithPoles(e, e, pj), s, e, vec2i(i32(qc >> 1u), i32(qc & 1u)), paintParams.world_size, pj);
    o.position = q.position; o.p = q.pos;
#ifdef TILE_CLIP
    o.tc = q.tile_clip;
#endif
    let pl = d.paint_layout; let pt = sg * (pl & 0xffu);
#ifndef HAS_UNIFORM_u_outline_color
    let ca = pt + ((pl >> 8u) & 0xffu);
    o.c = unpack_mix_color(vec4f(outlinePaint[ca], outlinePaint[ca + 1u], outlinePaint[ca + 2u], outlinePaint[ca + 3u]), d.outline_color_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    let oa = pt + ((pl >> 16u) & 0xffu);
    o.o = unpack_mix_float(vec2f(outlinePaint[oa], outlinePaint[oa + 1u]), d.opacity_t);
#endif
    return o;
}
"
    )),
    fragment: Some(FILL_OUTLINE_FRAGMENT),
};

/// The instanced fill outlines of a pattern.
pub(crate) const FILL_OUTLINE_PATTERN_INSTANCED: WgslSource = WgslSource {
    prelude: Some(FILL_OUTLINE_PATTERN_V),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let tp = tilePropsVector[i]; let pj = projectionVector[i];
",
        fill_pat_unpack!(),
        r"
#ifdef HAS_UNIFORM_u_outline_pos_arc
    let s = vec2f(in.outline_pos);
#else
    let s = round_corner(vec2f(in.outline_pos), in.outline_pos_arc, d.corner_distance);
#endif
#ifdef HAS_UNIFORM_u_outline_end_arc
    let e = vec2f(in.outline_end);
#else
    let e = round_corner(vec2f(in.outline_end), in.outline_end_arc, d.corner_distance);
#endif
    let q = outline_corner(projectTileWithPoles(s, s, pj), projectTileWithPoles(e, e, pj), s, e, in.pos, paintParams.world_size, pj);
    let p = mix(s, e, q.t);
    o.position = q.position; o.p = q.pos;
    o.a = get_pattern_pos(d.pixel_coord_upper, d.pixel_coord_lower, props.from_scale * da, d.tile_ratio, p);
    o.b = get_pattern_pos(d.pixel_coord_upper, d.pixel_coord_lower, props.to_scale * db, d.tile_ratio, p);
#ifdef TILE_CLIP
    o.tc = q.tile_clip;
#endif
#ifndef HAS_UNIFORM_u_color
    o.c = unpack_mix_color(in.color, d.color_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    o.o = unpack_mix_float(in.opacity, d.opacity_t);
#endif
    return o;
}
"
    )),
    fragment: Some(FILL_OUTLINE_PATTERN_FRAGMENT),
};
