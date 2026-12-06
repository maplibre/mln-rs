//! GLSL 450 (Vulkan, D3D12) and GLSL ES 3.00 (OpenGL, WebGL 2) shaders for
//! `org.maplibre.particles` and `org.maplibre.particle-volume`.

/// Shared GLSL closed-form particle simulation core.
pub(crate) const CORE: &str = r"
const highp float PARTICLE_TAU = 6.283185307179586;
const highp float PARTICLE_W = 4096.0;
const highp float PARTICLE_SPRITE_FLOOR = 4.0;
const highp float PARTICLE_STRETCHED_FLOOR = 2.0;

MLN_LOC(0) out highp vec4 v_uv;
MLN_LOC(1) flat out highp vec4 v_color;
MLN_LOC(2) flat out highp vec2 v_look;

highp uvec3 particle_hash(highp uvec3 v) {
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

highp float particle_unit(highp uint h) {
    return float(h >> 8u) * (1.0 / 16777216.0);
}

highp float particle_weyl(highp uint k) {
    return particle_unit(k * 0x9E3779B9u);
}

highp float particle_smooth(highp float x) {
    highp float c = clamp(x, 0.0, 1.0);
    return c * c * (3.0 - 2.0 * c);
}

highp float particle_prefix(highp float goal, highp float rank, highp float count) {
    highp float ramp = max(1.0, 0.125 * count);
    return clamp((goal - rank - 0.5) / ramp + 0.5, 0.0, 1.0) * clamp(2.0 * goal / ramp, 0.0, 1.0);
}

highp float particle_feature_keep(highp float density, highp float kind_idx, highp float rank, highp uint key, highp float canonical_ptu) {
    highp float d = clamp(density, 0.0, 256.0);
    if (kind_idx < 0.5) {
        return clamp(d - rank, 0.0, 1.0);
    }
    highp float s = 16.0 / max(canonical_ptu, 0.000001);
    highp float share = kind_idx < 1.5 ? d * s * (1.0 / 50.0) : d * s * s * (1.0 / 156.25);
    highp float threshold = particle_unit(particle_hash(uvec3(key, 0x4Bu, 0u)).x);
    return clamp((share - threshold) * 50.0, 0.0, 1.0);
}

highp vec3 particle_random(highp uint key, highp uint cycle, highp uint stream) {
    highp uvec3 h = particle_hash(uvec3(key, cycle, stream));
    return vec3(particle_unit(h.x), particle_unit(h.y), particle_unit(h.z));
}

highp vec3 particle_direction(highp float u, highp float v) {
    highp float z = 2.0 * u - 1.0;
    highp float r = 2.0 * sqrt(max(0.0, u * (1.0 - u)));
    return vec3(r * cos(PARTICLE_TAU * v), r * sin(PARTICLE_TAU * v), z);
}

highp vec2 particle_drag(highp float k, highp float tau) {
    highp float x = k * tau;
    if (x < 0.05) {
        highp float f1 = tau * (1.0 + x * (-0.5 + x * (1.0 / 6.0 + x * (-1.0 / 24.0 + x * (1.0 / 120.0)))));
        highp float f2 = tau * tau * (0.5 + x * (-1.0 / 6.0 + x * (1.0 / 24.0 + x * (-1.0 / 120.0 + x * (1.0 / 720.0)))));
        return vec2(f1, f2);
    }
    highp float f1 = (1.0 - exp(-x)) / k;
    return vec2(f1, (tau - f1) / k);
}

highp vec3 particle_motion(
    highp vec3 origin,
    highp vec3 v0,
    highp vec3 e0,
    highp vec3 e1,
    highp vec3 e2,
    highp vec3 rho,
    highp float tau
) {
    highp vec2 drag = particle_drag(props.cone.w, tau);
    highp vec3 p = origin + vec3(props.air.x, props.air.y, 0.0) * tau + v0 * drag.x;
    p.z -= props.cone.z * drag.y;
    highp float f = props.air.w * tau;
    highp vec3 wander = e0 * (sin(PARTICLE_TAU * fract(f + rho.x)) - sin(PARTICLE_TAU * rho.x));
    wander += e1 * (0.5 * (sin(PARTICLE_TAU * fract(2.17 * f + rho.y)) - sin(PARTICLE_TAU * rho.y)));
    wander += e2 * (0.25 * (sin(PARTICLE_TAU * fract(4.33 * f + rho.z)) - sin(PARTICLE_TAU * rho.z)));
    return p + wander * (props.air.z * (1.0 / 1.75));
}

highp vec3 particle_hue_rotate(highp vec3 rgb, highp float angle) {
    highp float c = cos(angle);
    highp float s = sin(angle);
    highp vec3 k = vec3(0.5773502691896258);
    return rgb * c + cross(k, rgb) * s + k * (dot(k, rgb) * (1.0 - c));
}

void emit_collapsed() {
    gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
    v_uv = vec4(0.0);
    v_color = vec4(0.0);
    v_look = vec2(0.0);
}

struct SimResult {
    bool alive;
    bool stretched;
    highp vec3 origin;
    highp vec3 head;
    highp vec3 tail;
    highp vec3 axis;
    highp float size_units;
    highp float strength_pre_vis;
    highp vec4 color_pre_strength;
    highp float additive;
    highp float spin_angle;
};

SimResult particle_simulate(
    highp uint key,
    highp uint group_key,
    highp float slot_idx,
    highp float kind,
    highp float keep_in,
    highp vec2 extent,
    highp vec4 base_color,
    highp vec2 size_range,
    bool screen_space,
    highp vec4 volume_eye,
    highp vec4 volume_pool0,
    highp vec4 volume_pool1,
    highp vec4 volume_weights
) {
    SimResult res;
    res.alive = false;

    bool volume = kind < 0.5;
    bool point = kind > 0.5 && kind < 1.5;
    bool line = kind > 1.5 && kind < 2.5;
    bool polygon = kind > 2.5;
    highp uint i = uint(max(slot_idx, 0.0));
    highp uint seed = uint(clamp(floor(props.config.x), 0.0, 65535.0));
    highp float count = props.emission.x;
    highp float explosiveness = props.emission.y;
    highp float time = props.emission.w;
    highp float scale = max(props.sprite.z, 0.000001);

    highp float base_phase = particle_unit(particle_hash(uvec3(seed, 0u, 7u)).x);
    highp float phase = 0.0;
    highp float group_phase = 0.0;
    highp float prefix = 1.0;
    if (volume) {
        phase = fract(base_phase + (1.0 - explosiveness) * particle_weyl(i >> 1u));
        group_phase = phase;
        highp float weight = (i & 1u) == 0u ? volume_weights.x : volume_weights.y;
        prefix = particle_prefix(count * weight, float(i >> 1u), count);
    } else if (point) {
        group_phase = particle_unit(group_key);
        phase = fract(group_phase + (1.0 - explosiveness) * particle_weyl(i));
    } else {
        group_phase = particle_unit(key);
        phase = group_phase;
    }
    highp float keep = keep_in * prefix;

    highp float life_max = max(props.timing.x, props.timing.y);
    highp float life_min = min(props.timing.x, props.timing.y);
    highp float interval = props.timing.z < life_max ? life_max : props.timing.z;
    highp float cycles = max(1.0, min(floor(PARTICLE_W / interval + 0.5), floor(PARTICLE_W * 1.00001 / life_max)));
    highp float period = PARTICLE_W / cycles;
    highp float u = time * cycles * (1.0 / PARTICLE_W) + 1.0 - phase;
    highp float cycle = floor(u);
    highp float cycle_id = cycle - cycles * floor((cycle + 0.5) / cycles);
    highp float group_cycle = cycle - (phase < group_phase ? 1.0 : 0.0);
    highp float group_id = group_cycle - cycles * floor((group_cycle + 0.5) / cycles);
    highp uvec3 burst = particle_hash(uvec3(group_key, uint(max(group_id, 0.0)), 0x71u));
    highp float jitter = props.timing.w * particle_unit(burst.x) * max(period - life_max, 0.0);
    highp float age = (u - cycle) * period - jitter;

    highp uint life_id = uint(max(cycle_id, 0.0));
    highp vec3 r_life = particle_random(key, life_id, 0u);
    highp vec3 r_spawn = particle_random(key, life_id, 1u);
    highp vec3 r_launch = particle_random(key, life_id, 2u);
    highp vec3 r_wander0 = particle_random(key, life_id, 3u);
    highp vec3 r_wander1 = particle_random(key, life_id, 4u);
    highp vec3 r_phase = particle_random(key, life_id, 5u);
    highp vec3 r_spin = particle_random(key, life_id, 6u);
    highp vec3 r_color = particle_random(key, life_id, 7u);
    highp vec3 r_group = particle_random(group_key, uint(max(group_id, 0.0)), 0x9E37u);

    highp float lifetime = min(mix(life_min, life_max, r_life.x), period);
    bool alive = age >= 0.0 && age < lifetime && keep > 0.0;
    highp float tau = max(age, 0.0);
    highp float l = clamp(tau / max(lifetime, 0.0001), 0.0, 1.0);

    highp vec3 origin = vec3(0.0);
    highp float line_angle = 0.0;
    if (point) {
        highp vec3 own = vec3(0.0, 0.0, mix(props.area.y, props.area.z, r_spawn.z));
        highp vec3 ctr = vec3(0.0, 0.0, mix(props.area.y, props.area.z, r_group.z));
        if (props.area.x > 0.0) {
            highp float own_r = props.area.x * sqrt(r_spawn.x);
            highp float ctr_r = props.area.x * sqrt(r_group.x);
            own = vec3(own_r * sin(PARTICLE_TAU * r_spawn.y), own_r * cos(PARTICLE_TAU * r_spawn.y), own.z);
            ctr = vec3(ctr_r * sin(PARTICLE_TAU * r_group.y), ctr_r * cos(PARTICLE_TAU * r_group.y), ctr.z);
        }
        origin = mix(own, ctr, explosiveness);
        if (screen_space) {
            origin = vec3(origin.x, 0.0, origin.z + origin.y);
        }
    } else if (line) {
        line_angle = extent.y;
        highp float along = (2.0 * r_spawn.x - 1.0) * extent.x;
        origin = vec3(along * sin(line_angle), along * cos(line_angle), mix(props.area.y, props.area.z, r_spawn.z));
    } else if (polygon) {
        origin = vec3((2.0 * r_spawn.x - 1.0) * extent.x, (2.0 * r_spawn.y - 1.0) * extent.x, mix(props.area.y, props.area.z, r_spawn.z));
    }

    highp float flatness = props.cone.y;
    highp float azimuth = props.launch.z * (PARTICLE_TAU / 360.0) + line_angle;
    highp float elevation = props.launch.w * (PARTICLE_TAU / 360.0);
    highp vec3 axis = vec3(sin(azimuth) * cos(elevation), cos(azimuth) * cos(elevation), sin(elevation));
    highp float half_spread = sin(props.cone.x * (PARTICLE_TAU / 720.0));
    highp float off_axis = 2.0 * r_launch.x * half_spread * half_spread;
    highp float cos_cone = 1.0 - off_axis;
    highp float sin_cone = sqrt(max(0.0, off_axis * (2.0 - off_axis)));
    highp vec3 ref_up = abs(axis.z) < 0.999 ? vec3(0.0, 0.0, 1.0) : vec3(1.0, 0.0, 0.0);
    highp vec3 t1 = normalize(cross(ref_up, axis));
    highp vec3 t2 = cross(axis, t1);
    highp float cone_turn = PARTICLE_TAU * r_launch.y;
    highp vec3 launch_dir = cos_cone * axis + sin_cone * (cos(cone_turn) * t1 + sin(cone_turn) * t2);
    launch_dir.z *= 1.0 - flatness;
    highp vec3 v0 = mix(props.launch.x, props.launch.y, r_launch.z) * launch_dir;
    highp vec3 e0 = particle_direction(r_wander0.x, r_wander0.y);
    highp vec3 e1 = particle_direction(r_wander0.z, r_wander1.x);
    highp vec3 e2 = particle_direction(r_wander1.y, r_wander1.z);
    e0.z *= 1.0 - flatness;
    e1.z *= 1.0 - flatness;
    e2.z *= 1.0 - flatness;

    highp float stretch = props.size.w;
    bool stretched = stretch > 0.0;
    highp vec3 head = particle_motion(origin, v0, e0, e1, e2, r_phase, tau);
    highp vec3 tail = stretched ? particle_motion(origin, v0, e0, e1, e2, r_phase, max(tau - stretch, 0.0)) : head;
    highp float size_units = mix(size_range.x, size_range.y, r_spin.z) * mix(1.0, props.size.z, l);

    highp float fade = 1.0;
    highp float altitude = head.z;
    highp float ground_size = size_units;
    if (line) {
        highp float along = abs(dot(head.xy, vec2(sin(line_angle), cos(line_angle)))) / max(extent.x, 0.000001);
        alive = alive && along <= 1.0;
        fade *= 1.0 - particle_smooth((along - 0.8) * 5.0);
    }
    if (volume) {
        highp vec4 pool = (i & 1u) == 0u ? volume_pool0 : volume_pool1;
        highp float box_u = max(pool.w * volume_eye.w / scale, 0.000001);
        if (screen_space) {
            highp float rel_x = box_u * (fract(r_spawn.x + 0.5 + head.x / box_u) - 0.5);
            highp float rel_z = box_u * (fract(r_spawn.z + 0.5 + head.z / box_u) - 0.5);
            highp vec3 rel = vec3(rel_x, 0.0, rel_z);
            tail = rel - vec3(head.x - tail.x, 0.0, head.z - tail.z);
            head = rel;
            highp float edge = max(abs(rel.x), abs(rel.z)) / (0.5 * box_u);
            fade *= 1.0 - particle_smooth((edge - 0.85) * (1.0 / 0.15));
        } else {
            highp vec3 window = volume_eye.xyz * (0.4 * box_u);
            highp vec3 rel = box_u * (fract(r_spawn - pool.xyz + 0.5 + (head - window) / box_u) - 0.5) + window;
            tail = rel - (head - tail);
            head = rel;
            altitude = (volume_weights.z - volume_weights.w) / scale + rel.z;
            ground_size = size_units;
            highp vec3 in_win = abs(rel - window);
            highp float edge = max(max(in_win.x, in_win.y), in_win.z) / (0.5 * box_u);
            fade *= 1.0 - particle_smooth((edge - 0.8) * 5.0);
            fade *= particle_smooth((length(rel) / box_u - 0.02) * (1.0 / 0.06));
        }
    }
    if (!screen_space) {
        if (volume) {
            highp float min_h = min(props.area.y, props.area.z);
            highp float max_h = max(props.area.y, props.area.z);
            highp float floor_t = 1.0 + (altitude - min_h) / max(ground_size, 0.000001);
            alive = alive && floor_t > 0.0;
            fade *= particle_smooth(floor_t);
            if (max_h > min_h) {
                highp float ceil_t = 1.0 + (max_h - altitude) / max(ground_size, 0.000001);
                alive = alive && ceil_t > 0.0;
                fade *= particle_smooth(ceil_t);
            }
        } else {
            highp float ground = 1.0 + altitude / max(ground_size, 0.000001);
            alive = alive && ground > 0.0;
            fade *= particle_smooth(ground);
        }
    }

    highp vec4 end_over = vec4(
        props.color_end.rgb + base_color.rgb * (1.0 - props.color_end.a),
        props.color_end.a + base_color.a * (1.0 - props.color_end.a)
    );
    highp vec4 color = mix(base_color, end_over, l) * props.sprite.y;
    highp float hue = ((2.0 * r_color.x - 1.0) * props.sparkle.z + (2.0 * particle_unit(burst.y) - 1.0) * props.sparkle.w) * (PARTICLE_TAU / 360.0);
    color.rgb = clamp(particle_hue_rotate(color.rgb, hue), vec3(0.0), vec3(color.a));
    highp float fade_in = props.fade_add.x > 0.0 ? particle_smooth(l / props.fade_add.x) : 1.0;
    highp float fade_out = props.fade_add.y > 0.0 ? particle_smooth((1.0 - l) / props.fade_add.y) : 1.0;
    highp float amount = props.sparkle.x;
    highp float wave = 0.5 + 0.5 * sin(PARTICLE_TAU * fract(props.sparkle.y * (1.0 + 0.6 * (r_color.y - 0.5)) * tau + r_color.z));
    highp float twinkle = 1.0 - amount + amount * pow(max(wave, 0.0), 1.0 + 3.0 * amount);
    highp float strength = fade_in * fade_out * twinkle * keep * fade;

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

highp vec4 particle_map_quad_offset(
    SimResult sim,
    highp float sx,
    highp float sy,
    highp float half_units
) {
    if (sim.stretched) {
        highp vec2 delta_en = sim.head.xy - sim.tail.xy;
        highp float span_u = length(delta_en);
        if (span_u > 0.0001) {
            highp vec2 dir_en = delta_en / span_u;
            highp vec2 perp_en = vec2(-dir_en.y, dir_en.x);
            highp float along_u = sx < 0.0 ? -half_units : span_u + half_units;
            highp vec2 off_en = (sim.tail.xy - sim.head.xy) + dir_en * along_u + perp_en * (sy * half_units);
            return vec4(off_en.x, off_en.y, along_u / half_units, span_u / half_units);
        }
        return vec4(sx * half_units, sy * half_units, sx, 0.0);
    }
    highp float c = cos(sim.spin_angle);
    highp float s = sin(sim.spin_angle);
    highp float rx = c * sx - s * sy;
    highp float ry = s * sx + c * sy;
    return vec4(rx * half_units, ry * half_units, sx, 0.0);
}

void emit_billboard(
    highp vec4 head_clip,
    highp vec4 tail_clip,
    highp float sx,
    highp float sy,
    highp vec4 screen,
    highp vec4 view,
    SimResult sim,
    highp float blur,
    highp float extra_fade
) {
    highp float raw_px = sim.size_units * view.z * (view.w > 0.5 ? view.x / head_clip.w : 1.0);
    highp float size_px = min(max(raw_px, props.size_spin.x), props.size_spin.y);
    highp float ratio = max(view.y, 0.000001);
    highp vec2 ndc_head = head_clip.xy / head_clip.w;
    highp vec2 px_head = ndc_head / screen.xy;
    highp vec2 px_tail = sim.stretched ? (tail_clip.xy / tail_clip.w) / screen.xy : px_head;
    highp float span = length(px_head - px_tail);
    highp float floor_px = (sim.stretched ? PARTICLE_STRETCHED_FLOOR : PARTICLE_SPRITE_FLOOR) / ratio;
    highp float area_fade = extra_fade;
    if (size_px < floor_px) {
        highp float s = size_px / floor_px;
        area_fade *= sim.stretched ? s * (span + 0.6283185 * size_px) / (span + 0.6283185 * floor_px) : s * s;
        size_px = floor_px;
    }
    highp float strength = sim.strength_pre_vis * area_fade;
    if (strength <= 0.0) {
        emit_collapsed();
        return;
    }
    highp float half_px = 0.5 * size_px;
    highp float aa = 2.0 / (size_px * ratio);

    highp vec2 px = px_head;
    if (sim.stretched) {
        highp vec2 dir = span > 0.001 ? (px_head - px_tail) / span : vec2(0.0, -1.0);
        highp float along = sx < 0.0 ? -half_px : span + half_px;
        px = px_tail + dir * along + vec2(-dir.y, dir.x) * (sy * half_px);
        v_uv = vec4(along / half_px, sy, span / half_px, aa);
    } else {
        highp float c = cos(sim.spin_angle);
        highp float s = sin(sim.spin_angle);
        px = px_head + vec2(c * sx - s * sy, s * sx + c * sy) * half_px;
        v_uv = vec4(sx, sy, 0.0, aa);
    }
    v_color = vec4(sim.color_pre_strength.rgb * strength, sim.color_pre_strength.a * strength * (1.0 - sim.additive));
    v_look = vec2(blur, props.sprite.x);
    gl_Position = vec4(px * screen.xy, 0.0, 1.0);
}
";

/// GLSL vertex entry for `org.maplibre.particle-volume`.
pub(crate) const VOLUME_VERTEX: &str = r"
void main() {
    highp float sx = float(a_corner.x);
    highp float sy = float(a_corner.y);
    highp float slot_f = a_slot;
    highp uint i = uint(max(slot_f, 0.0));
    highp uint seed = uint(clamp(floor(props.config.x), 0.0, 65535.0));
    highp float blur = clamp(props.config.y, 0.0, 1.0);
    highp float space = props.config.z;
    bool screen_space = space < 0.5;
    bool map_aligned = props.config.w > 0.5 && !screen_space;

    highp uint key = particle_hash(uvec3(i, seed, 0x5EEDu)).x;
    SimResult sim = particle_simulate(
        key,
        key,
        slot_f,
        0.0,
        1.0,
        vec2(0.0),
        props.color,
        props.size.xy,
        screen_space,
        MLN_ELEM(drawableVector).volume_eye,
        MLN_ELEM(drawableVector).volume_pool0,
        MLN_ELEM(drawableVector).volume_pool1,
        MLN_ELEM(drawableVector).volume_weights
    );
    if (!sim.alive) {
        emit_collapsed();
        return;
    }

    highp vec4 frame_c = MLN_ELEM(drawableVector).frame_c;
    highp vec4 frame_x = MLN_ELEM(drawableVector).frame_x;
    highp vec4 frame_y = MLN_ELEM(drawableVector).frame_y;
    highp vec4 frame_z = MLN_ELEM(drawableVector).frame_z;
    highp vec4 screen = MLN_ELEM(drawableVector).screen;
    highp vec4 view = MLN_ELEM(drawableVector).view;
    highp vec4 anchor_geo = MLN_ELEM(drawableVector).anchor_geo;
    highp vec4 anchor_scale = MLN_ELEM(drawableVector).anchor_scale;

    highp vec4 head_clip;
    highp vec4 tail_clip;
#ifdef PROJECTION_GLOBE
    if (anchor_scale.y > 0.5) {
        highp vec2 anchor_xy = anchor_geo.xy;
        highp float base_h = anchor_geo.z;
        highp float tu_per_u = anchor_geo.w;
        highp float m_per_u = anchor_scale.x;
        highp vec2 head_xy = anchor_xy + vec2(sim.head.x * tu_per_u, -sim.head.y * tu_per_u);
        highp vec2 tail_xy = anchor_xy + vec2(sim.tail.x * tu_per_u, -sim.tail.y * tu_per_u);
        head_clip = projectTileWithElevation(head_xy, base_h + sim.head.z * m_per_u);
        tail_clip = projectTileWithElevation(tail_xy, base_h + sim.tail.z * m_per_u);
        if (head_clip.w <= 0.000001 || head_clip.z / head_clip.w > 1.0) {
            emit_collapsed();
            return;
        }
    } else {
        head_clip = frame_c + sim.head.x * frame_x + sim.head.y * frame_y + sim.head.z * frame_z;
        tail_clip = frame_c + sim.tail.x * frame_x + sim.tail.y * frame_y + sim.tail.z * frame_z;
    }
#else
    head_clip = frame_c + sim.head.x * frame_x + sim.head.y * frame_y + sim.head.z * frame_z;
    tail_clip = frame_c + sim.tail.x * frame_x + sim.tail.y * frame_y + sim.tail.z * frame_z;
#endif

    if (head_clip.w <= 0.000001 || (sim.stretched && !map_aligned && tail_clip.w <= 0.000001)) {
        emit_collapsed();
        return;
    }

    highp float extra_fade = 1.0;
    if (!screen_space && props.area.w > 0.0) {
        highp vec4 vanish = sim.axis.x * frame_x + sim.axis.y * frame_y + sim.axis.z * frame_z;
        if (vanish.w > 0.000001) {
            highp vec2 offset = head_clip.xy / head_clip.w - vanish.xy / vanish.w;
            offset.x *= screen.z / max(screen.w, 1.0);
            extra_fade *= mix(1.0, particle_smooth((length(offset) - 0.05) * (1.0 / 0.55)), props.area.w);
        }
    }
#ifdef TERRAIN
    if (!screen_space) {
        highp float view_height = paintParams.world_size.y / paintParams.pixel_ratio;
        extra_fade *= ground_visibility(head_clip, view_height);
    }
#endif

    if (map_aligned) {
        highp float raw_px = sim.size_units * view.z * (view.w > 0.5 ? view.x / head_clip.w : 1.0);
        highp float ratio = max(view.y, 0.000001);
        highp float floor_px = PARTICLE_SPRITE_FLOOR / ratio;
        highp float size_px = min(max(raw_px, props.size_spin.x), props.size_spin.y);
        if (size_px < floor_px) {
            highp float s = size_px / floor_px;
            extra_fade *= s * s;
            size_px = floor_px;
        }
        highp float strength = sim.strength_pre_vis * extra_fade;
        if (strength <= 0.0) {
            emit_collapsed();
            return;
        }
        highp float aa = 2.0 / (size_px * ratio);
        highp float half_units = 0.5 * sim.size_units * size_px / max(raw_px, 0.000001);
        highp vec4 quad = particle_map_quad_offset(sim, sx, sy, half_units);
        highp vec4 corner_clip;
#ifdef PROJECTION_GLOBE
        if (anchor_scale.y > 0.5) {
            highp float tu_per_u = anchor_geo.w;
            highp float base_h = anchor_geo.z;
            highp vec2 corner_xy = anchor_geo.xy + vec2((sim.head.x + quad.x) * tu_per_u, -(sim.head.y + quad.y) * tu_per_u);
            corner_clip = projectTileWithElevation(corner_xy, base_h + sim.head.z * anchor_scale.x);
            if (corner_clip.w <= 0.000001) {
                emit_collapsed();
                return;
            }
        } else {
            corner_clip = head_clip + quad.x * frame_x + quad.y * frame_y;
            if (corner_clip.w <= 0.000001) {
                emit_collapsed();
                return;
            }
        }
#else
        corner_clip = head_clip + quad.x * frame_x + quad.y * frame_y;
        if (corner_clip.w <= 0.000001) {
            emit_collapsed();
            return;
        }
#endif
        gl_Position = vec4(corner_clip.x, corner_clip.y, 0.0, corner_clip.w);
        v_uv = vec4(quad.z, sy, quad.w, aa);
        v_color = vec4(sim.color_pre_strength.rgb * strength, sim.color_pre_strength.a * strength * (1.0 - sim.additive));
        v_look = vec2(blur, props.sprite.x);
        return;
    }

    emit_billboard(head_clip, tail_clip, sx, sy, screen, view, sim, blur, extra_fade);
}
";

/// GLSL vertex entry for `org.maplibre.particles`.
pub(crate) const PARTICLES_VERTEX: &str = r"
void main() {
    highp vec4 up_clip = MLN_ELEM(drawableVector).up_clip;
    highp vec4 screen = MLN_ELEM(drawableVector).screen;
    highp vec4 view = MLN_ELEM(drawableVector).view;
    highp vec4 tile_scale = MLN_ELEM(drawableVector).tile_scale;
    highp vec4 tile_geo = MLN_ELEM(drawableVector).tile_geo;
    highp vec4 interp = MLN_ELEM(drawableVector).interp;
    highp float sx = float(a_corner.x);
    highp float sy = float(a_corner.y);

#ifdef HAS_UNIFORM_u_density
    highp float density = props.emission.x;
#else
    highp float density = unpack_mix_float(a_density, interp.x);
#endif
#ifdef HAS_UNIFORM_u_color
    highp vec4 base_color = props.color;
#else
    highp vec4 base_color = unpack_mix_color(a_color, interp.y);
#endif
#ifdef HAS_UNIFORM_u_size
    highp vec2 size_range = props.size.xy;
#else
    highp vec2 size_range = mix(a_size.xy, a_size.zw, interp.z);
#endif
#ifdef HAS_UNIFORM_u_blur
    highp float blur = clamp(props.config.y, 0.0, 1.0);
#else
    highp float blur = clamp(unpack_mix_float(a_blur, interp.w), 0.0, 1.0);
#endif

    highp uint code = uint(max(a_emit_meta.x, 0.0));
    highp uint sub_kind = code & 3u;
    highp uint slot_u = code >> 2u;
    highp uint fseed = uint(max(a_emit_meta.y, 0.0));
    highp uint layer_seed = uint(clamp(floor(props.config.x), 0.0, 65535.0));
    highp uint key = particle_hash(uvec3(fseed ^ (layer_seed * 2654435761u), slot_u, sub_kind + 0x13u)).x;
    highp uint group_key = sub_kind == 0u ? particle_hash(uvec3(fseed ^ (layer_seed * 2654435761u), 0xB0Bu, 0u)).x : key;
    highp float canonical_ptu = tile_scale.y;
    highp float keep = particle_feature_keep(density, float(sub_kind), float(slot_u), key, canonical_ptu);
    if (keep <= 0.0) {
        emit_collapsed();
        return;
    }

    highp float space = props.config.z;
    bool screen_space = space < 0.5;
    bool world_space = space > 1.5;
    bool map_aligned = props.config.w > 0.5 && !screen_space;

    highp vec2 anchor = a_emit_pos.xy;
    highp float ptu = max(tile_scale.x, 0.000001);
    highp float scale = max(props.sprite.z, 0.000001);

    highp float cos_lat = 1.0;
    if (tile_geo.z > 0.5) {
        highp float wy = clamp(tile_geo.x + anchor.y * tile_geo.y, 0.0001, 0.9999);
        highp float et = exp(3.14159265 * (1.0 - 2.0 * wy));
        cos_lat = max((2.0 * et) / (et * et + 1.0), 0.001);
    }
    highp float tu_per_unit = world_space ? (tile_scale.z / cos_lat) * scale : ptu * scale;
    highp float size_unit = world_space ? (tile_scale.w / cos_lat) * scale : scale;
    highp float perspective = screen_space ? 0.0 : 1.0;
    highp float extent_units = a_emit_pos.z / max(tu_per_unit, 0.000001);
    highp vec2 extent = vec2(extent_units, a_emit_pos.w);

    SimResult sim = particle_simulate(
        key,
        group_key,
        float(slot_u),
        1.0 + float(sub_kind),
        keep,
        extent,
        base_color,
        clamp(size_range, vec2(0.0), vec2(10000.0)),
        screen_space,
        vec4(0.0),
        vec4(0.0),
        vec4(0.0),
        vec4(0.0)
    );
    if (!sim.alive) {
        emit_collapsed();
        return;
    }

#ifdef TERRAIN
    highp float ele = a_ground_height;
#else
    highp float ele = 0.0;
#endif

    highp vec2 head_tile = anchor + vec2(sim.head.x * tu_per_unit, -sim.head.y * tu_per_unit);
    highp vec4 head_clip;
    highp vec4 tail_clip;
    if (screen_space) {
        highp vec2 spawn_tile = sub_kind == 0u ? anchor : anchor + vec2(sim.origin.x * tu_per_unit, -sim.origin.y * tu_per_unit);
        highp vec4 base_clip = projectTileWithElevation(spawn_tile, ele);
        if (base_clip.w <= 0.000001) {
            emit_collapsed();
            return;
        }
#ifdef PROJECTION_GLOBE
        if (base_clip.z / base_clip.w > 1.0) {
            emit_collapsed();
            return;
        }
#endif
        highp vec2 base_ndc = base_clip.xy / base_clip.w;
        highp vec3 dh = sub_kind == 0u ? sim.head : sim.head - vec3(sim.origin.xy, 0.0);
        highp vec3 dt = sub_kind == 0u ? sim.tail : sim.tail - vec3(sim.origin.xy, 0.0);
        head_clip = vec4(base_ndc + vec2(dh.x * scale * screen.x, -dh.z * scale * screen.y), 0.0, 1.0);
        tail_clip = vec4(base_ndc + vec2(dt.x * scale * screen.x, -dt.z * scale * screen.y), 0.0, 1.0);
    } else if (world_space) {
        highp vec2 tail_tile = anchor + vec2(sim.tail.x * tu_per_unit, -sim.tail.y * tu_per_unit);
        head_clip = projectTileWithElevation(head_tile, ele + sim.head.z * scale);
        tail_clip = projectTileWithElevation(tail_tile, ele + sim.tail.z * scale);
    } else {
        highp vec2 tail_tile = anchor + vec2(sim.tail.x * tu_per_unit, -sim.tail.y * tu_per_unit);
        head_clip = projectTileWithElevation(head_tile, ele) + sim.head.z * up_clip;
        tail_clip = projectTileWithElevation(tail_tile, ele) + sim.tail.z * up_clip;
    }

    if (head_clip.w <= 0.000001 || (sim.stretched && !map_aligned && tail_clip.w <= 0.000001)) {
        emit_collapsed();
        return;
    }
#ifdef PROJECTION_GLOBE
    if (!screen_space && head_clip.z / head_clip.w > 1.0) {
        emit_collapsed();
        return;
    }
#endif

    highp float extra_fade = 1.0;
#ifdef TERRAIN
    if (!screen_space) {
        highp float view_height = paintParams.world_size.y / paintParams.pixel_ratio;
        extra_fade *= ground_visibility(head_clip, view_height);
    }
#endif

    highp vec4 view_vec = vec4(view.x, view.y, size_unit, perspective);

    if (map_aligned) {
        highp float raw_px = sim.size_units * size_unit * (view.x / head_clip.w);
        highp float ratio = max(view.y, 0.000001);
        highp float floor_px = PARTICLE_SPRITE_FLOOR / ratio;
        highp float size_px = min(max(raw_px, props.size_spin.x), props.size_spin.y);
        if (size_px < floor_px) {
            highp float s = size_px / floor_px;
            extra_fade *= s * s;
            size_px = floor_px;
        }
        highp float strength = sim.strength_pre_vis * extra_fade;
        if (strength <= 0.0) {
            emit_collapsed();
            return;
        }
        highp float aa = 2.0 / (size_px * ratio);
        highp float half_units = 0.5 * sim.size_units * (size_px / max(raw_px, 0.000001));
        highp vec4 quad = particle_map_quad_offset(sim, sx, sy, half_units);
        highp vec2 corner_tile = head_tile + vec2(quad.x * tu_per_unit, -quad.y * tu_per_unit);
        highp vec4 corner_clip;
        if (world_space) {
            corner_clip = projectTileWithElevation(corner_tile, ele + sim.head.z * scale);
        } else {
            corner_clip = projectTileWithElevation(corner_tile, ele) + sim.head.z * up_clip;
        }
        if (corner_clip.w <= 0.000001) {
            emit_collapsed();
            return;
        }
        gl_Position = vec4(corner_clip.x, corner_clip.y, 0.0, corner_clip.w);
        v_uv = vec4(quad.z, sy, quad.w, aa);
        v_color = vec4(sim.color_pre_strength.rgb * strength, sim.color_pre_strength.a * strength * (1.0 - sim.additive));
        v_look = vec2(blur, props.sprite.x);
        return;
    }

    emit_billboard(head_clip, tail_clip, sx, sy, screen, view_vec, sim, blur, extra_fade);
}
";

/// Shared GLSL fragment shader for blurred circles/capsules and optional
/// RGBA/SDF style sprite images.
pub(crate) const FRAGMENT: &str = r"
MLN_LOC(0) in highp vec4 v_uv;
MLN_LOC(1) flat in highp vec4 v_color;
MLN_LOC(2) flat in highp vec2 v_look;

highp float shape_smooth(highp float x) {
    highp float c = clamp(x, 0.0, 1.0);
    return c * c * (3.0 - 2.0 * c);
}

void main() {
    highp vec2 p = v_uv.xy;
    highp float aa = max(v_uv.w, 0.0001);
    highp float span = max(v_uv.z, 0.0);
    bool stretched = span > 0.0;
    highp float t = stretched ? clamp(p.x / max(span, 0.000001), 0.0, 1.0) : 1.0;
    highp float r = length(vec2(p.x - clamp(p.x, 0.0, span), p.y));
    highp float r_pixel = fwidth(r);
    highp float blur = clamp(v_look.x, 0.0, 1.0);
    highp float sprite_mode = v_look.y;

    highp vec2 sprite_uv = stretched ? vec2(t, p.y * 0.5 + 0.5) : p * 0.5 + 0.5;
    highp vec4 texel = textureLod(u_sprite_tex, sprite_uv, 0.0);
    highp float sdf_gamma = max(fwidth(texel.a) * 0.5, 0.02);

    if (sprite_mode > 0.5) {
        if (any(lessThan(sprite_uv, vec2(0.0))) || any(greaterThan(sprite_uv, vec2(1.0)))) {
            fragColor = vec4(0.0);
            return;
        }
        if (sprite_mode > 1.5) {
            highp float cov = smoothstep(0.75 - sdf_gamma, 0.75 + sdf_gamma, texel.a);
            fragColor = v_color * cov;
            return;
        }
        fragColor = vec4(texel.rgb * v_color.rgb, texel.a * v_color.a);
        return;
    }

    highp float edge = max(blur, max(aa, r_pixel * 0.70710678));
    highp float coverage = shape_smooth((1.0 - r) / edge);
    fragColor = v_color * coverage;
}
";
