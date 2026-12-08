//! The WGSL of the rasters' program.

use mln_gfx::shaders::source::WgslSource;

pub(crate) const RASTER: WgslSource = mln_gfx::wgsl_source! {
    prelude: Some(
        r"
struct V {
    @builtin(position) position: vec4f,
    @location(0) p0: vec3f,
    @location(1) p1: vec3f,
    @location(2) f: vec2f,
};
",
    ),
    vertex: Some(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i];
    let f = vec2f(in.pos) / 8192.0;
    let tl = props.coords_top.xy; let tr = props.coords_top.zw; let bl = props.coords_bottom.xy; let br = props.coords_bottom.zw;
    let bi = mix(mix(tl, tr, f.x), mix(bl, br, f.x), f.y);
    let dn = dot(props.image_warp.xy, f) + 1.0;
    let pr = ((tr - tl + props.image_warp.x * tr) * f.x + (bl - tl + props.image_warp.y * bl) * f.y + tl) / dn;
    let p = mix(pr, bi, props.image_warp.z);
    o.position = projectTileWithPoles(p, p, projectionVector[i]);
    let w = mix(1.0 / dn, 1.0, props.image_warp.z);
    let p0 = (vec2f(in.texture_pos) / 8192.0 - 0.5) / props.buffer_scale + 0.5;
    o.p0 = vec3f(p0 * w, w);
    o.p1 = vec3f((p0 * d.scale_parent + d.tl_parent) * w, w);
    o.f = vec2f(d.fade_t, d.fade_opacity);
    return o;
}
",
    ),
    fragment: Some(
        r"
@fragment
fn main(in: V) -> @location(0) vec4f {
    var c = mix(textureSample(image0, image0_sampler, in.p0.xy / in.p0.z), textureSample(image1, image1_sampler, in.p1.xy / in.p1.z), in.f.x);
    if (c.a > 0.0) { c = vec4f(c.rgb / c.a, c.a); }
    c.a *= props.opacity * in.f.y;
    let sw = props.spin_weights.xyz;
    var r = vec3f(dot(c.rgb, sw), dot(c.rgb, sw.zxy), dot(c.rgb, sw.yzx));
    r += ((c.r + c.g + c.b) / 3.0 - r) * props.saturation_factor;
    r = (r - 0.5) * props.contrast_factor + 0.5;
    return vec4f(mix(vec3f(props.brightness_low), vec3f(props.brightness_high), r) * c.a, c.a);
}
",
    ),
};
