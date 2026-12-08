//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the terrain's
//! programs, and the snippets of the ground that other programs include.

use mln_gfx::shaders::source::{GlslEsDeclarations, GlslEsSource, GlslSource};

/// The DEM, which GL ES samples at `highp`.
const TERRAIN_DECLARATIONS: GlslEsDeclarations =
    GlslEsDeclarations { highp_samplers: &["ground_dem"], ..GlslEsDeclarations::DEFAULT };

/// What the terrain variant of a program that hides behind the ground in
/// front of it reads of the ground's depth, within `#ifdef TERRAIN` of its
/// vertex stage: whether that ground hides a point (`ground_visibility`).
#[doc(hidden)]
#[macro_export]
macro_rules! terrain_glsl_ground_visibility {
    () => {
        r"
#ifdef TERRAIN
highp float _gdo(highp vec2 n, highp float w, highp float df) {
    if (any(greaterThan(abs(n), vec2(1.0)))) return 1.0;
    ivec2 sz = textureSize(u_ground_depth, 0);
#ifdef MLN_GL
    highp vec2 p = (n * 0.5 + 0.5) * vec2(sz);
#else
    highp vec2 p = (vec2(n.x, -n.y) * 0.5 + 0.5) * vec2(sz);
#endif
    ivec2 tx = clamp(ivec2(floor(p)), ivec2(0), sz - 1);
    highp uvec4 b = uvec4(round(texelFetch(u_ground_depth, tx, 0) * 255.0));
    highp float g = uintBitsToFloat(b.x | (b.y << 8u) | (b.z << 16u) | (b.w << 24u));
    if (!(g > 0.0)) return 1.0;
    return 1.0 - clamp(-500.0 * (df * (1.0 / w - 1.0 / g) + 0.0001), 0.0, 1.0);
}
highp float ground_visibility(highp vec4 c, highp float vh) {
    if (c.w <= 0.0) return 1.0;
    highp vec2 n = c.xy / c.w;
    highp float df = vh / 25.0;
    highp float v = _gdo(n, c.w, df);
    if (v > 0.95) return 1.0;
    return (v + _gdo(n + vec2(0.0, 0.01), c.w, df)) * 0.5;
}
#endif
"
    };
}

/// The height rule of `crate::tile::dem`, over the DEM tile a draw reads: its
/// RGBA8 texels behind a one-texel border, decoded by the terrain's uniform
/// block, `terrain`. A macro, so that `concat!` puts it in the vertex stages
/// that read the DEM.
#[doc(hidden)]
#[macro_export]
macro_rules! terrain_glsl_ground_height {
    () => {
        r"
highp float _gth(ivec2 tx) {
    ivec2 la = textureSize(u_ground_dem, 0) - 1;
    highp vec3 c = round(texelFetch(u_ground_dem, clamp(tx, ivec2(0), la), 0).rgb * 255.0);
    highp vec4 u = terrain.unpack;
    return (c.r * u.x + c.g * u.y + c.b * u.z + u.w) * terrain.unpack_scale;
}
highp float ground_height(highp vec2 p, highp vec4 dc) {
    highp float dm = dc.w;
    if (dm == 0.0) return 0.0;
    highp vec2 cd = (p / 8192.0 * dc.x + dc.yz) * dm + 0.5;
    highp vec2 fl = floor(cd), f = cd - fl;
    ivec2 tx = ivec2(fl);
    return mix(mix(_gth(tx), _gth(tx + ivec2(1, 0)), f.x), mix(_gth(tx + ivec2(0, 1)), _gth(tx + ivec2(1, 1)), f.x), f.y) * terrain.exaggeration;
}
"
    };
}
pub(crate) use crate::terrain_glsl_ground_height as ground_height;

/// `fogged`, which covers a color of the surface with the fog of the
/// terrain's uniform block, `terrain`.
#[doc(hidden)]
#[macro_export]
macro_rules! terrain_glsl_terrain_fog {
    () => {
        r"
highp vec4 fogged(highp vec4 c, highp float vd) {
    highp float n = terrain.depth_range.x, r = terrain.depth_range.y;
    highp float d = min(r / (r - n) * (1.0 - n / vd), 1.0);
    if (terrain.ground_blend >= 1.0 || d <= terrain.ground_blend || c.a == 0.0) return c;
    highp vec4 t = mix(terrain.fog_color, terrain.horizon_color, smoothstep(0.0, 1.0, (d - terrain.horizon_blend) / max(1.0 - terrain.horizon_blend, 1e-6)));
    highp float a = (d - terrain.ground_blend) / (1.0 - terrain.ground_blend), s = a * a;
    highp vec3 m = pow(c.rgb / c.a, vec3(2.2)) * (1.0 - s * t.a) + t.rgb * s;
    return vec4(pow(m, vec3(1.0 / 2.2)) * c.a, c.a);
}
"
    };
}
pub(crate) use crate::terrain_glsl_terrain_fog as terrain_fog;

/// The surface's and the probe's vertex prelude: the height rule, and the
/// height of the surface's vertices.
#[doc(hidden)]
#[macro_export]
macro_rules! terrain_glsl_terrain_props {
    () => {
        concat!(
            ground_height!(),
            r"
highp float surface_height(highp vec2 p, highp vec4 dc) {
    return (p.y < GLOBE_POLE_NORTH_Y || p.y > GLOBE_POLE_SOUTH_Y) ? 0.0 : ground_height(p, dc);
}
"
        )
    };
}
pub(crate) use crate::terrain_glsl_terrain_props as terrain_props;

/// How a hillshade shades its slopes: `hillshade`, which writes to
/// `fragColor` a slope shaded by the lights of `props`, a
/// `HillshadeEvaluatedPropsUBO`. A macro, so that `concat!` puts it in the
/// fragment stages of the hillshade and of the terrain's surface, which shades
/// a drape of a hillshade's slopes.
#[doc(hidden)]
#[macro_export]
macro_rules! terrain_glsl_hillshade_shading {
    () => {
        r"
float _ga(vec2 d) { return d.x != 0.0 ? atan(d.y, -d.x) : PI * 0.5 * (d.y > 0.0 ? 1.0 : -1.0); }
float _ca(vec2 d, float cz, float sz, float al) {
    float ca = cos(al);
    return (sin(al) - (d.y * cz * ca - d.x * sz * ca)) / sqrt(1.0 + dot(d, d));
}
void hillshade(vec2 dv, float ex, int nl, int m) {
    float az = props.azimuths.x + PI;
    if (m == 4) {
        vec2 d = dv * ex * 2.0;
        float s = clamp(_ca(d, cos(az), sin(az), props.altitudes.x), 0.0, 1.0);
        fragColor = s > 0.5 ? props.highlights[0] * (2.0 * s - 1.0) : props.shadows[0] * (1.0 - 2.0 * s);
    } else if (m == 1) {
        vec2 d = dv * ex * 2.0;
        float c = clamp(acos(_ca(d, cos(az), sin(az), props.altitudes.x)), 0.0, PI * 0.5);
        float k = atan(length(d)) * 4.0 / PI / PI;
        fragColor = props.shadows[0] * (c * k) + props.highlights[0] * ((PI * 0.5 - c) * k);
    } else if (m == 2) {
        vec2 d = dv * ex * 2.0;
        float ss = atan(length(d)) * 2.0 / PI, a = 1.0 - abs(mod((_ga(d) + az) / PI + 0.5, 2.0) - 1.0);
        fragColor = props.shadows[0] * (ss * a) + props.highlights[0] * (ss * (1.0 - a));
    } else if (m == 3) {
        vec2 d = dv * ex * 2.0;
        vec4 tc = vec4(0.0);
        int n = min(nl, 4);
        for (int i = 0; i < 4; i++) {
            if (i >= n) break;
            float al = i == 0 ? props.altitudes.x : i == 1 ? props.altitudes.y : i == 2 ? props.altitudes.z : props.altitudes.w;
            float z = i == 0 ? props.azimuths.x : i == 1 ? props.azimuths.y : i == 2 ? props.azimuths.z : props.azimuths.w;
            float s = clamp(_ca(d, -cos(z), -sin(z), al), 0.0, 1.0);
            tc += (s > 0.5 ? props.highlights[i] * (2.0 * s - 1.0) : props.shadows[i] * (1.0 - 2.0 * s)) / float(n);
        }
        fragColor = tc;
    } else {
        float sl = atan(0.625 * length(dv)), b = 1.875 - ex * 1.75, mv = 0.5 * PI;
        float ss = abs(ex - 0.5) > 1e-6 ? ((pow(b, sl) - 1.0) / (pow(b, mv) - 1.0)) * mv : sl;
        float k = clamp(ex * 2.0, 0.0, 1.0);
        vec4 ac = (1.0 - cos(ss)) * props.accent * k;
        vec4 sc = mix(props.shadows[0], props.highlights[0], abs(mod((_ga(dv) + az) / PI + 0.5, 2.0) - 1.0)) * sin(ss) * k;
        fragColor = ac * (1.0 - sc.a) + sc;
    }
}
"
    };
}
pub(crate) use crate::terrain_glsl_hillshade_shading as hillshade_shading;

/// The terrain's surface: a tile's grid, raised to the heights of the tile's
/// DEM with its skirts lowered and projected through the tile's projection,
/// in the colors of the tile's drape. A pole's vertices stand at sea level.
/// GL stores the drape's rows bottom first, so GL samples it at `1 - v`.
/// Where the tile's `lightVector` has lights, the drape holds a hillshade's
/// slopes, premultiplied by its coverage, which the surface shades with them;
/// a cap to a pole, which has no DEM of its own, shades as flat ground. The
/// fog of `terrain` covers it.
pub(crate) const TERRAIN: GlslSource = mln_gfx::glsl_source! {
    vertex: concat!(
        terrain_props!(),
        r"
MLN_LOC(0) out vec2 v_dp;
MLN_LOC(1) out highp float v_vd;
MLN_LOC(2) out float v_ty;
MLN_LOC(3) out float v_cp;
void main() {
    vec2 p = vec2(a_pos.xy);
    float h = surface_height(p, MLN_ELEM(drawableVector).dem_coords);
    vec2 tp = clamp(p / 8192.0, vec2(0.0), vec2(1.0));
    gl_Position = projectTileFor3D(p, h - float(a_pos.z) * terrain.skirt_length);
    vec2 dp = tp * MLN_ELEM(drawableVector).drape_coords.x + MLN_ELEM(drawableVector).drape_coords.yz;
#ifdef MLN_GL
    v_dp = vec2(dp.x, 1.0 - dp.y);
#else
    v_dp = dp;
#endif
    v_vd = gl_Position.w;
    v_ty = tp.y;
    v_cp = p.y < GLOBE_POLE_NORTH_Y || p.y > GLOBE_POLE_SOUTH_Y ? 1.0 : 0.0;
}
"
    ),
    fragment: concat!(
        terrain_fog!(),
        r"
MLN_LOC(0) in vec2 v_dp;
MLN_LOC(1) in highp float v_vd;
MLN_LOC(2) in float v_ty;
MLN_LOC(3) in float v_cp;
",
        hillshade_shading!(),
        r"
void main() {
    vec4 c = texture(u_drape, v_dp);
    int nl = MLN_ELEM(lightVector).num_lights;
    if (nl == 0 || c.a == 0.0) { fragColor = fogged(c, v_vd); return; }
    vec2 d = v_cp > 0.0 ? vec2(0.0) : ((c.rg / c.a - 128.0 / 255.0) * 8.0) / cos(radians(mix(MLN_ELEM(lightVector).latrange.x, MLN_ELEM(lightVector).latrange.y, v_ty)));
    hillshade(d, MLN_ELEM(lightVector).exaggeration, nl, MLN_ELEM(lightVector).method);
    fragColor = fogged(fragColor * c.a, v_vd);
}
"
    ),
};

pub(crate) const TERRAIN_ES: GlslEsSource = TERRAIN.es(&TERRAIN_DECLARATIONS);

/// The ground's depth: the surface's grid, raised and projected as
/// `TERRAIN` does, writing each pixel's eye distance, an `f32`'s bits,
/// least significant byte first, as the texel's channels.
pub(crate) const TERRAIN_DEPTH: GlslSource = mln_gfx::glsl_source! {
    vertex: concat!(
        terrain_props!(),
        r"
MLN_LOC(0) out highp float v_d;
void main() {
    vec2 p = vec2(a_pos.xy);
    float h = surface_height(p, MLN_ELEM(drawableVector).dem_coords);
    gl_Position = projectTileFor3D(p, h - float(a_pos.z) * terrain.skirt_length);
    v_d = gl_Position.w;
}
"
    ),
    fragment: r"
MLN_LOC(0) in highp float v_d;
void main() {
    highp uint b = floatBitsToUint(v_d);
    fragColor = vec4(uvec4(b, b >> 8u, b >> 16u, b >> 24u) & uvec4(255u)) / 255.0;
}
",
};

pub(crate) const TERRAIN_DEPTH_ES: GlslEsSource = TERRAIN_DEPTH.es(&TERRAIN_DECLARATIONS);
