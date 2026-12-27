//! GLSL / GLSL ES 300 / Vulkan GLSL fragment helpers for GPU `COLRv0`/`COLRv1` + Slug rendering.

macro_rules! helpers {
    () => {
        r"
highp vec4 vcolr_fetch(highp uint idx) {
    return texelFetch(u_vector_glyphs, ivec2(int(idx & 1023u), int(idx >> 10u)), 0);
}

highp vec3 vcolr_srgb_to_linear(highp vec3 c) {
    return mix(c / 12.92, pow(max((c + 0.055) / 1.055, vec3(0.0001)), vec3(2.4)), greaterThan(c, vec3(0.04045)));
}

highp vec3 vcolr_linear_to_srgb(highp vec3 c) {
    highp vec3 cl = clamp(c, vec3(0.0), vec3(1.0));
    return mix(cl * 12.92, 1.055 * pow(max(cl, vec3(0.0031308)), vec3(1.0 / 2.4)) - 0.055, greaterThan(cl, vec3(0.0031308)));
}

highp vec4 vcolr_premul_srgb_to_straight_linear(highp vec4 c) {
    if (c.a <= 0.000001) {
        return vec4(0.0);
    }
    return vec4(vcolr_srgb_to_linear(clamp(c.rgb / c.a, vec3(0.0), vec3(1.0))), clamp(c.a, 0.0, 1.0));
}

highp uint vcolr_root_code(highp float y1, highp float y2, highp float y3) {
    highp uint i1 = floatBitsToUint(y1) >> 31u;
    highp uint i2 = floatBitsToUint(y2) >> 30u;
    highp uint i3 = floatBitsToUint(y3) >> 29u;
    highp uint shift = (i3 & 4u) | (i2 & 2u) | (i1 & 1u);
    return (0x2E74u >> shift) & 0x0101u;
}

highp vec2 vcolr_solve_horiz(highp vec2 a, highp vec2 b, highp vec2 p1) {
    highp float t1, t2;
    if (abs(a.y) <= abs(b.y) * 0.00001) {
        t1 = abs(b.y) > 1e-12 ? p1.y / (2.0 * b.y) : 0.0;
        t2 = t1;
    } else {
        highp float d = sqrt(max(b.y * b.y - a.y * p1.y, 0.0));
        highp float ra = 1.0 / a.y;
        t1 = (b.y - d) * ra;
        t2 = (b.y + d) * ra;
    }
    return vec2((a.x * t1 - 2.0 * b.x) * t1 + p1.x, (a.x * t2 - 2.0 * b.x) * t2 + p1.x);
}

highp vec2 vcolr_solve_vert(highp vec2 a, highp vec2 b, highp vec2 p1) {
    highp float t1, t2;
    if (abs(a.x) <= abs(b.x) * 0.00001) {
        t1 = abs(b.x) > 1e-12 ? p1.x / (2.0 * b.x) : 0.0;
        t2 = t1;
    } else {
        highp float d = sqrt(max(b.x * b.x - a.x * p1.x, 0.0));
        highp float ra = 1.0 / a.x;
        t1 = (b.x - d) * ra;
        t2 = (b.x + d) * ra;
    }
    return vec2((a.y * t1 - 2.0 * b.y) * t1 + p1.y, (a.y * t2 - 2.0 * b.y) * t2 + p1.y);
}

highp vec2 vcolr_slug_sample(highp vec2 rc, highp vec2 pixels_per_em, highp uint clip_base) {
    highp vec4 ext = vcolr_fetch(clip_base);
    highp vec2 half_px = vec2(0.5) / pixels_per_em;
    if (rc.x < ext.x - half_px.x || rc.x > ext.z + half_px.x || rc.y < ext.y - half_px.y || rc.y > ext.w + half_px.y) {
        return vec2(0.0, 0.0);
    }
    highp vec4 h1 = vcolr_fetch(clip_base + 1u);
    highp uint num_h = uint(h1.x);
    highp uint num_v = uint(h1.y);
    highp uint bands_off = clip_base + uint(h1.z);
    highp uint curves_off = clip_base + uint(h1.w);

    highp vec2 ext_size = max(ext.zw - ext.xy, vec2(0.000001));
    highp uint bx = uint(clamp(floor((rc.x - ext.x) / ext_size.x * float(num_v)), 0.0, float(num_v - 1u)));
    highp uint by = uint(clamp(floor((rc.y - ext.y) / ext_size.y * float(num_h)), 0.0, float(num_h - 1u)));

    highp vec4 hband = vcolr_fetch(bands_off + by);
    highp uint h_count = uint(hband.x);
    bool h_left = rc.x < hband.w;
    highp uint h_list = clip_base + uint(h_left ? hband.z : hband.y);

    highp float xcov = 0.0;
    highp float xwgt = 0.0;
    highp float xpos = 0.0;
    highp float xneg = 0.0;
    for (highp uint ci = 0u; ci < h_count; ci++) {
        highp vec4 idx_tex = vcolr_fetch(h_list + (ci >> 2u));
        highp uint lane = ci & 3u;
        highp uint curve_idx = uint(lane < 2u ? (lane == 0u ? idx_tex.x : idx_tex.y) : (lane == 2u ? idx_tex.z : idx_tex.w));
        highp vec4 q01 = vcolr_fetch(curves_off + curve_idx * 2u);
        highp vec4 q2 = vcolr_fetch(curves_off + curve_idx * 2u + 1u);
        highp vec2 p1 = q01.xy - rc;
        highp vec2 p2 = q01.zw - rc;
        highp vec2 p3 = q2.xy - rc;
        if (h_left) {
            if (min(min(p1.x, p2.x), p3.x) * pixels_per_em.x > 0.5) { break; }
        } else {
            if (max(max(p1.x, p2.x), p3.x) * pixels_per_em.x < -0.5) { break; }
        }
        highp uint code = vcolr_root_code(p1.y, p2.y, p3.y);
        if (code != 0u) {
            highp vec2 a = q01.xy - 2.0 * q01.zw + q2.xy;
            highp vec2 b = q01.xy - q01.zw;
            highp vec2 r = vcolr_solve_horiz(a, b, p1) * pixels_per_em.x;
            highp vec2 cov = h_left ? clamp(vec2(0.5) - r, vec2(0.0), vec2(1.0)) : clamp(r + vec2(0.5), vec2(0.0), vec2(1.0));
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

    highp vec4 vband = vcolr_fetch(bands_off + num_h + bx);
    highp uint v_count = uint(vband.x);
    bool v_down = rc.y < vband.w;
    highp uint v_list = clip_base + uint(v_down ? vband.z : vband.y);

    highp float ycov = 0.0;
    highp float ywgt = 0.0;
    highp float ypos = 0.0;
    highp float yneg = 0.0;
    for (highp uint ci = 0u; ci < v_count; ci++) {
        highp vec4 idx_tex = vcolr_fetch(v_list + (ci >> 2u));
        highp uint lane = ci & 3u;
        highp uint curve_idx = uint(lane < 2u ? (lane == 0u ? idx_tex.x : idx_tex.y) : (lane == 2u ? idx_tex.z : idx_tex.w));
        highp vec4 q01 = vcolr_fetch(curves_off + curve_idx * 2u);
        highp vec4 q2 = vcolr_fetch(curves_off + curve_idx * 2u + 1u);
        highp vec2 p1 = q01.xy - rc;
        highp vec2 p2 = q01.zw - rc;
        highp vec2 p3 = q2.xy - rc;
        if (v_down) {
            if (min(min(p1.y, p2.y), p3.y) * pixels_per_em.y > 0.5) { break; }
        } else {
            if (max(max(p1.y, p2.y), p3.y) * pixels_per_em.y < -0.5) { break; }
        }
        highp uint code = vcolr_root_code(p1.x, p2.x, p3.x);
        if (code != 0u) {
            highp vec2 a = q01.xy - 2.0 * q01.zw + q2.xy;
            highp vec2 b = q01.xy - q01.zw;
            highp vec2 r = vcolr_solve_vert(a, b, p1) * pixels_per_em.y;
            highp vec2 cov = v_down ? clamp(vec2(0.5) - r, vec2(0.0), vec2(1.0)) : clamp(r + vec2(0.5), vec2(0.0), vec2(1.0));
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

    highp float cov = clamp(max(abs(xcov * xwgt + ycov * ywgt) / max(xwgt + ywgt, 1.0 / 65536.0), min(abs(xcov), abs(ycov))), 0.0, 1.0);
    return vec2(cov, max(max(xpos, xneg), max(ypos, yneg)));
}

highp float vcolr_slug(highp vec2 rc, highp vec2 pixels_per_em, highp uint clip_base) {
    highp vec2 s = vcolr_slug_sample(rc, pixels_per_em, clip_base);
    highp float ppem = min(pixels_per_em.x, pixels_per_em.y);
    bool refine = s.y > 1.05;
    if (refine || ppem < 16.0) {
        highp vec2 d = refine ? (vec2(0.25) / pixels_per_em) : ((vec2(1.0) / pixels_per_em) * (1.0 / 3.0));
        highp vec2 sub = refine ? (pixels_per_em * 2.0) : pixels_per_em;
        highp float sum = 0.0;
        for (highp uint k = 0u; k < 4u; k++) {
            highp vec2 off = vec2((k & 1u) != 0u ? d.x : -d.x, (k & 2u) != 0u ? d.y : -d.y);
            sum += vcolr_slug_sample(rc + off, sub, clip_base).x;
        }
        highp float sub_cov = 0.25 * sum;
        return refine ? sub_cov : mix(s.x, sub_cov, 1.0 - smoothstep(8.0, 16.0, ppem));
    }
    return s.x;
}

highp float vcolr_eval_clips(highp vec2 rc, highp vec2 pixels_per_em, highp uint blob_base, highp uint count, highp vec4 clips) {
    highp float cov = 1.0;
    for (highp uint ci = 0u; ci < count; ci++) {
        if (cov <= 0.0) { break; }
        highp uint off = uint(ci < 2u ? (ci == 0u ? clips.x : clips.y) : (ci == 2u ? clips.z : clips.w));
        cov *= vcolr_slug(rc, pixels_per_em, blob_base + off);
    }
    return cov;
}

highp vec4 vcolr_resolve_color(
    highp int palette_idx,
    highp float alpha_mul,
    highp vec4 default_rgba,
    highp vec4 fg_lin,
    highp ivec4 ov_idx,
    highp vec4 ov0,
    highp vec4 ov1,
    highp vec4 ov2,
    highp vec4 ov3
) {
    highp vec4 rgba = default_rgba;
    if (palette_idx == 65535) { rgba = fg_lin; }
    else if (palette_idx == ov_idx.x && ov0.a >= 0.0) { rgba = ov0; }
    else if (palette_idx == ov_idx.y && ov1.a >= 0.0) { rgba = ov1; }
    else if (palette_idx == ov_idx.z && ov2.a >= 0.0) { rgba = ov2; }
    else if (palette_idx == ov_idx.w && ov3.a >= 0.0) { rgba = ov3; }
    highp float a = clamp(rgba.a * alpha_mul, 0.0, 1.0);
    return vec4(rgba.rgb * a, a);
}

highp vec3 vcolr_unpremul(highp vec4 c) {
    if (c.a <= 0.000001) { return vec3(0.0); }
    return clamp(c.rgb / c.a, vec3(0.0), vec3(1.0));
}

highp float vcolr_hard_light(highp float cb, highp float cs) {
    if (cs <= 0.5) { return cb * (2.0 * cs); }
    highp float s = 2.0 * cs - 1.0;
    return cb + s - cb * s;
}

highp float vcolr_color_dodge(highp float cb, highp float cs) {
    if (cb <= 0.0) { return 0.0; }
    if (cs >= 1.0) { return 1.0; }
    return min(cb / (1.0 - cs), 1.0);
}

highp float vcolr_color_burn(highp float cb, highp float cs) {
    if (cb >= 1.0) { return 1.0; }
    if (cs <= 0.0) { return 0.0; }
    return 1.0 - min((1.0 - cb) / cs, 1.0);
}

highp float vcolr_soft_light(highp float cb, highp float cs) {
    if (cs <= 0.5) { return cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb); }
    highp float d = cb <= 0.25 ? ((16.0 * cb - 12.0) * cb + 4.0) * cb : sqrt(cb);
    return cb + (2.0 * cs - 1.0) * (d - cb);
}

highp float vcolr_lum(highp vec3 c) { return 0.3 * c.r + 0.59 * c.g + 0.11 * c.b; }
highp float vcolr_sat(highp vec3 c) { return max(max(c.r, c.g), c.b) - min(min(c.r, c.g), c.b); }

highp vec3 vcolr_clip_color(highp vec3 c) {
    highp float l = vcolr_lum(c);
    highp float n = min(min(c.r, c.g), c.b);
    highp float x = max(max(c.r, c.g), c.b);
    if (n < 0.0 && abs(l - n) > 0.000001) { c = vec3(l) + (c - vec3(l)) * (l / (l - n)); }
    if (x > 1.0 && abs(x - l) > 0.000001) { c = vec3(l) + (c - vec3(l)) * ((1.0 - l) / (x - l)); }
    return c;
}

highp vec3 vcolr_set_lum(highp vec3 c, highp float l) { return vcolr_clip_color(c + vec3(l - vcolr_lum(c))); }

highp vec3 vcolr_set_sat(highp vec3 c, highp float s) {
    highp float mn = min(min(c.r, c.g), c.b);
    highp float mx = max(max(c.r, c.g), c.b);
    highp float span = mx - mn;
    if (span <= 0.000001) { return vec3(0.0); }
    return (c - vec3(mn)) * (s / span);
}

highp vec4 vcolr_composite(highp vec4 src, highp vec4 dst, highp uint mode) {
    highp float sa = src.a;
    highp float da = dst.a;
    if (mode == 3u) { return src + dst * (1.0 - sa); }
    if (mode == 0u) { return vec4(0.0); }
    if (mode == 1u) { return src; }
    if (mode == 2u) { return dst; }
    if (mode == 4u) { return dst + src * (1.0 - da); }
    if (mode == 5u) { return src * da; }
    if (mode == 6u) { return dst * sa; }
    if (mode == 7u) { return src * (1.0 - da); }
    if (mode == 8u) { return dst * (1.0 - sa); }
    if (mode == 9u) { return vec4(src.rgb * da + dst.rgb * (1.0 - sa), da); }
    if (mode == 10u) { return vec4(dst.rgb * sa + src.rgb * (1.0 - da), sa); }
    if (mode == 11u) { return vec4(src.rgb * (1.0 - da) + dst.rgb * (1.0 - sa), sa * (1.0 - da) + da * (1.0 - sa)); }
    if (mode == 12u) { return min(src + dst, vec4(1.0)); }

    highp vec3 cs = vcolr_unpremul(src);
    highp vec3 cb = vcolr_unpremul(dst);
    highp vec3 b = cs;
    if (mode == 13u) { b = cb + cs - cb * cs; }
    else if (mode == 14u) { b = vec3(vcolr_hard_light(cs.r, cb.r), vcolr_hard_light(cs.g, cb.g), vcolr_hard_light(cs.b, cb.b)); }
    else if (mode == 15u) { b = min(cb, cs); }
    else if (mode == 16u) { b = max(cb, cs); }
    else if (mode == 17u) { b = vec3(vcolr_color_dodge(cb.r, cs.r), vcolr_color_dodge(cb.g, cs.g), vcolr_color_dodge(cb.b, cs.b)); }
    else if (mode == 18u) { b = vec3(vcolr_color_burn(cb.r, cs.r), vcolr_color_burn(cb.g, cs.g), vcolr_color_burn(cb.b, cs.b)); }
    else if (mode == 19u) { b = vec3(vcolr_hard_light(cb.r, cs.r), vcolr_hard_light(cb.g, cs.g), vcolr_hard_light(cb.b, cs.b)); }
    else if (mode == 20u) { b = vec3(vcolr_soft_light(cb.r, cs.r), vcolr_soft_light(cb.g, cs.g), vcolr_soft_light(cb.b, cs.b)); }
    else if (mode == 21u) { b = abs(cb - cs); }
    else if (mode == 22u) { b = cb + cs - 2.0 * cb * cs; }
    else if (mode == 23u) { b = cb * cs; }
    else if (mode == 24u) { b = vcolr_set_lum(vcolr_set_sat(cs, vcolr_sat(cb)), vcolr_lum(cb)); }
    else if (mode == 25u) { b = vcolr_set_lum(vcolr_set_sat(cb, vcolr_sat(cs)), vcolr_lum(cb)); }
    else if (mode == 26u) { b = vcolr_set_lum(cs, vcolr_lum(cb)); }
    else if (mode == 27u) { b = vcolr_set_lum(cb, vcolr_lum(cs)); }
    highp float ao = clamp(sa + da - sa * da, 0.0, 1.0);
    highp vec3 co = clamp((1.0 - da) * src.rgb + (1.0 - sa) * dst.rgb + sa * da * b, vec3(0.0), vec3(ao));
    return vec4(co, ao);
}

highp vec4 vcolr_eval_glyph(
    highp vec2 uv,
    highp vec2 uv_step,
    highp uint blob_base,
    highp vec4 fg_lin,
    highp ivec4 ov_idx,
    highp vec4 ov0,
    highp vec4 ov1,
    highp vec4 ov2,
    highp vec4 ov3
) {
    highp vec4 ext = vcolr_fetch(blob_base);
    highp vec2 rc = vec2(mix(ext.x, ext.z, uv.x), mix(ext.w, ext.y, uv.y));
    highp vec2 ems_per_px = max(uv_step * vec2(ext.z - ext.x, ext.w - ext.y), vec2(0.000001));
    highp vec2 pixels_per_em = vec2(1.0) / ems_per_px;

    highp vec4 h1 = vcolr_fetch(blob_base + 1u);
    highp uint num_ops = uint(h1.x);
    highp uint cursor = blob_base + uint(h1.y);
    highp vec4 acc = vec4(0.0);
    highp vec4 stack[4];
    stack[0] = vec4(0.0);
    stack[1] = vec4(0.0);
    stack[2] = vec4(0.0);
    stack[3] = vec4(0.0);
    highp uint sp = 0u;

    for (highp uint i = 0u; i < num_ops; i++) {
        highp vec4 t0 = vcolr_fetch(cursor);
        highp uint op = uint(t0.x);
        highp float cov = 1.0;
        if (op == 0u || op == 1u || (op == 3u && sp > 0u)) {
            highp vec4 clips = vcolr_fetch(cursor + 1u);
            highp uint clip_count = op == 3u ? uint(t0.z) : uint(t0.y);
            cov = vcolr_eval_clips(rc, pixels_per_em, blob_base, clip_count, clips);
        }
        if (op == 0u) {
            if (cov > 0.0) {
                highp vec4 default_rgba = vcolr_fetch(cursor + 2u);
                highp vec4 c = vcolr_resolve_color(int(t0.z), t0.w, default_rgba, fg_lin, ov_idx, ov0, ov1, ov2, ov3);
                highp vec4 src = c * cov;
                acc = src + acc * (1.0 - src.a);
            }
            cursor += 3u;
        } else if (op == 1u) {
            if (cov > 0.0) {
                highp vec4 t2 = vcolr_fetch(cursor + 2u);
                highp uint gbase = blob_base + uint(t2.x);
                highp uint stop_count = uint(t2.y);
                highp uint subtype = uint(t0.z);
                highp uint extend = uint(t0.w);
                highp vec4 m = vcolr_fetch(gbase);
                highp vec4 tr = vcolr_fetch(gbase + 1u);
                highp vec4 g2 = vcolr_fetch(gbase + 2u);
                highp vec4 g3 = vcolr_fetch(gbase + 3u);
                highp float bx = m.x * rc.x + m.y * rc.y + tr.x;
                highp float by = m.z * rc.x + m.w * rc.y + tr.y;
                bool valid = true;
                highp float t = 0.0;
                if (subtype == 0u) {
                    if (stop_count == 1u) { t = 0.0; }
                    else if (g3.x <= 1e-12) { valid = false; }
                    else { t = ((bx - g2.x) * g2.z + (by - g2.y) * g2.w) / g3.x; }
                } else if (subtype == 1u) {
                    highp float pdx = bx - g2.x;
                    highp float pdy = by - g2.y;
                    highp float r0 = g2.z;
                    highp float rd = g2.w;
                    highp float cdx = g3.x;
                    highp float cdy = g3.y;
                    highp float a = g3.z;
                    highp float hb = -(pdx * cdx + pdy * cdy + r0 * rd);
                    highp float cc = pdx * pdx + pdy * pdy - r0 * r0;
                    if (abs(a) < 0.000001) {
                        if (abs(hb) < 0.000001) { valid = false; }
                        else {
                            t = -cc / (2.0 * hb);
                            if (r0 + t * rd < 0.0) { valid = false; }
                        }
                    } else {
                        highp float disc = hb * hb - a * cc;
                        if (disc < 0.0) { valid = false; }
                        else {
                            highp float sd = sqrt(disc);
                            highp float r1 = (-hb + sd) / a;
                            highp float r2 = (-hb - sd) / a;
                            highp float hi = max(r1, r2);
                            highp float lo = min(r1, r2);
                            if (r0 + hi * rd >= 0.0) { t = hi; }
                            else if (r0 + lo * rd >= 0.0) { t = lo; }
                            else { valid = false; }
                        }
                    }
                } else {
                    highp float angle = degrees(atan(-(by - g2.y), bx - g2.x));
                    angle = angle - 360.0 * floor(angle / 360.0);
                    highp float span = g2.w;
                    if (abs(span) <= 0.000001) {
                        if (extend == 0u) { t = angle < g2.z ? 0.0 : 1.0; }
                        else { valid = false; }
                    } else {
                        t = (angle - g2.z) / span;
                    }
                }
                if (valid && stop_count > 0u) {
                    highp float u = clamp(t, 0.0, 1.0);
                    if (extend == 1u) { u = t - floor(t); }
                    else if (extend == 2u) {
                        highp float mm = t - 2.0 * floor(t * 0.5);
                        u = mm > 1.0 ? 2.0 - mm : mm;
                    }
                    highp vec4 s0_first = vcolr_fetch(gbase + 4u);
                    highp vec4 s1_first = vcolr_fetch(gbase + 5u);
                    highp float prev_off = s0_first.x;
                    highp vec4 prev_col = vcolr_resolve_color(int(s0_first.y), s0_first.z, s1_first, fg_lin, ov_idx, ov0, ov1, ov2, ov3);
                    highp vec4 col = prev_col;
                    if (u > prev_off) {
                        for (highp uint si = 1u; si < stop_count; si++) {
                            highp vec4 s0 = vcolr_fetch(gbase + 4u + si * 2u);
                            highp vec4 s1 = vcolr_fetch(gbase + 5u + si * 2u);
                            highp float off = s0.x;
                            highp vec4 c = vcolr_resolve_color(int(s0.y), s0.z, s1, fg_lin, ov_idx, ov0, ov1, ov2, ov3);
                            if (u <= off) {
                                highp float spn = off - prev_off;
                                highp float f = spn <= 0.000001 ? 0.0 : clamp((u - prev_off) / spn, 0.0, 1.0);
                                col = mix(prev_col, c, f);
                                break;
                            }
                            prev_off = off;
                            prev_col = c;
                            col = c;
                        }
                    }
                    highp vec4 src = col * cov;
                    acc = src + acc * (1.0 - src.a);
                }
            }
            cursor += 3u;
        } else if (op == 2u) {
            if (sp < 4u) {
                stack[sp] = acc;
                sp++;
            }
            acc = vec4(0.0);
            cursor += 1u;
        } else if (op == 3u) {
            if (sp > 0u) {
                sp--;
                highp vec4 src = acc;
                highp vec4 dst = stack[sp];
                highp vec4 blended = vcolr_composite(src, dst, uint(t0.y));
                acc = mix(dst, blended, cov);
            }
            cursor += 2u;
        } else {
            break;
        }
    }

    if (acc.a <= 0.000001) { return vec4(0.0); }
    highp vec3 srgb = vcolr_linear_to_srgb(acc.rgb / acc.a);
    return vec4(srgb * acc.a, acc.a);
}
"
    };
}
pub(crate) use helpers;
