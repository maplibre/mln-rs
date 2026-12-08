//! The WGSL of the lines' programs.

use mln_gfx::shaders::source::WgslSource;

macro_rules! line_vertex_common {
    () => {
        r"
#ifndef HAS_UNIFORM_u_blur
    o.b = unpack_mix_float(in.blur, d.blur_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    o.o = unpack_mix_float(in.opacity, d.opacity_t);
#endif
#ifdef HAS_UNIFORM_u_gapwidth
    let gw = props.gapwidth * 0.5;
#else
    let gw = unpack_mix_float(in.gapwidth, d.gapwidth_t) * 0.5;
#endif
#ifdef HAS_UNIFORM_u_offset
    let os = -props.offset;
#else
    let os = -unpack_mix_float(in.offset, d.offset_t);
#endif
#ifdef HAS_UNIFORM_u_width
    let wi = props.width;
#else
    let wi = unpack_mix_float(in.width, d.width_t);
#endif
    let g = line_geom(in.pos_normal, in.data, in.offset_normal, gw, os, wi, d.ratio, DEVICE_PIXEL_RATIO, d.matrix, paintParams.units_to_pixels, projectionVector[globalIndex.value]);
    o.position = g.position; o.w = g.width2; o.n = g.normal; o.g = g.gamma_scale;
#ifdef PROJECTION_GLOBE
    o.x = g.tile_x;
#else
#ifdef TILE_CLIP
    o.tc = g.tile_clip;
#endif
#endif
"
    };
}

macro_rules! line_sdf_tex_coords {
    () => {
        r"
    var sa = d.patternscale_a; var sb = d.patternscale_b; var ya = d.tex_y_a; var yb = d.tex_y_b;
#ifndef HAS_UNIFORM_u_dasharray
    sa = vec2f(d.patternscale_a.x / in.dasharray.z, -in.dasharray.y * 0.5 / d.atlas_height);
    sb = vec2f(d.patternscale_b.x / in.dasharray.z, sa.y);
    ya = (in.dasharray.x + 0.5) / d.atlas_height; yb = ya;
    o.dw = in.dasharray.z;
#endif
    o.ta = vec2f(g.linesofar * sa.x / fw, g.normal.y * sa.y + ya);
    o.tb = vec2f(g.linesofar * sb.x / fw, g.normal.y * sb.y + yb);
"
    };
}

macro_rules! line_frag_clip {
    () => {
        r"
#ifndef PROJECTION_GLOBE
#ifdef TILE_CLIP
    if (tile_clipped(in.tc)) { discard; }
#endif
#endif
"
    };
}

pub(crate) const LINE_GRADIENT_SDF: WgslSource = WgslSource {
    prelude: Some(mln_gfx::shader_wgsl!(
        r"
override DEVICE_PIXEL_RATIO: f32 = 1.0;
struct V {
    @builtin(position) position: vec4f,
    @location(0) w: vec2f,
    @location(1) n: vec2f,
    @location(2) g: f32,
    @location(3) ta: vec2f,
    @location(4) tb: vec2f,
#ifndef HAS_UNIFORM_u_blur
    @location(5) b: f32,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(6) o: f32,
#endif
#ifndef HAS_UNIFORM_u_floorwidth
    @location(7) fw: f32,
#endif
    @location(8) uv: vec2f,
#ifdef PROJECTION_GLOBE
    @location(9) x: f32,
#else
#ifdef TILE_CLIP
    @location(9) tc: vec4f,
#endif
#endif
#ifndef HAS_UNIFORM_u_dasharray
    @location(10) @interpolate(flat) dw: f32,
#endif
};
"
    )),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let d = drawableVector[globalIndex.value];
#ifdef HAS_UNIFORM_u_floorwidth
    let fw = props.floorwidth;
#else
    let fw = unpack_mix_float(in.floorwidth, d.floorwidth_t);
    o.fw = fw;
#endif
",
        line_vertex_common!(),
        line_sdf_tex_coords!(),
        "o.uv = vec2f(in.progress.x, (in.progress.y + 0.5) / d.ramp_height); return o; }\n"
    )),
    fragment: Some(mln_gfx::shader_wgsl!(
        r"
@fragment
fn main(in: V) -> @location(0) vec4f {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(in.x)) { discard; }
#endif
    let tp = tilePropsVector[globalIndex.value];
#ifdef HAS_UNIFORM_u_blur
    let b = props.blur;
#else
    let b = in.b;
#endif
#ifdef HAS_UNIFORM_u_opacity
    let o = props.opacity;
#else
    let o = in.o;
#endif
#ifdef HAS_UNIFORM_u_floorwidth
    let fw = props.floorwidth;
#else
    let fw = in.fw;
#endif
    var sg = tp.sdfgamma;
#ifndef HAS_UNIFORM_u_dasharray
    sg = sg / in.dw;
#endif
    let a = line_sdf_a(in.n, in.w, in.g, b, DEVICE_PIXEL_RATIO, textureSample(image_dash, image_dash_sampler, in.ta).r, textureSample(image_dash, image_dash_sampler, in.tb).r, tp.mix, sg, fw);
    let c = textureSample(image, image_sampler, in.uv);
",
        line_frag_clip!(),
        "return c * (a * o); }\n"
    )),
};

pub(crate) const LINE_GRADIENT: WgslSource = WgslSource {
    prelude: Some(mln_gfx::shader_wgsl!(
        r"
override DEVICE_PIXEL_RATIO: f32 = 1.0;
struct V {
    @builtin(position) position: vec4f,
    @location(0) w: vec2f,
    @location(1) n: vec2f,
    @location(2) g: f32,
    @location(3) uv: vec2f,
#ifndef HAS_UNIFORM_u_blur
    @location(4) b: f32,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(5) o: f32,
#endif
#ifdef PROJECTION_GLOBE
    @location(6) x: f32,
#else
#ifdef TILE_CLIP
    @location(6) tc: vec4f,
#endif
#endif
};
"
    )),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let d = drawableVector[globalIndex.value];
",
        line_vertex_common!(),
        "o.uv = vec2f(in.progress.x, (in.progress.y + 0.5) / d.ramp_height); return o; }\n"
    )),
    fragment: Some(mln_gfx::shader_wgsl!(
        r"
@fragment
fn main(in: V) -> @location(0) vec4f {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(in.x)) { discard; }
#endif
#ifdef HAS_UNIFORM_u_blur
    let b = props.blur;
#else
    let b = in.b;
#endif
#ifdef HAS_UNIFORM_u_opacity
    let o = props.opacity;
#else
    let o = in.o;
#endif
    let a = line_alpha(in.n, in.w, in.g, b, DEVICE_PIXEL_RATIO);
    let c = textureSample(image, image_sampler, in.uv);
",
        line_frag_clip!(),
        "return c * (a * o); }\n"
    )),
};

pub(crate) const LINE_PATTERN: WgslSource = WgslSource {
    prelude: Some(mln_gfx::shader_wgsl!(
        r"
override DEVICE_PIXEL_RATIO: f32 = 1.0;
struct V {
    @builtin(position) position: vec4f,
    @location(0) w: vec2f,
    @location(1) n: vec2f,
    @location(2) g: f32,
    @location(3) ls: f32,
#ifndef HAS_UNIFORM_u_blur
    @location(4) b: f32,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(5) o: f32,
#endif
#ifndef HAS_UNIFORM_u_pattern_from
    @location(6) @interpolate(flat) pf: vec4f,
#endif
#ifndef HAS_UNIFORM_u_pattern_to
    @location(7) @interpolate(flat) pt: vec4f,
#endif
#ifndef HAS_UNIFORM_u_width
    @location(8) fw: f32,
#endif
#ifdef PROJECTION_GLOBE
    @location(9) x: f32,
#else
#ifdef TILE_CLIP
    @location(9) tc: vec4f,
#endif
#endif
};
"
    )),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let d = drawableVector[globalIndex.value];
#ifndef HAS_UNIFORM_u_width
    o.fw = unpack_mix_float(in.width, d.floorwidth_t);
#endif
#ifndef HAS_UNIFORM_u_pattern_from
    o.pf = vec4f(in.pattern_from);
#endif
#ifndef HAS_UNIFORM_u_pattern_to
    o.pt = vec4f(in.pattern_to);
#endif
",
        line_vertex_common!(),
        "o.ls = g.linesofar; return o; }\n"
    )),
    fragment: Some(mln_gfx::shader_wgsl!(
        r"
@fragment
fn main(in: V) -> @location(0) vec4f {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(in.x)) { discard; }
#endif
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
#ifdef HAS_UNIFORM_u_blur
    let b = props.blur;
#else
    let b = in.b;
#endif
#ifdef HAS_UNIFORM_u_opacity
    let o = props.opacity;
#else
    let o = in.o;
#endif
#ifdef HAS_UNIFORM_u_width
    let fw = max(props.floorwidth, 1e-6);
#else
    let fw = max(in.fw, 1e-6);
#endif
    let a = line_alpha(in.n, in.w, in.g, b, DEVICE_PIXEL_RATIO);
    let y = 0.5 * in.n.y + 0.5; let ts = 1.0 / tp.texsize; let sc = tp.scale;
    var ca = vec4f(0.0); var cb = vec4f(0.0);
    if (tp.fade < 1.0) { ca = textureSample(image, image_sampler, line_pat_uv(in.ls, pf, y, sc.x, sc.y, sc.z, fw, ts)); }
    if (tp.fade > 0.0) { cb = textureSample(image, image_sampler, line_pat_uv(in.ls, pt, y, sc.x, sc.y, sc.w, fw, ts)); }
    let c = mix(ca, cb, tp.fade);
",
        line_frag_clip!(),
        "return c * (a * o); }\n"
    )),
};

pub(crate) const LINE_SDF: WgslSource = WgslSource {
    prelude: Some(mln_gfx::shader_wgsl!(
        r"
override DEVICE_PIXEL_RATIO: f32 = 1.0;
struct V {
    @builtin(position) position: vec4f,
    @location(0) w: vec2f,
    @location(1) n: vec2f,
    @location(2) g: f32,
    @location(3) ta: vec2f,
    @location(4) tb: vec2f,
#ifndef HAS_UNIFORM_u_color
    @location(5) c: vec4f,
#endif
#ifndef HAS_UNIFORM_u_blur
    @location(6) b: f32,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(7) o: f32,
#endif
#ifndef HAS_UNIFORM_u_floorwidth
    @location(8) fw: f32,
#endif
#ifdef PROJECTION_GLOBE
    @location(9) x: f32,
#else
#ifdef TILE_CLIP
    @location(9) tc: vec4f,
#endif
#endif
#ifndef HAS_UNIFORM_u_dasharray
    @location(10) @interpolate(flat) dw: f32,
#endif
};
"
    )),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let d = drawableVector[globalIndex.value];
#ifndef HAS_UNIFORM_u_color
    o.c = unpack_mix_color(in.color, d.color_t);
#endif
#ifdef HAS_UNIFORM_u_floorwidth
    let fw = props.floorwidth;
#else
    let fw = unpack_mix_float(in.floorwidth, d.floorwidth_t);
    o.fw = fw;
#endif
",
        line_vertex_common!(),
        line_sdf_tex_coords!(),
        "return o; }\n"
    )),
    fragment: Some(mln_gfx::shader_wgsl!(
        r"
@fragment
fn main(in: V) -> @location(0) vec4f {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(in.x)) { discard; }
#endif
    let tp = tilePropsVector[globalIndex.value];
#ifdef HAS_UNIFORM_u_color
    let c = props.color;
#else
    let c = in.c;
#endif
#ifdef HAS_UNIFORM_u_blur
    let b = props.blur;
#else
    let b = in.b;
#endif
#ifdef HAS_UNIFORM_u_opacity
    let o = props.opacity;
#else
    let o = in.o;
#endif
#ifdef HAS_UNIFORM_u_floorwidth
    let fw = props.floorwidth;
#else
    let fw = in.fw;
#endif
    var sg = tp.sdfgamma;
#ifndef HAS_UNIFORM_u_dasharray
    sg = sg / in.dw;
#endif
    let a = line_sdf_a(in.n, in.w, in.g, b, DEVICE_PIXEL_RATIO, textureSample(image, image_sampler, in.ta).r, textureSample(image, image_sampler, in.tb).r, tp.mix, sg, fw);
",
        line_frag_clip!(),
        "return c * (a * o); }\n"
    )),
};

pub(crate) const LINE: WgslSource = WgslSource {
    prelude: Some(mln_gfx::shader_wgsl!(
        r"
override DEVICE_PIXEL_RATIO: f32 = 1.0;
struct V {
    @builtin(position) position: vec4f,
    @location(0) w: vec2f,
    @location(1) n: vec2f,
    @location(2) g: f32,
#ifndef HAS_UNIFORM_u_color
    @location(3) c: vec4f,
#endif
#ifndef HAS_UNIFORM_u_blur
    @location(4) b: f32,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(5) o: f32,
#endif
#ifdef PROJECTION_GLOBE
    @location(6) x: f32,
#else
#ifdef TILE_CLIP
    @location(6) tc: vec4f,
#endif
#endif
};
"
    )),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let d = drawableVector[globalIndex.value];
#ifndef HAS_UNIFORM_u_color
    o.c = unpack_mix_color(in.color, d.color_t);
#endif
",
        line_vertex_common!(),
        "return o; }\n"
    )),
    fragment: Some(mln_gfx::shader_wgsl!(
        r"
@fragment
fn main(in: V) -> @location(0) vec4f {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(in.x)) { discard; }
#endif
",
        line_frag_clip!(),
        r"
#ifdef HAS_UNIFORM_u_color
    let c = props.color;
#else
    let c = in.c;
#endif
#ifdef HAS_UNIFORM_u_blur
    let b = props.blur;
#else
    let b = in.b;
#endif
#ifdef HAS_UNIFORM_u_opacity
    let o = props.opacity;
#else
    let o = in.o;
#endif
    return c * (line_alpha(in.n, in.w, in.g, b, DEVICE_PIXEL_RATIO) * o);
}
"
    )),
};
