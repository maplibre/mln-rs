//! The WGSL of the symbols' programs.

use mln_gfx::shaders::source::WgslSource;

/// Helpers shared by `SYMBOL_ICON`, `SYMBOL_SDF`, and `SYMBOL_TEXT_AND_ICON`.
///
/// `md` in `sy_g`: `0u` = icon, `1u` = SDF, `2u` = text+icon.
const SYMBOL_PRELUDE: &str = mln_gfx::shader_wgsl!(
    r"
struct SG {
    position: vec4f,
    t: vec2f,
    to: vec2f,
    fs: f32,
    gs: f32,
    ic: f32,
    cu: bool,
};
fn sy_f(pxy: vec2f, ho: f32, fo: f32, d: SymbolDrawableUBO, pj: ProjectionUBO) -> f32 {
#ifdef TERRAIN
    let gv = ground_visibility_tex(ground_depth, projectTileWithElevation(pxy + d.translation, ho, pj), paintParams.world_size.y / paintParams.pixel_ratio);
#else
    let gv = 1.0;
#endif
    let r = unpack_opacity(fo);
    return max(0.0, min(gv, r.x + select(-paintParams.symbol_fade_change, paintParams.symbol_fade_change, r.y > 0.5)));
}
fn sy_g(po: vec4i, da: vec4u, px: vec2f, ms: vec2f, pp: vec4f, to: vec2u, ho: f32, d: SymbolDrawableUBO, pj: ProjectionUBO, md: u32) -> SG {
    var g: SG;
    let ap = vec2f(po.xy); let ao = vec2f(po.zw); let at = vec2f(da.xy); let sz = vec2f(da.zw);
    let sm = floor(sz.x * 0.5); let is_sdf = sz.x - 2.0 * sm; let sa = -pp.z;
    let zc = d.is_size_zoom_constant != 0; let fc = d.is_size_feature_constant != 0;
    var s: f32;
    if (!zc && !fc) { s = mix(sm, sz.y, d.size_t) / 128.0; }
    else if (zc && !fc) { s = sm / 128.0; }
    else { s = d.size; }
    let pw = d.pitch_with_map != 0;
    let tp = ap + d.translation;
    let pt = projectTileWithElevation(tp, ho, pj);
    if (!pw) {
#ifdef PROJECTION_GLOBE
        let ph = ho <= 0.0 && pt.z > pt.w;
#else
        let ph = paintParams.shows_horizon != 0 && pt.z > pt.w;
#endif
        if (pt.w <= 0.0 || ph) { g.position = vec4f(-2.0, -2.0, -2.0, 1.0); g.cu = true; return g; }
    }
    let dr = select(paintParams.camera_to_center_distance / pt.w, pt.w / paintParams.camera_to_center_distance, pw);
    if (d.is_offset == 0) { s *= clamp(0.5 + 0.5 * dr, 0.0, 4.0); }
    let fs = select(s, s / 24.0, md == 2u || d.is_text_prop != 0);
    g.fs = fs;
    var sr = 0.0;
    if (d.rotate_symbol != 0) {
        let op = projectTileWithElevation(tp + vec2f(1.0, 0.0), ho, pj);
        let a = pt.xy / pt.w; let b = op.xy / op.w;
        sr = atan2((b.y - a.y) / paintParams.aspect_ratio, b.x - a.x);
    }
    let sn = sin(sa + sr); let cs = cos(sa + sr);
    let rm = mat2x2f(cs, -sn, sn, cs);
    var q: vec4f;
    if (d.is_along_line != 0 || d.is_variable_anchor != 0) { q = vec4f(pp.xy, select(ho, pp.w, d.is_along_line != 0), 1.0); }
    else if (pw) { q = d.label_plane_matrix * vec4f(pp.xy + d.translation, ho, 1.0); }
    else { q = d.label_plane_matrix * projectTileWithElevation(pp.xy + d.translation, ho, pj); }
    let z = select(0.0, q.z / q.w, pw);
    var ps = 1.0;
#ifdef PROJECTION_GLOBE
    if (pw && (md != 2u || d.is_along_line == 0)) {
        let ay = (d.coord_matrix * vec4f(q.xy / q.w, z, 1.0)).y;
        ps = mix(ps, 1.0 / circumferenceRatioAtTileY(ay, pj) * d.pitched_scale, pj.projection_transition);
    }
#endif
    var pr: vec2f;
    if (md == 0u) { pr = ao * max(ms, vec2f(fs)) / 32.0 + px / 16.0; }
    else if (md == 1u) { pr = ao / 32.0 * fs + px; }
    else { pr = ao / 32.0 * fs; }
    var cp = d.coord_matrix * vec4f(q.xy / q.w + rm * pr * ps, z, 1.0);
    if (pw) { cp = projectTileWithElevation(cp.xy, cp.z, pj); }
    g.gs = cp.w;
    g.position = applyLayerDepth(cp, pj);
    let ic = select(0.0, select(1.0, 0.0, is_sdf == 1.0), md == 2u);
    g.ic = ic;
    let tf = vec2f(to);
    if (md == 2u) {
        let it = 1.0 / select(d.texsize, d.texsize_icon, ic != 0.0);
        g.t = (at - tf) * it;
        g.to = tf * it;
    } else {
        g.t = (at - tf) / d.texsize;
        g.to = tf / d.texsize;
    }
    g.cu = false;
    return g;
}
"
);

macro_rules! symbol_sdf_tail {
    () => {
        r"
#ifdef HAS_UNIFORM_u_opacity
    o.fo = fo;
#else
    o.fo = fo * op;
#endif
#ifndef HAS_UNIFORM_u_halo_width
    let hw = unpack_mix_float(in.halo_width, d.halo_width_t);
#else
    let hw = select(props.icon_halo_width, props.text_halo_width, d.is_text_prop != 0);
#endif
#ifndef HAS_UNIFORM_u_halo_blur
    let hb = unpack_mix_float(in.halo_blur, d.halo_blur_t);
#else
    let hb = select(props.icon_halo_blur, props.text_halo_blur, d.is_text_prop != 0);
#endif
    o.ih = select(0u, 1u, d.draws_halo != 0 && ii == 0u);
    o.gs = (select(0.0, hb * 1.19 / 8.0, o.ih != 0u) + 0.105 / paintParams.pixel_ratio) / (g.fs * d.gamma_scale) * g.gs;
    o.he = (6.0 - hw / g.fs) / 8.0;
#ifndef HAS_UNIFORM_u_fill_color
    o.fc = unpack_mix_color(in.fill_color, d.fill_color_t);
#endif
#ifndef HAS_UNIFORM_u_halo_color
    o.hc = unpack_mix_color(in.halo_color, d.halo_color_t);
#endif
"
    };
}

macro_rules! symbol_sdf_frag_unpack {
    () => {
        r"
    let d = drawableVector[globalIndex.value];
    let tx = d.is_text_prop != 0;
#ifndef HAS_UNIFORM_u_fill_color
    let fc = in.fc;
#else
    let fc = select(props.icon_fill_color, props.text_fill_color, tx);
#endif
#ifndef HAS_UNIFORM_u_halo_color
    let hc = in.hc;
#else
    let hc = select(props.icon_halo_color, props.text_halo_color, tx);
#endif
#ifndef HAS_UNIFORM_u_opacity
    let op = in.fo;
#else
    let op = select(props.icon_opacity, props.text_opacity, tx) * in.fo;
#endif
"
    };
}

pub(crate) const SYMBOL_ICON: WgslSource = WgslSource {
    prelude: Some(SYMBOL_PRELUDE),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
struct V {
    @builtin(position) position: vec4f,
    @location(0) t: vec2f,
    @location(1) fo: f32,
#ifndef HAS_UNIFORM_u_opacity
    @location(2) op: f32,
#endif
    @location(3) @interpolate(flat) to: vec2f,
};
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
    let fo = sy_f(vec2f(in.pos_offset.xy), in.height_offset, in.fade_opacity, d, pj);
#ifdef HAS_UNIFORM_u_opacity
    let vi = fo;
#else
    let vi = unpack_mix_float(in.opacity, d.opacity_t) * fo;
#endif
    if (vi == 0.0) { o.position = vec4f(-2.0, -2.0, -2.0, 1.0); return o; }
    let g = sy_g(in.pos_offset, in.data, vec2f(in.pixeloffset.xy), vec2f(in.pixeloffset.zw) / 256.0, in.projected_pos, in.tex_origin, in.height_offset, d, pj, 0u);
    o.position = g.position; if (g.cu) { return o; }
    o.t = g.t; o.to = g.to; o.fo = fo;
#ifndef HAS_UNIFORM_u_opacity
    o.op = vi;
#endif
    return o;
}
"
    )),
    fragment: Some(mln_gfx::shader_wgsl!(
        r"
struct F {
    @location(0) t: vec2f,
    @location(1) fo: f32,
#ifndef HAS_UNIFORM_u_opacity
    @location(2) op: f32,
#endif
    @location(3) @interpolate(flat) to: vec2f,
};
@fragment
fn main(in: F) -> @location(0) vec4f {
    let d = drawableVector[globalIndex.value];
#ifdef HAS_UNIFORM_u_opacity
    let op = select(props.icon_opacity, props.text_opacity, d.is_text_prop != 0) * in.fo;
#else
    let op = in.op;
#endif
    return textureSample(texture, texture_sampler, atlas_pos(in.to, in.t)) * op;
}
"
    )),
};

pub(crate) const SYMBOL_SDF: WgslSource = WgslSource {
    prelude: Some(SYMBOL_PRELUDE),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
struct V {
    @builtin(position) position: vec4f,
    @location(0) t: vec2f,
    @location(1) fo: f32,
    @location(2) gs: f32,
    @location(3) he: f32,
    @location(7) @interpolate(flat) ih: u32,
#ifndef HAS_UNIFORM_u_fill_color
    @location(4) fc: vec4f,
#endif
#ifndef HAS_UNIFORM_u_halo_color
    @location(5) hc: vec4f,
#endif
    @location(9) @interpolate(flat) to: vec2f,
};
@vertex
fn main(in: VertexInput, @builtin(instance_index) ii: u32) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
    let fo = sy_f(vec2f(in.pos_offset.xy), in.height_offset, in.fade_opacity, d, pj);
#ifdef HAS_UNIFORM_u_opacity
    let vi = fo;
#else
    let op = unpack_mix_float(in.opacity, d.opacity_t);
    let vi = min(fo, op);
#endif
    if (vi == 0.0) { o.position = vec4f(-2.0, -2.0, -2.0, 1.0); return o; }
    let g = sy_g(in.pos_offset, in.data, vec2f(in.pixeloffset.xy), vec2f(0.0), in.projected_pos, in.tex_origin, in.height_offset, d, pj, 1u);
    o.position = g.position; if (g.cu) { return o; }
    o.t = g.t; o.to = g.to;
",
        symbol_sdf_tail!(),
        "return o; }\n"
    )),
    fragment: Some(mln_gfx::shader_wgsl!(
        r"
struct F {
    @location(0) t: vec2f,
    @location(1) fo: f32,
    @location(2) gs: f32,
    @location(3) he: f32,
    @location(7) @interpolate(flat) ih: u32,
#ifndef HAS_UNIFORM_u_fill_color
    @location(4) fc: vec4f,
#endif
#ifndef HAS_UNIFORM_u_halo_color
    @location(5) hc: vec4f,
#endif
    @location(9) @interpolate(flat) to: vec2f,
};
@fragment fn main(in: F) -> @location(0) vec4f {
",
        symbol_sdf_frag_unpack!(),
        r"
    let s = textureSample(texture, texture_sampler, atlas_pos(in.to, in.t));
    return symbol_sdf_shade(select(s.a, s.r, tx), fc, hc, op, in.gs, in.he, in.ih);
}
"
    )),
};

pub(crate) const SYMBOL_TEXT_AND_ICON: WgslSource = WgslSource {
    prelude: Some(SYMBOL_PRELUDE),
    vertex: Some(mln_gfx::shader_wgsl!(
        r"
struct V {
    @builtin(position) position: vec4f,
    @location(0) t: vec2f,
    @location(1) fo: f32,
    @location(2) gs: f32,
    @location(3) he: f32,
    @location(7) @interpolate(flat) ih: u32,
    @location(4) ic: f32,
#ifndef HAS_UNIFORM_u_fill_color
    @location(5) fc: vec4f,
#endif
#ifndef HAS_UNIFORM_u_halo_color
    @location(6) hc: vec4f,
#endif
    @location(10) @interpolate(flat) to: vec2f,
};
@vertex
fn main(in: VertexInput, @builtin(instance_index) ii: u32) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
    let fo = sy_f(vec2f(in.pos_offset.xy), in.height_offset, in.fade_opacity, d, pj);
#ifdef HAS_UNIFORM_u_opacity
    let vi = fo;
#else
    let op = unpack_mix_float(in.opacity, d.opacity_t);
    let vi = min(fo, op);
#endif
    if (vi == 0.0) { o.position = vec4f(-2.0, -2.0, -2.0, 1.0); return o; }
    let g = sy_g(in.pos_offset, in.data, vec2f(0.0), vec2f(0.0), in.projected_pos, in.tex_origin, in.height_offset, d, pj, 2u);
    o.position = g.position; if (g.cu) { return o; }
    o.t = g.t; o.to = g.to; o.ic = g.ic;
",
        symbol_sdf_tail!(),
        "return o; }\n"
    )),
    fragment: Some(mln_gfx::shader_wgsl!(
        r"
struct F {
    @location(0) t: vec2f,
    @location(1) fo: f32,
    @location(2) gs: f32,
    @location(3) he: f32,
    @location(7) @interpolate(flat) ih: u32,
    @location(4) ic: f32,
#ifndef HAS_UNIFORM_u_fill_color
    @location(5) fc: vec4f,
#endif
#ifndef HAS_UNIFORM_u_halo_color
    @location(6) hc: vec4f,
#endif
    @location(10) @interpolate(flat) to: vec2f,
};
@fragment fn main(in: F) -> @location(0) vec4f {
",
        symbol_sdf_frag_unpack!(),
        r"
    let p = atlas_pos(in.to, in.t);
    if (in.ic != 0.0) { return textureSampleLevel(texture_icon, texture_icon_sampler, p, 0.0) * op; }
    let s = textureSampleLevel(texture, texture_sampler, p, 0.0);
    return symbol_sdf_shade(select(s.a, s.r, tx), fc, hc, op, in.gs, in.he, in.ih);
}
"
    )),
};
