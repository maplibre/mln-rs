//! The engine's WGSL helpers, which every program's stages start with.

/// The start of every program's stages: the engine's helpers, which any
/// program can use.
pub(crate) const PRELUDE: &str = mln_gfx::shader_wgsl!(
    r"
const PI: f32 = 3.14159265358979323846;
fn glMod(x: f32, y: f32) -> f32 { return x - y * floor(x / y); }
fn glMod2v(x: vec2f, y: vec2f) -> vec2f { return x - y * floor(x / y); }
fn radians(d: f32) -> f32 { return PI * d / 180.0; }
fn fe_shade(ic: vec4f, l: vec2f, o: f32, li: f32, lc: vec3f) -> vec4f {
    let lu = dot(ic.rgb, vec3f(0.2126, 0.7152, 0.0722));
    let c = ic + vec4f(0.03, 0.03, 0.03, 1.0);
    let d = mix(1.0 - li, max(1.0 - lu + li, 1.0), l.x) * l.y;
    return vec4f(clamp(c.rgb * d * lc, mix(vec3f(0.0), vec3f(0.3), 1.0 - lc), vec3f(1.0)), 1.0) * o;
}
fn fe_light_of(n: vec3f, l: vec3f, t: f32, b: f32, h: f32, li: f32, vg: f32) -> vec2f {
    let df = clamp(dot(n, l), 0.0, 1.0);
    var g = 1.0;
    if (n.z == 0.0) {
        let f = clamp((t + b) * pow(h / 150.0, 0.5), mix(0.7, 0.98, 1.0 - li), 1.0);
        g = (1.0 - vg) + vg * f;
    }
    return vec2f(df, g);
}
fn get_pattern_pos(u: vec2f, l: vec2f, s: vec2f, r: f32, p: vec2f) -> vec2f {
    let a = glMod2v(u, s) * 256.0;
    let b = glMod2v(a, s) * 256.0 + l;
    return (r * p + glMod2v(b, s)) / s;
}
const GLOBE_POLE_NORTH_Y: f32 = -32767.5;
const GLOBE_POLE_SOUTH_Y: f32 = 32766.5;
fn unpack_opacity(p: f32) -> vec2f { let i = i32(p) / 2; return vec2f(f32(i) / 127.0, glMod(p, 2.0)); }
fn mln_ground_depth_opacity(gd: texture_2d<f32>, nc: vec2f, w: f32, df: f32) -> f32 {
    if (any(abs(nc) > vec2f(1.0))) { return 1.0; }
    let sz = vec2i(textureDimensions(gd));
    let tx = clamp(vec2i(floor((vec2f(nc.x, -nc.y) * 0.5 + 0.5) * vec2f(sz))), vec2i(0), sz - 1);
    let b = vec4u(round(textureLoad(gd, tx, 0) * 255.0));
    let g = bitcast<f32>(b.x | (b.y << 8u) | (b.z << 16u) | (b.w << 24u));
    if (!(g > 0.0)) { return 1.0; }
    return 1.0 - clamp(-500.0 * (df * (1.0 / w - 1.0 / g) + 0.0001), 0.0, 1.0);
}
fn ground_visibility_tex(gd: texture_2d<f32>, cl: vec4f, vh: f32) -> f32 {
    if (cl.w <= 0.0) { return 1.0; }
    let nc = cl.xy / cl.w;
    let df = vh / 25.0;
    let v = mln_ground_depth_opacity(gd, nc, cl.w, df);
    if (v > 0.95) { return 1.0; }
    return (v + mln_ground_depth_opacity(gd, nc + vec2f(0.0, 0.01), cl.w, df)) * 0.5;
}
#ifdef PROJECTION_GLOBE
const GLOBE_RADIUS: f32 = 6371008.8;
const GLOBE_ANCHOR: f32 = 4096.0;
fn globeExpm1(x: f32) -> f32 {
    if (abs(x) < 0.01) { return x * (1.0 + x * (0.5 + x * (1.0 / 6.0 + x * (1.0 / 24.0)))); }
    return exp(x) - 1.0;
}
fn globeAtan(x: f32) -> f32 {
    let q = x * x;
    if (abs(x) < 0.05) { return x * (1.0 - q * (1.0 / 3.0 - q * (0.2 - q / 7.0))); }
    return atan(x);
}
fn globeTan(a: f32) -> f32 {
    let q = a * a;
    if (abs(a) < 0.1) { return a * (1.0 + q * (1.0 / 3.0 + q * (2.0 / 15.0))); }
    return tan(a);
}
fn globeTurn(sc: vec2f, a: f32) -> vec2f {
    let q = a * a;
    var s = a * (1.0 - q / 6.0 * (1.0 - q / 20.0));
    var v = q * 0.5 * (1.0 - q / 12.0 * (1.0 - q / 30.0));
    if (abs(a) >= 0.1) { let h = sin(a * 0.5); s = sin(a); v = 2.0 * h * h; }
    return vec2f(sc.y * s - sc.x * v, -sc.x * s - sc.y * v);
}
fn projectToSphere(tp: vec2f, rp: vec2f, pj: ProjectionUBO) -> vec3f {
    let d = tp - GLOBE_ANCHOR;
    let an = pj.anchor_angles;
    let e = globeExpm1(d.y * pj.tile_mercator_coords.w * (-2.0 * PI));
    let lg = globeTurn(an.xy, d.x * pj.tile_mercator_coords.z * (2.0 * PI));
    let lt = globeTurn(an.zw, 2.0 * globeAtan(an.w * e / (2.0 + (1.0 + an.z) * e)));
    let cl = an.w + lt.y;
    var o = vec3f(lg.x * cl + an.x * lt.y, lt.x, lg.y * cl + an.y * lt.y);
    if (rp.y < GLOBE_POLE_NORTH_Y) { o = vec3f(0.0, 1.0, 0.0) - pj.anchor.xyz; }
    if (rp.y > GLOBE_POLE_SOUTH_Y) { o = vec3f(0.0, -1.0, 0.0) - pj.anchor.xyz; }
    return o;
}
fn globeRotateVector(o: vec3f, a: vec2f, pj: ProjectionUBO) -> vec3f {
    let u = pj.anchor.xyz + o;
    let r = normalize(vec3f(u.z, 0.0, -u.x));
    let p = normalize(cross(r, u));
    let v = r * globeTan(a.x) + p * globeTan(a.y);
    let q = dot(v, v);
    let l = sqrt(1.0 + q);
    return o + (v - u * (q / (l + 1.0))) / l;
}
fn circumferenceRatioAtTileY(y: f32, pj: ProjectionUBO) -> f32 {
    let m = pj.tile_mercator_coords.y + pj.tile_mercator_coords.w * y;
    let t = exp(PI - m * PI * 2.0);
    return (2.0 * t) / (t * t + 1.0);
}
fn projectLineThickness(y: f32, pj: ProjectionUBO) -> f32 {
    let t = 1.0 / circumferenceRatioAtTileY(y, pj);
    if (pj.projection_transition < 0.999) { return mix(1.0, t, pj.projection_transition); }
    return t;
}
fn globeComputeClippingZ(o: vec3f, pj: ProjectionUBO) -> f32 { return 1.0 - (dot(o, pj.clipping_plane.xyz) + pj.anchor.w); }
fn globeElevate(o: vec3f, e: f32, pj: ProjectionUBO) -> vec3f { return o + (pj.anchor.xyz + o) * (e / GLOBE_RADIUS); }
fn interpolateProjection(p: vec2f, so: vec3f, e: f32, pj: ProjectionUBO) -> vec4f {
    let eo = globeElevate(so, e, pj);
    var g = pj.matrix * vec4f(eo, 1.0);
    g.z = globeComputeClippingZ(eo, pj) * g.w - pj.depth_offset;
    let tr = pj.projection_transition;
    if (tr > 0.999) { return g; }
    let f = pj.fallback_matrix * vec4f(p, e, 1.0);
    let xyw = mix(f.xyw, g.xyw, tr);
    var r = vec4f(xyw.x, xyw.y, mix(0.0, g.z, clamp((tr - 0.2) / 0.8, 0.0, 1.0)), xyw.z);
    if (p.y < GLOBE_POLE_NORTH_Y || p.y > GLOBE_POLE_SOUTH_Y) {
        r = g;
        r.z = mix(g.z, 100.0, pow(max((1.0 - tr) / 0.02, 0.0), 8.0));
    }
    return r;
}
fn interpolateProjectionFor3D(p: vec2f, so: vec3f, e: f32, pj: ProjectionUBO) -> vec4f {
    let g = pj.matrix * vec4f(globeElevate(so, e, pj), 1.0);
    if (pj.projection_transition > 0.999) { return g; }
    return mix(pj.fallback_matrix * vec4f(p, e, 1.0), g, pj.projection_transition);
}
fn projectTile(p: vec2f, pj: ProjectionUBO) -> vec4f { return interpolateProjection(p, projectToSphere(p + pj.translate, vec2f(0.0), pj), 0.0, pj); }
fn antimeridianClipX(p: vec2f, pj: ProjectionUBO) -> f32 { return select(0.0, p.x, pj.tile_mercator_coords.z * 8192.0 >= 1.0); }
fn projectTileWithPoles(p: vec2f, r: vec2f, pj: ProjectionUBO) -> vec4f { return interpolateProjection(p, projectToSphere(p + pj.translate, r, pj), 0.0, pj); }
fn projectTileWithElevation(p: vec2f, e: f32, pj: ProjectionUBO) -> vec4f { return interpolateProjection(p, projectToSphere(p + pj.translate, vec2f(0.0), pj), e, pj); }
fn projectTileFor3D(p: vec2f, e: f32, pj: ProjectionUBO) -> vec4f { return interpolateProjectionFor3D(p, projectToSphere(p + pj.translate, p, pj), e, pj); }
fn applyLayerDepth(p: vec4f, pj: ProjectionUBO) -> vec4f { return p; }
#else
fn applyLayerDepth(p: vec4f, pj: ProjectionUBO) -> vec4f {
#ifdef CLIP_LAYER_DEPTH
    var r = p;
    if (pj.depth_offset > 0.0) { r.z = pj.depth_offset * r.w; }
    return r;
#else
    return p;
#endif
}
fn projectTile(p: vec2f, pj: ProjectionUBO) -> vec4f { return applyLayerDepth(pj.matrix * vec4f(p, 0.0, 1.0), pj); }
fn projectTileWithPoles(p: vec2f, r: vec2f, pj: ProjectionUBO) -> vec4f {
    var q = applyLayerDepth(pj.matrix * vec4f(p, 0.0, 1.0), pj);
    if (r.y < GLOBE_POLE_NORTH_Y || r.y > GLOBE_POLE_SOUTH_Y) { q.z = -10000000.0; }
    return q;
}
fn projectTileWithElevation(p: vec2f, e: f32, pj: ProjectionUBO) -> vec4f { return pj.matrix * vec4f(p, e, 1.0); }
fn projectTileFor3D(p: vec2f, e: f32, pj: ProjectionUBO) -> vec4f { return pj.matrix * vec4f(p, e, 1.0); }
fn projectLineThickness(y: f32, pj: ProjectionUBO) -> f32 { return 1.0; }
#endif
#ifdef VERTEX
fn unpack_float(p: f32) -> vec2f { let i = i32(p); let v = i / 256; return vec2f(f32(v), f32(i - v * 256)); }
fn decode_color(e: vec2f) -> vec4f { return vec4f(unpack_float(e.x) / 255.0, unpack_float(e.y) / 255.0); }
fn unpack_mix_float(p: vec2f, t: f32) -> f32 { return mix(p.x, p.y, t); }
fn unpack_mix_color(p: vec4f, t: f32) -> vec4f { return mix(decode_color(p.xy), decode_color(p.zw), t); }
fn tile_clip_rect(p: vec2f, t: vec2f) -> vec4f { return vec4f(p.x + t.x, (8192.0 - p.x) - t.x, p.y + t.y, (8192.0 - p.y) - t.y); }
fn round_corner(p: vec2f, a: vec4i, d: f32) -> vec2f { return p + vec2f(a.xy) / 16384.0 * clamp(d, f32(a.w), f32(a.z)); }
fn screen_pos(c: vec4f, w: vec2f) -> vec2f { return (c.xy / c.w * vec2f(1.0, -1.0) + vec2f(1.0)) * 0.5 * w; }
struct OutlineCorner {
    position: vec4f,
    pos: vec2f,
    t: f32,
#ifdef TILE_CLIP
    tile_clip: vec4f,
#endif
};
fn outline_corner(s: vec4f, e: vec4f, st: vec2f, et: vec2f, c: vec2i, w: vec2f, pj: ProjectionUBO) -> OutlineCorner {
    var o: OutlineCorner;
    let nw = max(s.w, e.w) * 1e-4;
    if (s.w <= nw && e.w <= nw) { return o; }
    var a = s; var b = e; var ta = 0.0; var tb = 1.0;
    if (a.w < nw) { ta = (a.w - nw) / (a.w - b.w); a = mix(s, e, ta); }
    if (b.w < nw) { tb = (s.w - nw) / (s.w - b.w); b = mix(s, e, tb); }
    let sa = screen_pos(a, w); let sb = screen_pos(b, w); let d = sb - sa;
    if (all(d == vec2f(0.0))) { return o; }
    let os = select(vec2f(1.0, 0.0), vec2f(0.0, 1.0), abs(d.x) >= abs(d.y)) * (f32(c.y) - 0.5) * 2.0;
    let ae = c.x != 0;
    let cl = select(a, b, ae);
    let dn = os * vec2f(2.0, -2.0) / w;
    o.position = cl + vec4f(dn * cl.w, 0.0, 0.0);
    o.pos = select(sa, sb, ae);
    o.t = select(ta, tb, ae);
#ifdef TILE_CLIP
    let rh = dn * cl.w;
    let nc = o.position.xy / cl.w;
    let j0 = pj.matrix[0].xy - nc * pj.matrix[0].w;
    let j1 = pj.matrix[1].xy - nc * pj.matrix[1].w;
    let dt = j0.x * j1.y - j0.y * j1.x;
    let dl = select(vec2f(0.0), vec2f(j1.y * rh.x - j1.x * rh.y, -j0.y * rh.x + j0.x * rh.y) / dt, abs(dt) > 1e-20);
    let bs = mix(st, et, o.t);
    let pc = bs + dl;
    let pw = pj.matrix[0].w * pc.x + pj.matrix[1].w * pc.y + pj.matrix[3].w;
    o.tile_clip = tile_clip_rect(bs, dl + pj.translate) * select(1.0, cl.w / pw, pw > 1e-6);
#endif
    return o;
}
struct LineGeom {
    position: vec4f,
    width2: vec2f,
    normal: vec2f,
    gamma_scale: f32,
    linesofar: f32,
    tile_x: f32,
    tile_clip: vec4f,
};
fn line_geom(pn: vec2i, da: vec4u, on: vec2i, gw: f32, os: f32, wi: f32, ri: f32, pr: f32, m: mat4x4f, up: vec2f, pj: ProjectionUBO) -> LineGeom {
    var g: LineGeom;
    let ra = max(ri, 1e-6);
    let aa = 0.5 / max(pr, 1e-6);
    let ex = vec2f(da.xy) - 128.0;
    g.linesofar = (floor(f32(da.z) * 0.25) + f32(da.w) * 64.0) * 2.0;
    let rp = vec2f(pn); let p = floor(rp * 0.5); let nm = rp - 2.0 * p;
    let vn = vec2f(nm.x, nm.y * 2.0 - 1.0);
    let hw = wi * 0.5;
    let ins = gw + select(0.0, aa, gw > 0.0);
    let ous = gw + hw * select(1.0, 2.0, gw > 0.0) + select(0.0, aa, hw != 0.0);
    let d = ous * ex * (1.0 / 63.0);
    let o2 = os * vec2f(on) * (1.0 / 63.0) * vn.y;
#ifdef PROJECTION_GLOBE
    let at = projectLineThickness(p.y, pj);
    let p0 = projectTile(p + o2 / ra * at, pj);
    let ep = p + (o2 + d) / ra * at;
    let cp = projectTile(ep, pj);
    g.tile_x = antimeridianClipX(ep, pj);
    let pe = cp - p0;
#else
    let pe = m * vec4f(d / ra, 0.0, 0.0);
    let po = m * vec4f(o2 / ra, 0.0, 0.0);
    let cp = applyLayerDepth(m * vec4f(p, 0.0, 1.0) + po + pe, pj);
    g.tile_clip = tile_clip_rect(p, (o2 + d) / ra + pj.translate);
#endif
    g.position = cp;
    g.width2 = vec2f(ous, ins);
    g.normal = vn;
    g.gamma_scale = length(d) / max(length(pe.xy / cp.w * up), 1e-6);
    return g;
}
fn wall_normal(b: u32, o: vec2f) -> vec2f {
    if ((b & 2u) == 0u) { return o; }
    let a = f32(b >> 2u) * (6.28318530718 / 16384.0) - 3.14159265359;
    return vec2f(cos(a), sin(a));
}
struct FeWall { at: vec2f, n: vec3f };
fn fe_wall(p1: vec2f, p2: vec2f, b1: u32, b2: u32, px: i32) -> FeWall {
    let e = normalize(p2 - p1); let o = vec2f(-e.y, e.x);
    return FeWall(select(p2, p1, px == 0), vec3f(select(wall_normal(b2, o), wall_normal(b1, o), px == 0), 0.0));
}
fn fe_light_at(p: vec2f, lp: vec3f, glp: vec3f, pj: ProjectionUBO) -> vec3f {
#ifdef PROJECTION_GLOBE
    let u = pj.anchor.xyz + projectToSphere(p + pj.translate, p, pj);
    let e = normalize(vec3f(u.z, 0.0, -u.x)); let s = cross(e, u);
    return mix(lp, vec3f(dot(glp, e), dot(glp, s), dot(glp, u)), pj.projection_transition);
#else
    return lp;
#endif
}
fn fe_lighting_of(n: vec3f, l: vec3f, t: f32, b: f32, h: f32, o: f32, li: f32, vg: f32, lc: vec3f) -> vec4f {
    let f = fe_light_of(n, l, t, b, h, li, vg);
    let d = mix(1.0 - li, max(0.5 + li, 1.0), f.x) * f.y;
    return vec4f(clamp(d * lc, mix(vec3f(0.0), vec3f(0.3), 1.0 - lc), vec3f(1.0)), 1.0) * o;
}
#endif
#ifdef FRAGMENT
#ifdef PROJECTION_GLOBE
fn clippedAtAntimeridian(x: f32) -> bool { return x < 0.0 || x >= 8192.0; }
#endif
fn atlas_pos(o: vec2f, d: vec2f) -> vec2f { return o + round(d * 16777216.0) / 16777216.0; }
fn pat_uv(p: vec2f, r: vec4f, ts: vec2f) -> vec2f { return atlas_pos(r.xy / ts, (r.zw - r.xy) / ts * glMod2v(p, vec2f(1.0))); }
fn line_alpha(vn: vec2f, vw: vec2f, vg: f32, bl: f32, pr: f32) -> f32 {
    let d = length(vn) * vw.x;
    let b = (bl + 1.0 / max(pr, 1e-6)) * vg;
    return clamp(min(d - (vw.y - b), vw.x - d) / max(b, 1e-6), 0.0, 1.0);
}
fn line_sdf_a(vn: vec2f, vw: vec2f, vg: f32, bl: f32, pr: f32, da: f32, db: f32, mx: f32, sg: f32, fw: f32) -> f32 {
    let g = sg / fw;
    return line_alpha(vn, vw, vg, bl, pr) * smoothstep(0.5 - g, 0.5 + g, mix(da, db, mx));
}
fn line_pat_uv(ls: f32, r: vec4f, y: f32, pr: f32, tz: f32, sc: f32, fw: f32, ts: vec2f) -> vec2f {
    let ds = (r.zw - r.xy) / pr;
    let px = max(ds.x * sc / max(tz, 1e-6), 1e-6);
    let x = glMod(ls / px * (ds.y / fw), 1.0);
    let p = atlas_pos((r.xy - 1.0) * ts, (r.zw - r.xy + 2.0) * ts * vec2f(x, y));
    return clamp(p, (r.xy - 1.0) * ts + 0.5 * ts, (r.zw + 1.0) * ts - 0.5 * ts);
}
fn symbol_sdf_shade(d: f32, fc: vec4f, hc: vec4f, o: f32, gs: f32, he: f32, ih: u32) -> vec4f {
    let c = select(fc, hc, ih != 0u);
    let ie = 0.75 + select(0.0, gs, ih != 0u);
    var a = smoothstep(ie - gs, ie + gs, d);
    if (ih != 0u) { a = min(smoothstep(he - gs, he + gs, d), 1.0 - a); }
    return c * (a * o);
}
fn tile_clipped(tc: vec4f) -> bool {
    let e = fwidth(tc) * 0.01;
    return tc.x < -e.x || tc.y <= e.y || tc.z < -e.z || tc.w <= e.w;
}
fn fill_pat_mix(a: vec4f, b: vec4f, f: f32, sdf: f32, c: vec4f, o: f32, al: f32) -> vec4f {
    let ga = max(fwidth(a.a) * 0.5, 1.0 / 4080.0);
    let gb = max(fwidth(b.a) * 0.5, 1.0 / 4080.0);
    if (sdf > 0.5) {
        let e = 0.75;
        return mix(c * smoothstep(e - ga, e + ga, a.a), c * smoothstep(e - gb, e + gb, b.a), f) * (al * o);
    }
    return mix(a, b, f) * (al * o);
}
#endif
"
);
