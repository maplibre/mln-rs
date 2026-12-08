//! The WGSL of the color reliefs' program.

use mln_gfx::shaders::source::WgslSource;

pub(crate) const COLOR_RELIEF: WgslSource = mln_gfx::wgsl_source! {
    prelude: Some(
        r"
struct V {
    @builtin(position) position: vec4f,
    @location(0) p: vec2f,
};
",
    ),
    vertex: Some(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let _d = drawableVector[i]; let tp = tilePropsVector[i];
    let p = vec2f(in.pos);
    o.position = projectTileWithPoles(p, p, projectionVector[i]);
    var q = p / 8192.0 * ((tp.dimension.x - 2.0) / tp.dimension.x) + 1.0 / tp.dimension;
    q.y = select(q.y, 0.0, p.y < -32767.5);
    q.y = select(q.y, 1.0, p.y > 32766.5);
    o.p = q;
    return o;
}
",
    ),
    fragment: Some(
        r"
fn es(i: i32, n: i32) -> f32 { return textureSampleLevel(elevation_stops, elevation_stops_sampler, vec2f((f32(i) + 0.5) / f32(n), 0.5), 0.0).r; }
fn cs(i: i32, n: i32) -> vec4f { return textureSample(color_stops, color_stops_sampler, vec2f((f32(i) + 0.5) / f32(n), 0.5)); }
@fragment
fn main(in: V) -> @location(0) vec4f {
    let n = tilePropsVector[globalIndex.value].color_ramp_size;
    let e = textureSample(image, image_sampler, in.p).r;
    var r = n - 1; var l = 0; var el = 0.0; var er = 0.0;
    loop {
        if (r - l <= 1) { break; }
        let m = (r + l) / 2; let em = es(m, n);
        if (e < em) { r = m; er = em; } else { l = m; el = em; }
    }
    if (l == 0) { el = es(0, n); }
    if (r == n - 1) { er = es(r, n); }
    let d = er - el;
    let t = select(0.0, clamp((e - el) / d, 0.0, 1.0), abs(d) >= 0.0001);
    return mix(cs(l, n), cs(r, n), t) * props.opacity;
}
",
    ),
};
