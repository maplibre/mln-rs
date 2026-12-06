//! Metal Shading Language shaders for `org.maplibre.particles` and
//! `org.maplibre.particle-volume`.

/// Shared MSL closed-form particle simulation core.
pub(crate) const CORE: &str = r"
constant float PARTICLE_TAU = 6.283185307179586;
constant float PARTICLE_W = 4096.0;
constant float PARTICLE_SPRITE_FLOOR = 4.0;
constant float PARTICLE_STRETCHED_FLOOR = 2.0;

struct FragmentStage {
    float4 position [[position, invariant]];
    float4 uv;
    float4 color [[flat]];
    float2 look [[flat]];
};

static uint3 particle_hash(uint3 v) {
    v = v * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v = v ^ (v >> 16u);
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return v;
}

static float particle_unit(uint h) {
    return float(h >> 8u) * (1.0 / 16777216.0);
}

static float particle_weyl(uint k) {
    return particle_unit(k * 0x9E3779B9u);
}

static float particle_smooth(float x) {
    const float c = clamp(x, 0.0, 1.0);
    return c * c * (3.0 - 2.0 * c);
}

static float particle_prefix(float goal, float rank, float count) {
    const float ramp = max(1.0, 0.125 * count);
    return clamp((goal - rank - 0.5) / ramp + 0.5, 0.0, 1.0) * clamp(2.0 * goal / ramp, 0.0, 1.0);
}

static float particle_feature_keep(float density, float kind_idx, float rank, uint key, float canonical_ptu) {
    const float d = clamp(density, 0.0, 256.0);
    if (kind_idx < 0.5) {
        return clamp(d - rank, 0.0, 1.0);
    }
    const float s = 16.0 / max(canonical_ptu, 0.000001);
    const float share = kind_idx < 1.5 ? d * s * (1.0 / 50.0) : d * s * s * (1.0 / 156.25);
    const float threshold = particle_unit(particle_hash(uint3(key, 0x4Bu, 0u)).x);
    return clamp((share - threshold) * 50.0, 0.0, 1.0);
}

static float3 particle_random(uint key, uint cycle, uint stream) {
    const uint3 h = particle_hash(uint3(key, cycle, stream));
    return float3(particle_unit(h.x), particle_unit(h.y), particle_unit(h.z));
}

static float3 particle_direction(float u, float v) {
    const float z = 2.0 * u - 1.0;
    const float r = 2.0 * sqrt(max(0.0, u * (1.0 - u)));
    return float3(r * cos(PARTICLE_TAU * v), r * sin(PARTICLE_TAU * v), z);
}

static float2 particle_drag(float k, float tau) {
    const float x = k * tau;
    if (x < 0.05) {
        const float f1 = tau * (1.0 + x * (-0.5 + x * (1.0 / 6.0 + x * (-1.0 / 24.0 + x * (1.0 / 120.0)))));
        const float f2 = tau * tau * (0.5 + x * (-1.0 / 6.0 + x * (1.0 / 24.0 + x * (-1.0 / 120.0 + x * (1.0 / 720.0)))));
        return float2(f1, f2);
    }
    const float f1 = (1.0 - exp(-x)) / k;
    return float2(f1, (tau - f1) / k);
}

static float3 particle_motion(
    device const ParticlePropsUBO& props,
    float3 origin,
    float3 v0,
    float3 e0,
    float3 e1,
    float3 e2,
    float3 rho,
    float tau
) {
    const float2 drag = particle_drag(props.cone.w, tau);
    float3 p = origin + float3(props.air.x, props.air.y, 0.0) * tau + v0 * drag.x;
    p.z -= props.cone.z * drag.y;
    const float f = props.air.w * tau;
    float3 wander = e0 * (sin(PARTICLE_TAU * fract(f + rho.x)) - sin(PARTICLE_TAU * rho.x));
    wander += e1 * (0.5 * (sin(PARTICLE_TAU * fract(2.17 * f + rho.y)) - sin(PARTICLE_TAU * rho.y)));
    wander += e2 * (0.25 * (sin(PARTICLE_TAU * fract(4.33 * f + rho.z)) - sin(PARTICLE_TAU * rho.z)));
    return p + wander * (props.air.z * (1.0 / 1.75));
}

static float3 particle_hue_rotate(float3 rgb, float angle) {
    const float c = cos(angle);
    const float s = sin(angle);
    const float3 k = float3(0.5773502691896258);
    return rgb * c + cross(k, rgb) * s + k * (dot(k, rgb) * (1.0 - c));
}

static FragmentStage particle_collapsed() {
    return {
        .position = float4(2.0, 2.0, 2.0, 1.0),
        .uv = float4(0.0),
        .color = float4(0.0),
        .look = float2(0.0),
    };
}

struct SimResult {
    bool alive;
    bool stretched;
    float3 origin;
    float3 head;
    float3 tail;
    float3 axis;
    float size_units;
    float strength_pre_vis;
    float4 color_pre_strength;
    float additive;
    float spin_angle;
};

static SimResult particle_simulate(
    device const ParticlePropsUBO& props,
    uint key,
    uint group_key,
    float slot_idx,
    float kind,
    float keep_in,
    float2 extent,
    float4 base_color,
    float2 size_range,
    bool screen_space,
    float4 volume_eye,
    float4 volume_pool0,
    float4 volume_pool1,
    float4 volume_weights
) {
    SimResult res;
    res.alive = false;

    const bool volume = kind < 0.5;
    const bool point = kind > 0.5 && kind < 1.5;
    const bool line = kind > 1.5 && kind < 2.5;
    const bool polygon = kind > 2.5;
    const uint i = uint(max(slot_idx, 0.0));
    const uint seed = uint(clamp(floor(props.config.x), 0.0, 65535.0));
    const float count = props.emission.x;
    const float explosiveness = props.emission.y;
    const float time = props.emission.w;
    const float scale = max(props.sprite.z, 0.000001);

    const float base_phase = particle_unit(particle_hash(uint3(seed, 0u, 7u)).x);
    float phase = 0.0;
    float group_phase = 0.0;
    float prefix = 1.0;
    if (volume) {
        phase = fract(base_phase + (1.0 - explosiveness) * particle_weyl(i >> 1u));
        group_phase = phase;
        const float weight = (i & 1u) == 0u ? volume_weights.x : volume_weights.y;
        prefix = particle_prefix(count * weight, float(i >> 1u), count);
    } else if (point) {
        group_phase = particle_unit(group_key);
        phase = fract(group_phase + (1.0 - explosiveness) * particle_weyl(i));
    } else {
        group_phase = particle_unit(key);
        phase = group_phase;
    }
    const float keep = keep_in * prefix;

    const float life_max = max(props.timing.x, props.timing.y);
    const float life_min = min(props.timing.x, props.timing.y);
    const float interval = props.timing.z < life_max ? life_max : props.timing.z;
    const float cycles = max(1.0, min(floor(PARTICLE_W / interval + 0.5), floor(PARTICLE_W * 1.00001 / life_max)));
    const float period = PARTICLE_W / cycles;
    const float u = time * cycles * (1.0 / PARTICLE_W) + 1.0 - phase;
    const float cycle = floor(u);
    const float cycle_id = cycle - cycles * floor((cycle + 0.5) / cycles);
    const float group_cycle = cycle - (phase < group_phase ? 1.0 : 0.0);
    const float group_id = group_cycle - cycles * floor((group_cycle + 0.5) / cycles);
    const uint3 burst = particle_hash(uint3(group_key, uint(max(group_id, 0.0)), 0x71u));
    const float jitter = props.timing.w * particle_unit(burst.x) * max(period - life_max, 0.0);
    const float age = (u - cycle) * period - jitter;

    const uint life_id = uint(max(cycle_id, 0.0));
    const float3 r_life = particle_random(key, life_id, 0u);
    const float3 r_spawn = particle_random(key, life_id, 1u);
    const float3 r_launch = particle_random(key, life_id, 2u);
    const float3 r_wander0 = particle_random(key, life_id, 3u);
    const float3 r_wander1 = particle_random(key, life_id, 4u);
    const float3 r_phase = particle_random(key, life_id, 5u);
    const float3 r_spin = particle_random(key, life_id, 6u);
    const float3 r_color = particle_random(key, life_id, 7u);
    const float3 r_group = particle_random(group_key, uint(max(group_id, 0.0)), 0x9E37u);

    const float lifetime = min(mix(life_min, life_max, r_life.x), period);
    bool alive = age >= 0.0 && age < lifetime && keep > 0.0;
    const float tau = max(age, 0.0);
    const float l = clamp(tau / max(lifetime, 0.0001), 0.0, 1.0);

    float3 origin = float3(0.0);
    float line_angle = 0.0;
    if (point) {
        float3 own = float3(0.0, 0.0, mix(props.area.y, props.area.z, r_spawn.z));
        float3 ctr = float3(0.0, 0.0, mix(props.area.y, props.area.z, r_group.z));
        if (props.area.x > 0.0) {
            const float own_r = props.area.x * sqrt(r_spawn.x);
            const float ctr_r = props.area.x * sqrt(r_group.x);
            own = float3(own_r * sin(PARTICLE_TAU * r_spawn.y), own_r * cos(PARTICLE_TAU * r_spawn.y), own.z);
            ctr = float3(ctr_r * sin(PARTICLE_TAU * r_group.y), ctr_r * cos(PARTICLE_TAU * r_group.y), ctr.z);
        }
        origin = mix(own, ctr, explosiveness);
        if (screen_space) {
            origin = float3(origin.x, 0.0, origin.z + origin.y);
        }
    } else if (line) {
        line_angle = extent.y;
        const float along = (2.0 * r_spawn.x - 1.0) * extent.x;
        origin = float3(along * sin(line_angle), along * cos(line_angle), mix(props.area.y, props.area.z, r_spawn.z));
    } else if (polygon) {
        origin = float3((2.0 * r_spawn.x - 1.0) * extent.x, (2.0 * r_spawn.y - 1.0) * extent.x, mix(props.area.y, props.area.z, r_spawn.z));
    }

    const float flatness = props.cone.y;
    const float azimuth = props.launch.z * (PARTICLE_TAU / 360.0) + line_angle;
    const float elevation = props.launch.w * (PARTICLE_TAU / 360.0);
    const float3 axis = float3(sin(azimuth) * cos(elevation), cos(azimuth) * cos(elevation), sin(elevation));
    const float half_spread = sin(props.cone.x * (PARTICLE_TAU / 720.0));
    const float off_axis = 2.0 * r_launch.x * half_spread * half_spread;
    const float cos_cone = 1.0 - off_axis;
    const float sin_cone = sqrt(max(0.0, off_axis * (2.0 - off_axis)));
    const float3 ref_up = abs(axis.z) < 0.999 ? float3(0.0, 0.0, 1.0) : float3(1.0, 0.0, 0.0);
    const float3 t1 = normalize(cross(ref_up, axis));
    const float3 t2 = cross(axis, t1);
    const float cone_turn = PARTICLE_TAU * r_launch.y;
    float3 launch_dir = cos_cone * axis + sin_cone * (cos(cone_turn) * t1 + sin(cone_turn) * t2);
    launch_dir.z *= 1.0 - flatness;
    const float3 v0 = mix(props.launch.x, props.launch.y, r_launch.z) * launch_dir;
    float3 e0 = particle_direction(r_wander0.x, r_wander0.y);
    float3 e1 = particle_direction(r_wander0.z, r_wander1.x);
    float3 e2 = particle_direction(r_wander1.y, r_wander1.z);
    e0.z *= 1.0 - flatness;
    e1.z *= 1.0 - flatness;
    e2.z *= 1.0 - flatness;

    const float stretch = props.size.w;
    const bool stretched = stretch > 0.0;
    float3 head = particle_motion(props, origin, v0, e0, e1, e2, r_phase, tau);
    float3 tail = stretched ? particle_motion(props, origin, v0, e0, e1, e2, r_phase, max(tau - stretch, 0.0)) : head;
    const float size_units = mix(size_range.x, size_range.y, r_spin.z) * mix(1.0, props.size.z, l);

    float fade = 1.0;
    float altitude = head.z;
    float ground_size = size_units;
    if (line) {
        const float along = abs(dot(head.xy, float2(sin(line_angle), cos(line_angle)))) / max(extent.x, 0.000001);
        alive = alive && along <= 1.0;
        fade *= 1.0 - particle_smooth((along - 0.8) * 5.0);
    }
    if (volume) {
        const float4 pool = (i & 1u) == 0u ? volume_pool0 : volume_pool1;
        const float box_u = max(pool.w * volume_eye.w / scale, 0.000001);
        if (screen_space) {
            const float rel_x = box_u * (fract(r_spawn.x + 0.5 + head.x / box_u) - 0.5);
            const float rel_z = box_u * (fract(r_spawn.z + 0.5 + head.z / box_u) - 0.5);
            const float3 rel = float3(rel_x, 0.0, rel_z);
            tail = rel - float3(head.x - tail.x, 0.0, head.z - tail.z);
            head = rel;
            const float edge = max(abs(rel.x), abs(rel.z)) / (0.5 * box_u);
            fade *= 1.0 - particle_smooth((edge - 0.85) * (1.0 / 0.15));
        } else {
            const float3 window = volume_eye.xyz * (0.4 * box_u);
            const float3 rel = box_u * (fract(r_spawn - pool.xyz + 0.5 + (head - window) / box_u) - 0.5) + window;
            tail = rel - (head - tail);
            head = rel;
            altitude = (volume_weights.z - volume_weights.w) / scale + rel.z;
            ground_size = size_units;
            const float3 in_win = abs(rel - window);
            const float edge = max(max(in_win.x, in_win.y), in_win.z) / (0.5 * box_u);
            fade *= 1.0 - particle_smooth((edge - 0.8) * 5.0);
            fade *= particle_smooth((length(rel) / box_u - 0.02) * (1.0 / 0.06));
        }
    }
    if (!screen_space) {
        if (volume) {
            const float min_h = min(props.area.y, props.area.z);
            const float max_h = max(props.area.y, props.area.z);
            const float floor_t = 1.0 + (altitude - min_h) / max(ground_size, 0.000001);
            alive = alive && floor_t > 0.0;
            fade *= particle_smooth(floor_t);
            if (max_h > min_h) {
                const float ceil_t = 1.0 + (max_h - altitude) / max(ground_size, 0.000001);
                alive = alive && ceil_t > 0.0;
                fade *= particle_smooth(ceil_t);
            }
        } else {
            const float ground = 1.0 + altitude / max(ground_size, 0.000001);
            alive = alive && ground > 0.0;
            fade *= particle_smooth(ground);
        }
    }

    const float4 end_over = float4(
        props.color_end.rgb + base_color.rgb * (1.0 - props.color_end.a),
        props.color_end.a + base_color.a * (1.0 - props.color_end.a)
    );
    float4 color = mix(base_color, end_over, l) * props.sprite.y;
    const float hue = ((2.0 * r_color.x - 1.0) * props.sparkle.z + (2.0 * particle_unit(burst.y) - 1.0) * props.sparkle.w) * (PARTICLE_TAU / 360.0);
    color.rgb = clamp(particle_hue_rotate(color.rgb, hue), float3(0.0), float3(color.a));
    const float fade_in = props.fade_add.x > 0.0 ? particle_smooth(l / props.fade_add.x) : 1.0;
    const float fade_out = props.fade_add.y > 0.0 ? particle_smooth((1.0 - l) / props.fade_add.y) : 1.0;
    const float amount = props.sparkle.x;
    const float wave = 0.5 + 0.5 * sin(PARTICLE_TAU * fract(props.sparkle.y * (1.0 + 0.6 * (r_color.y - 0.5)) * tau + r_color.z));
    const float twinkle = 1.0 - amount + amount * pow(max(wave, 0.0), 1.0 + 3.0 * amount);
    const float strength = fade_in * fade_out * twinkle * keep * fade;

    res.alive = alive && strength > 0.0;
    res.stretched = stretched;
    res.origin = origin;
    res.head = head;
    res.tail = tail;
    res.axis = axis;
    res.size_units = size_units;
    res.strength_pre_vis = strength;
    res.color_pre_strength = color;
    res.additive = clamp(mix(props.fade_add.z, props.fade_add.w, l), 0.0, 1.0);
    res.spin_angle = PARTICLE_TAU * fract(r_spin.x + mix(props.size_spin.z, props.size_spin.w, r_spin.y) * (1.0 / 360.0) * tau);
    return res;
}

static float4 particle_map_quad_offset(
    SimResult sim,
    float sx,
    float sy,
    float half_units
) {
    if (sim.stretched) {
        const float2 delta_en = sim.head.xy - sim.tail.xy;
        const float span_u = length(delta_en);
        if (span_u > 0.0001) {
            const float2 dir_en = delta_en / span_u;
            const float2 perp_en = float2(-dir_en.y, dir_en.x);
            const float along_u = sx < 0.0 ? -half_units : span_u + half_units;
            const float2 off_en = (sim.tail.xy - sim.head.xy) + dir_en * along_u + perp_en * (sy * half_units);
            return float4(off_en.x, off_en.y, along_u / half_units, span_u / half_units);
        }
        return float4(sx * half_units, sy * half_units, sx, 0.0);
    }
    const float c = cos(sim.spin_angle);
    const float s = sin(sim.spin_angle);
    const float rx = c * sx - s * sy;
    const float ry = s * sx + c * sy;
    return float4(rx * half_units, ry * half_units, sx, 0.0);
}

static FragmentStage particle_finalize_billboard(
    device const ParticlePropsUBO& props,
    float4 head_clip,
    float4 tail_clip,
    float sx,
    float sy,
    float4 screen,
    float4 view,
    SimResult sim,
    float blur,
    float extra_fade
) {
    const float raw_px = sim.size_units * view.z * (view.w > 0.5 ? view.x / head_clip.w : 1.0);
    float size_px = min(max(raw_px, props.size_spin.x), props.size_spin.y);
    const float ratio = max(view.y, 0.000001);
    const float2 ndc_head = head_clip.xy / head_clip.w;
    const float2 px_head = ndc_head / screen.xy;
    const float2 px_tail = sim.stretched ? (tail_clip.xy / tail_clip.w) / screen.xy : px_head;
    const float span = length(px_head - px_tail);
    const float floor_px = (sim.stretched ? PARTICLE_STRETCHED_FLOOR : PARTICLE_SPRITE_FLOOR) / ratio;
    float area_fade = extra_fade;
    if (size_px < floor_px) {
        const float s = size_px / floor_px;
        area_fade *= sim.stretched ? s * (span + 0.6283185 * size_px) / (span + 0.6283185 * floor_px) : s * s;
        size_px = floor_px;
    }
    const float strength = sim.strength_pre_vis * area_fade;
    if (strength <= 0.0) {
        return particle_collapsed();
    }
    const float half_px = 0.5 * size_px;
    const float aa = 2.0 / (size_px * ratio);

    float2 px = px_head;
    float4 uv_out;
    if (sim.stretched) {
        const float2 dir = span > 0.001 ? (px_head - px_tail) / span : float2(0.0, -1.0);
        const float along = sx < 0.0 ? -half_px : span + half_px;
        px = px_tail + dir * along + float2(-dir.y, dir.x) * (sy * half_px);
        uv_out = float4(along / half_px, sy, span / half_px, aa);
    } else {
        const float c = cos(sim.spin_angle);
        const float s = sin(sim.spin_angle);
        px = px_head + float2(c * sx - s * sy, s * sx + c * sy) * half_px;
        uv_out = float4(sx, sy, 0.0, aa);
    }
    return {
        .position = float4(px * screen.xy, 0.0, 1.0),
        .uv = uv_out,
        .color = float4(sim.color_pre_strength.rgb * strength, sim.color_pre_strength.a * strength * (1.0 - sim.additive)),
        .look = float2(blur, props.sprite.x),
    };
}
";

/// MSL vertex entry for `org.maplibre.particle-volume`.
pub(crate) const VOLUME_VERTEX: &str = r"
FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {
    device const VolumeDrawUBO& drawable = drawableVector[uboIndex];
    device const ProjectionUBO& projection = projectionVector[uboIndex];
    const float sx = float(vertx.corner.x);
    const float sy = float(vertx.corner.y);
    const float slot_f = vertx.slot;
    const uint i = uint(max(slot_f, 0.0));
    const uint seed = uint(clamp(floor(props.config.x), 0.0, 65535.0));
    const float blur = clamp(props.config.y, 0.0, 1.0);
    const float space = props.config.z;
    const bool screen_space = space < 0.5;
    const bool map_aligned = props.config.w > 0.5 && !screen_space;

    const uint key = particle_hash(uint3(i, seed, 0x5EEDu)).x;
    const SimResult sim = particle_simulate(
        props,
        key,
        key,
        slot_f,
        0.0,
        1.0,
        float2(0.0),
        props.color,
        props.size.xy,
        screen_space,
        drawable.volume_eye,
        drawable.volume_pool0,
        drawable.volume_pool1,
        drawable.volume_weights
    );
    if (!sim.alive) {
        return particle_collapsed();
    }

    float4 head_clip;
    float4 tail_clip;
#if defined(PROJECTION_GLOBE)
    if (drawable.anchor_scale.y > 0.5) {
        const float2 anchor_xy = drawable.anchor_geo.xy;
        const float base_h = drawable.anchor_geo.z;
        const float tu_per_u = drawable.anchor_geo.w;
        const float m_per_u = drawable.anchor_scale.x;
        const float2 head_xy = anchor_xy + float2(sim.head.x * tu_per_u, -sim.head.y * tu_per_u);
        const float2 tail_xy = anchor_xy + float2(sim.tail.x * tu_per_u, -sim.tail.y * tu_per_u);
        head_clip = projectTileWithElevation(head_xy, base_h + sim.head.z * m_per_u, projection);
        tail_clip = projectTileWithElevation(tail_xy, base_h + sim.tail.z * m_per_u, projection);
        if (head_clip.w <= 0.000001 || head_clip.z / head_clip.w > 1.0) {
            return particle_collapsed();
        }
    } else {
        head_clip = drawable.frame_c + sim.head.x * drawable.frame_x + sim.head.y * drawable.frame_y + sim.head.z * drawable.frame_z;
        tail_clip = drawable.frame_c + sim.tail.x * drawable.frame_x + sim.tail.y * drawable.frame_y + sim.tail.z * drawable.frame_z;
    }
#else
    head_clip = drawable.frame_c + sim.head.x * drawable.frame_x + sim.head.y * drawable.frame_y + sim.head.z * drawable.frame_z;
    tail_clip = drawable.frame_c + sim.tail.x * drawable.frame_x + sim.tail.y * drawable.frame_y + sim.tail.z * drawable.frame_z;
#endif

    if (head_clip.w <= 0.000001 || (sim.stretched && !map_aligned && tail_clip.w <= 0.000001)) {
        return particle_collapsed();
    }

    float extra_fade = 1.0;
    if (!screen_space && props.area.w > 0.0) {
        const float4 vanish = sim.axis.x * drawable.frame_x + sim.axis.y * drawable.frame_y + sim.axis.z * drawable.frame_z;
        if (vanish.w > 0.000001) {
            float2 offset = head_clip.xy / head_clip.w - vanish.xy / vanish.w;
            offset.x *= drawable.screen.z / max(drawable.screen.w, 1.0);
            extra_fade *= mix(1.0, particle_smooth((length(offset) - 0.05) * (1.0 / 0.55)), props.area.w);
        }
    }
#if defined(TERRAIN)
    if (!screen_space) {
        const float view_height = paintParams.world_size.y / paintParams.pixel_ratio;
        extra_fade *= ground_visibility(head_clip, view_height, ground_depth);
    }
#endif

    if (map_aligned) {
        const float raw_px = sim.size_units * drawable.view.z * (drawable.view.w > 0.5 ? drawable.view.x / head_clip.w : 1.0);
        const float ratio = max(drawable.view.y, 0.000001);
        const float floor_px = PARTICLE_SPRITE_FLOOR / ratio;
        float size_px = min(max(raw_px, props.size_spin.x), props.size_spin.y);
        if (size_px < floor_px) {
            const float s = size_px / floor_px;
            extra_fade *= s * s;
            size_px = floor_px;
        }
        const float strength = sim.strength_pre_vis * extra_fade;
        if (strength <= 0.0) {
            return particle_collapsed();
        }
        const float aa = 2.0 / (size_px * ratio);
        const float half_units = 0.5 * sim.size_units * size_px / max(raw_px, 0.000001);
        const float4 quad = particle_map_quad_offset(sim, sx, sy, half_units);
        float4 corner_clip;
#if defined(PROJECTION_GLOBE)
        if (drawable.anchor_scale.y > 0.5) {
            const float tu_per_u = drawable.anchor_geo.w;
            const float base_h = drawable.anchor_geo.z;
            const float2 corner_xy = drawable.anchor_geo.xy + float2((sim.head.x + quad.x) * tu_per_u, -(sim.head.y + quad.y) * tu_per_u);
            corner_clip = projectTileWithElevation(corner_xy, base_h + sim.head.z * drawable.anchor_scale.x, projection);
            if (corner_clip.w <= 0.000001) {
                return particle_collapsed();
            }
        } else {
            corner_clip = head_clip + quad.x * drawable.frame_x + quad.y * drawable.frame_y;
            if (corner_clip.w <= 0.000001) {
                return particle_collapsed();
            }
        }
#else
        corner_clip = head_clip + quad.x * drawable.frame_x + quad.y * drawable.frame_y;
        if (corner_clip.w <= 0.000001) {
            return particle_collapsed();
        }
#endif
        return {
            .position = float4(corner_clip.x, corner_clip.y, 0.0, corner_clip.w),
            .uv = float4(quad.z, sy, quad.w, aa),
            .color = float4(sim.color_pre_strength.rgb * strength, sim.color_pre_strength.a * strength * (1.0 - sim.additive)),
            .look = float2(blur, props.sprite.x),
        };
    }

    return particle_finalize_billboard(props, head_clip, tail_clip, sx, sy, drawable.screen, drawable.view, sim, blur, extra_fade);
}
";

/// MSL vertex entry for `org.maplibre.particles`.
pub(crate) const PARTICLES_VERTEX: &str = r"
FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {
    device const ParticlesDrawUBO& drawable = drawableVector[uboIndex];
    device const ProjectionUBO& projection = projectionVector[uboIndex];
    const float sx = float(vertx.corner.x);
    const float sy = float(vertx.corner.y);

#if defined(HAS_UNIFORM_u_density)
    const float density = props.emission.x;
#else
    const float density = unpack_mix_float(vertx.density, drawable.interp.x);
#endif
#if defined(HAS_UNIFORM_u_color)
    const float4 base_color = props.color;
#else
    const float4 base_color = unpack_mix_color(vertx.color, drawable.interp.y);
#endif
#if defined(HAS_UNIFORM_u_size)
    const float2 size_range = props.size.xy;
#else
    const float2 size_range = mix(vertx.size.xy, vertx.size.zw, drawable.interp.z);
#endif
#if defined(HAS_UNIFORM_u_blur)
    const float blur = clamp(props.config.y, 0.0, 1.0);
#else
    const float blur = clamp(unpack_mix_float(vertx.blur, drawable.interp.w), 0.0, 1.0);
#endif

    const uint code = uint(max(vertx.emit_meta.x, 0.0));
    const uint sub_kind = code & 3u;
    const uint slot_u = code >> 2u;
    const uint fseed = uint(max(vertx.emit_meta.y, 0.0));
    const uint layer_seed = uint(clamp(floor(props.config.x), 0.0, 65535.0));
    const uint key = particle_hash(uint3(fseed ^ (layer_seed * 2654435761u), slot_u, sub_kind + 0x13u)).x;
    const uint group_key = sub_kind == 0u ? particle_hash(uint3(fseed ^ (layer_seed * 2654435761u), 0xB0Bu, 0u)).x : key;
    const float canonical_ptu = drawable.tile_scale.y;
    const float keep = particle_feature_keep(density, float(sub_kind), float(slot_u), key, canonical_ptu);
    if (keep <= 0.0) {
        return particle_collapsed();
    }

    const float space = props.config.z;
    const bool screen_space = space < 0.5;
    const bool world_space = space > 1.5;
    const bool map_aligned = props.config.w > 0.5 && !screen_space;

    const float2 anchor = vertx.emit_pos.xy;
    const float ptu = max(drawable.tile_scale.x, 0.000001);
    const float scale = max(props.sprite.z, 0.000001);

    float cos_lat = 1.0;
    if (drawable.tile_geo.z > 0.5) {
        const float wy = clamp(drawable.tile_geo.x + anchor.y * drawable.tile_geo.y, 0.0001, 0.9999);
        const float et = exp(3.14159265 * (1.0 - 2.0 * wy));
        cos_lat = max((2.0 * et) / (et * et + 1.0), 0.001);
    }
    const float tu_per_unit = world_space ? (drawable.tile_scale.z / cos_lat) * scale : ptu * scale;
    const float size_unit = world_space ? (drawable.tile_scale.w / cos_lat) * scale : scale;
    const float perspective = screen_space ? 0.0 : 1.0;
    const float extent_units = vertx.emit_pos.z / max(tu_per_unit, 0.000001);
    const float2 extent = float2(extent_units, vertx.emit_pos.w);

    const SimResult sim = particle_simulate(
        props,
        key,
        group_key,
        float(slot_u),
        1.0 + float(sub_kind),
        keep,
        extent,
        base_color,
        clamp(size_range, float2(0.0), float2(10000.0)),
        screen_space,
        float4(0.0),
        float4(0.0),
        float4(0.0),
        float4(0.0)
    );
    if (!sim.alive) {
        return particle_collapsed();
    }

#if defined(TERRAIN)
    const float ele = vertx.ground_height;
#else
    const float ele = 0.0;
#endif

    const float2 head_tile = anchor + float2(sim.head.x * tu_per_unit, -sim.head.y * tu_per_unit);
    float4 head_clip;
    float4 tail_clip;
    if (screen_space) {
        const float2 spawn_tile = sub_kind == 0u ? anchor : anchor + float2(sim.origin.x * tu_per_unit, -sim.origin.y * tu_per_unit);
        const float4 base_clip = projectTileWithElevation(spawn_tile, ele, projection);
        if (base_clip.w <= 0.000001) {
            return particle_collapsed();
        }
#if defined(PROJECTION_GLOBE)
        if (base_clip.z / base_clip.w > 1.0) {
            return particle_collapsed();
        }
#endif
        const float2 base_ndc = base_clip.xy / base_clip.w;
        const float3 dh = sub_kind == 0u ? sim.head : sim.head - float3(sim.origin.xy, 0.0);
        const float3 dt = sub_kind == 0u ? sim.tail : sim.tail - float3(sim.origin.xy, 0.0);
        head_clip = float4(base_ndc + float2(dh.x * scale * drawable.screen.x, -dh.z * scale * drawable.screen.y), 0.0, 1.0);
        tail_clip = float4(base_ndc + float2(dt.x * scale * drawable.screen.x, -dt.z * scale * drawable.screen.y), 0.0, 1.0);
    } else if (world_space) {
        const float2 tail_tile = anchor + float2(sim.tail.x * tu_per_unit, -sim.tail.y * tu_per_unit);
        head_clip = projectTileWithElevation(head_tile, ele + sim.head.z * scale, projection);
        tail_clip = projectTileWithElevation(tail_tile, ele + sim.tail.z * scale, projection);
    } else {
        const float2 tail_tile = anchor + float2(sim.tail.x * tu_per_unit, -sim.tail.y * tu_per_unit);
        head_clip = projectTileWithElevation(head_tile, ele, projection) + sim.head.z * drawable.up_clip;
        tail_clip = projectTileWithElevation(tail_tile, ele, projection) + sim.tail.z * drawable.up_clip;
    }

    if (head_clip.w <= 0.000001 || (sim.stretched && !map_aligned && tail_clip.w <= 0.000001)) {
        return particle_collapsed();
    }
#if defined(PROJECTION_GLOBE)
    if (!screen_space && head_clip.z / head_clip.w > 1.0) {
        return particle_collapsed();
    }
#endif

    float extra_fade = 1.0;
#if defined(TERRAIN)
    if (!screen_space) {
        const float view_height = paintParams.world_size.y / paintParams.pixel_ratio;
        extra_fade *= ground_visibility(head_clip, view_height, ground_depth);
    }
#endif

    const float4 view_vec = float4(drawable.view.x, drawable.view.y, size_unit, perspective);

    if (map_aligned) {
        const float raw_px = sim.size_units * size_unit * (drawable.view.x / head_clip.w);
        const float ratio = max(drawable.view.y, 0.000001);
        const float floor_px = PARTICLE_SPRITE_FLOOR / ratio;
        float size_px = min(max(raw_px, props.size_spin.x), props.size_spin.y);
        if (size_px < floor_px) {
            const float s = size_px / floor_px;
            extra_fade *= s * s;
            size_px = floor_px;
        }
        const float strength = sim.strength_pre_vis * extra_fade;
        if (strength <= 0.0) {
            return particle_collapsed();
        }
        const float aa = 2.0 / (size_px * ratio);
        const float half_units = 0.5 * sim.size_units * (size_px / max(raw_px, 0.000001));
        const float4 quad = particle_map_quad_offset(sim, sx, sy, half_units);
        const float2 corner_tile = head_tile + float2(quad.x * tu_per_unit, -quad.y * tu_per_unit);
        float4 corner_clip;
        if (world_space) {
            corner_clip = projectTileWithElevation(corner_tile, ele + sim.head.z * scale, projection);
        } else {
            corner_clip = projectTileWithElevation(corner_tile, ele, projection) + sim.head.z * drawable.up_clip;
        }
        if (corner_clip.w <= 0.000001) {
            return particle_collapsed();
        }
        return {
            .position = float4(corner_clip.x, corner_clip.y, 0.0, corner_clip.w),
            .uv = float4(quad.z, sy, quad.w, aa),
            .color = float4(sim.color_pre_strength.rgb * strength, sim.color_pre_strength.a * strength * (1.0 - sim.additive)),
            .look = float2(blur, props.sprite.x),
        };
    }

    return particle_finalize_billboard(props, head_clip, tail_clip, sx, sy, drawable.screen, view_vec, sim, blur, extra_fade);
}
";

/// Shared MSL fragment shader for blurred circles/capsules and optional
/// RGBA/SDF style sprite images.
pub(crate) const FRAGMENT: &str = r"
static float shape_smooth(float x) {
    const float c = clamp(x, 0.0, 1.0);
    return c * c * (3.0 - 2.0 * c);
}

half4 fragment fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {
    const float2 p = in.uv.xy;
    const float aa = max(in.uv.w, 0.0001);
    const float span = max(in.uv.z, 0.0);
    const bool stretched = span > 0.0;
    const float t = stretched ? clamp(p.x / max(span, 0.000001), 0.0, 1.0) : 1.0;
    const float r = length(float2(p.x - clamp(p.x, 0.0, span), p.y));
    const float r_pixel = fwidth(r);
    const float blur = clamp(in.look.x, 0.0, 1.0);
    const float sprite_mode = in.look.y;

    const float2 sprite_uv = stretched ? float2(t, p.y * 0.5 + 0.5) : p * 0.5 + 0.5;
    const float4 texel = sprite_tex.sample(sprite_tex_sampler, sprite_uv, level(0.0));
    const float sdf_gamma = max(fwidth(texel.a) * 0.5, 0.02);

    if (sprite_mode > 0.5) {
        if (any(sprite_uv < float2(0.0)) || any(sprite_uv > float2(1.0))) {
            return half4(0.0);
        }
        if (sprite_mode > 1.5) {
            const float cov = smoothstep(0.75 - sdf_gamma, 0.75 + sdf_gamma, texel.a);
            return half4(in.color * cov);
        }
        return half4(float4(texel.rgb * in.color.rgb, texel.a * in.color.a));
    }

    const float edge = max(blur, max(aa, r_pixel * 0.70710678));
    const float coverage = shape_smooth((1.0 - r) / edge);
    return half4(in.color * coverage);
}
";
