//! MSL fragment helpers for GPU `COLRv0`/`COLRv1` + Slug rendering.

macro_rules! helpers {
    () => {
        r"
float4 vcolr_fetch(texture2d<float, access::read> vg, uint idx) {
    return vg.read(uint2(idx & 1023u, idx >> 10u));
}

float3 vcolr_srgb_to_linear(float3 c) {
    return select(c / 12.92, pow(max((c + 0.055) / 1.055, float3(0.0001)), float3(2.4)), c > float3(0.04045));
}

float3 vcolr_linear_to_srgb(float3 c) {
    float3 cl = clamp(c, float3(0.0), float3(1.0));
    return select(cl * 12.92, 1.055 * pow(max(cl, float3(0.0031308)), float3(1.0 / 2.4)) - 0.055, cl > float3(0.0031308));
}

float4 vcolr_premul_srgb_to_straight_linear(float4 c) {
    if (c.a <= 0.000001) {
        return float4(0.0);
    }
    return float4(vcolr_srgb_to_linear(clamp(c.rgb / c.a, float3(0.0), float3(1.0))), clamp(c.a, 0.0, 1.0));
}

uint vcolr_root_code(float y1, float y2, float y3) {
    uint i1 = as_type<uint>(y1) >> 31u;
    uint i2 = as_type<uint>(y2) >> 30u;
    uint i3 = as_type<uint>(y3) >> 29u;
    uint shift = (i3 & 4u) | (i2 & 2u) | (i1 & 1u);
    return (0x2E74u >> shift) & 0x0101u;
}

float2 vcolr_solve_horiz(float2 a, float2 b, float2 p1) {
    float t1, t2;
    if (abs(a.y) <= abs(b.y) * 0.00001) {
        t1 = abs(b.y) > 1e-12 ? p1.y / (2.0 * b.y) : 0.0;
        t2 = t1;
    } else {
        float d = sqrt(max(b.y * b.y - a.y * p1.y, 0.0));
        float ra = 1.0 / a.y;
        t1 = (b.y - d) * ra;
        t2 = (b.y + d) * ra;
    }
    return float2((a.x * t1 - 2.0 * b.x) * t1 + p1.x, (a.x * t2 - 2.0 * b.x) * t2 + p1.x);
}

float2 vcolr_solve_vert(float2 a, float2 b, float2 p1) {
    float t1, t2;
    if (abs(a.x) <= abs(b.x) * 0.00001) {
        t1 = abs(b.x) > 1e-12 ? p1.x / (2.0 * b.x) : 0.0;
        t2 = t1;
    } else {
        float d = sqrt(max(b.x * b.x - a.x * p1.x, 0.0));
        float ra = 1.0 / a.x;
        t1 = (b.x - d) * ra;
        t2 = (b.x + d) * ra;
    }
    return float2((a.y * t1 - 2.0 * b.y) * t1 + p1.y, (a.y * t2 - 2.0 * b.y) * t2 + p1.y);
}

float2 vcolr_slug_sample(texture2d<float, access::read> vg, float2 rc, float2 pixels_per_em, uint clip_base) {
    float4 ext = vcolr_fetch(vg, clip_base);
    float2 half_px = float2(0.5) / pixels_per_em;
    if (rc.x < ext.x - half_px.x || rc.x > ext.z + half_px.x || rc.y < ext.y - half_px.y || rc.y > ext.w + half_px.y) {
        return float2(0.0, 0.0);
    }
    float4 h1 = vcolr_fetch(vg, clip_base + 1u);
    uint num_h = uint(h1.x);
    uint num_v = uint(h1.y);
    uint bands_off = clip_base + uint(h1.z);
    uint curves_off = clip_base + uint(h1.w);

    float2 ext_size = max(ext.zw - ext.xy, float2(0.000001));
    uint bx = uint(clamp(floor((rc.x - ext.x) / ext_size.x * float(num_v)), 0.0, float(num_v - 1u)));
    uint by = uint(clamp(floor((rc.y - ext.y) / ext_size.y * float(num_h)), 0.0, float(num_h - 1u)));

    float4 hband = vcolr_fetch(vg, bands_off + by);
    uint h_count = uint(hband.x);
    bool h_left = rc.x < hband.w;
    uint h_list = clip_base + uint(h_left ? hband.z : hband.y);

    float xcov = 0.0;
    float xwgt = 0.0;
    float xpos = 0.0;
    float xneg = 0.0;
    for (uint ci = 0u; ci < h_count; ci++) {
        float4 idx_tex = vcolr_fetch(vg, h_list + (ci >> 2u));
        uint curve_idx = uint(idx_tex[ci & 3u]);
        float4 q01 = vcolr_fetch(vg, curves_off + curve_idx * 2u);
        float4 q2 = vcolr_fetch(vg, curves_off + curve_idx * 2u + 1u);
        float2 p1 = q01.xy - rc;
        float2 p2 = q01.zw - rc;
        float2 p3 = q2.xy - rc;
        if (h_left) {
            if (min(min(p1.x, p2.x), p3.x) * pixels_per_em.x > 0.5) { break; }
        } else {
            if (max(max(p1.x, p2.x), p3.x) * pixels_per_em.x < -0.5) { break; }
        }
        uint code = vcolr_root_code(p1.y, p2.y, p3.y);
        if (code != 0u) {
            float2 a = q01.xy - 2.0 * q01.zw + q2.xy;
            float2 b = q01.xy - q01.zw;
            float2 r = vcolr_solve_horiz(a, b, p1) * pixels_per_em.x;
            float2 cov = h_left ? clamp(float2(0.5) - r, float2(0.0), float2(1.0)) : clamp(r + float2(0.5), float2(0.0), float2(1.0));
            if ((code & 1u) != 0u) {
                xcov += cov.x;
                xwgt = max(xwgt, clamp(1.0 - abs(r.x) * 2.0, 0.0, 1.0));
                xpos += clamp(1.0 - abs(r.x), 0.0, 1.0);
            }
            if (code > 1u) {
                xcov -= cov.y;
                xwgt = max(xwgt, clamp(1.0 - abs(r.y) * 2.0, 0.0, 1.0));
                xneg += clamp(1.0 - abs(r.y), 0.0, 1.0);
            }
        }
    }
    if (h_left) { xcov = -xcov; }

    float4 vband = vcolr_fetch(vg, bands_off + num_h + bx);
    uint v_count = uint(vband.x);
    bool v_down = rc.y < vband.w;
    uint v_list = clip_base + uint(v_down ? vband.z : vband.y);

    float ycov = 0.0;
    float ywgt = 0.0;
    float ypos = 0.0;
    float yneg = 0.0;
    for (uint ci = 0u; ci < v_count; ci++) {
        float4 idx_tex = vcolr_fetch(vg, v_list + (ci >> 2u));
        uint curve_idx = uint(idx_tex[ci & 3u]);
        float4 q01 = vcolr_fetch(vg, curves_off + curve_idx * 2u);
        float4 q2 = vcolr_fetch(vg, curves_off + curve_idx * 2u + 1u);
        float2 p1 = q01.xy - rc;
        float2 p2 = q01.zw - rc;
        float2 p3 = q2.xy - rc;
        if (v_down) {
            if (min(min(p1.y, p2.y), p3.y) * pixels_per_em.y > 0.5) { break; }
        } else {
            if (max(max(p1.y, p2.y), p3.y) * pixels_per_em.y < -0.5) { break; }
        }
        uint code = vcolr_root_code(p1.x, p2.x, p3.x);
        if (code != 0u) {
            float2 a = q01.xy - 2.0 * q01.zw + q2.xy;
            float2 b = q01.xy - q01.zw;
            float2 r = vcolr_solve_vert(a, b, p1) * pixels_per_em.y;
            float2 cov = v_down ? clamp(float2(0.5) - r, float2(0.0), float2(1.0)) : clamp(r + float2(0.5), float2(0.0), float2(1.0));
            if ((code & 1u) != 0u) {
                ycov -= cov.x;
                ywgt = max(ywgt, clamp(1.0 - abs(r.x) * 2.0, 0.0, 1.0));
                yneg += clamp(1.0 - abs(r.x), 0.0, 1.0);
            }
            if (code > 1u) {
                ycov += cov.y;
                ywgt = max(ywgt, clamp(1.0 - abs(r.y) * 2.0, 0.0, 1.0));
                ypos += clamp(1.0 - abs(r.y), 0.0, 1.0);
            }
        }
    }
    if (v_down) { ycov = -ycov; }

    float cov = clamp(max(abs(xcov * xwgt + ycov * ywgt) / max(xwgt + ywgt, 1.0 / 65536.0), min(abs(xcov), abs(ycov))), 0.0, 1.0);
    return float2(cov, max(max(xpos, xneg), max(ypos, yneg)));
}

float vcolr_slug(texture2d<float, access::read> vg, float2 rc, float2 pixels_per_em, uint clip_base) {
    float2 s = vcolr_slug_sample(vg, rc, pixels_per_em, clip_base);
    float ppem = min(pixels_per_em.x, pixels_per_em.y);
    bool refine = s.y > 1.05;
    if (refine || ppem < 16.0) {
        float2 d = refine ? (float2(0.25) / pixels_per_em) : ((float2(1.0) / pixels_per_em) * (1.0 / 3.0));
        float2 sub = refine ? (pixels_per_em * 2.0) : pixels_per_em;
        float sum = 0.0;
        for (uint k = 0u; k < 4u; k++) {
            float2 off = float2((k & 1u) != 0u ? d.x : -d.x, (k & 2u) != 0u ? d.y : -d.y);
            sum += vcolr_slug_sample(vg, rc + off, sub, clip_base).x;
        }
        float sub_cov = 0.25 * sum;
        return refine ? sub_cov : mix(s.x, sub_cov, 1.0 - smoothstep(8.0, 16.0, ppem));
    }
    return s.x;
}

float vcolr_eval_clips(texture2d<float, access::read> vg, float2 rc, float2 pixels_per_em, uint blob_base, uint count, float4 clips) {
    float cov = 1.0;
    for (uint ci = 0u; ci < count; ci++) {
        if (cov <= 0.0) { break; }
        uint off = uint(ci < 2u ? (ci == 0u ? clips.x : clips.y) : (ci == 2u ? clips.z : clips.w));
        cov *= vcolr_slug(vg, rc, pixels_per_em, blob_base + off);
    }
    return cov;
}

float4 vcolr_resolve_color(
    int palette_idx,
    float alpha_mul,
    float4 default_rgba,
    float4 fg_lin,
    int4 ov_idx,
    float4 ov0,
    float4 ov1,
    float4 ov2,
    float4 ov3
) {
    float4 rgba = default_rgba;
    if (palette_idx == 65535) { rgba = fg_lin; }
    else if (palette_idx == ov_idx.x && ov0.a >= 0.0) { rgba = ov0; }
    else if (palette_idx == ov_idx.y && ov1.a >= 0.0) { rgba = ov1; }
    else if (palette_idx == ov_idx.z && ov2.a >= 0.0) { rgba = ov2; }
    else if (palette_idx == ov_idx.w && ov3.a >= 0.0) { rgba = ov3; }
    float a = clamp(rgba.a * alpha_mul, 0.0, 1.0);
    return float4(rgba.rgb * a, a);
}

float3 vcolr_unpremul(float4 c) {
    if (c.a <= 0.000001) { return float3(0.0); }
    return clamp(c.rgb / c.a, float3(0.0), float3(1.0));
}

float vcolr_hard_light(float cb, float cs) {
    if (cs <= 0.5) { return cb * (2.0 * cs); }
    float s = 2.0 * cs - 1.0;
    return cb + s - cb * s;
}

float vcolr_color_dodge(float cb, float cs) {
    if (cb <= 0.0) { return 0.0; }
    if (cs >= 1.0) { return 1.0; }
    return min(cb / (1.0 - cs), 1.0);
}

float vcolr_color_burn(float cb, float cs) {
    if (cb >= 1.0) { return 1.0; }
    if (cs <= 0.0) { return 0.0; }
    return 1.0 - min((1.0 - cb) / cs, 1.0);
}

float vcolr_soft_light(float cb, float cs) {
    if (cs <= 0.5) { return cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb); }
    float d = cb <= 0.25 ? ((16.0 * cb - 12.0) * cb + 4.0) * cb : sqrt(cb);
    return cb + (2.0 * cs - 1.0) * (d - cb);
}

float vcolr_lum(float3 c) { return 0.3 * c.r + 0.59 * c.g + 0.11 * c.b; }
float vcolr_sat(float3 c) { return max(max(c.r, c.g), c.b) - min(min(c.r, c.g), c.b); }

float3 vcolr_clip_color(float3 c) {
    float l = vcolr_lum(c);
    float n = min(min(c.r, c.g), c.b);
    float x = max(max(c.r, c.g), c.b);
    if (n < 0.0 && abs(l - n) > 0.000001) { c = float3(l) + (c - float3(l)) * (l / (l - n)); }
    if (x > 1.0 && abs(x - l) > 0.000001) { c = float3(l) + (c - float3(l)) * ((1.0 - l) / (x - l)); }
    return c;
}

float3 vcolr_set_lum(float3 c, float l) { return vcolr_clip_color(c + float3(l - vcolr_lum(c))); }

float3 vcolr_set_sat(float3 c, float s) {
    float mn = min(min(c.r, c.g), c.b);
    float mx = max(max(c.r, c.g), c.b);
    float span = mx - mn;
    if (span <= 0.000001) { return float3(0.0); }
    return (c - float3(mn)) * (s / span);
}

float4 vcolr_composite(float4 src, float4 dst, uint mode) {
    float sa = src.a;
    float da = dst.a;
    if (mode == 3u) { return src + dst * (1.0 - sa); }
    if (mode == 0u) { return float4(0.0); }
    if (mode == 1u) { return src; }
    if (mode == 2u) { return dst; }
    if (mode == 4u) { return dst + src * (1.0 - da); }
    if (mode == 5u) { return src * da; }
    if (mode == 6u) { return dst * sa; }
    if (mode == 7u) { return src * (1.0 - da); }
    if (mode == 8u) { return dst * (1.0 - sa); }
    if (mode == 9u) { return float4(src.rgb * da + dst.rgb * (1.0 - sa), da); }
    if (mode == 10u) { return float4(dst.rgb * sa + src.rgb * (1.0 - da), sa); }
    if (mode == 11u) { return float4(src.rgb * (1.0 - da) + dst.rgb * (1.0 - sa), sa * (1.0 - da) + da * (1.0 - sa)); }
    if (mode == 12u) { return min(src + dst, float4(1.0)); }

    float3 cs = vcolr_unpremul(src);
    float3 cb = vcolr_unpremul(dst);
    float3 b = cs;
    if (mode == 13u) { b = cb + cs - cb * cs; }
    else if (mode == 14u) { b = float3(vcolr_hard_light(cs.r, cb.r), vcolr_hard_light(cs.g, cb.g), vcolr_hard_light(cs.b, cb.b)); }
    else if (mode == 15u) { b = min(cb, cs); }
    else if (mode == 16u) { b = max(cb, cs); }
    else if (mode == 17u) { b = float3(vcolr_color_dodge(cb.r, cs.r), vcolr_color_dodge(cb.g, cs.g), vcolr_color_dodge(cb.b, cs.b)); }
    else if (mode == 18u) { b = float3(vcolr_color_burn(cb.r, cs.r), vcolr_color_burn(cb.g, cs.g), vcolr_color_burn(cb.b, cs.b)); }
    else if (mode == 19u) { b = float3(vcolr_hard_light(cb.r, cs.r), vcolr_hard_light(cb.g, cs.g), vcolr_hard_light(cb.b, cs.b)); }
    else if (mode == 20u) { b = float3(vcolr_soft_light(cb.r, cs.r), vcolr_soft_light(cb.g, cs.g), vcolr_soft_light(cb.b, cs.b)); }
    else if (mode == 21u) { b = abs(cb - cs); }
    else if (mode == 22u) { b = cb + cs - 2.0 * cb * cs; }
    else if (mode == 23u) { b = cb * cs; }
    else if (mode == 24u) { b = vcolr_set_lum(vcolr_set_sat(cs, vcolr_sat(cb)), vcolr_lum(cb)); }
    else if (mode == 25u) { b = vcolr_set_lum(vcolr_set_sat(cb, vcolr_sat(cs)), vcolr_lum(cb)); }
    else if (mode == 26u) { b = vcolr_set_lum(cs, vcolr_lum(cb)); }
    else if (mode == 27u) { b = vcolr_set_lum(cb, vcolr_lum(cs)); }
    float ao = clamp(sa + da - sa * da, 0.0, 1.0);
    float3 co = clamp((1.0 - da) * src.rgb + (1.0 - sa) * dst.rgb + sa * da * b, float3(0.0), float3(ao));
    return float4(co, ao);
}

float4 vcolr_eval_glyph(
    texture2d<float, access::read> vg,
    float2 uv,
    float2 uv_step,
    uint blob_base,
    float4 fg_lin,
    int4 ov_idx,
    float4 ov0,
    float4 ov1,
    float4 ov2,
    float4 ov3
) {
    float4 ext = vcolr_fetch(vg, blob_base);
    float2 rc = float2(mix(ext.x, ext.z, uv.x), mix(ext.w, ext.y, uv.y));
    float2 ems_per_px = max(uv_step * float2(ext.z - ext.x, ext.w - ext.y), float2(0.000001));
    float2 pixels_per_em = float2(1.0) / ems_per_px;

    float4 h1 = vcolr_fetch(vg, blob_base + 1u);
    uint num_ops = uint(h1.x);
    uint cursor = blob_base + uint(h1.y);
    float4 acc = float4(0.0);
    float4 stack[4];
    uint sp = 0u;

    for (uint i = 0u; i < num_ops; i++) {
        float4 t0 = vcolr_fetch(vg, cursor);
        uint op = uint(t0.x);
        float cov = 1.0;
        if (op == 0u || op == 1u || (op == 3u && sp > 0u)) {
            float4 clips = vcolr_fetch(vg, cursor + 1u);
            uint clip_count = op == 3u ? uint(t0.z) : uint(t0.y);
            cov = vcolr_eval_clips(vg, rc, pixels_per_em, blob_base, clip_count, clips);
        }
        if (op == 0u) {
            if (cov > 0.0) {
                float4 default_rgba = vcolr_fetch(vg, cursor + 2u);
                float4 c = vcolr_resolve_color(int(t0.z), t0.w, default_rgba, fg_lin, ov_idx, ov0, ov1, ov2, ov3);
                float4 src = c * cov;
                acc = src + acc * (1.0 - src.a);
            }
            cursor += 3u;
        } else if (op == 1u) {
            if (cov > 0.0) {
                float4 t2 = vcolr_fetch(vg, cursor + 2u);
                uint gbase = blob_base + uint(t2.x);
                uint stop_count = uint(t2.y);
                uint subtype = uint(t0.z);
                uint extend = uint(t0.w);
                float4 m = vcolr_fetch(vg, gbase);
                float4 tr = vcolr_fetch(vg, gbase + 1u);
                float4 g2 = vcolr_fetch(vg, gbase + 2u);
                float4 g3 = vcolr_fetch(vg, gbase + 3u);
                float bx = m.x * rc.x + m.y * rc.y + tr.x;
                float by = m.z * rc.x + m.w * rc.y + tr.y;
                bool valid = true;
                float t = 0.0;
                if (subtype == 0u) {
                    if (stop_count == 1u) { t = 0.0; }
                    else if (g3.x <= 1e-12) { valid = false; }
                    else { t = ((bx - g2.x) * g2.z + (by - g2.y) * g2.w) / g3.x; }
                } else if (subtype == 1u) {
                    float pdx = bx - g2.x;
                    float pdy = by - g2.y;
                    float r0 = g2.z;
                    float rd = g2.w;
                    float cdx = g3.x;
                    float cdy = g3.y;
                    float a = g3.z;
                    float hb = -(pdx * cdx + pdy * cdy + r0 * rd);
                    float cc = pdx * pdx + pdy * pdy - r0 * r0;
                    if (abs(a) < 0.000001) {
                        if (abs(hb) < 0.000001) { valid = false; }
                        else {
                            t = -cc / (2.0 * hb);
                            if (r0 + t * rd < 0.0) { valid = false; }
                        }
                    } else {
                        float disc = hb * hb - a * cc;
                        if (disc < 0.0) { valid = false; }
                        else {
                            float sd = sqrt(disc);
                            float r1 = (-hb + sd) / a;
                            float r2 = (-hb - sd) / a;
                            float hi = max(r1, r2);
                            float lo = min(r1, r2);
                            if (r0 + hi * rd >= 0.0) { t = hi; }
                            else if (r0 + lo * rd >= 0.0) { t = lo; }
                            else { valid = false; }
                        }
                    }
                } else {
                    float angle = atan2(-(by - g2.y), bx - g2.x) * (180.0 / 3.141592653589793);
                    angle = angle - 360.0 * floor(angle / 360.0);
                    float span = g2.w;
                    if (abs(span) <= 0.000001) {
                        if (extend == 0u) { t = angle < g2.z ? 0.0 : 1.0; }
                        else { valid = false; }
                    } else {
                        t = (angle - g2.z) / span;
                    }
                }
                if (valid && stop_count > 0u) {
                    float u = clamp(t, 0.0, 1.0);
                    if (extend == 1u) { u = t - floor(t); }
                    else if (extend == 2u) {
                        float mm = t - 2.0 * floor(t * 0.5);
                        u = mm > 1.0 ? 2.0 - mm : mm;
                    }
                    float4 s0_first = vcolr_fetch(vg, gbase + 4u);
                    float4 s1_first = vcolr_fetch(vg, gbase + 5u);
                    float prev_off = s0_first.x;
                    float4 prev_col = vcolr_resolve_color(int(s0_first.y), s0_first.z, s1_first, fg_lin, ov_idx, ov0, ov1, ov2, ov3);
                    float4 col = prev_col;
                    if (u > prev_off) {
                        for (uint si = 1u; si < stop_count; si++) {
                            float4 s0 = vcolr_fetch(vg, gbase + 4u + si * 2u);
                            float4 s1 = vcolr_fetch(vg, gbase + 5u + si * 2u);
                            float off = s0.x;
                            float4 c = vcolr_resolve_color(int(s0.y), s0.z, s1, fg_lin, ov_idx, ov0, ov1, ov2, ov3);
                            if (u <= off) {
                                float spn = off - prev_off;
                                float f = spn <= 0.000001 ? 0.0 : clamp((u - prev_off) / spn, 0.0, 1.0);
                                col = mix(prev_col, c, f);
                                break;
                            }
                            prev_off = off;
                            prev_col = c;
                            col = c;
                        }
                    }
                    float4 src = col * cov;
                    acc = src + acc * (1.0 - src.a);
                }
            }
            cursor += 3u;
        } else if (op == 2u) {
            if (sp < 4u) {
                stack[sp] = acc;
                sp++;
            }
            acc = float4(0.0);
            cursor += 1u;
        } else if (op == 3u) {
            if (sp > 0u) {
                sp--;
                float4 src = acc;
                float4 dst = stack[sp];
                float4 blended = vcolr_composite(src, dst, uint(t0.y));
                acc = mix(dst, blended, cov);
            }
            cursor += 2u;
        } else {
            break;
        }
    }

    if (acc.a <= 0.000001) { return float4(0.0); }
    float3 srgb = vcolr_linear_to_srgb(acc.rgb / acc.a);
    return float4(srgb * acc.a, acc.a);
}
"
    };
}
pub(crate) use helpers;
