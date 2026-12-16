//! The MSL of the water's program.

pub(crate) const SOURCE: &str = r"

struct FragmentStage {
    float4 position [[position, invariant]];
    // The water's depth in meters and its velocity in m/s, east and south.
    float4 water;
    // The rise of the water's surface per meter east and south.
    float2 slope;
    // Where the fragment is on the grid, in cells.
    float2 at;
#if defined(TERRAIN)
    float4 clip;
#endif
};

FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {
    device const ProjectionUBO& projection = projectionVector[uboIndex];
    const float2 at = float2(vertx.cell);
    const float2 tile = props.grid.xy + at * props.grid.z;
    // Over terrain, the water lies on the ground under each cell.
#if defined(TERRAIN)
    const float ground = vertx.ground_height;
#else
    const float ground = 0.0;
#endif
    const float4 position = projectTileWithElevation(tile, ground + vertx.water.x, projection);
    return {
        .position = position,
        .water = vertx.water,
        .slope = vertx.slope,
        .at = at,
#if defined(TERRAIN)
        .clip = position,
#endif
    };
}

static float runoff_hash(float2 p) {
    const float3 q = fract(float3(p.x, p.y, p.x) * 0.1031);
    const float3 r = q + dot(q, q.yzx + 33.33);
    return fract((r.x + r.y) * r.z);
}

static float runoff_noise(float2 p) {
    const float2 cell = floor(p);
    const float2 f = fract(p);
    const float2 u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(runoff_hash(cell), runoff_hash(cell + float2(1.0, 0.0)), u.x),
        mix(runoff_hash(cell + float2(0.0, 1.0)), runoff_hash(cell + float2(1.0, 1.0)), u.x),
        u.y);
}

// How much of the rain of `burst` falls at `at`.
static float runoff_cover(float4 burst, float2 at) {
    const float distance = length(at - burst.xy) / max(burst.z, 0.001);
    return burst.w * (1.0 - smoothstep(0.35, 1.0, distance));
}

half4 fragment fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {
    const float depth = in.water.x;
    const float2 velocity = in.water.yz;
    const float speed = length(velocity);
    const float time = props.clock.x;

    // How many cells the fragment is from the grid's edge.
    const float size = props.grid.w - 1.0;
    const float edge = min(min(in.at.x, in.at.y), min(size - in.at.x, size - in.at.y));
    // Rain on the whole grid thins out toward its edge.
    const float storm = props.eye.w * smoothstep(0.0, 40.0, edge);
    const float rain = max(
        max(runoff_cover(props.burst0, in.at), runoff_cover(props.burst1, in.at)),
        max(max(runoff_cover(props.burst2, in.at), runoff_cover(props.burst3, in.at)), storm));

    // The water's own color: paler where it is shallow.
    const float wet = smoothstep(0.01, 0.12, depth);
    const float body = 1.0 - exp(-1.4 * depth);
    float3 color = mix(props.shallow.rgb, props.deep.rgb, body);
    float alpha = wet * mix(props.shallow.a, props.deep.a, body);

    // Streaks that drift with the flow: noise carried along the velocity,
    // in two phases that fade into each other before either stretches far.
    const float2 phase = fract(float2(0.4 * time, 0.4 * time + 0.5));
    const float2 drift = velocity * props.rate.x;
    const float streak = mix(
        runoff_noise(0.8 * in.at - drift * phase.x),
        runoff_noise(0.8 * in.at - drift * phase.y + float2(17.3, 5.1)),
        abs(1.0 - 2.0 * phase.x));
    const float foam = smoothstep(1.5, 9.0, speed) * smoothstep(0.5, 0.85, streak);

    // The sun, from the northwest, on a surface that ripples a little.
    const float2 ripple = float2(
        runoff_noise(1.7 * in.at + float2(0.9 * time, 0.0)),
        runoff_noise(1.7 * in.at + float2(31.0, 0.7 * time))) - 0.5;
    const float3 normal = normalize(float3(-in.slope - 0.35 * ripple * (0.3 + rain), 1.0));
    const float3 sun = normalize(float3(-0.5, -0.6, 0.62));
    const float glint = pow(max(dot(normal, normalize(sun + props.eye.xyz)), 0.0), 48.0);
    color = color * (0.72 + 0.28 * max(dot(normal, sun), 0.0)) + float3(0.55 * foam + 0.7 * glint);
    alpha = clamp(alpha + wet * (0.35 * foam + 0.5 * glint), 0.0, 1.0);

    // Drops patter where it rains, and the clouds shade the ground.
    const float drop = step(0.955, runoff_hash(floor(2.5 * in.at) + floor(14.0 * time) * float2(7.13, 3.71)));
    const float patter = 0.55 * rain * drop;
    float4 result = float4(color * alpha, alpha);
    result += float4(float3(0.9, 0.95, 1.0) * patter, patter) * (1.0 - result.a);
    result += float4(0.0, 0.0, 0.0, 0.2 * rain) * (1.0 - result.a);

    // The water fades out at the grid's edge, where it leaves.
    result *= smoothstep(0.0, 6.0, edge);

    result *= props.clock.y;
#if defined(TERRAIN)
    result *= ground_visibility(in.clip, props.clock.z, ground_depth);
#endif
    if (result.a < 0.004) {
        discard_fragment();
    }
    return half4(result);
}
";
