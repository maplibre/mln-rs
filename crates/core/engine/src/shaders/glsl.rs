//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the engine's
//! programs.

use mln_gfx::shaders::source::{GlslEsDeclarations, GlslEsSource, GlslSource};

pub(crate) const CLIPPING_MASK: GlslSource = mln_gfx::glsl_source! {
    vertex: r"
void main() {
    gl_Position = projectTile(vec2(a_pos), vec2(a_pos));
}
",
    fragment: r"
void main() {
    fragColor = vec4(1.0);
}
",
};

pub(crate) const CLIPPING_MASK_ES: GlslEsSource = CLIPPING_MASK.es(&GlslEsDeclarations::DEFAULT);

pub(crate) const GLOBE_DEPTH: GlslSource = mln_gfx::glsl_source! {
    vertex: r"

void main() {
    gl_Position = projectTileFor3D(vec2(a_pos), 0.0);
}
",
    fragment: r"
void main() {
    fragColor = vec4(0.0);
}
",
};

pub(crate) const GLOBE_DEPTH_ES: GlslEsSource = GLOBE_DEPTH.es(&GlslEsDeclarations::DEFAULT);

/// A layer's texture, the size of the frame, composited onto it
/// texel for texel, with its opacity and, for the blend modes that no blend
/// function expresses, against a copy of the frame (`u_backdrop`).
pub(crate) const LAYER_COMPOSITE: GlslSource = mln_gfx::glsl_source! {
    vertex: r"
void main() { gl_Position = vec4(vec2(a_pos) * 2.0 - 1.0, 0.0, 1.0); }
",
    fragment: r"
float _lu(vec3 c) { return dot(c, vec3(0.3, 0.59, 0.11)); }
vec3 _sl(vec3 v, float l) {
    vec3 c = v + (l - _lu(v));
    float k = _lu(c), n = min(min(c.r, c.g), c.b), x = max(max(c.r, c.g), c.b);
    if (n < 0.0) c = k + (c - k) * k / max(k - n, 1e-6);
    if (x > 1.0) c = k + (c - k) * (1.0 - k) / max(x - k, 1e-6);
    return c;
}
float _sa(vec3 c) { return max(max(c.r, c.g), c.b) - min(min(c.r, c.g), c.b); }
vec3 _ss(vec3 c, float s) {
    float n = min(min(c.r, c.g), c.b), x = max(max(c.r, c.g), c.b);
    return x > n ? (c - n) * s / (x - n) : vec3(0.0);
}
vec3 _bl(vec3 cs, vec3 cb, int m) {
    if (m == 3) return _sl(cs, _lu(cb));
    if (m == 4) return _sl(cb, _lu(cs));
    if (m == 10) {
        vec3 d = mix(sqrt(cb), ((16.0 * cb - 12.0) * cb + 4.0) * cb, step(cb, vec3(0.25)));
        return mix(cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb), cb + (2.0 * cs - 1.0) * (d - cb), step(0.5, cs));
    }
    if (m == 11) return min(vec3(1.0), cb / max(1.0 - cs, vec3(1e-6)));
    if (m == 12) return 1.0 - min(vec3(1.0), (1.0 - cb) / max(cs, vec3(1e-6)));
    if (m == 13) return _sl(_ss(cs, _sa(cb)), _lu(cb));
    return _sl(_ss(cb, _sa(cs)), _lu(cb));
}
vec4 _cp(vec4 s, vec4 d, int m) {
    float id = 1.0 - d.a, is = 1.0 - s.a;
    vec3 co;
    if (m == 1) co = id * s.rgb + is * d.rgb + s.rgb * d.rgb;
    else if (m == 2 || m == 5) {
        vec3 sc = m == 2 ? step(d.a, 2.0 * d.rgb) : step(s.a, 2.0 * s.rgb);
        vec3 ml = id * s.rgb + is * d.rgb + 2.0 * d.rgb * s.rgb;
        vec3 sr = s.rgb + d.rgb + d.a * s.rgb + s.a * d.rgb - vec3(s.a * d.a) - 2.0 * d.rgb * s.rgb;
        co = mix(ml, sr, sc);
    } else if (m == 6) co = s.rgb + d.rgb - 2.0 * min(s.rgb * d.a, d.rgb * s.a);
    else if (m == 7) co = s.rgb + d.rgb - 2.0 * s.rgb * d.rgb;
    else if (m == 8) co = s.rgb + d.rgb - max(s.rgb * d.a, d.rgb * s.a);
    else if (m == 9) co = s.rgb + d.rgb - min(s.rgb * d.a, d.rgb * s.a);
    else {
        vec3 cs = s.a > 0.0 ? clamp(s.rgb / s.a, 0.0, 1.0) : vec3(0.0);
        vec3 cb = d.a > 0.0 ? clamp(d.rgb / d.a, 0.0, 1.0) : vec3(0.0);
        co = id * s.rgb + is * d.rgb + s.a * d.a * _bl(cs, cb, m);
    }
    return vec4(co, s.a + d.a * is);
}
void main() {
    ivec2 tx = ivec2(gl_FragCoord.xy);
    vec4 s = texelFetch(u_image, tx, 0) * props.opacity;
    fragColor = props.blend == 0 ? s : _cp(s, texelFetch(u_backdrop, tx, 0), props.blend);
}
",
};

pub(crate) const LAYER_COMPOSITE_ES: GlslEsSource = LAYER_COMPOSITE.es(&GlslEsDeclarations::DEFAULT);

pub(crate) const SKY: GlslSource = mln_gfx::glsl_source! {
    vertex: r"
MLN_LOC(0) out vec2 v_p;
MLN_LOC(1) out vec3 v_vd;
void main() {
    v_p = vec2(a_pos);
    vec4 vp = sky.inv_view_projection * vec4(v_p, 0.0, 1.0);
    v_vd = vp.xyz / vp.w;
    gl_Position = vec4(v_p, 1.0, 1.0);
}
",
    fragment: r"#ifdef GL_ES
precision highp float;
#endif
MLN_LOC(0) in vec2 v_p;
MLN_LOC(1) in vec3 v_vd;
const float _AH = 100000.0 / 6371000.0;
void main() {
    vec2 px = (v_p * 0.5 + 0.5) * sky.viewport_size;
    float dh = dot(px - sky.horizon, sky.horizon_normal), op = 1.0;
    if (sky.sky_blend > 0.0) {
        vec3 r = normalize(v_vd), ct = sky.globe_center.xyz;
        float cd = length(ct);
        float dl = ((acos(clamp(dot(r, ct) / cd, -1.0, 1.0)) - asin(min(1.0 / cd, 1.0))) * sky.pixels_per_radian + 1.0) * sky.pixel_ratio;
        dh = mix(dh, dl, sky.sky_blend);
        float ca = max(dot(r, ct), 0.0), la = sqrt(max(cd * cd - ca * ca, 0.0)) - 1.0;
        op = (1.0 - smoothstep(_AH, 10.0 * _AH, cd - 1.0)) * (1.0 - smoothstep(0.0, _AH, la)) * (1.0 - sky.atmosphere_blend);
    }
    vec4 c = vec4(0.0);
    if (dh > 0.0) {
        if (sky.sky_horizon_blend > 0.0 && dh < sky.sky_horizon_blend) {
            float b = 1.0 - dh / sky.sky_horizon_blend;
            c = mix(sky.sky_color, sky.horizon_color, b * b);
        } else c = sky.sky_color;
    }
    fragColor = c * mix(1.0, op, sky.sky_blend);
}
",
};

pub(crate) const SKY_ES: GlslEsSource = SKY.es(&GlslEsDeclarations::DEFAULT);

pub(crate) const ATMOSPHERE: GlslSource = mln_gfx::glsl_source! {
    vertex: r"
MLN_LOC(0) out vec3 v_vd;
void main() {
    vec2 p = vec2(a_pos);
    vec4 t = atmosphere.inv_view_projection * vec4(p, 0.0, 1.0);
    v_vd = t.xyz / t.w - atmosphere.camera_position.xyz;
#ifdef MLN_GL
    gl_Position = vec4(p, 0.0, 1.0);
#else
    gl_Position = vec4(p, 0.5, 1.0);
#endif
}
",
    fragment: r"#ifdef GL_ES
precision highp float;
#endif
MLN_LOC(0) in vec3 v_vd;
const float _ER = 6371000.0, _AR = 6471000.0;
vec2 _rsi(vec3 o, vec3 d, float r) {
    float a = dot(d, d), b = 2.0 * dot(d, o), k = b * b - 4.0 * a * (dot(o, o) - r * r);
    if (k < 0.0) return vec2(1e5, -1e5);
    float s = sqrt(k);
    return vec2((-b - s) / (2.0 * a), (-b + s) / (2.0 * a));
}
vec4 _sc(vec3 dir, vec3 o, vec3 sun) {
    const vec3 rc = vec3(5.5e-6, 13.0e-6, 22.4e-6);
    const float mc = 21e-6, g = 0.758;
    vec3 r = normalize(dir), sd = normalize(sun);
    vec2 bd = _rsi(o, r, _AR);
    if (bd.x > bd.y) return vec4(0.0, 0.0, 0.0, 1.0);
    bd.x = max(bd.x, 0.0);
    vec2 gr = _rsi(o, r, _ER);
    if (gr.x <= gr.y && gr.x > 0.0) bd.y = min(bd.y, gr.x);
    float ps = (bd.y - bd.x) / 5.0, pt = bd.x + ps * 0.5, prd = 0.0, pmd = 0.0;
    vec3 tr = vec3(0.0), tm = vec3(0.0);
    float mu = dot(r, sd), m2 = mu * mu, g2 = g * g;
    float rp = 3.0 / (16.0 * PI) * (1.0 + m2);
    float mp = 3.0 / (8.0 * PI) * ((1.0 - g2) * (m2 + 1.0)) / (pow(1.0 + g2 - 2.0 * mu * g, 1.5) * (2.0 + g2));
    for (int i = 0; i < 5; ++i) {
        vec3 sp = o + r * pt;
        float sh = length(sp) - _ER, rs = exp(-sh / 8e3) * ps, ms = exp(-sh / 1.2e3) * ps;
        prd += rs; pmd += ms;
        float ls = _rsi(sp, sd, _AR).y / 3.0, lt = ls * 0.5, lrd = 0.0, lmd = 0.0;
        for (int j = 0; j < 3; ++j) {
            float lh = length(sp + sd * lt) - _ER;
            lrd += exp(-lh / 8e3) * ls; lmd += exp(-lh / 1.2e3) * ls; lt += ls;
        }
        vec3 at = exp(-(mc * (pmd + lmd) + rc * (prd + lrd)));
        tr += rs * at; tm += ms * at; pt += ps;
    }
    return vec4(22.0 * (rp * rc * tr + mp * mc * tm), exp(-(length(rc) * length(tr) + mc * length(tm))));
}
void main() {
    vec4 c = _sc(v_vd, atmosphere.camera_position.xyz * _ER, atmosphere.sun_position.xyz);
    c.rgb = 1.0 - exp(-c.rgb);
    c = pow(c, vec4(1.0 / 2.2));
    fragColor = vec4(c.rgb, 1.0 - c.a) * atmosphere.sun_position.w;
}
",
};

pub(crate) const ATMOSPHERE_ES: GlslEsSource = ATMOSPHERE.es(&GlslEsDeclarations::DEFAULT);
