//! The WGSL of the backgrounds' programs.

use mln_gfx::shaders::source::WgslSource;

pub(crate) const BACKGROUND_PATTERN: WgslSource = mln_gfx::wgsl_source! {
    prelude: Some(
        r"
struct V {
    @builtin(position) position: vec4f,
    @location(0) a: vec2f,
    @location(1) b: vec2f,
};
",
    ),
    vertex: Some(
        r"
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let d = drawableVector[globalIndex.value];
    let p = vec2f(in.pos);
    o.a = get_pattern_pos(d.pixel_coord_upper, d.pixel_coord_lower, props.scale_a * props.pattern_size_a, d.tile_units_to_pixels, p);
    o.b = get_pattern_pos(d.pixel_coord_upper, d.pixel_coord_lower, props.scale_b * props.pattern_size_b, d.tile_units_to_pixels, p);
    o.position = projectTileWithPoles(p, p, projectionVector[globalIndex.value]);
    return o;
}
",
    ),
    fragment: Some(
        r"
@fragment
fn main(in: V) -> @location(0) vec4f {
    var a = vec4f(0.0); var b = vec4f(0.0);
    if (props.mix < 1.0) { a = textureSample(image, image_sampler, pat_uv(in.a, vec4f(props.pattern_tl_a, props.pattern_br_a), props.texsize)); }
    if (props.mix > 0.0) { b = textureSample(image, image_sampler, pat_uv(in.b, vec4f(props.pattern_tl_b, props.pattern_br_b), props.texsize)); }
    return mix(a, b, props.mix) * props.opacity;
}
",
    ),
};

pub(crate) const BACKGROUND: WgslSource = mln_gfx::wgsl_source! {
    prelude: None,
    vertex: Some(
        r"
@vertex
fn main(in: VertexInput) -> @builtin(position) vec4f {
    let _d = drawableVector[globalIndex.value];
    let p = vec2f(in.pos);
    return projectTileWithPoles(p, p, projectionVector[globalIndex.value]);
}
",
    ),
    fragment: Some(
        r"
@fragment
fn main() -> @location(0) vec4f {
    return props.color * props.opacity;
}
",
    ),
};
