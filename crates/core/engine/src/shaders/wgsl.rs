//! The WGSL of the engine's programs.

use mln_gfx::shaders::source::WgslSource;

pub(crate) const ATMOSPHERE: WgslSource = mln_gfx::wgsl_source! {
    vertex: Some(
        r"
struct V { @builtin(position) position: vec4f, @location(0) vd: vec3f, };
@vertex
fn main(in: VertexInput) -> V {
    let p = vec2f(in.pos);
    let vp = atmosphere.inv_view_projection * vec4f(p, 0.0, 1.0);
    var o: V;
    o.position = vec4f(p, 0.5, 1.0);
    o.vd = vp.xyz / vp.w - atmosphere.camera_position.xyz;
    return o;
}
",
    ),
    fragment: Some(
        r"
struct F { @location(0) vd: vec3f, };
const _PI: f32 = 3.141592653589793;
const _ER: f32 = 6371000.0;
const _AR: f32 = 6471000.0;
fn _rsi(o: vec3f, d: vec3f, r: f32) -> vec2f {
    let a = dot(d, d);
    let b = 2.0 * dot(d, o);
    let k = b * b - 4.0 * a * (dot(o, o) - r * r);
    if (k < 0.0) { return vec2f(1e5, -1e5); }
    let s = sqrt(k);
    return vec2f((-b - s) / (2.0 * a), (-b + s) / (2.0 * a));
}
fn _sc(dir: vec3f, o: vec3f, sun: vec3f) -> vec4f {
    let rc = vec3f(5.5e-6, 13.0e-6, 22.4e-6);
    let mc = 21e-6;
    let g = 0.758;
    let r = normalize(dir);
    let sd = normalize(sun);
    var bd = _rsi(o, r, _AR);
    if (bd.x > bd.y) { return vec4f(0.0, 0.0, 0.0, 1.0); }
    bd.x = max(bd.x, 0.0);
    let gr = _rsi(o, r, _ER);
    if (gr.x <= gr.y && gr.x > 0.0) { bd.y = min(bd.y, gr.x); }
    let ps = (bd.y - bd.x) / 5.0;
    var pt = bd.x + ps * 0.5;
    var prd = 0.0; var pmd = 0.0;
    var tr = vec3f(0.0); var tm = vec3f(0.0);
    let mu = dot(r, sd); let m2 = mu * mu; let g2 = g * g;
    let rp = 3.0 / (16.0 * _PI) * (1.0 + m2);
    let mp = 3.0 / (8.0 * _PI) * ((1.0 - g2) * (m2 + 1.0)) / (pow(1.0 + g2 - 2.0 * mu * g, 1.5) * (2.0 + g2));
    for (var i: i32 = 0; i < 5; i++) {
        let sp = o + r * pt;
        let sh = length(sp) - _ER;
        let rs = exp(-sh / 8e3) * ps;
        let ms = exp(-sh / 1.2e3) * ps;
        prd += rs; pmd += ms;
        let ls = _rsi(sp, sd, _AR).y / 3.0;
        var lt = ls * 0.5;
        var lrd = 0.0; var lmd = 0.0;
        for (var j: i32 = 0; j < 3; j++) {
            let lh = length(sp + sd * lt) - _ER;
            lrd += exp(-lh / 8e3) * ls;
            lmd += exp(-lh / 1.2e3) * ls;
            lt += ls;
        }
        let at = exp(-(mc * (pmd + lmd) + rc * (prd + lrd)));
        tr += rs * at; tm += ms * at;
        pt += ps;
    }
    let op = exp(-(length(rc) * length(tr) + mc * length(tm)));
    return vec4f(22.0 * (rp * rc * tr + mp * mc * tm), op);
}
@fragment
fn main(in: F) -> @location(0) vec4f {
    var c = _sc(in.vd, atmosphere.camera_position.xyz * _ER, atmosphere.sun_position.xyz);
    c = pow(vec4f(1.0 - exp(-c.rgb), c.a), vec4f(1.0 / 2.2));
    return vec4f(c.rgb, 1.0 - c.a) * atmosphere.sun_position.w;
}
",
    ),
    prelude: None,
};

pub(crate) const CLIPPING_MASK: WgslSource = mln_gfx::wgsl_source! {
    vertex: Some(
        r"
@vertex
fn main(in: VertexInput) -> @builtin(position) vec4f {
    let p = vec2f(in.pos);
    return projectTileWithPoles(p, p, projection);
}
",
    ),
    fragment: Some(
        r"
@fragment
fn main() -> @location(0) vec4f { return vec4f(0.0); }
",
    ),
    prelude: None,
};

pub(crate) const GLOBE_DEPTH: WgslSource = mln_gfx::wgsl_source! {
    vertex: Some(
        r"
@vertex
fn main(in: VertexInput) -> @builtin(position) vec4f {
    return projectTileFor3D(vec2f(in.pos), 0.0, projectionVector[globalIndex.value]);
}
",
    ),
    fragment: Some(
        r"
@fragment
fn main() -> @location(0) vec4f { return vec4f(0.0); }
",
    ),
    prelude: None,
};

/// A layer's texture, the size of the frame, composited onto it
/// texel for texel, with its opacity and, for the blend modes that no blend
/// function expresses, against a copy of the frame (`backdrop_texture`).
pub(crate) const LAYER_COMPOSITE: WgslSource = mln_gfx::wgsl_source! {
    vertex: Some(
        r"
@vertex
fn main(in: VertexInput) -> @builtin(position) vec4f {
    return vec4f(vec2f(in.pos) * 2.0 - 1.0, 0.0, 1.0);
}
",
    ),
    fragment: Some(
        r"
fn _lu(c: vec3f) -> f32 { return dot(c, vec3f(0.3, 0.59, 0.11)); }
fn _sl(v: vec3f, l: f32) -> vec3f {
    var c = v + (l - _lu(v));
    let k = _lu(c);
    let n = min(min(c.r, c.g), c.b);
    let x = max(max(c.r, c.g), c.b);
    if (n < 0.0) { c = k + (c - k) * k / max(k - n, 1e-6); }
    if (x > 1.0) { c = k + (c - k) * (1.0 - k) / max(x - k, 1e-6); }
    return c;
}
fn _sa(c: vec3f) -> f32 { return max(max(c.r, c.g), c.b) - min(min(c.r, c.g), c.b); }
fn _ss(c: vec3f, s: f32) -> vec3f {
    let n = min(min(c.r, c.g), c.b);
    let x = max(max(c.r, c.g), c.b);
    return select(vec3f(0.0), (c - n) * s / (x - n), x > n);
}
fn _bl(cs: vec3f, cb: vec3f, m: i32) -> vec3f {
    if (m == 3) { return _sl(cs, _lu(cb)); }
    if (m == 4) { return _sl(cb, _lu(cs)); }
    if (m == 10) {
        let d = mix(sqrt(cb), ((16.0 * cb - 12.0) * cb + 4.0) * cb, step(cb, vec3f(0.25)));
        return mix(cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb), cb + (2.0 * cs - 1.0) * (d - cb), step(vec3f(0.5), cs));
    }
    if (m == 11) { return min(vec3f(1.0), cb / max(1.0 - cs, vec3f(1e-6))); }
    if (m == 12) { return 1.0 - min(vec3f(1.0), (1.0 - cb) / max(cs, vec3f(1e-6))); }
    if (m == 13) { return _sl(_ss(cs, _sa(cb)), _lu(cb)); }
    return _sl(_ss(cb, _sa(cs)), _lu(cb));
}
fn _cp(s: vec4f, d: vec4f, m: i32) -> vec4f {
    let id = 1.0 - d.a; let is = 1.0 - s.a;
    var co: vec3f;
    if (m == 1) { co = id * s.rgb + is * d.rgb + s.rgb * d.rgb; }
    else if (m == 2 || m == 5) {
        let sc = select(step(vec3f(s.a), 2.0 * s.rgb), step(vec3f(d.a), 2.0 * d.rgb), m == 2);
        let ml = id * s.rgb + is * d.rgb + 2.0 * d.rgb * s.rgb;
        let sr = s.rgb + d.rgb + d.a * s.rgb + s.a * d.rgb - vec3f(s.a * d.a) - 2.0 * d.rgb * s.rgb;
        co = mix(ml, sr, sc);
    } else if (m == 6) { co = s.rgb + d.rgb - 2.0 * min(s.rgb * d.a, d.rgb * s.a); }
    else if (m == 7) { co = s.rgb + d.rgb - 2.0 * s.rgb * d.rgb; }
    else if (m == 8) { co = s.rgb + d.rgb - max(s.rgb * d.a, d.rgb * s.a); }
    else if (m == 9) { co = s.rgb + d.rgb - min(s.rgb * d.a, d.rgb * s.a); }
    else {
        var cs = vec3f(0.0); if (s.a > 0.0) { cs = saturate(s.rgb / s.a); }
        var cb = vec3f(0.0); if (d.a > 0.0) { cb = saturate(d.rgb / d.a); }
        co = id * s.rgb + is * d.rgb + s.a * d.a * _bl(cs, cb, m);
    }
    return vec4f(co, s.a + d.a * is);
}
@fragment
fn main(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let tx = vec2i(p.xy);
    let s = textureLoad(image, tx, 0) * props.opacity;
    if (props.blend == 0) { return s; }
    return _cp(s, textureLoad(backdrop, tx, 0), props.blend);
}
",
    ),
    prelude: None,
};

pub(crate) const SKY: WgslSource = mln_gfx::wgsl_source! {
    vertex: Some(
        r"
struct V { @builtin(position) position: vec4f, @location(0) p: vec2f, @location(1) vd: vec3f, };
@vertex
fn main(in: VertexInput) -> V {
    let p = vec2f(in.pos);
    let vp = sky.inv_view_projection * vec4f(p, 0.0, 1.0);
    var o: V;
    o.position = vec4f(p, 1.0, 1.0);
    o.p = p;
    o.vd = vp.xyz / vp.w;
    return o;
}
",
    ),
    fragment: Some(
        r"
struct F { @location(0) p: vec2f, @location(1) vd: vec3f, };
const _AH: f32 = 100000.0 / 6371000.0;
@fragment
fn main(in: F) -> @location(0) vec4f {
    let px = (in.p * 0.5 + 0.5) * sky.viewport_size;
    var dh = dot(px - sky.horizon, sky.horizon_normal);
    var op = 1.0;
    if (sky.sky_blend > 0.0) {
        let r = normalize(in.vd);
        let ct = sky.globe_center.xyz;
        let cd = length(ct);
        let dl = ((acos(clamp(dot(r, ct) / cd, -1.0, 1.0)) - asin(min(1.0 / cd, 1.0))) * sky.pixels_per_radian + 1.0) * sky.pixel_ratio;
        dh = mix(dh, dl, sky.sky_blend);
        let ca = max(dot(r, ct), 0.0);
        let la = sqrt(max(cd * cd - ca * ca, 0.0)) - 1.0;
        op = (1.0 - smoothstep(_AH, 10.0 * _AH, cd - 1.0)) * (1.0 - smoothstep(0.0, _AH, la)) * (1.0 - sky.atmosphere_blend);
    }
    var c = vec4f(0.0);
    if (dh > 0.0) {
        if (sky.sky_horizon_blend > 0.0 && dh < sky.sky_horizon_blend) {
            let b = 1.0 - dh / sky.sky_horizon_blend;
            c = mix(sky.sky_color, sky.horizon_color, b * b);
        } else {
            c = sky.sky_color;
        }
    }
    return c * mix(1.0, op, sky.sky_blend);
}
",
    ),
    prelude: None,
};
