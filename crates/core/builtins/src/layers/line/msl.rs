//! The MSL of the lines' programs.

use mln_engine::draw::shadow::msl::shadow_sample;
use mln_gfx::shaders::source::MslSource;

/// The line programs' `LINE_NORMAL_SCALE`.
macro_rules! line_constants {
    () => {
        r#"
// The maximum allowed miter limit is 2.0 at the moment. the extrude normal is stored
// in a byte (-128..127). We scale regular normals up to length 63, but there are also
// "special" normals that have a bigger length (of up to 126 in this case).
#define LINE_NORMAL_SCALE (1.0 / (127 / 2))

#if defined(LINE_VIEWPORT)
// Which way is to the right of a line on the screen, in pixels, y down, at a
// vertex of it at `at`, whose segments come from `before` and go to `after`. A
// miter no longer than `miter_limit` joins them; past it, the vertex is `turn`
// of the way from the one to the other. On the inside of the turn, which `side`,
// 1 to the right and -1 to the left, is on or not, a longer one still does.
// Then how much farther along the line a pixel that way is, for segments of
// `lengths`, in tile units at a distance from the camera of `focal`.
inline float3 line_right(float4 at, float4 before, float4 after, float2 units, float side, float turn, float miter_limit, float2 lengths, float focal) {
    // Which way a point moves, however far it goes, even from behind the camera.
    float2 arrives = (at.xy * before.w - before.xy * at.w) * units;
    float2 leaves = (after.xy * at.w - at.xy * after.w) * units;
    float shortest = 1e-4 * at.w * at.w;
    if (length(leaves) <= shortest) {
        leaves = length(arrives) > shortest ? arrives : float2(1.0, 0.0);
    }
    if (length(arrives) <= shortest) {
        arrives = leaves;
    }
    float2 per_pixel = lengths * focal * at.w / max(float2(length(arrives), length(leaves)), float2(shortest, shortest));
    arrives = normalize(arrives);
    leaves = normalize(leaves);
    float cos_angle = dot(arrives, leaves);
    float cos_half_angle = sqrt(max(0.5 + 0.5 * cos_angle, 0.0));
    float2 way = (arrives + leaves) / max(2.0 * cos_half_angle * cos_half_angle, 1e-6);
    float sin_angle = arrives.x * leaves.y - arrives.y * leaves.x;
    if (cos_half_angle * (sin_angle * side > 0.0 ? 2.0 : miter_limit) < 1.0) {
        float angle = atan2(sin_angle, cos_angle) * turn;
        way = float2(arrives.x * cos(angle) - arrives.y * sin(angle), arrives.x * sin(angle) + arrives.y * cos(angle));
    }
    float2 right = float2(-way.y, way.x);
    float along = mix(dot(right, arrives) * per_pixel.x, dot(right, leaves) * per_pixel.y, turn);
    return float3(right, along);
}
#endif
"#
    };
}

/// Clips a raised line to its tile, and applies the layer's opacity to it.
macro_rules! finish_raised_line {
    () => {
        r"
#if defined(LINE_HEIGHT)
    // A stencil mask of the tile lies on the ground and can't clip what is above
    // it, so this clips by the line's place in the tile's plane. The tile ends a
    // hundredth of a pixel early on both sides, so that of the tiles on either side
    // of a seam through pixels' centers one draws them, whatever the rounding.
    // The draws that write depth alone, late and in the shadow map, have no opacity,
    // and are where the line covers half a pixel.
    const float2 tile_at = in.tile_at + fwidth(in.tile_at) * 0.01;
    if (any(tile_at < 0.0) || any(tile_at >= 8192.0) || (props.raised_opacity <= 0.0 && (coverage < 0.5 || drawn.a == 0.0))) {
        discard_fragment();
    }
#if defined(SHADOWS)
    // As the ground takes a shadow, so that a bridge matches its road.
    drawn.rgb *= 1.0 - shadow.params.rgb * shadow_occluded(in.shadow_coord, shadow.params.w, shadow_map, shadow_map_sampler);
#endif
    drawn *= props.raised_opacity;
#endif
    return half4(drawn);
}
"
    };
}

macro_rules! project_line {
    () => {
        r"
    const float2 pos = floor(float2(vertx.pos_normal) * 0.5);

    // x is 1 if it's a round cap, 0 otherwise
    // y is 1 if the normal points up, and -1 if it points down
    // We store these in the least significant bit of a_pos_normal
    const float2 normal = float2(vertx.pos_normal) - 2.0 * pos;
    const float2 v_normal = float2(normal.x, normal.y * 2.0 - 1.0);

    const float halfwidth = width / 2.0;
    const float inset = gapwidth + (gapwidth > 0.0 ? ANTIALIASING : 0.0);
    const float outset = gapwidth + halfwidth * (gapwidth > 0.0 ? 2.0 : 1.0) + (halfwidth == 0.0 ? 0.0 : ANTIALIASING);

#if defined(LINE_HEIGHT)
    const float4 raised = vertx.raised;
#else
    const float4 raised = float4(0.0);
#endif
#if defined(LINE_VIEWPORT)
    // The line faces the viewport, as wide as at the map's center there. The
    // extrusion is how far along the line a cap goes, and the offset where in its
    // join the vertex is and how long a miter joins it.
    const float4 center = projectTileFor3D(pos, raised.x, projectionVector[uboIndex]);
    const float4 before = projectTileFor3D(raised.yz, raised.w, projectionVector[uboIndex]);
    const float4 after = projectTileFor3D(vertx.after.xy, vertx.after.z, projectionVector[uboIndex]);
    const float2 units_to_pixels = float2(paintParams.units_to_pixels);
    const float2 join = -v_normal.y * float2(vertx.offset_normal) * LINE_NORMAL_SCALE;
    const float2 lengths = float2(
        length(float3(pos - raised.yz, (raised.x - raised.w) * vertx.after.w)),
        length(float3(vertx.after.xy - pos, (vertx.after.z - raised.x) * vertx.after.w))
    );
    const float3 sideways = line_right(center, before, after, units_to_pixels, -v_normal.y, join.x, join.y, lengths, paintParams.camera_to_center_distance);
    const float2 right = sideways.xy;
    // Along the line, the vertex is as far as where it draws, not where its corner is.
    const float farther = (-v_normal.y * outset - offset) * sideways.z;
    const float2 dist = -v_normal.y * outset * (right + float2(right.y, -right.x) * a_extrude.x * LINE_NORMAL_SCALE);
    const float2 to_clip = paintParams.camera_to_center_distance / units_to_pixels;
    const float4 projected_extrude = float4(dist * to_clip, 0.0, 0.0);
    const float4 position = center + float4(-offset * right * to_clip, 0.0, 0.0) + projected_extrude;
    const float2 extrudedPos = pos;
#else
    const float farther = 0.0;

    // Scale the extrusion vector down to a normal and then up by the line width of this vertex.
    const float2 dist = outset * a_extrude * LINE_NORMAL_SCALE;

    // Offset the line to the side: along the miter vector of a join, which
    // every vertex of the join shares, and the vertex's normal elsewhere.
    const float2 offset2 = offset * float2(vertx.offset_normal) * LINE_NORMAL_SCALE * v_normal.y;

#if defined(PROJECTION_GLOBE)
    const float adjustedThickness = projectLineThickness(pos.y, projectionVector[uboIndex]);
    const float2 extrudedPos = pos + (offset2 + dist) / drawable.ratio * adjustedThickness;
#if defined(LINE_HEIGHT)
    const float4 projected_no_extrude = projectTileFor3D(pos + offset2 / drawable.ratio * adjustedThickness, raised.x, projectionVector[uboIndex]);
    const float4 position = projectTileFor3D(extrudedPos, raised.x, projectionVector[uboIndex]);
#else
    const float4 projected_no_extrude = projectTile(pos + offset2 / drawable.ratio * adjustedThickness, projectionVector[uboIndex]);
    const float4 position = projectTile(extrudedPos, projectionVector[uboIndex]);
#endif
    const float4 projected_extrude = position - projected_no_extrude;
#else
    device const ProjectionUBO& projection = projectionVector[uboIndex];
    const float4 projected_extrude = projection.matrix * float4(dist / drawable.ratio, 0.0, 0.0);
#if defined(LINE_HEIGHT)
    const float2 extrudedPos = pos + (offset2 + dist) / drawable.ratio;
    const float4 position = projection.matrix * float4(pos + offset2 / drawable.ratio, raised.x, 1.0) + projected_extrude;
#else
    const float4 position = applyLayerDepth(projection.matrix * float4(pos + offset2 / drawable.ratio, 0.0, 1.0) + projected_extrude, projection);
#endif
#endif
#endif

#if defined(LINE_HEIGHT)
    // High above the far side of a globe, the line is past the far plane, which is
    // not much farther than the horizon. It draws there too, behind all else.
    float clip_z = min(position.z, position.w * 0.999999);
    // In the shadow map, what is above all that a shadow can fall on is at the
    // near plane, where it casts as from its height.
    if (props.raised_opacity < 0.0) {
        clip_z = max(clip_z, 0.0);
    }
    const float4 clip_position = float4(position.xy, clip_z, position.w);
#if defined(SHADOWS)
    const float4 seen = float4(position.xyw, 1.0);
    const float3 shadow_coord = float3(dot(shadow.row0, seen), dot(shadow.row1, seen), dot(shadow.row2, seen));
#endif
#else
    const float4 clip_position = position;
#endif

    // calculate how much the perspective view squishes or stretches the extrude
    const float extrude_length_without_perspective = length(dist);
    // The shadow map's pixels aren't the screen's: a line's edges don't fade there.
    const float extrude_length_with_perspective = props.raised_opacity < 0.0
        ? extrude_length_without_perspective
        : length(projected_extrude.xy / position.w * paintParams.units_to_pixels);
"
    };
}

pub(crate) const LINE_PATTERN: MslSource = MslSource {
    vertex_main_function: r"vertexMain",
    fragment_main_function: r"fragmentMain",
    source: concat!(
        line_constants!(),
        shadow_sample!(),
        r"

struct FragmentStage {
    float4 position [[position, invariant]];
#if defined(PROJECTION_GLOBE)
    float tile_x;
    float3 globe_normal;
#endif
#if defined(LINE_HEIGHT)
    float2 tile_at;
#if defined(SHADOWS)
    float3 shadow_coord;
#endif
#endif
    float2 width2;
    float linesofar;
    half2 normal;
    half gamma_scale;

#if !defined(HAS_UNIFORM_u_blur)
    half blur;
#endif
#if !defined(HAS_UNIFORM_u_opacity)
    half opacity;
#endif
#if !defined(HAS_UNIFORM_u_pattern_from)
    float4 pattern_from [[flat]];
#endif
#if !defined(HAS_UNIFORM_u_pattern_to)
    float4 pattern_to [[flat]];
#endif
#if !defined(HAS_UNIFORM_u_width)
    float floorwidth;
#endif
};

FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {

    device const LinePatternDrawableUBO& drawable = drawableVector[uboIndex];

#if defined(HAS_UNIFORM_u_gapwidth)
    const auto gapwidth = props.gapwidth / 2;
#else
    const auto gapwidth = unpack_mix_float(vertx.gapwidth, drawable.gapwidth_t) / 2;
#endif

#if defined(HAS_UNIFORM_u_offset)
    const auto offset   = props.offset * -1;
#else
    const auto offset   = unpack_mix_float(vertx.offset, drawable.offset_t) * -1;
#endif

#if defined(HAS_UNIFORM_u_width)
    const auto width    = props.width;
#else
    const auto width    = unpack_mix_float(vertx.width, drawable.width_t);
#endif

#if !defined(HAS_UNIFORM_u_width)
    const auto floorwidth = unpack_mix_float(vertx.width, drawable.floorwidth_t);
#endif

    // the distance over which the line edge fades out.
    // Retina devices need a smaller distance to avoid aliasing.
    const float ANTIALIASING = 1.0 / paintParams.pixel_ratio / 2.0;
    const float LINE_DISTANCE_SCALE = 2.0;

    const float2 a_extrude = float2(vertx.data.xy) - 128.0;
    const float linesofar = (floor(vertx.data.z / 4.0) + vertx.data.w * 64.0) * LINE_DISTANCE_SCALE;",
        project_line!(),
        r"
    return {
        .position     = clip_position,
#if defined(PROJECTION_GLOBE)
        .tile_x       = antimeridianClipX(extrudedPos, projectionVector[uboIndex]),
        .globe_normal = globeSurfaceNormal(extrudedPos, float2(0.0, 0.0), projectionVector[uboIndex]),
#endif
#if defined(LINE_HEIGHT)
        .tile_at      = extrudedPos,
#if defined(SHADOWS)
        .shadow_coord = shadow_coord,
#endif
#endif
        .width2       = float2(outset, inset),
        .normal       = half2(v_normal),
        .gamma_scale  = half(extrude_length_without_perspective / extrude_length_with_perspective),
        .linesofar    = linesofar + farther,

#if !defined(HAS_UNIFORM_u_blur)
        .blur         = half(unpack_mix_float(vertx.blur, drawable.blur_t)),
#endif
#if !defined(HAS_UNIFORM_u_opacity)
        .opacity      = half(unpack_mix_float(vertx.opacity, drawable.opacity_t)),
#endif
#if !defined(HAS_UNIFORM_u_pattern_from)
        .pattern_from = float4(vertx.pattern_from),
#endif
#if !defined(HAS_UNIFORM_u_pattern_to)
        .pattern_to   = float4(vertx.pattern_to),
#endif
#if !defined(HAS_UNIFORM_u_width)
        .floorwidth   = floorwidth,
#endif
    };
}

half4 fragment fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {

#if defined(PROJECTION_GLOBE)
    if (clippedAtAntimeridian(in.tile_x)) {
        discard_fragment();
    }
#endif

    device const LinePatternTilePropsUBO& tileProps = tilePropsVector[uboIndex];

#if defined(HAS_UNIFORM_u_blur)
    const float blur = props.blur;
#else
    const float blur = in.blur;
#endif

#if defined(HAS_UNIFORM_u_opacity)
    const float opacity = props.opacity;
#else
    const float opacity = in.opacity;
#endif

#if defined(HAS_UNIFORM_u_pattern_from)
    const auto pattern_from = float4(tileProps.pattern_from);
#else
    const auto pattern_from = float4(in.pattern_from);
#endif

#if defined(HAS_UNIFORM_u_pattern_to)
    const auto pattern_to   = float4(tileProps.pattern_to);
#else
    const auto pattern_to   = float4(in.pattern_to);
#endif

    const float2 pattern_tl_a = pattern_from.xy;
    const float2 pattern_br_a = pattern_from.zw;
    const float2 pattern_tl_b = pattern_to.xy;
    const float2 pattern_br_b = pattern_to.zw;

    const float pixelRatio = tileProps.scale.x;
    const float tileZoomRatio = tileProps.scale.y;
    const float fromScale = tileProps.scale.z;
    const float toScale = tileProps.scale.w;

    const float2 display_size_a = float2((pattern_br_a.x - pattern_tl_a.x) / pixelRatio, (pattern_br_a.y - pattern_tl_a.y) / pixelRatio);
    const float2 display_size_b = float2((pattern_br_b.x - pattern_tl_b.x) / pixelRatio, (pattern_br_b.y - pattern_tl_b.y) / pixelRatio);

    const float2 pattern_size_a = float2(display_size_a.x * fromScale / tileZoomRatio, display_size_a.y);
    const float2 pattern_size_b = float2(display_size_b.x * toScale / tileZoomRatio, display_size_b.y);

#if defined(HAS_UNIFORM_u_width)
    const float floorwidth = props.floorwidth;
#else
    const float floorwidth = in.floorwidth;
#endif
    const float aspect_a = display_size_a.y / floorwidth;
    const float aspect_b = display_size_b.y / floorwidth;

    // Calculate the distance of the pixel from the line in pixels.
    const float dist = length(in.normal) * in.width2.x;

    // Calculate the antialiasing fade factor. This is either when fading in
    // the line in case of an offset line (in.width2.y) or when fading out
    // (in.width2.x)
    const float blur2 = (blur + 1.0 / paintParams.pixel_ratio) * in.gamma_scale;
    const float alpha = clamp(min(dist - (in.width2.y - blur2), in.width2.x - dist) / blur2, 0.0, 1.0);

    const float y = 0.5 * in.normal.y + 0.5;

    const float2 texel_size = 1.0 / tileProps.texsize;
    const float2 half_texel = 0.5 * texel_size;
    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    float4 color_a = float4(0.0);
    if (tileProps.fade < 1.0) {
        const float x_a = glMod(in.linesofar / pattern_size_a.x * aspect_a, 1.0);
        float2 pos_a = atlas_pos((pattern_tl_a - 1.0) * texel_size, (pattern_br_a - pattern_tl_a + 2.0) * texel_size * float2(x_a, y));
        pos_a = clamp(pos_a, (pattern_tl_a - 1.0) * texel_size + half_texel, (pattern_br_a + 1.0) * texel_size - half_texel);
        color_a = image.sample(image_sampler, pos_a);
    }
    float4 color_b = float4(0.0);
    if (tileProps.fade > 0.0) {
        const float x_b = glMod(in.linesofar / pattern_size_b.x * aspect_b, 1.0);
        float2 pos_b = atlas_pos((pattern_tl_b - 1.0) * texel_size, (pattern_br_b - pattern_tl_b + 2.0) * texel_size * float2(x_b, y));
        pos_b = clamp(pos_b, (pattern_tl_b - 1.0) * texel_size + half_texel, (pattern_br_b + 1.0) * texel_size - half_texel);
        color_b = image.sample(image_sampler, pos_b);
    }

    const float4 color = mix(color_a, color_b, tileProps.fade);

#if defined(PROJECTION_GLOBE)
    const float ndotl = mln_globe_ndotl(in.globe_normal, paintParams);
#else
    const float ndotl = paintParams.light_ambient.w;
#endif
    const float coverage = alpha * color.a;
    float4 drawn = mln_fog(mln_light(float4(color * alpha * opacity), ndotl, props.lighting_mix, paintParams), in.position.w, paintParams);
",
        finish_raised_line!(),
    ),
    fast_math: true,
};

pub(crate) const LINE_SDF: MslSource = MslSource {
    vertex_main_function: r"vertexMain",
    fragment_main_function: r"fragmentMain",
    source: concat!(
        line_constants!(),
        shadow_sample!(),
        r"

struct FragmentStage {
    float4 position [[position, invariant]];
#if defined(PROJECTION_GLOBE)
    float tile_x;
    float3 globe_normal;
#endif
#if defined(LINE_HEIGHT)
    float2 tile_at;
#if defined(SHADOWS)
    float3 shadow_coord;
#endif
#endif
    float2 width2;
    float2 normal;
    float2 tex_a;
    float2 tex_b;
    half gamma_scale;

#if defined(LINE_GRADIENT)
    float2 uv;
#elif !defined(HAS_UNIFORM_u_color)
    float4 color;
#endif
#if !defined(HAS_UNIFORM_u_blur)
    float blur;
#endif
#if !defined(HAS_UNIFORM_u_opacity)
    float opacity;
#endif
#if !defined(HAS_UNIFORM_u_floorwidth)
    float floorwidth;
#endif
#if !defined(HAS_UNIFORM_u_dasharray)
    float dash_width [[flat]];
#endif
};

FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {

    device const LineSDFDrawableUBO& drawable = drawableVector[uboIndex];

#if defined(HAS_UNIFORM_u_gapwidth)
    const auto gapwidth = props.gapwidth / 2.0;
#else
    const auto gapwidth = unpack_mix_float(vertx.gapwidth, drawable.gapwidth_t) / 2.0;
#endif

#if defined(HAS_UNIFORM_u_offset)
    const auto offset   = props.offset * -1.0;
#else
    const auto offset   = unpack_mix_float(vertx.offset, drawable.offset_t) * -1.0;
#endif

#if defined(HAS_UNIFORM_u_width)
    const auto width    = props.width;
#else
    const auto width    = unpack_mix_float(vertx.width, drawable.width_t);
#endif

#if defined(HAS_UNIFORM_u_floorwidth)
    const auto floorwidth = props.floorwidth;
#else
    const auto floorwidth = unpack_mix_float(vertx.floorwidth, drawable.floorwidth_t);
#endif

    // the distance over which the line edge fades out.
    // Retina devices need a smaller distance to avoid aliasing.
    const float ANTIALIASING = 1.0 / paintParams.pixel_ratio / 2.0;
    const float LINE_DISTANCE_SCALE = 2.0;

    const float2 a_extrude = float2(vertx.data.xy) - 128.0;
    float linesofar = (floor(float(vertx.data.z) / 4.0) + float(vertx.data.w) * 64.0) * LINE_DISTANCE_SCALE;",
        project_line!(),
        r"
#if defined(HAS_UNIFORM_u_dasharray)
    const float2 patternscale_a = drawable.patternscale_a;
    const float2 patternscale_b = drawable.patternscale_b;
    const float tex_y_a = drawable.tex_y_a;
    const float tex_y_b = drawable.tex_y_b;
#else
    // The dash attribute: the pattern's middle row, row span and length.
    const float2 patternscale_a = float2(drawable.patternscale_a.x / vertx.dasharray.z, -vertx.dasharray.y / 2.0 / drawable.atlas_height);
    const float2 patternscale_b = float2(drawable.patternscale_b.x / vertx.dasharray.z, patternscale_a.y);
    const float tex_y_a = (vertx.dasharray.x + 0.5) / drawable.atlas_height;
    const float tex_y_b = tex_y_a;
#endif

    return {
        .position     = clip_position,
#if defined(PROJECTION_GLOBE)
        .tile_x       = antimeridianClipX(extrudedPos, projectionVector[uboIndex]),
        .globe_normal = globeSurfaceNormal(extrudedPos, float2(0.0, 0.0), projectionVector[uboIndex]),
#endif
#if defined(LINE_HEIGHT)
        .tile_at      = extrudedPos,
#if defined(SHADOWS)
        .shadow_coord = shadow_coord,
#endif
#endif
        .width2       = float2(outset, inset),
        .normal       = v_normal,
        .gamma_scale  = half(extrude_length_without_perspective / extrude_length_with_perspective),
        .tex_a        = float2((linesofar + farther) * patternscale_a.x / floorwidth, v_normal.y * patternscale_a.y + tex_y_a),
        .tex_b        = float2((linesofar + farther) * patternscale_b.x / floorwidth, v_normal.y * patternscale_b.y + tex_y_b),

#if defined(LINE_GRADIENT)
        // Along the row of the tile's color ramp that covers the clipped line.
        .uv           = float2(vertx.progress.x, (vertx.progress.y + 0.5) / drawable.ramp_height),
#elif !defined(HAS_UNIFORM_u_color)
        .color        = unpack_mix_color(vertx.color, drawable.color_t),
#endif
#if !defined(HAS_UNIFORM_u_blur)
        .blur         = unpack_mix_float(vertx.blur, drawable.blur_t),
#endif
#if !defined(HAS_UNIFORM_u_opacity)
        .opacity      = unpack_mix_float(vertx.opacity, drawable.opacity_t),
#endif
#if !defined(HAS_UNIFORM_u_floorwidth)
        .floorwidth   = floorwidth,
#endif
#if !defined(HAS_UNIFORM_u_dasharray)
        .dash_width   = vertx.dasharray.z,
#endif
    };
}

half4 fragment fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {

#if defined(PROJECTION_GLOBE)
    if (clippedAtAntimeridian(in.tile_x)) {
        discard_fragment();
    }
#endif

    device const LineSDFTilePropsUBO& tileProps = tilePropsVector[uboIndex];

#if defined(LINE_GRADIENT)
    const float4 color = color_ramp.sample(color_ramp_sampler, in.uv);
#elif defined(HAS_UNIFORM_u_color)
    const auto color     = props.color;
#else
    const float4 color = in.color;
#endif

#if defined(HAS_UNIFORM_u_blur)
    const float blur = props.blur;
#else
    const float blur = in.blur;
#endif

#if defined(HAS_UNIFORM_u_opacity)
    const float opacity = props.opacity;
#else
    const float opacity = in.opacity;
#endif

#if defined(HAS_UNIFORM_u_floorwidth)
    const auto floorwidth = props.floorwidth;
#else
    const auto floorwidth = in.floorwidth;
#endif

    // Calculate the distance of the pixel from the line in pixels.
    const float dist = length(in.normal) * in.width2.x;

    // Calculate the antialiasing fade factor. This is either when fading in the
    // line in case of an offset line (`v_width2.y`) or when fading out (`v_width2.x`)
    const float blur2 = (blur + 1.0 / paintParams.pixel_ratio) * in.gamma_scale;

    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    float sdfdist_a = 0.0;
    if (tileProps.mix < 1.0) {
        sdfdist_a = image.sample(image_sampler, in.tex_a).r;
    }
    float sdfdist_b = 0.0;
    if (tileProps.mix > 0.0) {
        sdfdist_b = image.sample(image_sampler, in.tex_b).r;
    }
    const float sdfdist = mix(sdfdist_a, sdfdist_b, tileProps.mix);
#if defined(HAS_UNIFORM_u_dasharray)
    const float sdfgamma = tileProps.sdfgamma;
#else
    const float sdfgamma = tileProps.sdfgamma / in.dash_width;
#endif
    const float alpha = clamp(min(dist - (in.width2.y - blur2), in.width2.x - dist) / blur2, 0.0, 1.0) *
                        smoothstep(0.5 - sdfgamma / floorwidth, 0.5 + sdfgamma / floorwidth, sdfdist);

#if defined(PROJECTION_GLOBE)
    const float ndotl = mln_globe_ndotl(in.globe_normal, paintParams);
#else
    const float ndotl = paintParams.light_ambient.w;
#endif
    const float coverage = alpha;
    float4 drawn = mln_fog(mln_light(float4(color * (alpha * opacity)), ndotl, props.lighting_mix, paintParams), in.position.w, paintParams);
",
        finish_raised_line!(),
    ),
    fast_math: true,
};

pub(crate) const LINE: MslSource = MslSource {
    vertex_main_function: r"vertexMain",
    fragment_main_function: r"fragmentMain",
    source: concat!(
        line_constants!(),
        shadow_sample!(),
        r"

struct FragmentStage {
    float4 position [[position, invariant]];
#if defined(PROJECTION_GLOBE)
    float tile_x;
    float3 globe_normal;
#endif
#if defined(LINE_HEIGHT)
    float2 tile_at;
#if defined(SHADOWS)
    float3 shadow_coord;
#endif
#endif
    float2 width2;
    float2 normal;
    half gamma_scale;

#if defined(LINE_GRADIENT)
    float2 uv;
#elif !defined(HAS_UNIFORM_u_color)
    float4 color;
#endif
#if !defined(HAS_UNIFORM_u_blur)
    float blur;
#endif
#if !defined(HAS_UNIFORM_u_opacity)
    float opacity;
#endif
};

FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {

    device const LineDrawableUBO& drawable = drawableVector[uboIndex];

#if defined(HAS_UNIFORM_u_gapwidth)
    const auto gapwidth = props.gapwidth / 2;
#else
    const auto gapwidth = unpack_mix_float(vertx.gapwidth, drawable.gapwidth_t) / 2;
#endif

#if defined(HAS_UNIFORM_u_offset)
    const auto offset   = props.offset * -1;
#else
    const auto offset   = unpack_mix_float(vertx.offset, drawable.offset_t) * -1;
#endif

#if defined(HAS_UNIFORM_u_width)
    const auto width    = props.width;
#else
    const auto width    = unpack_mix_float(vertx.width, drawable.width_t);
#endif

    // the distance over which the line edge fades out.
    // Retina devices need a smaller distance to avoid aliasing.
    const float ANTIALIASING = 1.0 / paintParams.pixel_ratio / 2.0;

    const float2 a_extrude = float2(vertx.data.xy) - 128.0;",
        project_line!(),
        r"
    return {
        .position    = clip_position,
#if defined(PROJECTION_GLOBE)
        .tile_x      = antimeridianClipX(extrudedPos, projectionVector[uboIndex]),
        .globe_normal = globeSurfaceNormal(extrudedPos, float2(0.0, 0.0), projectionVector[uboIndex]),
#endif
#if defined(LINE_HEIGHT)
        .tile_at      = extrudedPos,
#if defined(SHADOWS)
        .shadow_coord = shadow_coord,
#endif
#endif
        .width2      = float2(outset, inset),
        .normal      = v_normal,
        .gamma_scale = half(extrude_length_without_perspective / extrude_length_with_perspective),

#if defined(LINE_GRADIENT)
        // Along the row of the tile's color ramp that covers the clipped line.
        .uv          = float2(vertx.progress.x, (vertx.progress.y + 0.5) / drawable.ramp_height),
#elif !defined(HAS_UNIFORM_u_color)
        .color       = unpack_mix_color(vertx.color,   drawable.color_t),
#endif
#if !defined(HAS_UNIFORM_u_blur)
        .blur        = unpack_mix_float(vertx.blur,    drawable.blur_t),
#endif
#if !defined(HAS_UNIFORM_u_opacity)
        .opacity     = unpack_mix_float(vertx.opacity, drawable.opacity_t),
#endif
    };
}

half4 fragment fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {
#if defined(PROJECTION_GLOBE)
    if (clippedAtAntimeridian(in.tile_x)) {
        discard_fragment();
    }
#endif

#if defined(LINE_GRADIENT)
    const float4 color = color_ramp.sample(color_ramp_sampler, in.uv);
#elif defined(HAS_UNIFORM_u_color)
    const auto color     = props.color;
#else
    const float4 color = in.color;
#endif

#if defined(HAS_UNIFORM_u_blur)
    const float blur = props.blur;
#else
    const float blur = in.blur;
#endif

#if defined(HAS_UNIFORM_u_opacity)
    const float opacity = props.opacity;
#else
    const float opacity = in.opacity;
#endif

    // Calculate the distance of the pixel from the line in pixels.
    const float dist = length(in.normal) * in.width2.x;

    // Calculate the antialiasing fade factor. This is either when fading in the
    // line in case of an offset line (v_width2.y) or when fading out (v_width2.x)
    const float blur2 = (blur + 1.0 / paintParams.pixel_ratio) * in.gamma_scale;
    const float alpha = clamp(min(dist - (in.width2.y - blur2), in.width2.x - dist) / blur2, 0.0, 1.0);

#if defined(PROJECTION_GLOBE)
    const float ndotl = mln_globe_ndotl(in.globe_normal, paintParams);
#else
    const float ndotl = paintParams.light_ambient.w;
#endif
    const float coverage = alpha;
    float4 drawn = mln_fog(mln_light(float4(color * (alpha * opacity)), ndotl, props.lighting_mix, paintParams), in.position.w, paintParams);
",
        finish_raised_line!(),
    ),
    fast_math: true,
};
