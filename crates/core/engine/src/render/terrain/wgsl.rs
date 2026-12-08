//! The WGSL of the terrain's programs, and the snippets of the ground that
//! other programs include.

use mln_gfx::shaders::source::WgslSource;

/// What the terrain variant of a program that hides behind the ground in
/// front of it reads of the ground's depth, within `#ifdef TERRAIN` of its
/// vertex stage: whether that ground hides a point (`ground_visibility`).
#[doc(hidden)]
#[macro_export]
macro_rules! terrain_wgsl_ground_visibility {
    () => {
        r"
#ifdef TERRAIN
fn _gdo(n: vec2f, w: f32, df: f32) -> f32 {
    if (any(abs(n) > vec2f(1.0))) { return 1.0; }
    let sz = vec2i(textureDimensions(ground_depth));
    let tx = clamp(vec2i(floor((vec2f(n.x, -n.y) * 0.5 + 0.5) * vec2f(sz))), vec2i(0), sz - 1);
    let b = vec4u(round(textureLoad(ground_depth, tx, 0) * 255.0));
    let g = bitcast<f32>(b.x | (b.y << 8u) | (b.z << 16u) | (b.w << 24u));
    if (!(g > 0.0)) { return 1.0; }
    return 1.0 - clamp(-500.0 * (df * (1.0 / w - 1.0 / g) + 0.0001), 0.0, 1.0);
}
fn ground_visibility(c: vec4f, vh: f32) -> f32 {
    if (c.w <= 0.0) { return 1.0; }
    let n = c.xy / c.w;
    let df = vh / 25.0;
    let v = _gdo(n, c.w, df);
    if (v > 0.95) { return 1.0; }
    return (v + _gdo(n + vec2f(0.0, 0.01), c.w, df)) / 2.0;
}
#endif
"
    };
}
pub(crate) use crate::terrain_wgsl_ground_height as ground_height;

/// The height rule of `crate::tile::dem`, over the DEM tile a draw reads: its
/// RGBA8 texels behind a one-texel border, decoded by a `TerrainSurfaceUBO`.
#[doc(hidden)]
#[macro_export]
macro_rules! terrain_wgsl_ground_height {
    () => {
        r"
fn _gth(tx: vec2i, p: TerrainSurfaceUBO) -> f32 {
    let la = vec2i(textureDimensions(ground_dem)) - 1;
    let c = round(textureLoad(ground_dem, clamp(tx, vec2i(0), la), 0).rgb * 255.0);
    let u = p.unpack;
    return (c.r * u.x + c.g * u.y + c.b * u.z + u.w) * p.unpack_scale;
}
fn ground_height(pos: vec2f, dc: vec4f, p: TerrainSurfaceUBO) -> f32 {
    let dm = dc.w;
    if (dm == 0.0) { return 0.0; }
    let cd = (pos / 8192.0 * dc.x + dc.yz) * dm + 0.5;
    let fl = floor(cd);
    let f = cd - fl;
    let tx = vec2i(fl);
    let tl = _gth(tx, p);
    let tr = _gth(tx + vec2i(1, 0), p);
    let bl = _gth(tx + vec2i(0, 1), p);
    let br = _gth(tx + vec2i(1, 1), p);
    return mix(mix(tl, tr, f.x), mix(bl, br, f.x), f.y) * p.exaggeration;
}
"
    };
}

/// How a hillshade shades its slopes: its tile and evaluated blocks, and
/// `hillshade_color`, which shades a slope by the lights of `props`, the
/// `HillshadeEvaluatedPropsUBO` that the program binds. A macro, so that
/// `concat!` puts it in the fragment stages of the hillshade and of the
/// terrain's surface, which shades a drape of a hillshade's slopes.
#[doc(hidden)]
#[macro_export]
macro_rules! terrain_wgsl_hillshade_shading {
    () => {
        r"
fn _ga(d: vec2f) -> f32 {
    return select(0.5 * PI * select(-1.0, 1.0, d.y > 0.0), atan2(d.y, -d.x), d.x != 0.0);
}
fn _ca(d: vec2f, cz: f32, sz: f32, al: f32) -> f32 {
    let ca = cos(al);
    return (sin(al) - (d.y * cz * ca - d.x * sz * ca)) / sqrt(1.0 + dot(d, d));
}
fn hillshade_color(dv: vec2f, tp: HillshadeTilePropsUBO) -> vec4f {
    let m = tp.method;
    let ex = tp.exaggeration;
    let az = props.azimuths.x + PI;
    if (m == 4) {
        let d = dv * ex * 2.0;
        let s = clamp(_ca(d, cos(az), sin(az), props.altitudes.x), 0.0, 1.0);
        return select(props.shadows[0] * (1.0 - 2.0 * s), props.highlights[0] * (2.0 * s - 1.0), s > 0.5);
    } else if (m == 1) {
        let d = dv * ex * 2.0;
        let c = clamp(acos(_ca(d, cos(az), sin(az), props.altitudes.x)), 0.0, PI / 2.0);
        let k = atan(length(d)) * 4.0 / PI / PI;
        return props.shadows[0] * (c * k) + props.highlights[0] * ((PI / 2.0 - c) * k);
    } else if (m == 2) {
        let d = dv * ex * 2.0;
        let ss = atan(length(d)) * 2.0 / PI;
        let a = 1.0 - abs(glMod((_ga(d) + az) / PI + 0.5, 2.0) - 1.0);
        return props.shadows[0] * (ss * a) + props.highlights[0] * (ss * (1.0 - a));
    } else if (m == 3) {
        let d = dv * ex * 2.0;
        var tc = vec4f(0.0);
        let n = min(tp.num_lights, 4);
        for (var i: i32 = 0; i < n; i = i + 1) {
            let al = select(select(select(props.altitudes.x, props.altitudes.y, i == 1), props.altitudes.z, i == 2), props.altitudes.w, i == 3);
            let z = select(select(select(props.azimuths.x, props.azimuths.y, i == 1), props.azimuths.z, i == 2), props.azimuths.w, i == 3);
            let s = clamp(_ca(d, -cos(z), -sin(z), al), 0.0, 1.0);
            tc += select(props.shadows[i] * (1.0 - 2.0 * s), props.highlights[i] * (2.0 * s - 1.0), s > 0.5) / f32(n);
        }
        return tc;
    } else {
        let sl = atan(0.625 * length(dv));
        let b = 1.875 - ex * 1.75;
        let mv = 0.5 * PI;
        let ss = select(sl, ((pow(b, sl) - 1.0) / (pow(b, mv) - 1.0)) * mv, abs(ex - 0.5) > 1e-6);
        let k = clamp(ex * 2.0, 0.0, 1.0);
        let ac = (1.0 - cos(ss)) * props.accent * k;
        let s = abs(glMod((_ga(dv) + az) / PI + 0.5, 2.0) - 1.0);
        let sc = mix(props.shadows[0], props.highlights[0], s) * sin(ss) * k;
        return ac * (1.0 - sc.a) + sc;
    }
}
"
    };
}
pub(crate) use crate::terrain_wgsl_hillshade_shading as hillshade_shading;

/// The terrain's surface: a tile's grid, raised to the heights of the tile's
/// DEM with its skirts lowered and projected through the tile's entry of
/// `projectionVector`, in the colors of the tile's drape. A pole's vertices
/// stand at sea level. Where the tile's entry of `lightVector` has lights,
/// the drape holds a hillshade's slopes, premultiplied by its coverage,
/// which the surface shades with them; a cap to a pole, which has no DEM of
/// its own, shades as flat ground. The fog of `terrain` covers it.
pub(crate) const TERRAIN: WgslSource = mln_gfx::wgsl_source! {
    vertex: Some(
        r"
struct V {
    @builtin(position) position: vec4f,
    @location(0) dp: vec2f,
    @location(1) vd: f32,
    @location(2) ty: f32,
    @location(3) cp: f32,
};
@vertex
fn main(in: VertexInput) -> V {
    let i = globalIndex.value;
    let d = drawableVector[i];
    let p = vec2f(in.pos.xy);
    let h = surface_height(p, d.dem_coords, terrain);
    let tp = clamp(p / 8192.0, vec2f(0.0), vec2f(1.0));
    var o: V;
    o.position = projectTileFor3D(p, h - f32(in.pos.z) * terrain.skirt_length, projectionVector[i]);
    o.dp = tp * d.drape_coords.x + d.drape_coords.yz;
    o.vd = o.position.w;
    o.ty = tp.y;
    o.cp = select(0.0, 1.0, p.y < GLOBE_POLE_NORTH_Y || p.y > GLOBE_POLE_SOUTH_Y);
    return o;
}
",
    ),
    fragment: Some(concat!(
        hillshade_shading!(),
        r"
struct F {
    @location(0) dp: vec2f,
    @location(1) vd: f32,
    @location(2) ty: f32,
    @location(3) cp: f32,
};
@fragment
fn main(in: F) -> @location(0) vec4f {
    let c = textureSample(drape, drape_sampler, in.dp);
    let l = lightVector[globalIndex.value];
    if (l.num_lights == 0 || c.a == 0.0) { return fogged(c, in.vd, terrain); }
    let sl = ((c.rg / c.a - vec2f(128.0 / 255.0)) * 8.0) / cos(radians(mix(l.latrange.x, l.latrange.y, in.ty)));
    return fogged(hillshade_color(select(sl, vec2f(0.0), in.cp > 0.0), l) * c.a, in.vd, terrain);
}
"
    )),
    prelude: Some(TERRAIN_PRELUDE),
};

/// The ground's depth: the surface's grid, raised and projected as
/// `TERRAIN` does, writing each pixel's eye distance, an `f32`'s bits,
/// least significant byte first, as the texel's channels.
pub(crate) const TERRAIN_DEPTH: WgslSource = mln_gfx::wgsl_source! {
    vertex: Some(
        r"
struct V {
    @builtin(position) position: vec4f,
    @location(0) d: f32,
};
@vertex
fn main(in: VertexInput) -> V {
    let i = globalIndex.value;
    let p = vec2f(in.pos.xy);
    let h = surface_height(p, drawableVector[i].dem_coords, terrain);
    var o: V;
    o.position = projectTileFor3D(p, h - f32(in.pos.z) * terrain.skirt_length, projectionVector[i]);
    o.d = o.position.w;
    return o;
}
",
    ),
    fragment: Some(
        r"
@fragment
fn main(@location(0) d: f32) -> @location(0) vec4f {
    let b = bitcast<u32>(d);
    return vec4f(vec4u(b, b >> 8u, b >> 16u, b >> 24u) & vec4u(255u)) / 255.0;
}
",
    ),
    prelude: Some(TERRAIN_PRELUDE),
};

/// The surface's and the probe's prelude: the terrain's uniform block, the
/// height rule, the height of the surface's vertices, and the fog.
pub const TERRAIN_PRELUDE: &str = concat!(
    ground_height!(),
    r"
fn fogged(c: vec4f, vd: f32, f: TerrainSurfaceUBO) -> vec4f {
    let n = f.depth_range.x;
    let r = f.depth_range.y;
    let d = min(r / (r - n) * (1.0 - n / vd), 1.0);
    if (f.ground_blend >= 1.0 || d <= f.ground_blend || c.a == 0.0) { return c; }
    let t = mix(f.fog_color, f.horizon_color, smoothstep(0.0, 1.0, (d - f.horizon_blend) / max(1.0 - f.horizon_blend, 1e-6)));
    let a = (d - f.ground_blend) / (1.0 - f.ground_blend);
    let s = a * a;
    let g = vec3f(2.2);
    let m = pow(c.rgb / c.a, g) * (1.0 - s * t.a) + t.rgb * s;
    return vec4f(pow(m, 1.0 / g) * c.a, c.a);
}
fn surface_height(p: vec2f, dc: vec4f, pr: TerrainSurfaceUBO) -> f32 {
    if (p.y < GLOBE_POLE_NORTH_Y || p.y > GLOBE_POLE_SOUTH_Y) { return 0.0; }
    return ground_height(p, dc, pr);
}
"
);
