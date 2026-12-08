//! The WGSL of the heatmaps' programs.

use mln_gfx::shaders::source::WgslSource;

/// The heatmaps' kernel vertex stage, with `$extrude` the expression of a
/// vertex's corner of its kernel's unit square: decoded from the low bits of
/// `pos` for a quad, or the grid template's `extrude` for an instanced grid.
macro_rules! heatmap_vertex {
    ($extrude:literal) => {
        concat!(
            r"
const Z0: f32 = 1.0 / 255.0 / 16.0;
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
#ifdef HAS_UNIFORM_u_weight
    let w = props.weight;
#else
    let w = unpack_mix_float(in.weight, d.weight_t);
#endif
#ifdef HAS_UNIFORM_u_radius
    let r = props.radius;
#else
    let r = unpack_mix_float(in.radius, d.radius_t);
#endif
    let p = vec2f(in.pos);
    let ue = ",
            $extrude,
            r";
    let s = sqrt(-2.0 * log(Z0 / (max(w, Z0) * max(props.intensity, Z0) * 0.3989422804014327))) / 3.0;
    let ex = s * ue; let se = ex * r * d.extrude_scale; let cc = floor(p * 0.5);
#ifdef TERRAIN
    let el = in.ground_height;
#else
    let el = 0.0;
#endif
#ifdef PROJECTION_GLOBE
    let cv = projectToSphere(cc, vec2f(0.0), pj);
    o.position = interpolateProjection(cc + se, globeRotateVector(cv, ex * r * d.globe_extrude_scale, pj), el, pj);
#else
    o.position = d.matrix * vec4f(cc + se, el, 1.0);
#endif
#ifndef HAS_UNIFORM_u_weight
    o.w = w;
#endif
    o.e = ex;
    return o;
}
",
        )
    };
}

pub(crate) const HEATMAP: WgslSource = mln_gfx::wgsl_source! {
    prelude: Some(
        r"
struct V {
    @builtin(position) position: vec4f,
#ifndef HAS_UNIFORM_u_weight
    @location(0) w: f32,
#endif
    @location(1) e: vec2f,
};
",
    ),
    vertex: Some(heatmap_vertex!("fma(vec2f(f32(in.pos.x & 1), f32(in.pos.y & 1)), vec2f(2.0), vec2f(-1.0))")),
    fragment: Some(
        r"
@fragment
fn main(in: V) -> @location(0) vec4f {
#ifdef HAS_UNIFORM_u_weight
    let w = props.weight;
#else
    let w = in.w;
#endif
    return vec4f(w * props.intensity * 0.3989422804014327 * exp(-4.5 * dot(in.e, in.e)), 1.0, 1.0, 1.0);
}
",
    ),
};

/// [`HEATMAP`] over an instanced grid: the same prelude and fragment stage.
pub(crate) const HEATMAP_GRID: WgslSource = WgslSource {
    prelude: HEATMAP.prelude,
    vertex: mln_gfx::shader_wgsl_opt!(Some(heatmap_vertex!("in.extrude"))),
    fragment: HEATMAP.fragment,
};

pub(crate) const HEATMAP_TEXTURE: WgslSource = mln_gfx::wgsl_source! {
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
    let p = vec2f(in.pos);
    o.position = ubo.matrix * vec4f(p * paintParams.world_size, 0.0, 1.0);
    o.p = p;
    return o;
}
",
    ),
    fragment: Some(
        r"
@fragment
fn main(in: V) -> @location(0) vec4f {
    return textureSample(color_ramp, color_ramp_sampler, vec2f(textureSample(image, image_sampler, in.p).r, 0.5)) * ubo.opacity;
}
",
    ),
};
