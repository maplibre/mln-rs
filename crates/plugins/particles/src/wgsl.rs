//! WGSL shaders for `org.maplibre.particles` and
//! `org.maplibre.particle-volume`.

/// Shared WGSL closed-form particle simulation core (compiled into both
/// `ParticleVolumeShader` and `ParticlesShader` vertex stages).
pub(crate) const CORE: &str = r"
const PARTICLE_TAU: f32 = 6.283185307179586;
const PARTICLE_W: f32 = 4096.0;
const PARTICLE_SPRITE_FLOOR: f32 = 4.0;
const PARTICLE_STRETCHED_FLOOR: f32 = 2.0;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec4<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>,
    @location(2) @interpolate(flat) look: vec2<f32>,
};

fn particle_hash(v_in: vec3<u32>) -> vec3<u32> {
    var v = v_in * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v = v ^ (v >> vec3<u32>(16u));
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return v;
}

fn particle_unit(h: u32) -> f32 {
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

fn particle_weyl(k: u32) -> f32 {
    return particle_unit(k * 0x9E3779B9u);
}

fn particle_smooth(x: f32) -> f32 {
    let c = clamp(x, 0.0, 1.0);
    return c * c * (3.0 - 2.0 * c);
}

fn particle_prefix(goal: f32, rank: f32, count: f32) -> f32 {
    let ramp = max(1.0, 0.125 * count);
    return clamp((goal - rank - 0.5) / ramp + 0.5, 0.0, 1.0) * clamp(2.0 * goal / ramp, 0.0, 1.0);
}

fn particle_feature_keep(density: f32, kind_idx: f32, rank: f32, key: u32, canonical_ptu: f32) -> f32 {
    let d = clamp(density, 0.0, 256.0);
    if (kind_idx < 0.5) {
        return clamp(d - rank, 0.0, 1.0);
    }
    let s = 16.0 / max(canonical_ptu, 0.000001);
    let share = select(d * s * s * (1.0 / 156.25), d * s * (1.0 / 50.0), kind_idx < 1.5);
    let threshold = particle_unit(particle_hash(vec3<u32>(key, 0x4Bu, 0u)).x);
    return clamp((share - threshold) * 50.0, 0.0, 1.0);
}

fn particle_random(key: u32, cycle: u32, stream: u32) -> vec3<f32> {
    let h = particle_hash(vec3<u32>(key, cycle, stream));
    return vec3<f32>(particle_unit(h.x), particle_unit(h.y), particle_unit(h.z));
}

fn particle_direction(u: f32, v: f32) -> vec3<f32> {
    let z = 2.0 * u - 1.0;
    let r = 2.0 * sqrt(max(0.0, u * (1.0 - u)));
    return vec3<f32>(r * cos(PARTICLE_TAU * v), r * sin(PARTICLE_TAU * v), z);
}

fn particle_drag(k: f32, tau: f32) -> vec2<f32> {
    let x = k * tau;
    if (x < 0.05) {
        let f1 = tau * (1.0 + x * (-0.5 + x * (1.0 / 6.0 + x * (-1.0 / 24.0 + x * (1.0 / 120.0)))));
        let f2 = tau * tau * (0.5 + x * (-1.0 / 6.0 + x * (1.0 / 24.0 + x * (-1.0 / 120.0 + x * (1.0 / 720.0)))));
        return vec2<f32>(f1, f2);
    }
    let f1 = (1.0 - exp(-x)) / k;
    return vec2<f32>(f1, (tau - f1) / k);
}

fn particle_motion(
    origin: vec3<f32>,
    v0: vec3<f32>,
    e0: vec3<f32>,
    e1: vec3<f32>,
    e2: vec3<f32>,
    rho: vec3<f32>,
    tau: f32,
) -> vec3<f32> {
    let drag = particle_drag(props.cone.w, tau);
    var p = origin + vec3<f32>(props.air.x, props.air.y, 0.0) * tau + v0 * drag.x;
    p.z -= props.cone.z * drag.y;
    let f = props.air.w * tau;
    var wander = e0 * (sin(PARTICLE_TAU * fract(f + rho.x)) - sin(PARTICLE_TAU * rho.x));
    wander += e1 * (0.5 * (sin(PARTICLE_TAU * fract(2.17 * f + rho.y)) - sin(PARTICLE_TAU * rho.y)));
    wander += e2 * (0.25 * (sin(PARTICLE_TAU * fract(4.33 * f + rho.z)) - sin(PARTICLE_TAU * rho.z)));
    return p + wander * (props.air.z * (1.0 / 1.75));
}

fn particle_hue_rotate(rgb: vec3<f32>, angle: f32) -> vec3<f32> {
    let c = cos(angle);
    let s = sin(angle);
    let k = vec3<f32>(0.5773502691896258);
    return rgb * c + cross(k, rgb) * s + k * (dot(k, rgb) * (1.0 - c));
}

fn particle_collapsed() -> VertexOutput {
    var o: VertexOutput;
    o.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    o.uv = vec4<f32>(0.0);
    o.color = vec4<f32>(0.0);
    o.look = vec2<f32>(0.0);
    return o;
}

struct SimResult {
    alive: bool,
    stretched: bool,
    origin: vec3<f32>,
    head: vec3<f32>,
    tail: vec3<f32>,
    axis: vec3<f32>,
    size_units: f32,
    strength_pre_vis: f32,
    color_pre_strength: vec4<f32>,
    additive: f32,
    spin_angle: f32,
};

fn particle_simulate(
    key: u32,
    group_key: u32,
    slot_idx: f32,
    kind: f32,
    keep_in: f32,
    extent: vec2<f32>,
    base_color: vec4<f32>,
    size_range: vec2<f32>,
    screen_space: bool,
    volume_eye: vec4<f32>,
    volume_pool0: vec4<f32>,
    volume_pool1: vec4<f32>,
    volume_weights: vec4<f32>,
) -> SimResult {
    var res: SimResult;
    res.alive = false;

    let volume = kind < 0.5;
    let point = kind > 0.5 && kind < 1.5;
    let line = kind > 1.5 && kind < 2.5;
    let polygon = kind > 2.5;
    let i = u32(max(slot_idx, 0.0));
    let seed = u32(clamp(floor(props.config.x), 0.0, 65535.0));
    let count = props.emission.x;
    let explosiveness = props.emission.y;
    let time = props.emission.w;
    let scale = max(props.sprite.z, 0.000001);

    let base_phase = particle_unit(particle_hash(vec3<u32>(seed, 0u, 7u)).x);
    var phase = 0.0;
    var group_phase = 0.0;
    var prefix = 1.0;
    if (volume) {
        phase = fract(base_phase + (1.0 - explosiveness) * particle_weyl(i >> 1u));
        group_phase = phase;
        let weight = select(volume_weights.y, volume_weights.x, (i & 1u) == 0u);
        prefix = particle_prefix(count * weight, f32(i >> 1u), count);
    } else if (point) {
        group_phase = particle_unit(group_key);
        phase = fract(group_phase + (1.0 - explosiveness) * particle_weyl(i));
    } else {
        group_phase = particle_unit(key);
        phase = group_phase;
    }
    let keep = keep_in * prefix;

    let life_max = max(props.timing.x, props.timing.y);
    let life_min = min(props.timing.x, props.timing.y);
    let interval = select(props.timing.z, life_max, props.timing.z < life_max);
    let cycles = max(1.0, min(floor(PARTICLE_W / interval + 0.5), floor(PARTICLE_W * 1.00001 / life_max)));
    let period = PARTICLE_W / cycles;
    let u = time * cycles * (1.0 / PARTICLE_W) + 1.0 - phase;
    let cycle = floor(u);
    let cycle_id = cycle - cycles * floor((cycle + 0.5) / cycles);
    let group_cycle = cycle - select(0.0, 1.0, phase < group_phase);
    let group_id = group_cycle - cycles * floor((group_cycle + 0.5) / cycles);
    let burst = particle_hash(vec3<u32>(group_key, u32(max(group_id, 0.0)), 0x71u));
    let jitter = props.timing.w * particle_unit(burst.x) * max(period - life_max, 0.0);
    let age = (u - cycle) * period - jitter;

    let life_id = u32(max(cycle_id, 0.0));
    let r_life = particle_random(key, life_id, 0u);
    let r_spawn = particle_random(key, life_id, 1u);
    let r_launch = particle_random(key, life_id, 2u);
    let r_wander0 = particle_random(key, life_id, 3u);
    let r_wander1 = particle_random(key, life_id, 4u);
    let r_phase = particle_random(key, life_id, 5u);
    let r_spin = particle_random(key, life_id, 6u);
    let r_color = particle_random(key, life_id, 7u);
    let r_group = particle_random(group_key, u32(max(group_id, 0.0)), 0x9E37u);

    let lifetime = min(mix(life_min, life_max, r_life.x), period);
    var alive = age >= 0.0 && age < lifetime && keep > 0.0;
    let tau = max(age, 0.0);
    let l = clamp(tau / max(lifetime, 0.0001), 0.0, 1.0);

    var origin = vec3<f32>(0.0);
    var line_angle = 0.0;
    if (point) {
        var own = vec3<f32>(0.0, 0.0, mix(props.area.y, props.area.z, r_spawn.z));
        var ctr = vec3<f32>(0.0, 0.0, mix(props.area.y, props.area.z, r_group.z));
        if (props.area.x > 0.0) {
            let own_r = props.area.x * sqrt(r_spawn.x);
            let ctr_r = props.area.x * sqrt(r_group.x);
            own = vec3<f32>(own_r * sin(PARTICLE_TAU * r_spawn.y), own_r * cos(PARTICLE_TAU * r_spawn.y), own.z);
            ctr = vec3<f32>(ctr_r * sin(PARTICLE_TAU * r_group.y), ctr_r * cos(PARTICLE_TAU * r_group.y), ctr.z);
        }
        origin = mix(own, ctr, explosiveness);
        if (screen_space) {
            origin = vec3<f32>(origin.x, 0.0, origin.z + origin.y);
        }
    } else if (line) {
        line_angle = extent.y;
        let along = (2.0 * r_spawn.x - 1.0) * extent.x;
        origin = vec3<f32>(along * sin(line_angle), along * cos(line_angle), mix(props.area.y, props.area.z, r_spawn.z));
    } else if (polygon) {
        origin = vec3<f32>((2.0 * r_spawn.x - 1.0) * extent.x, (2.0 * r_spawn.y - 1.0) * extent.x, mix(props.area.y, props.area.z, r_spawn.z));
    }

    let flatness = props.cone.y;
    let azimuth = props.launch.z * (PARTICLE_TAU / 360.0) + line_angle;
    let elevation = props.launch.w * (PARTICLE_TAU / 360.0);
    let axis = vec3<f32>(sin(azimuth) * cos(elevation), cos(azimuth) * cos(elevation), sin(elevation));
    let half_spread = sin(props.cone.x * (PARTICLE_TAU / 720.0));
    let off_axis = 2.0 * r_launch.x * half_spread * half_spread;
    let cos_cone = 1.0 - off_axis;
    let sin_cone = sqrt(max(0.0, off_axis * (2.0 - off_axis)));
    let ref_up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(axis.z) < 0.999);
    let t1 = normalize(cross(ref_up, axis));
    let t2 = cross(axis, t1);
    let cone_turn = PARTICLE_TAU * r_launch.y;
    var launch_dir = cos_cone * axis + sin_cone * (cos(cone_turn) * t1 + sin(cone_turn) * t2);
    launch_dir.z *= 1.0 - flatness;
    let v0 = mix(props.launch.x, props.launch.y, r_launch.z) * launch_dir;
    var e0 = particle_direction(r_wander0.x, r_wander0.y);
    var e1 = particle_direction(r_wander0.z, r_wander1.x);
    var e2 = particle_direction(r_wander1.y, r_wander1.z);
    e0.z *= 1.0 - flatness;
    e1.z *= 1.0 - flatness;
    e2.z *= 1.0 - flatness;

    let stretch = props.size.w;
    let stretched = stretch > 0.0;
    var head = particle_motion(origin, v0, e0, e1, e2, r_phase, tau);
    var tail = head;
    if (stretched) {
        tail = particle_motion(origin, v0, e0, e1, e2, r_phase, max(tau - stretch, 0.0));
    }
    let size_units = mix(size_range.x, size_range.y, r_spin.z) * mix(1.0, props.size.z, l);

    var fade = 1.0;
    var altitude = head.z;
    var ground_size = size_units;
    if (line) {
        let along = abs(dot(head.xy, vec2<f32>(sin(line_angle), cos(line_angle)))) / max(extent.x, 0.000001);
        alive = alive && along <= 1.0;
        fade *= 1.0 - particle_smooth((along - 0.8) * 5.0);
    }
    if (volume) {
        let pool = select(volume_pool1, volume_pool0, (i & 1u) == 0u);
        let box_u = max(pool.w * volume_eye.w / scale, 0.000001);
        if (screen_space) {
            let rel_x = box_u * (fract(r_spawn.x + 0.5 + head.x / box_u) - 0.5);
            let rel_z = box_u * (fract(r_spawn.z + 0.5 + head.z / box_u) - 0.5);
            let rel = vec3<f32>(rel_x, 0.0, rel_z);
            tail = rel - vec3<f32>(head.x - tail.x, 0.0, head.z - tail.z);
            head = rel;
            let edge = max(abs(rel.x), abs(rel.z)) / (0.5 * box_u);
            fade *= 1.0 - particle_smooth((edge - 0.85) * (1.0 / 0.15));
        } else {
            let window = volume_eye.xyz * (0.4 * box_u);
            let rel = box_u * (fract(r_spawn - pool.xyz + 0.5 + (head - window) / box_u) - 0.5) + window;
            tail = rel - (head - tail);
            head = rel;
            altitude = (volume_weights.z - volume_weights.w) / scale + rel.z;
            ground_size = size_units;
            let in_win = abs(rel - window);
            let edge = max(max(in_win.x, in_win.y), in_win.z) / (0.5 * box_u);
            fade *= 1.0 - particle_smooth((edge - 0.8) * 5.0);
            fade *= particle_smooth((length(rel) / box_u - 0.02) * (1.0 / 0.06));
        }
    }
    if (!screen_space) {
        if (volume) {
            let min_h = min(props.area.y, props.area.z);
            let max_h = max(props.area.y, props.area.z);
            let floor_t = 1.0 + (altitude - min_h) / max(ground_size, 0.000001);
            alive = alive && floor_t > 0.0;
            fade *= particle_smooth(floor_t);
            if (max_h > min_h) {
                let ceil_t = 1.0 + (max_h - altitude) / max(ground_size, 0.000001);
                alive = alive && ceil_t > 0.0;
                fade *= particle_smooth(ceil_t);
            }
        } else {
            let ground = 1.0 + altitude / max(ground_size, 0.000001);
            alive = alive && ground > 0.0;
            fade *= particle_smooth(ground);
        }
    }

    let end_over = vec4<f32>(
        props.color_end.rgb + base_color.rgb * (1.0 - props.color_end.a),
        props.color_end.a + base_color.a * (1.0 - props.color_end.a),
    );
    var color = mix(base_color, end_over, l) * props.sprite.y;
    let hue = ((2.0 * r_color.x - 1.0) * props.sparkle.z + (2.0 * particle_unit(burst.y) - 1.0) * props.sparkle.w) * (PARTICLE_TAU / 360.0);
    color = vec4<f32>(clamp(particle_hue_rotate(color.rgb, hue), vec3<f32>(0.0), vec3<f32>(color.a)), color.a);
    let fade_in = select(1.0, particle_smooth(l / props.fade_add.x), props.fade_add.x > 0.0);
    let fade_out = select(1.0, particle_smooth((1.0 - l) / props.fade_add.y), props.fade_add.y > 0.0);
    let amount = props.sparkle.x;
    let wave = 0.5 + 0.5 * sin(PARTICLE_TAU * fract(props.sparkle.y * (1.0 + 0.6 * (r_color.y - 0.5)) * tau + r_color.z));
    let twinkle = 1.0 - amount + amount * pow(max(wave, 0.0), 1.0 + 3.0 * amount);
    let strength = fade_in * fade_out * twinkle * keep * fade;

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

fn particle_map_quad_offset(
    sim: SimResult,
    sx: f32,
    sy: f32,
    half_units: f32,
) -> vec4<f32> {
    if (sim.stretched) {
        let delta_en = sim.head.xy - sim.tail.xy;
        let span_u = length(delta_en);
        if (span_u > 0.0001) {
            let dir_en = delta_en / span_u;
            let perp_en = vec2<f32>(-dir_en.y, dir_en.x);
            let along_u = select(span_u + half_units, -half_units, sx < 0.0);
            let off_en = (sim.tail.xy - sim.head.xy) + dir_en * along_u + perp_en * (sy * half_units);
            return vec4<f32>(off_en.x, off_en.y, along_u / half_units, span_u / half_units);
        }
        return vec4<f32>(sx * half_units, sy * half_units, sx, 0.0);
    }
    let c = cos(sim.spin_angle);
    let s = sin(sim.spin_angle);
    let rx = c * sx - s * sy;
    let ry = s * sx + c * sy;
    return vec4<f32>(rx * half_units, ry * half_units, sx, 0.0);
}

fn particle_finalize_billboard(
    head_clip: vec4<f32>,
    tail_clip: vec4<f32>,
    sx: f32,
    sy: f32,
    screen: vec4<f32>,
    view: vec4<f32>,
    sim: SimResult,
    blur: f32,
    extra_fade: f32,
) -> VertexOutput {
    let raw_px = sim.size_units * view.z * select(1.0, view.x / head_clip.w, view.w > 0.5);
    var size_px = min(max(raw_px, props.size_spin.x), props.size_spin.y);
    let ratio = max(view.y, 0.000001);
    let ndc_head = head_clip.xy / head_clip.w;
    let px_head = ndc_head / screen.xy;
    let px_tail = select(px_head, (tail_clip.xy / tail_clip.w) / screen.xy, sim.stretched);
    let span = length(px_head - px_tail);
    let floor_px = select(PARTICLE_SPRITE_FLOOR, PARTICLE_STRETCHED_FLOOR, sim.stretched) / ratio;
    var area_fade = extra_fade;
    if (size_px < floor_px) {
        let s = size_px / floor_px;
        area_fade *= select(s * s, s * (span + 0.6283185 * size_px) / (span + 0.6283185 * floor_px), sim.stretched);
        size_px = floor_px;
    }
    let strength = sim.strength_pre_vis * area_fade;
    if (strength <= 0.0) {
        return particle_collapsed();
    }
    let half_px = 0.5 * size_px;
    let aa = 2.0 / (size_px * ratio);

    var o: VertexOutput;
    o.color = vec4<f32>(sim.color_pre_strength.rgb * strength, sim.color_pre_strength.a * strength * (1.0 - sim.additive));
    o.look = vec2<f32>(blur, props.sprite.x);

    var px = px_head;
    if (sim.stretched) {
        let dir = select(vec2<f32>(0.0, -1.0), (px_head - px_tail) / span, span > 0.001);
        let along = select(span + half_px, -half_px, sx < 0.0);
        px = px_tail + dir * along + vec2<f32>(-dir.y, dir.x) * (sy * half_px);
        o.uv = vec4<f32>(along / half_px, sy, span / half_px, aa);
    } else {
        let c = cos(sim.spin_angle);
        let s = sin(sim.spin_angle);
        px = px_head + vec2<f32>(c * sx - s * sy, s * sx + c * sy) * half_px;
        o.uv = vec4<f32>(sx, sy, 0.0, aa);
    }
    o.position = vec4<f32>(px * screen.xy, 0.0, 1.0);
    return o;
}
";

/// WGSL vertex entry for `org.maplibre.particle-volume`.
pub(crate) const VOLUME_VERTEX: &str = r"
@vertex
fn main(in: VertexInput) -> VertexOutput {
    let drawable = drawableVector[globalIndex.value];
    let projection = projectionVector[globalIndex.value];
    let sx = f32(in.corner.x);
    let sy = f32(in.corner.y);
    let slot_f = in.slot;
    let i = u32(max(slot_f, 0.0));
    let seed = u32(clamp(floor(props.config.x), 0.0, 65535.0));
    let blur = clamp(props.config.y, 0.0, 1.0);
    let space = props.config.z;
    let screen_space = space < 0.5;
    let map_aligned = props.config.w > 0.5 && !screen_space;

    let key = particle_hash(vec3<u32>(i, seed, 0x5EEDu)).x;
    let sim = particle_simulate(
        key,
        key,
        slot_f,
        0.0,
        1.0,
        vec2<f32>(0.0),
        props.color,
        props.size.xy,
        screen_space,
        drawable.volume_eye,
        drawable.volume_pool0,
        drawable.volume_pool1,
        drawable.volume_weights,
    );
    if (!sim.alive) {
        return particle_collapsed();
    }

    var head_clip: vec4<f32>;
    var tail_clip: vec4<f32>;
#ifdef PROJECTION_GLOBE
    if (drawable.anchor_scale.y > 0.5) {
        let anchor_xy = drawable.anchor_geo.xy;
        let base_h = drawable.anchor_geo.z;
        let tu_per_u = drawable.anchor_geo.w;
        let m_per_u = drawable.anchor_scale.x;
        let head_xy = anchor_xy + vec2<f32>(sim.head.x * tu_per_u, -sim.head.y * tu_per_u);
        let tail_xy = anchor_xy + vec2<f32>(sim.tail.x * tu_per_u, -sim.tail.y * tu_per_u);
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

    var extra_fade = 1.0;
    if (!screen_space && props.area.w > 0.0) {
        let vanish = sim.axis.x * drawable.frame_x + sim.axis.y * drawable.frame_y + sim.axis.z * drawable.frame_z;
        if (vanish.w > 0.000001) {
            var offset = head_clip.xy / head_clip.w - vanish.xy / vanish.w;
            offset.x *= drawable.screen.z / max(drawable.screen.w, 1.0);
            extra_fade *= mix(1.0, particle_smooth((length(offset) - 0.05) * (1.0 / 0.55)), props.area.w);
        }
    }
#ifdef TERRAIN
    if (!screen_space) {
        let view_height = paintParams.world_size.y / paintParams.pixel_ratio;
        extra_fade *= ground_visibility(head_clip, view_height);
    }
#endif

    if (map_aligned) {
        let raw_px = sim.size_units * drawable.view.z * select(1.0, drawable.view.x / head_clip.w, drawable.view.w > 0.5);
        let ratio = max(drawable.view.y, 0.000001);
        let floor_px = PARTICLE_SPRITE_FLOOR / ratio;
        var size_px = min(max(raw_px, props.size_spin.x), props.size_spin.y);
        if (size_px < floor_px) {
            let s = size_px / floor_px;
            extra_fade *= s * s;
            size_px = floor_px;
        }
        let strength = sim.strength_pre_vis * extra_fade;
        if (strength <= 0.0) {
            return particle_collapsed();
        }
        let aa = 2.0 / (size_px * ratio);
        let half_units = 0.5 * sim.size_units * size_px / max(raw_px, 0.000001);
        let quad = particle_map_quad_offset(sim, sx, sy, half_units);
        var corner_clip: vec4<f32>;
#ifdef PROJECTION_GLOBE
        if (drawable.anchor_scale.y > 0.5) {
            let tu_per_u = drawable.anchor_geo.w;
            let base_h = drawable.anchor_geo.z;
            let corner_xy = drawable.anchor_geo.xy + vec2<f32>((sim.head.x + quad.x) * tu_per_u, -(sim.head.y + quad.y) * tu_per_u);
            corner_clip = projectTileWithElevation(corner_xy, base_h + sim.head.z * drawable.anchor_scale.x, projection);
            if (corner_clip.w <= 0.000001) {
                return particle_collapsed();
            }
        } else {
            let east = drawable.frame_x * quad.x;
            let north = drawable.frame_y * quad.y;
            corner_clip = head_clip + east + north;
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
        var o: VertexOutput;
        o.position = vec4<f32>(corner_clip.x, corner_clip.y, 0.0, corner_clip.w);
        o.uv = vec4<f32>(quad.z, sy, quad.w, aa);
        o.color = vec4<f32>(sim.color_pre_strength.rgb * strength, sim.color_pre_strength.a * strength * (1.0 - sim.additive));
        o.look = vec2<f32>(blur, props.sprite.x);
        return o;
    }

    return particle_finalize_billboard(head_clip, tail_clip, sx, sy, drawable.screen, drawable.view, sim, blur, extra_fade);
}
";

/// WGSL vertex entry for `org.maplibre.particles`.
pub(crate) const PARTICLES_VERTEX: &str = r"
@vertex
fn main(in: VertexInput) -> VertexOutput {
    let drawable = drawableVector[globalIndex.value];
    let projection = projectionVector[globalIndex.value];
    let sx = f32(in.corner.x);
    let sy = f32(in.corner.y);

#ifdef HAS_UNIFORM_u_density
    let density = props.emission.x;
#else
    let density = unpack_mix_float(in.density, drawable.interp.x);
#endif
#ifdef HAS_UNIFORM_u_color
    let base_color = props.color;
#else
    let base_color = unpack_mix_color(in.color, drawable.interp.y);
#endif
#ifdef HAS_UNIFORM_u_size
    let size_range = props.size.xy;
#else
    let size_range = mix(in.size.xy, in.size.zw, drawable.interp.z);
#endif
#ifdef HAS_UNIFORM_u_blur
    let blur = clamp(props.config.y, 0.0, 1.0);
#else
    let blur = clamp(unpack_mix_float(in.blur, drawable.interp.w), 0.0, 1.0);
#endif

    let code = u32(max(in.emit_meta.x, 0.0));
    let sub_kind = code & 3u;
    let slot_u = code >> 2u;
    let fseed = u32(max(in.emit_meta.y, 0.0));
    let layer_seed = u32(clamp(floor(props.config.x), 0.0, 65535.0));
    let key = particle_hash(vec3<u32>(fseed ^ (layer_seed * 2654435761u), slot_u, sub_kind + 0x13u)).x;
    let group_key = select(key, particle_hash(vec3<u32>(fseed ^ (layer_seed * 2654435761u), 0xB0Bu, 0u)).x, sub_kind == 0u);
    let canonical_ptu = drawable.tile_scale.y;
    let keep = particle_feature_keep(density, f32(sub_kind), f32(slot_u), key, canonical_ptu);
    if (keep <= 0.0) {
        return particle_collapsed();
    }

    let space = props.config.z;
    let screen_space = space < 0.5;
    let world_space = space > 1.5;
    let map_aligned = props.config.w > 0.5 && !screen_space;

    let anchor = in.emit_pos.xy;
    let ptu = max(drawable.tile_scale.x, 0.000001);
    let scale = max(props.sprite.z, 0.000001);

    var cos_lat = 1.0;
    if (drawable.tile_geo.z > 0.5) {
        let wy = clamp(drawable.tile_geo.x + anchor.y * drawable.tile_geo.y, 0.0001, 0.9999);
        let et = exp(3.14159265 * (1.0 - 2.0 * wy));
        cos_lat = max((2.0 * et) / (et * et + 1.0), 0.001);
    }
    let tu_per_unit = select(ptu * scale, (drawable.tile_scale.z / cos_lat) * scale, world_space);
    let size_unit = select(scale, (drawable.tile_scale.w / cos_lat) * scale, world_space);
    let perspective = select(1.0, 0.0, screen_space);
    let extent_units = in.emit_pos.z / max(tu_per_unit, 0.000001);
    let extent = vec2<f32>(extent_units, in.emit_pos.w);

    let sim = particle_simulate(
        key,
        group_key,
        f32(slot_u),
        1.0 + f32(sub_kind),
        keep,
        extent,
        base_color,
        clamp(size_range, vec2<f32>(0.0), vec2<f32>(10000.0)),
        screen_space,
        vec4<f32>(0.0),
        vec4<f32>(0.0),
        vec4<f32>(0.0),
        vec4<f32>(0.0),
    );
    if (!sim.alive) {
        return particle_collapsed();
    }

#ifdef TERRAIN
    let ele = in.ground_height;
#else
    let ele = 0.0;
#endif

    var head_tile = anchor + vec2<f32>(sim.head.x * tu_per_unit, -sim.head.y * tu_per_unit);
    var head_clip: vec4<f32>;
    var tail_clip: vec4<f32>;
    if (screen_space) {
        let spawn_tile = select(anchor + vec2<f32>(sim.origin.x * tu_per_unit, -sim.origin.y * tu_per_unit), anchor, sub_kind == 0u);
        let base_clip = projectTileWithElevation(spawn_tile, ele, projection);
        if (base_clip.w <= 0.000001) {
            return particle_collapsed();
        }
#ifdef PROJECTION_GLOBE
        if (base_clip.z / base_clip.w > 1.0) {
            return particle_collapsed();
        }
#endif
        let base_ndc = base_clip.xy / base_clip.w;
        let dh = select(sim.head - vec3<f32>(sim.origin.xy, 0.0), sim.head, sub_kind == 0u);
        let dt = select(sim.tail - vec3<f32>(sim.origin.xy, 0.0), sim.tail, sub_kind == 0u);
        head_clip = vec4<f32>(base_ndc + vec2<f32>(dh.x * scale * drawable.screen.x, -dh.z * scale * drawable.screen.y), 0.0, 1.0);
        tail_clip = vec4<f32>(base_ndc + vec2<f32>(dt.x * scale * drawable.screen.x, -dt.z * scale * drawable.screen.y), 0.0, 1.0);
    } else if (world_space) {
        let tail_tile = anchor + vec2<f32>(sim.tail.x * tu_per_unit, -sim.tail.y * tu_per_unit);
        head_clip = projectTileWithElevation(head_tile, ele + sim.head.z * scale, projection);
        tail_clip = projectTileWithElevation(tail_tile, ele + sim.tail.z * scale, projection);
    } else {
        let tail_tile = anchor + vec2<f32>(sim.tail.x * tu_per_unit, -sim.tail.y * tu_per_unit);
        head_clip = projectTileWithElevation(head_tile, ele, projection) + sim.head.z * drawable.up_clip;
        tail_clip = projectTileWithElevation(tail_tile, ele, projection) + sim.tail.z * drawable.up_clip;
    }

    if (head_clip.w <= 0.000001 || (sim.stretched && !map_aligned && tail_clip.w <= 0.000001)) {
        return particle_collapsed();
    }
#ifdef PROJECTION_GLOBE
    if (!screen_space && head_clip.z / head_clip.w > 1.0) {
        return particle_collapsed();
    }
#endif

    var extra_fade = 1.0;
#ifdef TERRAIN
    if (!screen_space) {
        let view_height = paintParams.world_size.y / paintParams.pixel_ratio;
        extra_fade *= ground_visibility(head_clip, view_height);
    }
#endif

    let view_vec = vec4<f32>(drawable.view.x, drawable.view.y, size_unit, perspective);

    if (map_aligned) {
        let raw_px = sim.size_units * size_unit * (drawable.view.x / head_clip.w);
        let ratio = max(drawable.view.y, 0.000001);
        let floor_px = PARTICLE_SPRITE_FLOOR / ratio;
        var size_px = min(max(raw_px, props.size_spin.x), props.size_spin.y);
        if (size_px < floor_px) {
            let s = size_px / floor_px;
            extra_fade *= s * s;
            size_px = floor_px;
        }
        let strength = sim.strength_pre_vis * extra_fade;
        if (strength <= 0.0) {
            return particle_collapsed();
        }
        let aa = 2.0 / (size_px * ratio);
        let half_units = 0.5 * sim.size_units * (size_px / max(raw_px, 0.000001));
        let quad = particle_map_quad_offset(sim, sx, sy, half_units);
        let corner_tile = head_tile + vec2<f32>(quad.x * tu_per_unit, -quad.y * tu_per_unit);
        var corner_clip: vec4<f32>;
        if (world_space) {
            corner_clip = projectTileWithElevation(corner_tile, ele + sim.head.z * scale, projection);
        } else {
            corner_clip = projectTileWithElevation(corner_tile, ele, projection) + sim.head.z * drawable.up_clip;
        }
        if (corner_clip.w <= 0.000001) {
            return particle_collapsed();
        }
        var o: VertexOutput;
        o.position = vec4<f32>(corner_clip.x, corner_clip.y, 0.0, corner_clip.w);
        o.uv = vec4<f32>(quad.z, sy, quad.w, aa);
        o.color = vec4<f32>(sim.color_pre_strength.rgb * strength, sim.color_pre_strength.a * strength * (1.0 - sim.additive));
        o.look = vec2<f32>(blur, props.sprite.x);
        return o;
    }

    return particle_finalize_billboard(head_clip, tail_clip, sx, sy, drawable.screen, view_vec, sim, blur, extra_fade);
}
";

/// Shared WGSL fragment shader for blurred circles/capsules and optional
/// RGBA/SDF style sprite images.
pub(crate) const FRAGMENT: &str = r"
struct FragmentInput {
    @location(0) uv: vec4<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>,
    @location(2) @interpolate(flat) look: vec2<f32>,
};

fn shape_smooth(x: f32) -> f32 {
    let c = clamp(x, 0.0, 1.0);
    return c * c * (3.0 - 2.0 * c);
}

@fragment
fn main(in: FragmentInput) -> @location(0) vec4<f32> {
    let p = in.uv.xy;
    let aa = max(in.uv.w, 0.0001);
    let span = max(in.uv.z, 0.0);
    let stretched = span > 0.0;
    let t = select(1.0, clamp(p.x / max(span, 0.000001), 0.0, 1.0), stretched);
    let r = length(vec2<f32>(p.x - clamp(p.x, 0.0, span), p.y));
    let r_pixel = fwidth(r);
    let blur = clamp(in.look.x, 0.0, 1.0);
    let sprite_mode = in.look.y;

    let sprite_uv = select(p * 0.5 + 0.5, vec2<f32>(t, p.y * 0.5 + 0.5), stretched);
    let texel = textureSampleLevel(sprite_tex, sprite_tex_sampler, sprite_uv, 0.0);
    let sdf_gamma = max(fwidth(texel.a) * 0.5, 0.02);

    if (sprite_mode > 0.5) {
        if (any(sprite_uv < vec2<f32>(0.0)) || any(sprite_uv > vec2<f32>(1.0))) {
            return vec4<f32>(0.0);
        }
        if (sprite_mode > 1.5) {
            let cov = smoothstep(0.75 - sdf_gamma, 0.75 + sdf_gamma, texel.a);
            return in.color * cov;
        }
        return vec4<f32>(texel.rgb * in.color.rgb, texel.a * in.color.a);
    }

    let edge = max(blur, max(aa, r_pixel * 0.70710678));
    let coverage = shape_smooth((1.0 - r) / edge);
    return in.color * coverage;
}
";
