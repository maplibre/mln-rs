//! The WGSL of the hillshades' programs.

use mln_engine::draw::ground::wgsl::hillshade_shading;
use mln_gfx::shaders::source::WgslSource;

pub(crate) const HILLSHADE_PREPARE: WgslSource = mln_gfx::wgsl_source! {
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
    o.position = drawable.matrix * vec4f(vec2f(in.pos), 0.0, 1.0);
    o.p = vec2f(in.texture_pos) / 8192.0 * ((tileProps.dimension.x - 2.0) / tileProps.dimension.x) + 1.0 / tileProps.dimension;
    return o;
}
",
    ),
    fragment: Some(
        r"
fn el(c: vec2f) -> f32 {
    let r = textureSample(image, image_sampler, c).rgb * 255.0;
    let u = tileProps.unpack;
    return (r.r * u.x + r.g * u.y + r.b * u.z + u.w) * tileProps.unpack_scale;
}
@fragment
fn main(in: V) -> @location(0) vec4f {
    let e = 1.0 / tileProps.dimension;
    let a = el(in.p - e); let b = el(in.p + vec2f(0.0, -e.y)); let c = el(in.p + vec2f(e.x, -e.y));
    let d = el(in.p + vec2f(-e.x, 0.0)); let f = el(in.p + vec2f(e.x, 0.0));
    let g = el(in.p + vec2f(-e.x, e.y)); let h = el(in.p + vec2f(0.0, e.y)); let i = el(in.p + e);
    let z = tileProps.zoom;
    let ef = select(select(0.3, 0.35, z < 4.5), 0.4, z < 2.0);
    let ex = select(0.0, (z - 15.0) * ef, z < 15.0);
    let dv = vec2f((c + f + f + i) - (a + d + d + g), (g + h + h + i) - (a + b + b + c)) * (tileProps.dimension.x - 2.0) / pow(2.0, ex + (3.0 + tileProps.log2_world_width - z));
    return clamp(vec4f(dv / 8.0 + 128.0 / 255.0, 1.0, 1.0), vec4f(0.0), vec4f(1.0));
}
",
    ),
};

pub(crate) const HILLSHADE: WgslSource = mln_gfx::wgsl_source! {
    prelude: Some(
        r"
struct V {
    @builtin(position) position: vec4f,
    @location(0) p: vec2f,
    @location(1) c: f32,
};
",
    ),
    vertex: Some(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let _d = drawableVector[globalIndex.value];
    let p = vec2f(in.pos);
    o.position = projectTileWithPoles(p, p, projectionVector[globalIndex.value]);
    let t = vec2f(in.texture_pos) / 8192.0;
    o.p = vec2f(t.x, 1.0 - t.y);
    o.c = select(0.0, 1.0, p.y < GLOBE_POLE_NORTH_Y || p.y > GLOBE_POLE_SOUTH_Y);
    return o;
}
",
    ),
    fragment: Some(concat!(
        hillshade_shading!(),
        r"
@fragment
fn main(in: V) -> @location(0) vec4f {
    let tp = tilePropsVector[globalIndex.value];
    let px = textureSample(image, image_sampler, in.p);
    if (tp.num_lights == 0) { return px; }
    let lr = tp.latrange;
    let sl = ((px.rg - vec2f(128.0 / 255.0)) * 8.0) / cos(radians((lr.x - lr.y) * in.p.y + lr.y));
    return hillshade_color(select(sl, vec2f(0.0), in.c > 0.0), tp);
}
"
    )),
};
