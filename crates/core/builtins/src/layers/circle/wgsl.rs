//! The WGSL of the circles' program.

use mln_gfx::shaders::source::WgslSource;

/// The circles' vertex stage, with `$extrude` the expression of a vertex's
/// corner of its circle's unit square: decoded from the low bits of `pos`
/// for a quad, or the grid template's `extrude` for an instanced grid.
macro_rules! circle_vertex {
    ($extrude:literal) => {
        concat!(
            r"
override DEVICE_PIXEL_RATIO: f32 = 1.0;
@vertex
fn main(in: VertexInput) -> V {
    var o: V;
    let i = globalIndex.value; let d = drawableVector[i]; let pj = projectionVector[i];
    let sm = props.scale_with_map != 0; let pm = props.pitch_with_map != 0;
    let p = vec2f(in.pos); let ex = ",
            $extrude,
            r";
    let se = ex * d.extrude_scale; let cc = floor(p * 0.5);
#ifdef HAS_UNIFORM_u_radius
    let ra = props.radius;
#else
    let ra = unpack_mix_float(in.radius, d.radius_t); o.r = ra;
#endif
#ifdef HAS_UNIFORM_u_stroke_width
    let sw = props.stroke_width;
#else
    let sw = unpack_mix_float(in.stroke_width, d.stroke_width_t); o.sw = sw;
#endif
#ifndef HAS_UNIFORM_u_color
    o.c = unpack_mix_color(in.color, d.color_t);
#endif
#ifndef HAS_UNIFORM_u_blur
    o.b = unpack_mix_float(in.blur, d.blur_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    o.o = unpack_mix_float(in.opacity, d.opacity_t);
#endif
#ifndef HAS_UNIFORM_u_stroke_color
    o.sc = unpack_mix_color(in.stroke_color, d.stroke_color_t);
#endif
#ifndef HAS_UNIFORM_u_stroke_opacity
    o.so = unpack_mix_float(in.stroke_opacity, d.stroke_opacity_t);
#endif
    let rs = ra + sw;
#ifdef TERRAIN
    let el = in.ground_height; let vh = paintParams.world_size.y / paintParams.pixel_ratio;
#ifdef PROJECTION_GLOBE
    o.vi = ground_visibility_tex(ground_depth, projectTileWithElevation(cc, el, pj), vh);
#else
    o.vi = ground_visibility_tex(ground_depth, d.matrix * vec4f(cc, el, 1.0), vh);
#endif
#else
    let el = 0.0;
#endif
    var q: vec4f;
    if (pm) {
#ifdef PROJECTION_GLOBE
        let cv = projectToSphere(cc + pj.translate, vec2f(0.0), pj);
        var ag = d.globe_extrude_scale;
#endif
        var cp = cc;
        if (sm) {
            cp += se * rs;
#ifdef PROJECTION_GLOBE
            ag *= rs;
#endif
        } else {
#ifdef PROJECTION_GLOBE
            let pc = interpolateProjection(cc, cv, el, pj);
            ag *= rs * (pc.w / paintParams.camera_to_center_distance);
#else
            let pc = d.matrix * vec4f(cc, el, 1.0);
#endif
            cp += se * rs * (pc.w / paintParams.camera_to_center_distance);
        }
#ifdef PROJECTION_GLOBE
        q = interpolateProjection(cp, globeRotateVector(cv, ex * ag, pj), el, pj);
#else
        q = d.matrix * vec4f(cp, el, 1.0);
#endif
    } else {
#ifdef PROJECTION_GLOBE
        q = projectTileWithElevation(cc, el, pj);
        if (q.z / q.w > 1.0) { q.x = 10000.0; q.y = 10000.0; }
#else
        q = d.matrix * vec4f(cc, el, 1.0);
#endif
        let dl = se * rs * select(q.w, paintParams.camera_to_center_distance, sm);
        q = vec4f(q.xy + dl, q.zw);
    }
    o.position = select(q, applyLayerDepth(q, pj), pm || (q.z >= 0.0 && q.z <= q.w));
    o.e = ex; o.ab = 1.0 / max(DEVICE_PIXEL_RATIO * rs, 1e-6);
    return o;
}
",
        )
    };
}

pub(crate) const CIRCLE: WgslSource = mln_gfx::wgsl_source! {
    prelude: Some(
        r"
struct V {
    @builtin(position) position: vec4f,
    @location(0) e: vec2f,
    @location(1) ab: f32,
#ifndef HAS_UNIFORM_u_color
    @location(2) c: vec4f,
#endif
#ifndef HAS_UNIFORM_u_radius
    @location(3) r: f32,
#endif
#ifndef HAS_UNIFORM_u_blur
    @location(4) b: f32,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(5) o: f32,
#endif
#ifndef HAS_UNIFORM_u_stroke_color
    @location(6) sc: vec4f,
#endif
#ifndef HAS_UNIFORM_u_stroke_width
    @location(7) sw: f32,
#endif
#ifndef HAS_UNIFORM_u_stroke_opacity
    @location(8) so: f32,
#endif
#ifdef TERRAIN
    @location(9) vi: f32,
#endif
};
",
    ),
    vertex: Some(circle_vertex!("glMod2v(p, vec2f(2.0)) * 2.0 - vec2f(1.0)")),
    fragment: Some(
        r"
@fragment
fn main(in: V) -> @location(0) vec4f {
#ifdef HAS_UNIFORM_u_color
    let c = props.color;
#else
    let c = in.c;
#endif
#ifdef HAS_UNIFORM_u_radius
    let ra = props.radius;
#else
    let ra = in.r;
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
#ifdef HAS_UNIFORM_u_stroke_color
    let sc = props.stroke_color;
#else
    let sc = in.sc;
#endif
#ifdef HAS_UNIFORM_u_stroke_width
    let sw = props.stroke_width;
#else
    let sw = in.sw;
#endif
#ifdef HAS_UNIFORM_u_stroke_opacity
    let so = props.stroke_opacity;
#else
    let so = in.so;
#endif
    let l = length(in.e); let ab = -max(b, in.ab);
    let ot = smoothstep(0.0, ab, l - 1.0);
    let ct = select(smoothstep(ab, 0.0, l - ra / (ra + sw)), 0.0, sw < 0.01);
    let fc = ot * mix(c * o, sc * so, ct);
#ifdef TERRAIN
    return fc * in.vi;
#else
    return fc;
#endif
}
",
    ),
};

/// [`CIRCLE`] over an instanced grid: the same prelude and fragment stage.
pub(crate) const CIRCLE_GRID: WgslSource = WgslSource {
    prelude: CIRCLE.prelude,
    vertex: mln_gfx::shader_wgsl_opt!(Some(circle_vertex!("in.extrude"))),
    fragment: CIRCLE.fragment,
};
