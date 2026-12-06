//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the color reliefs'
//! program.

use mln_gfx::shaders::source::{GlslEsDeclarations, GlslEsSource, GlslSource};

/// The DEM and the color relief's elevations, which GL ES samples at
/// `highp`.
const COLOR_RELIEF_DECLARATIONS: GlslEsDeclarations =
    GlslEsDeclarations { highp_samplers: &["image", "elevation_stops"], ..GlslEsDeclarations::DEFAULT };

pub(crate) const COLOR_RELIEF: GlslSource = GlslSource {
    vertex: r"

MLN_LOC(0) out vec2 v_pos;

void main() {
#ifndef MLN_GL
    const ColorReliefDrawableUBO drawable = MLN_ELEM(drawableVector);
#endif

    gl_Position = projectTile(vec2(a_pos), vec2(a_pos));

    vec2 dimension = MLN_ELEM(tilePropsVector).dimension;
    highp vec2 epsilon = 1.0 / dimension;
    float scale = (dimension.x - 2.0) / dimension.x;
    v_pos = (vec2(a_pos) / 8192.0) * scale + epsilon;

    // Handle poles
    if (float(a_pos.y) < -32767.5) v_pos.y = 0.0;
    if (float(a_pos.y) > 32766.5) v_pos.y = 1.0;
}
",
    fragment: r"#ifdef GL_ES
precision highp float;
#endif

MLN_LOC(0) in vec2 v_pos;

// The height in meters of the DEM's texel `texel`, clamped to the DEM, by the
// rule of `mln_engine::tile::dem`.
highp float getTexelElevation(ivec2 texel, highp vec4 unpack, highp float unpack_scale) {
    ivec2 last = textureSize(u_image, 0) - 1;
    highp vec3 rgb = round(texelFetch(u_image, clamp(texel, ivec2(0), last), 0).rgb * 255.0);
    return (rgb.r * unpack.x + rgb.g * unpack.y + rgb.b * unpack.z + unpack.w) * unpack_scale;
}

// The height in meters of the DEM at `coord`, its uv: the nearest texel's
// with `nearest`, otherwise interpolated between the four texels around it.
// The heights are decoded before they're interpolated, as interpolating the
// encoded channels is exact only where the GPU filters them at full precision.
highp float getElevation(highp vec2 coord, bool nearest, highp vec4 unpack, highp float unpack_scale) {
    highp vec2 pos = coord * vec2(textureSize(u_image, 0));
    if (nearest) {
        return getTexelElevation(ivec2(floor(pos)), unpack, unpack_scale);
    }
    pos -= 0.5;
    highp vec2 first = floor(pos);
    highp vec2 f = pos - first;
    ivec2 texel = ivec2(first);
    highp float tl = getTexelElevation(texel, unpack, unpack_scale);
    highp float tr = getTexelElevation(texel + ivec2(1, 0), unpack, unpack_scale);
    highp float bl = getTexelElevation(texel + ivec2(0, 1), unpack, unpack_scale);
    highp float br = getTexelElevation(texel + ivec2(1, 1), unpack, unpack_scale);
    return mix(mix(tl, tr, f.x), mix(bl, br, f.x), f.y);
}

float getElevationStop(int stop, int color_ramp_size) {
    // Elevation stops are plain float values, not terrain-RGB encoded
    float x = (float(stop) + 0.5) / float(color_ramp_size);
    return texture(u_elevation_stops, vec2(x, 0.5)).r;
}

vec4 getColorStop(int stop, int color_ramp_size) {
    float x = (float(stop) + 0.5) / float(color_ramp_size);
    return texture(u_color_stops, vec2(x, 0.5));
}

void main() {
    float el = getElevation(v_pos, props.nearest != 0, MLN_ELEM(tilePropsVector).unpack, MLN_ELEM(tilePropsVector).unpack_scale);
    int ramp_size = MLN_ELEM(tilePropsVector).color_ramp_size;

    // Binary search to find surrounding elevation stops (l and r indices)
    int r = ramp_size - 1;
    int l = 0;
    // The elevations at l and r, as the search reads them.
    float el_l = 0.0;
    float el_r = 0.0;

    // Perform binary search
    while (r - l > 1) {
        int m = (r + l) / 2;
        float el_m = getElevationStop(m, ramp_size);

        if (el < el_m) {
            r = m;
            el_r = el_m;
        } else {
            l = m;
            el_l = el_m;
        }
    }

    // The search never reads the ramp's ends, so read an end that l or r
    // still is.
    if (l == 0) {
        el_l = getElevationStop(0, ramp_size);
    }
    if (r == ramp_size - 1) {
        el_r = getElevationStop(r, ramp_size);
    }

    vec4 color_l = getColorStop(l, ramp_size);
    vec4 color_r = getColorStop(r, ramp_size);

    // Interpolate color based on elevation
    // Guard against division by zero when el_r == el_l
    float denom = el_r - el_l;
    float t = (abs(denom) < 0.0001) ? 0.0 : clamp((el - el_l) / denom, 0.0, 1.0);

    fragColor = props.opacity * mix(color_l, color_r, t);
}
",
};

pub(crate) const COLOR_RELIEF_ES: GlslEsSource = COLOR_RELIEF.es(&COLOR_RELIEF_DECLARATIONS);
