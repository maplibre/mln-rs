//! The GLSL (for Vulkan, OpenGL, and OpenGL ES) of the lines'
//! programs.

use mln_engine::draw::shadow::glsl::shadow_sample;
use mln_gfx::shaders::block::{Block, UniformBlock};
use mln_gfx::shaders::source::Precision::{self, Low, Medium};
use mln_gfx::shaders::source::{GlslEsDeclarations, GlslEsSource, GlslSource};

use super::ubo::{
    LineDrawableUBO, LineEvaluatedPropsUBO, LinePatternDrawableUBO, LinePatternTilePropsUBO, LineSDFDrawableUBO,
};

/// The precisions of the members of the lines' evaluated properties.
const LINE_PROPS: [(&Block, Precision, &[&str]); 2] = [
    (LineEvaluatedPropsUBO::BLOCK, Medium, &["gapwidth", "width"]),
    (LineEvaluatedPropsUBO::BLOCK, Low, &["blur", "opacity", "offset", "floorwidth"]),
];

/// The precisions of the plain and gradient lines' values.
const LINE_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[
        (LineDrawableUBO::BLOCK, Medium, &["ratio"]),
        (LineDrawableUBO::BLOCK, Low, &["color_t", "blur_t", "opacity_t", "gapwidth_t", "offset_t", "width_t"]),
        LINE_PROPS[0],
        LINE_PROPS[1],
    ],
    attributes: &[(Medium, &["gapwidth", "width"]), (Low, &["blur", "offset", "opacity"])],
    ..GlslEsDeclarations::DEFAULT
};

/// The precisions of the pattern lines' values.
const LINE_PATTERN_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[
        (LinePatternDrawableUBO::BLOCK, Medium, &["ratio"]),
        (
            LinePatternDrawableUBO::BLOCK,
            Low,
            &[
                "blur_t",
                "opacity_t",
                "gapwidth_t",
                "offset_t",
                "width_t",
                "pattern_from_t",
                "pattern_to_t",
                "floorwidth_t",
            ],
        ),
        (LinePatternTilePropsUBO::BLOCK, Medium, &["scale"]),
        LINE_PROPS[0],
        LINE_PROPS[1],
    ],
    attributes: &[(Medium, &["gapwidth", "width"]), (Low, &["blur", "offset", "opacity"])],
    ..GlslEsDeclarations::DEFAULT
};

/// The precisions of the members of the dashed lines' draws.
const LINE_SDF_DRAWABLE: [(&Block, Precision, &[&str]); 2] = [
    (LineSDFDrawableUBO::BLOCK, Medium, &["ratio"]),
    (
        LineSDFDrawableUBO::BLOCK,
        Low,
        &["color_t", "blur_t", "opacity_t", "gapwidth_t", "offset_t", "width_t", "floorwidth_t"],
    ),
];

/// The precisions of the dashed and dashed-gradient lines' values.
const LINE_SDF_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[LINE_SDF_DRAWABLE[0], LINE_SDF_DRAWABLE[1], LINE_PROPS[0], LINE_PROPS[1]],
    attributes: &[(Medium, &["gapwidth", "width"]), (Low, &["blur", "floorwidth", "offset", "opacity"])],
    ..GlslEsDeclarations::DEFAULT
};

/// The line programs' `LINE_NORMAL_SCALE`.
macro_rules! line_constants {
    () => {
        r#"
// The maximum allowed miter limit is 2.0 at the moment. The extrude normal is stored
// in a byte (-128..127). We scale regular normals up to length 63, but there are also
// "special" normals that have a bigger length (of up to 126 in this case).
#define LINE_NORMAL_SCALE (1.0 / 63.0)

#ifdef LINE_VIEWPORT
// Which way is to the right of a line on the screen, in pixels, y down, at a
// vertex of it at `at`, whose segments come from `before` and go to `after`. A
// miter no longer than `miter_limit` joins them; past it, the vertex is `turn`
// of the way from the one to the other. On the inside of the turn, which `side`,
// 1 to the right and -1 to the left, is on or not, a longer one still does.
// Then how much farther along the line a pixel that way is, for segments of
// `lengths`, in tile units at a distance from the camera of `focal`.
vec3 line_right(vec4 at, vec4 before, vec4 after, vec2 units, float side, float turn, float miter_limit, vec2 lengths, float focal) {
    // Which way a point moves, however far it goes, even from behind the camera.
    vec2 arrives = (at.xy * before.w - before.xy * at.w) * units;
    vec2 leaves = (after.xy * at.w - at.xy * after.w) * units;
    float shortest = 1e-4 * at.w * at.w;
    if (length(leaves) <= shortest) {
        leaves = length(arrives) > shortest ? arrives : vec2(1.0, 0.0);
    }
    if (length(arrives) <= shortest) {
        arrives = leaves;
    }
    vec2 per_pixel = lengths * focal * at.w / max(vec2(length(arrives), length(leaves)), vec2(shortest, shortest));
    arrives = normalize(arrives);
    leaves = normalize(leaves);
    float cos_angle = dot(arrives, leaves);
    float cos_half_angle = sqrt(max(0.5 + 0.5 * cos_angle, 0.0));
    vec2 way = (arrives + leaves) / max(2.0 * cos_half_angle * cos_half_angle, 1e-6);
    float sin_angle = arrives.x * leaves.y - arrives.y * leaves.x;
    if (cos_half_angle * (sin_angle * side > 0.0 ? 2.0 : miter_limit) < 1.0) {
        float angle = atan(sin_angle, cos_angle) * turn;
        way = vec2(arrives.x * cos(angle) - arrives.y * sin(angle), arrives.x * sin(angle) + arrives.y * cos(angle));
    }
    vec2 right = vec2(-way.y, way.x);
    float along = mix(dot(right, arrives) * per_pixel.x, dot(right, leaves) * per_pixel.y, turn);
    return vec3(right, along);
}
#endif
"#
    };
}

/// Clips a raised line to its tile, and applies the layer's opacity to it.
macro_rules! finish_raised_line {
    () => {
        r"
#ifdef LINE_HEIGHT
    // A stencil mask of the tile lies on the ground and can't clip what is above
    // it, so this clips by the line's place in the tile's plane. The tile ends a
    // hundredth of a pixel early on both sides, so that of the tiles on either side
    // of a seam through pixels' centers one draws them, whatever the rounding.
    // The draws that write depth alone, late and in the shadow map, have no opacity,
    // and are where the line covers half a pixel.
    highp vec2 tile_at = v_tile_at + fwidth(v_tile_at) * 0.01;
    if (any(lessThan(tile_at, vec2(0.0))) || any(greaterThanEqual(tile_at, vec2(8192.0))) || (props.raised_opacity <= 0.0 && (coverage < 0.5 || fragColor.a == 0.0))) {
        discard;
    }
#ifdef SHADOWS
    // As the ground takes a shadow, so that a bridge matches its road.
    fragColor.rgb *= 1.0 - shadow.params.rgb * shadow_occluded(v_shadow_coord, shadow.params.w);
#endif
    fragColor *= props.raised_opacity;
#endif
"
    };
}

macro_rules! project_line {
    () => {
        r"

    // x is 1 if it's a round cap, 0 otherwise
    // y is 1 if the normal points up, and -1 if it points down
    // We store these in the least significant bit of a_pos_normal
    mediump vec2 normal = pos_normal - 2.0 * pos;
    normal.y = normal.y * 2.0 - 1.0;
    v_normal = normal;

    float halfwidth = width / 2.0;

    float inset = gapwidth + (gapwidth > 0.0 ? ANTIALIASING : 0.0);
    float outset = gapwidth + halfwidth * (gapwidth > 0.0 ? 2.0 : 1.0) + (halfwidth == 0.0 ? 0.0 : ANTIALIASING);

#ifdef LINE_HEIGHT
    vec4 raised = a_raised;
#else
    vec4 raised = vec4(0.0);
#endif
#ifdef LINE_VIEWPORT
    // The line faces the viewport, as wide as at the map's center there. The
    // extrusion is how far along the line a cap goes, and the offset where in its
    // join the vertex is and how long a miter joins it.
    vec4 center = projectTileFor3D(pos, raised.x);
    vec4 before = projectTileFor3D(raised.yz, raised.w);
    vec4 after = projectTileFor3D(a_after.xy, a_after.z);
    vec2 join = -normal.y * vec2(a_offset_normal) * LINE_NORMAL_SCALE;
    vec2 lengths = vec2(
        length(vec3(pos - raised.yz, (raised.x - raised.w) * a_after.w)),
        length(vec3(a_after.xy - pos, (a_after.z - raised.x) * a_after.w))
    );
    vec3 sideways = line_right(center, before, after, paintParams.units_to_pixels, -normal.y, join.x, join.y, lengths, paintParams.camera_to_center_distance);
    vec2 right = sideways.xy;
    // Along the line, the vertex is as far as where it draws, not where its corner is.
    highp float farther = (-normal.y * outset - offset) * sideways.z;
    vec2 dist = -normal.y * outset * (right + vec2(right.y, -right.x) * a_extrude.x * LINE_NORMAL_SCALE);
    vec2 to_clip = paintParams.camera_to_center_distance / paintParams.units_to_pixels;
    vec4 projected_extrude = vec4(dist * to_clip, 0.0, 0.0);
    gl_Position = center + vec4(-offset * right * to_clip, 0.0, 0.0) + projected_extrude;
    vec2 extrudedPos = pos;
#ifdef PROJECTION_GLOBE
    v_tile_x = antimeridianClipX(pos);
    v_globe_normal = globeSurfaceNormal(pos, vec2(0.0, 0.0));
#endif
#else
    highp float farther = 0.0;

    // Scale the extrusion vector down to a normal and then up by the line width
    // of this vertex.
    mediump vec2 dist = outset * a_extrude * LINE_NORMAL_SCALE;

    // Offset the line to the side: along the miter vector of a join, which
    // every vertex of the join shares, and the vertex's normal elsewhere.
    mediump vec2 offset2 = offset * vec2(a_offset_normal) * LINE_NORMAL_SCALE * normal.y;

    mediump float ratio = MLN_ELEM(drawableVector).ratio;
#ifdef PROJECTION_GLOBE
    float adjustedThickness = projectLineThickness(pos.y);
    vec2 extrudedPos = pos + (offset2 + dist) / ratio * adjustedThickness;
#ifdef LINE_HEIGHT
    vec4 projected_no_extrude = projectTileFor3D(pos + offset2 / ratio * adjustedThickness, raised.x);
    gl_Position = projectTileFor3D(extrudedPos, raised.x);
#else
    vec4 projected_no_extrude = projectTile(pos + offset2 / ratio * adjustedThickness);
    gl_Position = projectTile(extrudedPos);
#endif
    v_tile_x = antimeridianClipX(extrudedPos);
    v_globe_normal = globeSurfaceNormal(extrudedPos, vec2(0.0, 0.0));
    vec4 projected_extrude = gl_Position - projected_no_extrude;
#else
    vec4 projected_extrude = MLN_PROJECTION.matrix * vec4(dist / ratio, 0.0, 0.0);
#ifdef LINE_HEIGHT
    vec2 extrudedPos = pos + (offset2 + dist) / ratio;
    gl_Position = MLN_PROJECTION.matrix * vec4(pos + offset2 / ratio, raised.x, 1.0) + projected_extrude;
#else
    gl_Position = applyLayerDepth(MLN_PROJECTION.matrix * vec4(pos + offset2 / ratio, 0.0, 1.0) + projected_extrude);
#endif
#endif
#endif
#ifdef LINE_HEIGHT
    v_tile_at = extrudedPos;
    // High above the far side of a globe, the line is past the far plane, which is
    // not much farther than the horizon. It draws there too, behind all else.
    gl_Position.z = min(gl_Position.z, gl_Position.w * 0.999999);
    // In the shadow map, what is above all that a shadow can fall on is at the
    // near plane, where it casts as from its height.
    if (props.raised_opacity < 0.0) {
#ifdef MLN_GL
        gl_Position.z = max(gl_Position.z, -gl_Position.w);
#else
        gl_Position.z = max(gl_Position.z, 0.0);
#endif
    }
#ifdef SHADOWS
    highp vec4 seen = vec4(gl_Position.xyw, 1.0);
    v_shadow_coord = vec3(dot(shadow.row0, seen), dot(shadow.row1, seen), dot(shadow.row2, seen));
#endif
#endif

    // calculate how much the perspective view squishes or stretches the extrude
    float extrude_length_without_perspective = length(dist);
    float extrude_length_with_perspective = length(projected_extrude.xy / gl_Position.w * paintParams.units_to_pixels);
    // The shadow map's pixels aren't the screen's: a line's edges don't fade there.
    if (props.raised_opacity < 0.0) {
        extrude_length_with_perspective = extrude_length_without_perspective;
    }
    v_gamma_scale = extrude_length_without_perspective / extrude_length_with_perspective;

    v_width2 = vec2(outset, inset);
"
    };
}

pub(crate) const LINE: GlslSource = GlslSource {
    vertex: concat!(
        line_constants!(),
        r"

MLN_LOC(0) out vec2 v_normal;
MLN_LOC(1) out vec2 v_width2;
MLN_LOC(2) out float v_gamma_scale;

#ifdef LINE_GRADIENT
MLN_LOC(3) out highp vec2 v_uv;
#else
#if !defined(HAS_UNIFORM_u_color)
MLN_LOC(3) out highp vec4 v_color;
#endif
#endif

#if !defined(HAS_UNIFORM_u_blur)
MLN_LOC(4) out lowp float v_blur;
#endif

#if !defined(HAS_UNIFORM_u_opacity)
MLN_LOC(5) out lowp float v_opacity;
#endif

#ifdef PROJECTION_GLOBE
MLN_LOC(6) out highp float v_tile_x;
MLN_LOC(7) out highp vec3 v_globe_normal;
#endif

#ifdef LINE_HEIGHT
MLN_LOC(8) out highp vec2 v_tile_at;
#ifdef SHADOWS
MLN_LOC(9) out highp vec3 v_shadow_coord;
#endif
#endif

void main() {
#ifdef LINE_GRADIENT
    // Along the row of the tile's color ramp that covers the clipped line.
    v_uv = vec2(a_progress.x, (a_progress.y + 0.5) / MLN_ELEM(drawableVector).ramp_height);
#else
#ifndef HAS_UNIFORM_u_color
    v_color = unpack_mix_color(a_color, MLN_ELEM(drawableVector).color_t);
#endif
#endif

#ifndef HAS_UNIFORM_u_blur
    v_blur = unpack_mix_float(a_blur, MLN_ELEM(drawableVector).blur_t);
#endif

#ifndef HAS_UNIFORM_u_opacity
    v_opacity = unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t);
#endif

    mediump float gapwidth;
#ifndef HAS_UNIFORM_u_gapwidth
    gapwidth = unpack_mix_float(a_gapwidth, MLN_ELEM(drawableVector).gapwidth_t) / 2.0;
#else
    gapwidth = props.gapwidth / 2.0;
#endif

    lowp float offset;
#ifndef HAS_UNIFORM_u_offset
    offset = unpack_mix_float(a_offset, MLN_ELEM(drawableVector).offset_t) * -1.0;
#else
    offset = props.offset * -1.0;
#endif

    mediump float width;
#ifndef HAS_UNIFORM_u_width
    width = unpack_mix_float(a_width, MLN_ELEM(drawableVector).width_t);
#else
    width = props.width;
#endif

    // the distance over which the line edge fades out.
    // Retina devices need a smaller distance to avoid aliasing.
    float ANTIALIASING = 1.0 / paintParams.pixel_ratio / 2.0;

    vec2 a_extrude = vec2(a_data.xy) - 128.0;
    vec2 pos_normal = vec2(a_pos_normal);
    vec2 pos = floor(pos_normal * 0.5);",
        project_line!(),
        r"}
",
    ),
    fragment: concat!(
        shadow_sample!(),
        r"

MLN_LOC(0) in vec2 v_normal;
MLN_LOC(1) in vec2 v_width2;
MLN_LOC(2) in float v_gamma_scale;

#ifdef LINE_GRADIENT
MLN_LOC(3) in highp vec2 v_uv;
#else
#if !defined(HAS_UNIFORM_u_color)
MLN_LOC(3) in highp vec4 v_color;
#endif
#endif

#if !defined(HAS_UNIFORM_u_blur)
MLN_LOC(4) in lowp float v_blur;
#endif

#if !defined(HAS_UNIFORM_u_opacity)
MLN_LOC(5) in lowp float v_opacity;
#endif

#ifdef PROJECTION_GLOBE
MLN_LOC(6) in highp float v_tile_x;
MLN_LOC(7) in highp vec3 v_globe_normal;
#endif

#ifdef LINE_HEIGHT
MLN_LOC(8) in highp vec2 v_tile_at;
#ifdef SHADOWS
MLN_LOC(9) in highp vec3 v_shadow_coord;
#endif
#endif

void main() {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(v_tile_x)) {
        discard;
    }
#endif

    highp vec4 color;
#ifdef LINE_GRADIENT
    color = texture(u_color_ramp, v_uv);
#else
#ifdef HAS_UNIFORM_u_color
    color = props.color;
#else
    color = v_color;
#endif
#endif

    lowp float blur;
#ifdef HAS_UNIFORM_u_blur
    blur = props.blur;
#else
    blur = v_blur;
#endif

    lowp float opacity;
#ifdef HAS_UNIFORM_u_opacity
    opacity = props.opacity;
#else
    opacity = v_opacity;
#endif

    // Calculate the distance of the pixel from the line in pixels.
    float dist = length(v_normal) * v_width2.s;

    // Calculate the antialiasing fade factor. This is either when fading in
    // the line in case of an offset line (v_width2.t) or when fading out
    // (v_width2.s)
    float blur2 = (blur + 1.0 / paintParams.pixel_ratio) * v_gamma_scale;
    float alpha = clamp(min(dist - (v_width2.t - blur2), v_width2.s - dist) / blur2, 0.0, 1.0);

#ifdef PROJECTION_GLOBE
    highp float ndotl = mln_globe_ndotl(v_globe_normal);
#else
    highp float ndotl = paintParams.light_ambient.w;
#endif
    float coverage = alpha;
    fragColor = mln_fog(mln_light(color * (alpha * opacity), ndotl, props.lighting_mix), gl_FragCoord.w);
",
        finish_raised_line!(),
        r"}
",
    ),
};

pub(crate) const LINE_ES: GlslEsSource = LINE.es(&LINE_DECLARATIONS);

pub(crate) const LINE_PATTERN: GlslSource = GlslSource {
    vertex: concat!(
        line_constants!(),
        r"

MLN_LOC(0) out vec2 v_normal;
MLN_LOC(1) out vec2 v_width2;
MLN_LOC(2) out float v_gamma_scale;
MLN_LOC(3) out float v_linesofar;

#if !defined(HAS_UNIFORM_u_blur)
MLN_LOC(4) out lowp float v_blur;
#endif

#if !defined(HAS_UNIFORM_u_opacity)
MLN_LOC(5) out lowp float v_opacity;
#endif

#if !defined(HAS_UNIFORM_u_pattern_from)
MLN_LOC(6) flat out highp vec4 v_pattern_from;
#endif

#if !defined(HAS_UNIFORM_u_pattern_to)
MLN_LOC(7) flat out highp vec4 v_pattern_to;
#endif
#if !defined(HAS_UNIFORM_u_width)
MLN_LOC(8) out float v_floorwidth;
#endif

#ifdef PROJECTION_GLOBE
MLN_LOC(9) out highp float v_tile_x;
MLN_LOC(10) out highp vec3 v_globe_normal;
#endif

#ifdef LINE_HEIGHT
MLN_LOC(11) out highp vec2 v_tile_at;
#ifdef SHADOWS
MLN_LOC(12) out highp vec3 v_shadow_coord;
#endif
#endif

void main() {
#ifndef HAS_UNIFORM_u_blur
    v_blur = unpack_mix_float(a_blur, MLN_ELEM(drawableVector).blur_t);
#endif

#ifndef HAS_UNIFORM_u_opacity
    v_opacity = unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t);
#endif

    mediump float gapwidth;
#ifndef HAS_UNIFORM_u_gapwidth
    gapwidth = unpack_mix_float(a_gapwidth, MLN_ELEM(drawableVector).gapwidth_t) / 2.0;
#else
    gapwidth = props.gapwidth / 2.0;
#endif

    lowp float offset;
#ifndef HAS_UNIFORM_u_offset
    offset = unpack_mix_float(a_offset, MLN_ELEM(drawableVector).offset_t) * -1.0;
#else
    offset = props.offset * -1.0;
#endif

    mediump float width;
#ifndef HAS_UNIFORM_u_width
    width = unpack_mix_float(a_width, MLN_ELEM(drawableVector).width_t);
#else
    width = props.width;
#endif

#ifndef HAS_UNIFORM_u_pattern_from
    v_pattern_from = vec4(a_pattern_from);
#endif

#ifndef HAS_UNIFORM_u_pattern_to
    v_pattern_to = vec4(a_pattern_to);
#endif
#ifndef HAS_UNIFORM_u_width
    v_floorwidth = unpack_mix_float(a_width, MLN_ELEM(drawableVector).floorwidth_t);
#endif

    // the distance over which the line edge fades out.
    // Retina devices need a smaller distance to avoid aliasing.
    float ANTIALIASING = 1.0 / paintParams.pixel_ratio / 2.0;
    const float LINE_DISTANCE_SCALE = 2.0;

    vec4 data = vec4(a_data);
    vec2 a_extrude = data.xy - 128.0;
    vec2 pos_normal = vec2(a_pos_normal);
    vec2 pos = floor(pos_normal * 0.5);",
        project_line!(),
        r"    v_linesofar = (floor(data.z / 4.0) + data.w * 64.0) * LINE_DISTANCE_SCALE + farther;
}
",
    ),
    fragment: concat!(
        shadow_sample!(),
        r"#ifdef GL_ES
precision highp float;
#endif

MLN_LOC(0) in vec2 v_normal;
MLN_LOC(1) in vec2 v_width2;
MLN_LOC(2) in float v_gamma_scale;
MLN_LOC(3) in float v_linesofar;

#if !defined(HAS_UNIFORM_u_blur)
MLN_LOC(4) in lowp float v_blur;
#endif

#if !defined(HAS_UNIFORM_u_opacity)
MLN_LOC(5) in lowp float v_opacity;
#endif

#if !defined(HAS_UNIFORM_u_pattern_from)
MLN_LOC(6) flat in highp vec4 v_pattern_from;
#endif

#if !defined(HAS_UNIFORM_u_pattern_to)
MLN_LOC(7) flat in highp vec4 v_pattern_to;
#endif
#if !defined(HAS_UNIFORM_u_width)
MLN_LOC(8) in float v_floorwidth;
#endif

#ifdef PROJECTION_GLOBE
MLN_LOC(9) in highp float v_tile_x;
MLN_LOC(10) in highp vec3 v_globe_normal;
#endif

#ifdef LINE_HEIGHT
MLN_LOC(11) in highp vec2 v_tile_at;
#ifdef SHADOWS
MLN_LOC(12) in highp vec3 v_shadow_coord;
#endif
#endif

void main() {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(v_tile_x)) {
        discard;
    }
#endif

    lowp float blur;
#ifdef HAS_UNIFORM_u_blur
    blur = props.blur;
#else
    blur = v_blur;
#endif

    lowp float opacity;
#ifdef HAS_UNIFORM_u_opacity
    opacity = props.opacity;
#else
    opacity = v_opacity;
#endif

    highp vec4 pattern_from;
#ifdef HAS_UNIFORM_u_pattern_from
    pattern_from = MLN_ELEM(tilePropsVector).pattern_from;
#else
    pattern_from = v_pattern_from;
#endif

    highp vec4 pattern_to;
#ifdef HAS_UNIFORM_u_pattern_to
    pattern_to = MLN_ELEM(tilePropsVector).pattern_to;
#else
    pattern_to = v_pattern_to;
#endif

    vec2 pattern_tl_a = pattern_from.xy;
    vec2 pattern_br_a = pattern_from.zw;
    vec2 pattern_tl_b = pattern_to.xy;
    vec2 pattern_br_b = pattern_to.zw;

    vec4 tile_scale = MLN_ELEM(tilePropsVector).scale;
    float pixelRatio = tile_scale.x;
    float tileZoomRatio = tile_scale.y;
    float fromScale = tile_scale.z;
    float toScale = tile_scale.w;

    vec2 display_size_a = vec2((pattern_br_a.x - pattern_tl_a.x) / pixelRatio, (pattern_br_a.y - pattern_tl_a.y) / pixelRatio);
    vec2 display_size_b = vec2((pattern_br_b.x - pattern_tl_b.x) / pixelRatio, (pattern_br_b.y - pattern_tl_b.y) / pixelRatio);

    vec2 pattern_size_a = vec2(display_size_a.x * fromScale / tileZoomRatio, display_size_a.y);
    vec2 pattern_size_b = vec2(display_size_b.x * toScale / tileZoomRatio, display_size_b.y);

    float floorwidth;
#if defined(HAS_UNIFORM_u_width)
    floorwidth = props.floorwidth;
#else
    floorwidth = v_floorwidth;
#endif
    float aspect_a = display_size_a.y / floorwidth;
    float aspect_b = display_size_b.y / floorwidth;

    // Calculate the distance of the pixel from the line in pixels.
    float dist = length(v_normal) * v_width2.x;

    // Calculate the antialiasing fade factor. This is either when fading in
    // the line in case of an offset line (v_width2.y) or when fading out
    // (v_width2.x)
    float blur2 = (blur + 1.0 / paintParams.pixel_ratio) * v_gamma_scale;
    float alpha = clamp(min(dist - (v_width2.y - blur2), v_width2.x - dist) / blur2, 0.0, 1.0);

    float y = 0.5 * v_normal.y + 0.5;

    vec2 texel_size = 1.0 / MLN_ELEM(tilePropsVector).texsize;
    vec2 half_texel = 0.5 * texel_size;
    float fade = MLN_ELEM(tilePropsVector).fade;
    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    vec4 color_a = vec4(0.0);
    if (fade < 1.0) {
        float x_a = mod(v_linesofar / pattern_size_a.x * aspect_a, 1.0);
        highp vec2 pos_a = atlas_pos((pattern_tl_a - 1.0) * texel_size, (pattern_br_a - pattern_tl_a + 2.0) * texel_size * vec2(x_a, y));
        pos_a = clamp(pos_a, (pattern_tl_a - 1.0) * texel_size + half_texel, (pattern_br_a + 1.0) * texel_size - half_texel);
        color_a = texture(u_image, pos_a);
    }
    vec4 color_b = vec4(0.0);
    if (fade > 0.0) {
        float x_b = mod(v_linesofar / pattern_size_b.x * aspect_b, 1.0);
        highp vec2 pos_b = atlas_pos((pattern_tl_b - 1.0) * texel_size, (pattern_br_b - pattern_tl_b + 2.0) * texel_size * vec2(x_b, y));
        pos_b = clamp(pos_b, (pattern_tl_b - 1.0) * texel_size + half_texel, (pattern_br_b + 1.0) * texel_size - half_texel);
        color_b = texture(u_image, pos_b);
    }

    vec4 color = mix(color_a, color_b, fade);

#ifdef PROJECTION_GLOBE
    highp float ndotl = mln_globe_ndotl(v_globe_normal);
#else
    highp float ndotl = paintParams.light_ambient.w;
#endif
    float coverage = alpha * color.a;
    fragColor = mln_fog(mln_light(color * (alpha * opacity), ndotl, props.lighting_mix), gl_FragCoord.w);
",
        finish_raised_line!(),
        r"}
",
    ),
};

pub(crate) const LINE_PATTERN_ES: GlslEsSource = LINE_PATTERN.es(&LINE_PATTERN_DECLARATIONS);

pub(crate) const LINE_SDF: GlslSource = GlslSource {
    vertex: concat!(
        line_constants!(),
        r"

MLN_LOC(0) out vec2 v_normal;
MLN_LOC(1) out vec2 v_width2;
MLN_LOC(2) out float v_gamma_scale;
MLN_LOC(3) out highp vec2 v_tex_a;
MLN_LOC(4) out highp vec2 v_tex_b;

#ifdef LINE_GRADIENT
MLN_LOC(5) out highp vec2 v_uv;
#else
#if !defined(HAS_UNIFORM_u_color)
MLN_LOC(5) out highp vec4 v_color;
#endif
#endif

#if !defined(HAS_UNIFORM_u_blur)
MLN_LOC(6) out lowp float v_blur;
#endif

#if !defined(HAS_UNIFORM_u_opacity)
MLN_LOC(7) out lowp float v_opacity;
#endif

#if !defined(HAS_UNIFORM_u_floorwidth)
MLN_LOC(8) out lowp float v_floorwidth;
#endif

#ifdef PROJECTION_GLOBE
MLN_LOC(9) out highp float v_tile_x;
MLN_LOC(11) out highp vec3 v_globe_normal;
#endif

#ifdef LINE_HEIGHT
MLN_LOC(12) out highp vec2 v_tile_at;
#ifdef SHADOWS
MLN_LOC(13) out highp vec3 v_shadow_coord;
#endif
#endif

#if !defined(HAS_UNIFORM_u_dasharray)
MLN_LOC(10) flat out highp float v_dash_width;
#endif

void main() {
#ifdef LINE_GRADIENT
    // Along the row of the tile's color ramp that covers the clipped line.
    v_uv = vec2(a_progress.x, (a_progress.y + 0.5) / MLN_ELEM(drawableVector).ramp_height);
#else
#ifndef HAS_UNIFORM_u_color
    v_color = unpack_mix_color(a_color, MLN_ELEM(drawableVector).color_t);
#endif
#endif

#ifndef HAS_UNIFORM_u_blur
    v_blur = unpack_mix_float(a_blur, MLN_ELEM(drawableVector).blur_t);
#endif

#ifndef HAS_UNIFORM_u_opacity
    v_opacity = unpack_mix_float(a_opacity, MLN_ELEM(drawableVector).opacity_t);
#endif

    lowp float floorwidth;
#ifndef HAS_UNIFORM_u_floorwidth
    floorwidth = unpack_mix_float(a_floorwidth, MLN_ELEM(drawableVector).floorwidth_t);
    v_floorwidth = floorwidth;
#else
    floorwidth = props.floorwidth;
#endif

    lowp float offset;
#ifndef HAS_UNIFORM_u_offset
    offset = unpack_mix_float(a_offset, MLN_ELEM(drawableVector).offset_t) * -1.0;
#else
    offset = props.offset * -1.0;
#endif

    mediump float width;
#ifndef HAS_UNIFORM_u_width
    width = unpack_mix_float(a_width, MLN_ELEM(drawableVector).width_t);
#else
    width = props.width;
#endif

    mediump float gapwidth;
#ifndef HAS_UNIFORM_u_gapwidth
    gapwidth = unpack_mix_float(a_gapwidth, MLN_ELEM(drawableVector).gapwidth_t) / 2.0;
#else
    gapwidth = props.gapwidth / 2.0;
#endif

    // the distance over which the line edge fades out.
    // Retina devices need a smaller distance to avoid aliasing.
    float ANTIALIASING = 1.0 / paintParams.pixel_ratio / 2.0;
    const float LINE_DISTANCE_SCALE = 2.0;

    vec4 data = vec4(a_data);
    vec2 a_extrude = data.xy - 128.0;
    float linesofar = (floor(data.z / 4.0) + data.w * 64.0) * LINE_DISTANCE_SCALE;
    vec2 pos_normal = vec2(a_pos_normal);
    vec2 pos = floor(pos_normal * 0.5);",
        project_line!(),
        r"
    highp vec2 patternscale_a;
    highp vec2 patternscale_b;
    highp float tex_y_a;
    highp float tex_y_b;
#ifdef HAS_UNIFORM_u_dasharray
    patternscale_a = MLN_ELEM(drawableVector).patternscale_a;
    patternscale_b = MLN_ELEM(drawableVector).patternscale_b;
    tex_y_a = MLN_ELEM(drawableVector).tex_y_a;
    tex_y_b = MLN_ELEM(drawableVector).tex_y_b;
#else
    // The dash attribute: the pattern's middle row, row span and length.
    highp float atlas_height = MLN_ELEM(drawableVector).atlas_height;
    patternscale_a = vec2(MLN_ELEM(drawableVector).patternscale_a.x / a_dasharray.z, -a_dasharray.y / 2.0 / atlas_height);
    patternscale_b = vec2(MLN_ELEM(drawableVector).patternscale_b.x / a_dasharray.z, patternscale_a.y);
    tex_y_a = (a_dasharray.x + 0.5) / atlas_height;
    tex_y_b = tex_y_a;
    v_dash_width = a_dasharray.z;
#endif
    v_tex_a = vec2((linesofar + farther) * patternscale_a.x / floorwidth, normal.y * patternscale_a.y + tex_y_a);
    v_tex_b = vec2((linesofar + farther) * patternscale_b.x / floorwidth, normal.y * patternscale_b.y + tex_y_b);
}
",
    ),
    fragment: concat!(
        shadow_sample!(),
        r"

MLN_LOC(0) in vec2 v_normal;
MLN_LOC(1) in vec2 v_width2;
MLN_LOC(2) in float v_gamma_scale;
MLN_LOC(3) in highp vec2 v_tex_a;
MLN_LOC(4) in highp vec2 v_tex_b;

#ifdef LINE_GRADIENT
MLN_LOC(5) in highp vec2 v_uv;
#else
#if !defined(HAS_UNIFORM_u_color)
MLN_LOC(5) in highp vec4 v_color;
#endif
#endif

#if !defined(HAS_UNIFORM_u_blur)
MLN_LOC(6) in lowp float v_blur;
#endif

#if !defined(HAS_UNIFORM_u_opacity)
MLN_LOC(7) in lowp float v_opacity;
#endif

#if !defined(HAS_UNIFORM_u_floorwidth)
MLN_LOC(8) in lowp float v_floorwidth;
#endif

#ifdef PROJECTION_GLOBE
MLN_LOC(9) in highp float v_tile_x;
MLN_LOC(11) in highp vec3 v_globe_normal;
#endif

#ifdef LINE_HEIGHT
MLN_LOC(12) in highp vec2 v_tile_at;
#ifdef SHADOWS
MLN_LOC(13) in highp vec3 v_shadow_coord;
#endif
#endif

#if !defined(HAS_UNIFORM_u_dasharray)
MLN_LOC(10) flat in highp float v_dash_width;
#endif

void main() {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(v_tile_x)) {
        discard;
    }
#endif

    highp vec4 color;
#ifdef LINE_GRADIENT
    color = texture(u_color_ramp, v_uv);
#else
#ifdef HAS_UNIFORM_u_color
    color = props.color;
#else
    color = v_color;
#endif
#endif

    lowp float blur;
#ifdef HAS_UNIFORM_u_blur
    blur = props.blur;
#else
    blur = v_blur;
#endif

    lowp float opacity;
#ifdef HAS_UNIFORM_u_opacity
    opacity = props.opacity;
#else
    opacity = v_opacity;
#endif

    lowp float floorwidth;
#ifdef HAS_UNIFORM_u_floorwidth
    floorwidth = props.floorwidth;
#else
    floorwidth = v_floorwidth;
#endif

    // Calculate the distance of the pixel from the line in pixels.
    float dist = length(v_normal) * v_width2.x;

    // Calculate the antialiasing fade factor. This is either when fading in the
    // line in case of an offset line (`v_width2.y`) or when fading out (`v_width2.x`)
    float blur2 = (blur + 1.0 / paintParams.pixel_ratio) * v_gamma_scale;

    float fade = MLN_ELEM(tilePropsVector).mix;
    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    float sdfdist_a = 0.0;
    if (fade < 1.0) {
        sdfdist_a = texture(u_image, v_tex_a).r;
    }
    float sdfdist_b = 0.0;
    if (fade > 0.0) {
        sdfdist_b = texture(u_image, v_tex_b).r;
    }
    float sdfdist = mix(sdfdist_a, sdfdist_b, fade);
    highp float sdfgamma;
#ifdef HAS_UNIFORM_u_dasharray
    sdfgamma = MLN_ELEM(tilePropsVector).sdfgamma;
#else
    sdfgamma = MLN_ELEM(tilePropsVector).sdfgamma / v_dash_width;
#endif
    float alpha = clamp(min(dist - (v_width2.y - blur2), v_width2.x - dist) / blur2, 0.0, 1.0) *
                  smoothstep(0.5 - sdfgamma / floorwidth, 0.5 + sdfgamma / floorwidth, sdfdist);

#ifdef PROJECTION_GLOBE
    highp float ndotl = mln_globe_ndotl(v_globe_normal);
#else
    highp float ndotl = paintParams.light_ambient.w;
#endif
    float coverage = alpha;
    fragColor = mln_fog(mln_light(color * (alpha * opacity), ndotl, props.lighting_mix), gl_FragCoord.w);
",
        finish_raised_line!(),
        r"}
",
    ),
};

pub(crate) const LINE_SDF_ES: GlslEsSource = LINE_SDF.es(&LINE_SDF_DECLARATIONS);
