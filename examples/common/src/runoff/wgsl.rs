//! The WGSL of the water's program.

pub(crate) const VERTEX: &str = r"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    // The water's depth in meters and its velocity in m/s, east and south.
    @location(0) water: vec4<f32>,
    // The rise of the water's surface per meter east and south.
    @location(1) slope: vec2<f32>,
    // Where the fragment is on the grid, in cells.
    @location(2) at: vec2<f32>,
#ifdef TERRAIN
    @location(3) clip: vec4<f32>,
#endif
};

@vertex
fn main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let projection = projectionVector[globalIndex.value];
    let at = vec2<f32>(f32(in.cell.x), f32(in.cell.y));
    let tile = props.grid.xy + at * props.grid.z;
    // Over terrain, the water lies on the ground under each cell.
#ifdef TERRAIN
    let ground = in.ground_height;
#else
    let ground = 0.0;
#endif
    let position = projectTileWithElevation(tile, ground + in.water.x, projection);
    out.position = position;
    out.water = in.water;
    out.slope = in.slope;
    out.at = at;
#ifdef TERRAIN
    out.clip = position;
#endif
    return out;
}
";

pub(crate) const FRAGMENT: &str = r"
struct FragmentInput {
    @location(0) water: vec4<f32>,
    @location(1) slope: vec2<f32>,
    @location(2) at: vec2<f32>,
#ifdef TERRAIN
    @location(3) clip: vec4<f32>,
#endif
};

fn runoff_hash(p: vec2<f32>) -> f32 {
    let q = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    let r = q + dot(q, vec3<f32>(q.y, q.z, q.x) + 33.33);
    return fract((r.x + r.y) * r.z);
}

fn runoff_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(runoff_hash(cell), runoff_hash(cell + vec2<f32>(1.0, 0.0)), u.x),
        mix(runoff_hash(cell + vec2<f32>(0.0, 1.0)), runoff_hash(cell + vec2<f32>(1.0, 1.0)), u.x),
        u.y);
}

// How much of the rain of `burst` falls at `at`.
fn runoff_cover(burst: vec4<f32>, at: vec2<f32>) -> f32 {
    let distance = length(at - burst.xy) / max(burst.z, 0.001);
    return burst.w * (1.0 - smoothstep(0.35, 1.0, distance));
}

@fragment
fn main(in: FragmentInput) -> @location(0) vec4<f32> {
    let depth = in.water.x;
    let velocity = in.water.yz;
    let speed = length(velocity);
    let time = props.clock.x;

    // How many cells the fragment is from the grid's edge.
    let size = props.grid.w - 1.0;
    let edge = min(min(in.at.x, in.at.y), min(size - in.at.x, size - in.at.y));
    // Rain on the whole grid thins out toward its edge.
    let storm = props.eye.w * smoothstep(0.0, 40.0, edge);
    let rain = max(
        max(runoff_cover(props.burst0, in.at), runoff_cover(props.burst1, in.at)),
        max(max(runoff_cover(props.burst2, in.at), runoff_cover(props.burst3, in.at)), storm));

    // The water's own color: paler where it is shallow.
    let wet = smoothstep(0.01, 0.12, depth);
    let body = 1.0 - exp(-1.4 * depth);
    var color = mix(props.shallow.rgb, props.deep.rgb, body);
    var alpha = wet * mix(props.shallow.a, props.deep.a, body);

    // Streaks that drift with the flow: noise carried along the velocity,
    // in two phases that fade into each other before either stretches far.
    let phase = fract(vec2<f32>(0.4 * time, 0.4 * time + 0.5));
    let drift = velocity * props.rate.x;
    let streak = mix(
        runoff_noise(0.8 * in.at - drift * phase.x),
        runoff_noise(0.8 * in.at - drift * phase.y + vec2<f32>(17.3, 5.1)),
        abs(1.0 - 2.0 * phase.x));
    let foam = smoothstep(1.5, 9.0, speed) * smoothstep(0.5, 0.85, streak);

    // The sun, from the northwest, on a surface that ripples a little.
    let ripple = vec2<f32>(
        runoff_noise(1.7 * in.at + vec2<f32>(0.9 * time, 0.0)),
        runoff_noise(1.7 * in.at + vec2<f32>(31.0, 0.7 * time))) - 0.5;
    let normal = normalize(vec3<f32>(-in.slope - 0.35 * ripple * (0.3 + rain), 1.0));
    let sun = normalize(vec3<f32>(-0.5, -0.6, 0.62));
    let glint = pow(max(dot(normal, normalize(sun + props.eye.xyz)), 0.0), 48.0);
    color = color * (0.72 + 0.28 * max(dot(normal, sun), 0.0)) + vec3<f32>(0.55 * foam + 0.7 * glint);
    alpha = clamp(alpha + wet * (0.35 * foam + 0.5 * glint), 0.0, 1.0);

    // Drops patter where it rains, and the clouds shade the ground.
    let drop = step(0.955, runoff_hash(floor(2.5 * in.at) + floor(14.0 * time) * vec2<f32>(7.13, 3.71)));
    let patter = 0.55 * rain * drop;
    var result = vec4<f32>(color * alpha, alpha);
    result = result + vec4<f32>(vec3<f32>(0.9, 0.95, 1.0) * patter, patter) * (1.0 - result.a);
    result = result + vec4<f32>(0.0, 0.0, 0.0, 0.2 * rain) * (1.0 - result.a);

    // The water fades out at the grid's edge, where it leaves.
    result = result * smoothstep(0.0, 6.0, edge);

    result = result * props.clock.y;
#ifdef TERRAIN
    result = result * ground_visibility(in.clip, props.clock.z);
#endif
    if (result.a < 0.004) {
        discard;
    }
    return result;
}
";
