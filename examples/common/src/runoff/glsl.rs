//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the water's
//! program.

pub(crate) const VERTEX: &str = r"
// The water's depth in meters and its velocity in m/s, east and south.
MLN_LOC(0) out highp vec4 v_water;
// The rise of the water's surface per meter east and south.
MLN_LOC(1) out highp vec2 v_slope;
// Where the fragment is on the grid, in cells.
MLN_LOC(2) out highp vec2 v_at;
#ifdef TERRAIN
MLN_LOC(3) out highp vec4 v_clip;
#endif

void main() {
    highp vec2 at = vec2(a_cell);
    highp vec2 tile = props.grid.xy + at * props.grid.z;
    // Over terrain, the water lies on the ground under each cell.
#ifdef TERRAIN
    highp float ground = a_ground_height;
#else
    highp float ground = 0.0;
#endif
    highp vec4 position = projectTileWithElevation(tile, ground + a_water.x);
    gl_Position = position;
    v_water = a_water;
    v_slope = a_slope;
    v_at = at;
#ifdef TERRAIN
    v_clip = position;
#endif
}
";

pub(crate) const FRAGMENT: &str = r"
MLN_LOC(0) in highp vec4 v_water;
MLN_LOC(1) in highp vec2 v_slope;
MLN_LOC(2) in highp vec2 v_at;
#ifdef TERRAIN
MLN_LOC(3) in highp vec4 v_clip;
#endif

highp float runoff_hash(highp vec2 p) {
    highp vec3 q = fract(vec3(p.x, p.y, p.x) * 0.1031);
    highp vec3 r = q + dot(q, q.yzx + 33.33);
    return fract((r.x + r.y) * r.z);
}

highp float runoff_noise(highp vec2 p) {
    highp vec2 cell = floor(p);
    highp vec2 f = fract(p);
    highp vec2 u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(runoff_hash(cell), runoff_hash(cell + vec2(1.0, 0.0)), u.x),
        mix(runoff_hash(cell + vec2(0.0, 1.0)), runoff_hash(cell + vec2(1.0, 1.0)), u.x),
        u.y);
}

// How much of the rain of `burst` falls at `at`.
highp float runoff_cover(highp vec4 burst, highp vec2 at) {
    highp float distance = length(at - burst.xy) / max(burst.z, 0.001);
    return burst.w * (1.0 - smoothstep(0.35, 1.0, distance));
}

void main() {
    highp float depth = v_water.x;
    highp vec2 velocity = v_water.yz;
    highp float speed = length(velocity);
    highp float time = props.clock.x;

    // How many cells the fragment is from the grid's edge.
    highp float size = props.grid.w - 1.0;
    highp float edge = min(min(v_at.x, v_at.y), min(size - v_at.x, size - v_at.y));
    // Rain on the whole grid thins out toward its edge.
    highp float storm = props.eye.w * smoothstep(0.0, 40.0, edge);
    highp float rain = max(
        max(runoff_cover(props.burst0, v_at), runoff_cover(props.burst1, v_at)),
        max(max(runoff_cover(props.burst2, v_at), runoff_cover(props.burst3, v_at)), storm));

    // The water's own color: paler where it is shallow.
    highp float wet = smoothstep(0.01, 0.12, depth);
    highp float body = 1.0 - exp(-1.4 * depth);
    highp vec3 color = mix(props.shallow.rgb, props.deep.rgb, body);
    highp float alpha = wet * mix(props.shallow.a, props.deep.a, body);

    // Streaks that drift with the flow: noise carried along the velocity,
    // in two phases that fade into each other before either stretches far.
    highp vec2 phase = fract(vec2(0.4 * time, 0.4 * time + 0.5));
    highp vec2 drift = velocity * props.rate.x;
    highp float streak = mix(
        runoff_noise(0.8 * v_at - drift * phase.x),
        runoff_noise(0.8 * v_at - drift * phase.y + vec2(17.3, 5.1)),
        abs(1.0 - 2.0 * phase.x));
    highp float foam = smoothstep(1.5, 9.0, speed) * smoothstep(0.5, 0.85, streak);

    // The sun, from the northwest, on a surface that ripples a little.
    highp vec2 ripple = vec2(
        runoff_noise(1.7 * v_at + vec2(0.9 * time, 0.0)),
        runoff_noise(1.7 * v_at + vec2(31.0, 0.7 * time))) - 0.5;
    highp vec3 normal = normalize(vec3(-v_slope - 0.35 * ripple * (0.3 + rain), 1.0));
    highp vec3 sun = normalize(vec3(-0.5, -0.6, 0.62));
    highp float glint = pow(max(dot(normal, normalize(sun + props.eye.xyz)), 0.0), 48.0);
    color = color * (0.72 + 0.28 * max(dot(normal, sun), 0.0)) + vec3(0.55 * foam + 0.7 * glint);
    alpha = clamp(alpha + wet * (0.35 * foam + 0.5 * glint), 0.0, 1.0);

    // Drops patter where it rains, and the clouds shade the ground.
    highp float drop = step(0.955, runoff_hash(floor(2.5 * v_at) + floor(14.0 * time) * vec2(7.13, 3.71)));
    highp float patter = 0.55 * rain * drop;
    highp vec4 result = vec4(color * alpha, alpha);
    result += vec4(vec3(0.9, 0.95, 1.0) * patter, patter) * (1.0 - result.a);
    result += vec4(0.0, 0.0, 0.0, 0.2 * rain) * (1.0 - result.a);

    // The water fades out at the grid's edge, where it leaves.
    result *= smoothstep(0.0, 6.0, edge);

    result *= props.clock.y;
#ifdef TERRAIN
    result *= ground_visibility(v_clip, props.clock.z);
#endif
    if (result.a < 0.004) {
        discard;
    }
    fragColor = result;
}
";
