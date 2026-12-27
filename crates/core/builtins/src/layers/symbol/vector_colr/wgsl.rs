//! WGSL fragment helpers for GPU `COLRv0`/`COLRv1` + Slug rendering.

macro_rules! helpers {
    () => {
        r"
fn vcolr_fetch(idx: u32) -> vec4<f32> {
    return textureLoad(vector_glyphs, vec2<u32>(idx & 1023u, idx >> 10u), 0);
}

fn vcolr_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(c / 12.92, pow(max((c + 0.055) / 1.055, vec3<f32>(0.0001)), vec3<f32>(2.4)), c > vec3<f32>(0.04045));
}

fn vcolr_linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let cl = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(cl * 12.92, 1.055 * pow(max(cl, vec3<f32>(0.0031308)), vec3<f32>(1.0 / 2.4)) - 0.055, cl > vec3<f32>(0.0031308));
}

fn vcolr_premul_srgb_to_straight_linear(c: vec4<f32>) -> vec4<f32> {
    if (c.a <= 0.000001) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(vcolr_srgb_to_linear(clamp(c.rgb / c.a, vec3<f32>(0.0), vec3<f32>(1.0))), clamp(c.a, 0.0, 1.0));
}

fn vcolr_root_code(y1: f32, y2: f32, y3: f32) -> u32 {
    let i1 = bitcast<u32>(y1) >> 31u;
    let i2 = bitcast<u32>(y2) >> 30u;
    let i3 = bitcast<u32>(y3) >> 29u;
    let shift = (i3 & 4u) | (i2 & 2u) | (i1 & 1u);
    return (0x2E74u >> shift) & 0x0101u;
}

fn vcolr_solve_horiz(a: vec2<f32>, b: vec2<f32>, p1: vec2<f32>) -> vec2<f32> {
    var t1: f32;
    var t2: f32;
    if (abs(a.y) <= abs(b.y) * 0.00001) {
        t1 = select(0.0, p1.y / (2.0 * b.y), abs(b.y) > 1e-12);
        t2 = t1;
    } else {
        let d = sqrt(max(b.y * b.y - a.y * p1.y, 0.0));
        let ra = 1.0 / a.y;
        t1 = (b.y - d) * ra;
        t2 = (b.y + d) * ra;
    }
    return vec2<f32>(
        (a.x * t1 - 2.0 * b.x) * t1 + p1.x,
        (a.x * t2 - 2.0 * b.x) * t2 + p1.x
    );
}

fn vcolr_solve_vert(a: vec2<f32>, b: vec2<f32>, p1: vec2<f32>) -> vec2<f32> {
    var t1: f32;
    var t2: f32;
    if (abs(a.x) <= abs(b.x) * 0.00001) {
        t1 = select(0.0, p1.x / (2.0 * b.x), abs(b.x) > 1e-12);
        t2 = t1;
    } else {
        let d = sqrt(max(b.x * b.x - a.x * p1.x, 0.0));
        let ra = 1.0 / a.x;
        t1 = (b.x - d) * ra;
        t2 = (b.x + d) * ra;
    }
    return vec2<f32>(
        (a.y * t1 - 2.0 * b.y) * t1 + p1.y,
        (a.y * t2 - 2.0 * b.y) * t2 + p1.y
    );
}

fn vcolr_slug_sample(rc: vec2<f32>, pixels_per_em: vec2<f32>, clip_base: u32) -> vec2<f32> {
    let ext = vcolr_fetch(clip_base);
    let half_px = vec2<f32>(0.5) / pixels_per_em;
    if (rc.x < ext.x - half_px.x || rc.x > ext.z + half_px.x || rc.y < ext.y - half_px.y || rc.y > ext.w + half_px.y) {
        return vec2<f32>(0.0, 0.0);
    }
    let h1 = vcolr_fetch(clip_base + 1u);
    let num_h = u32(h1.x);
    let num_v = u32(h1.y);
    let bands_off = clip_base + u32(h1.z);
    let curves_off = clip_base + u32(h1.w);

    let ext_size = max(ext.zw - ext.xy, vec2<f32>(0.000001));
    let bx = u32(clamp(floor((rc.x - ext.x) / ext_size.x * f32(num_v)), 0.0, f32(num_v - 1u)));
    let by = u32(clamp(floor((rc.y - ext.y) / ext_size.y * f32(num_h)), 0.0, f32(num_h - 1u)));

    let hband = vcolr_fetch(bands_off + by);
    let h_count = u32(hband.x);
    let h_left = rc.x < hband.w;
    let h_list = clip_base + u32(select(hband.y, hband.z, h_left));

    var xcov: f32 = 0.0;
    var xwgt: f32 = 0.0;
    var xpos: f32 = 0.0;
    var xneg: f32 = 0.0;
    for (var ci: u32 = 0u; ci < h_count; ci = ci + 1u) {
        let idx_tex = vcolr_fetch(h_list + (ci >> 2u));
        let lane = ci & 3u;
        let curve_idx = u32(select(select(idx_tex.x, idx_tex.y, lane == 1u), select(idx_tex.z, idx_tex.w, lane == 3u), lane >= 2u));
        let q01 = vcolr_fetch(curves_off + curve_idx * 2u);
        let q2 = vcolr_fetch(curves_off + curve_idx * 2u + 1u);
        let p1 = q01.xy - rc;
        let p2 = q01.zw - rc;
        let p3 = q2.xy - rc;
        if (h_left) {
            if (min(min(p1.x, p2.x), p3.x) * pixels_per_em.x > 0.5) { break; }
        } else {
            if (max(max(p1.x, p2.x), p3.x) * pixels_per_em.x < -0.5) { break; }
        }
        let code = vcolr_root_code(p1.y, p2.y, p3.y);
        if (code != 0u) {
            let a = q01.xy - 2.0 * q01.zw + q2.xy;
            let b = q01.xy - q01.zw;
            let r = vcolr_solve_horiz(a, b, p1) * pixels_per_em.x;
            let cov = select(clamp(r + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0)), clamp(vec2<f32>(0.5) - r, vec2<f32>(0.0), vec2<f32>(1.0)), h_left);
            if ((code & 1u) != 0u) {
                xcov = xcov + cov.x;
                xwgt = max(xwgt, clamp(1.0 - abs(r.x) * 2.0, 0.0, 1.0));
                xpos = xpos + clamp(1.0 - abs(r.x), 0.0, 1.0);
            }
            if (code > 1u) {
                xcov = xcov - cov.y;
                xwgt = max(xwgt, clamp(1.0 - abs(r.y) * 2.0, 0.0, 1.0));
                xneg = xneg + clamp(1.0 - abs(r.y), 0.0, 1.0);
            }
        }
    }
    if (h_left) { xcov = -xcov; }

    let vband = vcolr_fetch(bands_off + num_h + bx);
    let v_count = u32(vband.x);
    let v_down = rc.y < vband.w;
    let v_list = clip_base + u32(select(vband.y, vband.z, v_down));

    var ycov: f32 = 0.0;
    var ywgt: f32 = 0.0;
    var ypos: f32 = 0.0;
    var yneg: f32 = 0.0;
    for (var ci: u32 = 0u; ci < v_count; ci = ci + 1u) {
        let idx_tex = vcolr_fetch(v_list + (ci >> 2u));
        let lane = ci & 3u;
        let curve_idx = u32(select(select(idx_tex.x, idx_tex.y, lane == 1u), select(idx_tex.z, idx_tex.w, lane == 3u), lane >= 2u));
        let q01 = vcolr_fetch(curves_off + curve_idx * 2u);
        let q2 = vcolr_fetch(curves_off + curve_idx * 2u + 1u);
        let p1 = q01.xy - rc;
        let p2 = q01.zw - rc;
        let p3 = q2.xy - rc;
        if (v_down) {
            if (min(min(p1.y, p2.y), p3.y) * pixels_per_em.y > 0.5) { break; }
        } else {
            if (max(max(p1.y, p2.y), p3.y) * pixels_per_em.y < -0.5) { break; }
        }
        let code = vcolr_root_code(p1.x, p2.x, p3.x);
        if (code != 0u) {
            let a = q01.xy - 2.0 * q01.zw + q2.xy;
            let b = q01.xy - q01.zw;
            let r = vcolr_solve_vert(a, b, p1) * pixels_per_em.y;
            let cov = select(clamp(r + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0)), clamp(vec2<f32>(0.5) - r, vec2<f32>(0.0), vec2<f32>(1.0)), v_down);
            if ((code & 1u) != 0u) {
                ycov = ycov - cov.x;
                ywgt = max(ywgt, clamp(1.0 - abs(r.x) * 2.0, 0.0, 1.0));
                yneg = yneg + clamp(1.0 - abs(r.x), 0.0, 1.0);
            }
            if (code > 1u) {
                ycov = ycov + cov.y;
                ywgt = max(ywgt, clamp(1.0 - abs(r.y) * 2.0, 0.0, 1.0));
                ypos = ypos + clamp(1.0 - abs(r.y), 0.0, 1.0);
            }
        }
    }
    if (v_down) { ycov = -ycov; }

    let cov = clamp(max(abs(xcov * xwgt + ycov * ywgt) / max(xwgt + ywgt, 1.0 / 65536.0), min(abs(xcov), abs(ycov))), 0.0, 1.0);
    return vec2<f32>(cov, max(max(xpos, xneg), max(ypos, yneg)));
}

fn vcolr_slug(rc: vec2<f32>, pixels_per_em: vec2<f32>, clip_base: u32) -> f32 {
    let s = vcolr_slug_sample(rc, pixels_per_em, clip_base);
    let ppem = min(pixels_per_em.x, pixels_per_em.y);
    let refine = s.y > 1.05;
    if (refine || ppem < 16.0) {
        let d = select((vec2<f32>(1.0) / pixels_per_em) * (1.0 / 3.0), vec2<f32>(0.25) / pixels_per_em, refine);
        let sub = select(pixels_per_em, pixels_per_em * 2.0, refine);
        var sum: f32 = 0.0;
        for (var k: u32 = 0u; k < 4u; k = k + 1u) {
            let off = vec2<f32>(select(-d.x, d.x, (k & 1u) != 0u), select(-d.y, d.y, (k & 2u) != 0u));
            sum = sum + vcolr_slug_sample(rc + off, sub, clip_base).x;
        }
        let sub_cov = 0.25 * sum;
        return select(mix(s.x, sub_cov, 1.0 - smoothstep(8.0, 16.0, ppem)), sub_cov, refine);
    }
    return s.x;
}

fn vcolr_eval_clips(rc: vec2<f32>, pixels_per_em: vec2<f32>, blob_base: u32, count: u32, clips: vec4<f32>) -> f32 {
    var cov: f32 = 1.0;
    for (var ci: u32 = 0u; ci < count; ci = ci + 1u) {
        if (cov <= 0.0) { break; }
        let off = u32(select(select(clips.x, clips.y, ci == 1u), select(clips.z, clips.w, ci == 3u), ci >= 2u));
        cov = cov * vcolr_slug(rc, pixels_per_em, blob_base + off);
    }
    return cov;
}

fn vcolr_resolve_color(
    palette_idx: i32,
    alpha_mul: f32,
    default_rgba: vec4<f32>,
    fg_lin: vec4<f32>,
    ov_idx: vec4<i32>,
    ov0: vec4<f32>,
    ov1: vec4<f32>,
    ov2: vec4<f32>,
    ov3: vec4<f32>
) -> vec4<f32> {
    var rgba = default_rgba;
    if (palette_idx == 65535) {
        rgba = fg_lin;
    } else if (palette_idx == ov_idx.x && ov0.a >= 0.0) {
        rgba = ov0;
    } else if (palette_idx == ov_idx.y && ov1.a >= 0.0) {
        rgba = ov1;
    } else if (palette_idx == ov_idx.z && ov2.a >= 0.0) {
        rgba = ov2;
    } else if (palette_idx == ov_idx.w && ov3.a >= 0.0) {
        rgba = ov3;
    }
    let a = clamp(rgba.a * alpha_mul, 0.0, 1.0);
    return vec4<f32>(rgba.rgb * a, a);
}

fn vcolr_unpremul(c: vec4<f32>) -> vec3<f32> {
    if (c.a <= 0.000001) { return vec3<f32>(0.0); }
    return clamp(c.rgb / c.a, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn vcolr_hard_light(cb: f32, cs: f32) -> f32 {
    if (cs <= 0.5) { return cb * (2.0 * cs); }
    let s = 2.0 * cs - 1.0;
    return cb + s - cb * s;
}

fn vcolr_color_dodge(cb: f32, cs: f32) -> f32 {
    if (cb <= 0.0) { return 0.0; }
    if (cs >= 1.0) { return 1.0; }
    return min(cb / (1.0 - cs), 1.0);
}

fn vcolr_color_burn(cb: f32, cs: f32) -> f32 {
    if (cb >= 1.0) { return 1.0; }
    if (cs <= 0.0) { return 0.0; }
    return 1.0 - min((1.0 - cb) / cs, 1.0);
}

fn vcolr_soft_light(cb: f32, cs: f32) -> f32 {
    if (cs <= 0.5) { return cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb); }
    let d = select(sqrt(cb), ((16.0 * cb - 12.0) * cb + 4.0) * cb, cb <= 0.25);
    return cb + (2.0 * cs - 1.0) * (d - cb);
}

fn vcolr_lum(c: vec3<f32>) -> f32 { return 0.3 * c.r + 0.59 * c.g + 0.11 * c.b; }
fn vcolr_sat(c: vec3<f32>) -> f32 { return max(max(c.r, c.g), c.b) - min(min(c.r, c.g), c.b); }

fn vcolr_clip_color(c_in: vec3<f32>) -> vec3<f32> {
    var c = c_in;
    let l = vcolr_lum(c);
    let n = min(min(c.r, c.g), c.b);
    let x = max(max(c.r, c.g), c.b);
    if (n < 0.0 && abs(l - n) > 0.000001) { c = vec3<f32>(l) + (c - vec3<f32>(l)) * (l / (l - n)); }
    if (x > 1.0 && abs(x - l) > 0.000001) { c = vec3<f32>(l) + (c - vec3<f32>(l)) * ((1.0 - l) / (x - l)); }
    return c;
}

fn vcolr_set_lum(c: vec3<f32>, l: f32) -> vec3<f32> { return vcolr_clip_color(c + vec3<f32>(l - vcolr_lum(c))); }

fn vcolr_set_sat(c: vec3<f32>, s: f32) -> vec3<f32> {
    let mn = min(min(c.r, c.g), c.b);
    let mx = max(max(c.r, c.g), c.b);
    let span = mx - mn;
    if (span <= 0.000001) { return vec3<f32>(0.0); }
    return (c - vec3<f32>(mn)) * (s / span);
}

fn vcolr_composite(src: vec4<f32>, dst: vec4<f32>, mode: u32) -> vec4<f32> {
    let sa = src.a;
    let da = dst.a;
    if (mode == 3u) { return src + dst * (1.0 - sa); }
    if (mode == 0u) { return vec4<f32>(0.0); }
    if (mode == 1u) { return src; }
    if (mode == 2u) { return dst; }
    if (mode == 4u) { return dst + src * (1.0 - da); }
    if (mode == 5u) { return src * da; }
    if (mode == 6u) { return dst * sa; }
    if (mode == 7u) { return src * (1.0 - da); }
    if (mode == 8u) { return dst * (1.0 - sa); }
    if (mode == 9u) { return vec4<f32>(src.rgb * da + dst.rgb * (1.0 - sa), da); }
    if (mode == 10u) { return vec4<f32>(dst.rgb * sa + src.rgb * (1.0 - da), sa); }
    if (mode == 11u) { return vec4<f32>(src.rgb * (1.0 - da) + dst.rgb * (1.0 - sa), sa * (1.0 - da) + da * (1.0 - sa)); }
    if (mode == 12u) { return min(src + dst, vec4<f32>(1.0)); }

    let cs = vcolr_unpremul(src);
    let cb = vcolr_unpremul(dst);
    var b = cs;
    if (mode == 13u) { b = cb + cs - cb * cs; }
    else if (mode == 14u) { b = vec3<f32>(vcolr_hard_light(cs.r, cb.r), vcolr_hard_light(cs.g, cb.g), vcolr_hard_light(cs.b, cb.b)); }
    else if (mode == 15u) { b = min(cb, cs); }
    else if (mode == 16u) { b = max(cb, cs); }
    else if (mode == 17u) { b = vec3<f32>(vcolr_color_dodge(cb.r, cs.r), vcolr_color_dodge(cb.g, cs.g), vcolr_color_dodge(cb.b, cs.b)); }
    else if (mode == 18u) { b = vec3<f32>(vcolr_color_burn(cb.r, cs.r), vcolr_color_burn(cb.g, cs.g), vcolr_color_burn(cb.b, cs.b)); }
    else if (mode == 19u) { b = vec3<f32>(vcolr_hard_light(cb.r, cs.r), vcolr_hard_light(cb.g, cs.g), vcolr_hard_light(cb.b, cs.b)); }
    else if (mode == 20u) { b = vec3<f32>(vcolr_soft_light(cb.r, cs.r), vcolr_soft_light(cb.g, cs.g), vcolr_soft_light(cb.b, cs.b)); }
    else if (mode == 21u) { b = abs(cb - cs); }
    else if (mode == 22u) { b = cb + cs - 2.0 * cb * cs; }
    else if (mode == 23u) { b = cb * cs; }
    else if (mode == 24u) { b = vcolr_set_lum(vcolr_set_sat(cs, vcolr_sat(cb)), vcolr_lum(cb)); }
    else if (mode == 25u) { b = vcolr_set_lum(vcolr_set_sat(cb, vcolr_sat(cs)), vcolr_lum(cb)); }
    else if (mode == 26u) { b = vcolr_set_lum(cs, vcolr_lum(cb)); }
    else if (mode == 27u) { b = vcolr_set_lum(cb, vcolr_lum(cs)); }
    let ao = clamp(sa + da - sa * da, 0.0, 1.0);
    let co = clamp((1.0 - da) * src.rgb + (1.0 - sa) * dst.rgb + sa * da * b, vec3<f32>(0.0), vec3<f32>(ao));
    return vec4<f32>(co, ao);
}

fn vcolr_eval_glyph(
    uv: vec2<f32>,
    uv_step: vec2<f32>,
    blob_base: u32,
    fg_lin: vec4<f32>,
    ov_idx: vec4<i32>,
    ov0: vec4<f32>,
    ov1: vec4<f32>,
    ov2: vec4<f32>,
    ov3: vec4<f32>
) -> vec4<f32> {
    let ext = vcolr_fetch(blob_base);
    let rc = vec2<f32>(mix(ext.x, ext.z, uv.x), mix(ext.w, ext.y, uv.y));
    let ems_per_px = max(uv_step * vec2<f32>(ext.z - ext.x, ext.w - ext.y), vec2<f32>(0.000001));
    let pixels_per_em = vec2<f32>(1.0) / ems_per_px;

    let h1 = vcolr_fetch(blob_base + 1u);
    let num_ops = u32(h1.x);
    var cursor = blob_base + u32(h1.y);
    var acc = vec4<f32>(0.0);
    var stack: array<vec4<f32>, 4>;
    var sp: u32 = 0u;

    for (var i: u32 = 0u; i < num_ops; i = i + 1u) {
        let t0 = vcolr_fetch(cursor);
        let op = u32(t0.x);
        var cov: f32 = 1.0;
        if (op == 0u || op == 1u || (op == 3u && sp > 0u)) {
            let clips = vcolr_fetch(cursor + 1u);
            let clip_count = select(u32(t0.y), u32(t0.z), op == 3u);
            cov = vcolr_eval_clips(rc, pixels_per_em, blob_base, clip_count, clips);
        }
        if (op == 0u) {
            if (cov > 0.0) {
                let default_rgba = vcolr_fetch(cursor + 2u);
                let c = vcolr_resolve_color(i32(t0.z), t0.w, default_rgba, fg_lin, ov_idx, ov0, ov1, ov2, ov3);
                let src = c * cov;
                acc = src + acc * (1.0 - src.a);
            }
            cursor = cursor + 3u;
        } else if (op == 1u) {
            if (cov > 0.0) {
                let t2 = vcolr_fetch(cursor + 2u);
                let gbase = blob_base + u32(t2.x);
                let stop_count = u32(t2.y);
                let subtype = u32(t0.z);
                let extend = u32(t0.w);
                let m = vcolr_fetch(gbase);
                let tr = vcolr_fetch(gbase + 1u);
                let g2 = vcolr_fetch(gbase + 2u);
                let g3 = vcolr_fetch(gbase + 3u);
                let bx = m.x * rc.x + m.y * rc.y + tr.x;
                let by = m.z * rc.x + m.w * rc.y + tr.y;
                var valid = true;
                var t: f32 = 0.0;
                if (subtype == 0u) {
                    if (stop_count == 1u) { t = 0.0; }
                    else if (g3.x <= 1e-12) { valid = false; }
                    else { t = ((bx - g2.x) * g2.z + (by - g2.y) * g2.w) / g3.x; }
                } else if (subtype == 1u) {
                    let pdx = bx - g2.x;
                    let pdy = by - g2.y;
                    let r0 = g2.z;
                    let rd = g2.w;
                    let cdx = g3.x;
                    let cdy = g3.y;
                    let a = g3.z;
                    let hb = -(pdx * cdx + pdy * cdy + r0 * rd);
                    let cc = pdx * pdx + pdy * pdy - r0 * r0;
                    if (abs(a) < 0.000001) {
                        if (abs(hb) < 0.000001) { valid = false; }
                        else {
                            t = -cc / (2.0 * hb);
                            if (r0 + t * rd < 0.0) { valid = false; }
                        }
                    } else {
                        let disc = hb * hb - a * cc;
                        if (disc < 0.0) { valid = false; }
                        else {
                            let sd = sqrt(disc);
                            let r1 = (-hb + sd) / a;
                            let r2 = (-hb - sd) / a;
                            let hi = max(r1, r2);
                            let lo = min(r1, r2);
                            if (r0 + hi * rd >= 0.0) { t = hi; }
                            else if (r0 + lo * rd >= 0.0) { t = lo; }
                            else { valid = false; }
                        }
                    }
                } else {
                    var angle = degrees(atan2(-(by - g2.y), bx - g2.x));
                    angle = angle - 360.0 * floor(angle / 360.0);
                    let span = g2.w;
                    if (abs(span) <= 0.000001) {
                        if (extend == 0u) { t = select(1.0, 0.0, angle < g2.z); }
                        else { valid = false; }
                    } else {
                        t = (angle - g2.z) / span;
                    }
                }
                if (valid && stop_count > 0u) {
                    var u = clamp(t, 0.0, 1.0);
                    if (extend == 1u) { u = t - floor(t); }
                    else if (extend == 2u) {
                        let mm = t - 2.0 * floor(t * 0.5);
                        u = select(mm, 2.0 - mm, mm > 1.0);
                    }
                    let s0_first = vcolr_fetch(gbase + 4u);
                    let s1_first = vcolr_fetch(gbase + 5u);
                    var prev_off = s0_first.x;
                    var prev_col = vcolr_resolve_color(i32(s0_first.y), s0_first.z, s1_first, fg_lin, ov_idx, ov0, ov1, ov2, ov3);
                    var col = prev_col;
                    if (u > prev_off) {
                        for (var si: u32 = 1u; si < stop_count; si = si + 1u) {
                            let s0 = vcolr_fetch(gbase + 4u + si * 2u);
                            let s1 = vcolr_fetch(gbase + 5u + si * 2u);
                            let off = s0.x;
                            let c = vcolr_resolve_color(i32(s0.y), s0.z, s1, fg_lin, ov_idx, ov0, ov1, ov2, ov3);
                            if (u <= off) {
                                let spn = off - prev_off;
                                let f = select(clamp((u - prev_off) / spn, 0.0, 1.0), 0.0, spn <= 0.000001);
                                col = mix(prev_col, c, f);
                                break;
                            }
                            prev_off = off;
                            prev_col = c;
                            col = c;
                        }
                    }
                    let src = col * cov;
                    acc = src + acc * (1.0 - src.a);
                }
            }
            cursor = cursor + 3u;
        } else if (op == 2u) {
            if (sp < 4u) {
                stack[sp] = acc;
                sp = sp + 1u;
            }
            acc = vec4<f32>(0.0);
            cursor = cursor + 1u;
        } else if (op == 3u) {
            if (sp > 0u) {
                sp = sp - 1u;
                let src = acc;
                let dst = stack[sp];
                let blended = vcolr_composite(src, dst, u32(t0.y));
                acc = mix(dst, blended, cov);
            }
            cursor = cursor + 2u;
        } else {
            break;
        }
    }

    if (acc.a <= 0.000001) { return vec4<f32>(0.0); }
    let srgb = vcolr_linear_to_srgb(acc.rgb / acc.a);
    return vec4<f32>(srgb * acc.a, acc.a);
}
"
    };
}
pub(crate) use helpers;
