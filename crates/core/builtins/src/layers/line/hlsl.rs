use mln_engine::draw::shadow::hlsl::SHADOW_SAMPLE;
use mln_gfx::shaders::source::HlslSource;

/// Clips a raised line to its tile, and applies the layer's opacity to it.
const FINISH_RAISED_LINE: &str = r"
#ifdef LINE_HEIGHT
    // A stencil mask of the tile lies on the ground and can't clip what is above
    // it, so this clips by the line's place in the tile's plane. The tile ends a
    // hundredth of a pixel early on both sides, so that of the tiles on either side
    // of a seam through pixels' centers one draws them, whatever the rounding.
    // The draws that write depth alone, late and in the shadow map, have no opacity,
    // and are where the line covers half a pixel.
    float2 tile_at = input.tile_at + fwidth(input.tile_at) * 0.01;
    if (any(tile_at < 0.0) || any(tile_at >= 8192.0) || (props.raised_opacity <= 0.0 && (coverage < 0.5 || drawn.a == 0.0))) {
        discard;
    }
#ifdef SHADOWS
    // As the ground takes a shadow, so that a bridge matches its road.
    drawn.rgb *= 1.0 - shadow.params.rgb * shadow_occluded(input.shadow_coord, shadow.params.w);
#endif
    drawn *= props.raised_opacity;
#endif
    return drawn;
}
";

const PROJECT_LINE: &str = r"
// The maximum allowed miter limit is 2.0 at the moment. The extrude normal is stored
// in a byte (-128..127). We scale regular normals up to length 63, but there are also
// 'special' normals that have a bigger length (of up to 126 in this case).
#define LINE_NORMAL_SCALE (1.0 / 63.0)

#ifdef LINE_VIEWPORT
// Which way is to the right of a line on the screen, in pixels, y down, at a
// vertex of it at `at`, whose segments come from `before` and go to `after`. A
// miter no longer than `miter_limit` joins them; past it, the vertex is `turn`
// of the way from the one to the other. On the inside of the turn, which `side`,
// 1 to the right and -1 to the left, is on or not, a longer one still does.
// Then how much farther along the line a pixel that way is, for segments of
// `lengths`, in tile units at a distance from the camera of `focal`.
float3 line_right(float4 at, float4 before, float4 after, float2 units, float side, float turn, float miter_limit, float2 lengths, float focal) {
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
    float along = lerp(dot(right, arrives) * per_pixel.x, dot(right, leaves) * per_pixel.y, turn);
    return float3(right, along);
}
#endif

// Returns how much farther along the line the vertex draws than its corner is.
float project_line(VertexInput input, inout Varyings output, float gapwidth, float offset, float width) {
    // the distance over which the line edge fades out.
    // Retina devices need a smaller distance to avoid aliasing.
    float ANTIALIASING = 1.0 / paintParams.pixel_ratio / 2.0;

    float2 a_extrude = float2(input.a_data.xy) - 128.0;
    float2 pos_normal = float2(input.a_pos_normal);
    float2 pos = floor(pos_normal * 0.5);

    // x is 1 if it's a round cap, 0 otherwise
    // y is 1 if the normal points up, and -1 if it points down
    // We store these in the least significant bit of input.a_pos_normal
    float2 normal = pos_normal - 2.0 * pos;
    normal.y = normal.y * 2.0 - 1.0;
    output.normal = normal;

    float halfwidth = width / 2.0;

    float inset = gapwidth + (gapwidth > 0.0 ? ANTIALIASING : 0.0);
    float outset = gapwidth + halfwidth * (gapwidth > 0.0 ? 2.0 : 1.0) + (halfwidth == 0.0 ? 0.0 : ANTIALIASING);

#ifdef LINE_HEIGHT
    float4 raised = input.a_raised;
#else
    float4 raised = float4(0.0, 0.0, 0.0, 0.0);
#endif
#ifdef LINE_VIEWPORT
    // The line faces the viewport, as wide as at the map's center there. The
    // extrusion is how far along the line a cap goes, and the offset where in its
    // join the vertex is and how long a miter joins it.
    float4 center = projectTileFor3D(pos, raised.x);
    float4 before = projectTileFor3D(raised.yz, raised.w);
    float4 after = projectTileFor3D(input.a_after.xy, input.a_after.z);
    float2 join = -normal.y * float2(input.a_offset_normal) * LINE_NORMAL_SCALE;
    float2 lengths = float2(
        length(float3(pos - raised.yz, (raised.x - raised.w) * input.a_after.w)),
        length(float3(input.a_after.xy - pos, (input.a_after.z - raised.x) * input.a_after.w))
    );
    float3 sideways = line_right(center, before, after, paintParams.units_to_pixels, -normal.y, join.x, join.y, lengths, paintParams.camera_to_center_distance);
    float2 right = sideways.xy;
    // Along the line, the vertex is as far as where it draws, not where its corner is.
    float farther = (-normal.y * outset - offset) * sideways.z;
    float2 dist = -normal.y * outset * (right + float2(right.y, -right.x) * a_extrude.x * LINE_NORMAL_SCALE);
    float2 to_clip = paintParams.camera_to_center_distance / paintParams.units_to_pixels;
    float4 projected_extrude = float4(dist * to_clip, 0.0, 0.0);
    output.position = center + float4(-offset * right * to_clip, 0.0, 0.0) + projected_extrude;
    float2 extrudedPos = pos;
#ifdef PROJECTION_GLOBE
    output.tile_x = antimeridianClipX(pos);
    output.globe_normal = globeSurfaceNormal(pos, float2(0.0, 0.0));
#endif
#else
    float farther = 0.0;

    // Scale the extrusion vector down to a normal and then up by the line width
    // of this vertex.
    float2 dist = outset * a_extrude * LINE_NORMAL_SCALE;

    // Offset the line to the side: along the miter vector of a join, which
    // every vertex of the join shares, and the vertex's normal elsewhere.
    float2 offset2 = offset * float2(input.a_offset_normal) * LINE_NORMAL_SCALE * normal.y;

    float ratio = drawableVector[ubo_index].ratio;
#ifdef PROJECTION_GLOBE
    float adjustedThickness = projectLineThickness(pos.y);
    float2 extrudedPos = pos + (offset2 + dist) / ratio * adjustedThickness;
#ifdef LINE_HEIGHT
    float4 projected_no_extrude = projectTileFor3D(pos + offset2 / ratio * adjustedThickness, raised.x);
    output.position = projectTileFor3D(extrudedPos, raised.x);
#else
    float4 projected_no_extrude = projectTile(pos + offset2 / ratio * adjustedThickness);
    output.position = projectTile(extrudedPos);
#endif
    output.tile_x = antimeridianClipX(extrudedPos);
    output.globe_normal = globeSurfaceNormal(extrudedPos, float2(0.0, 0.0));
    float4 projected_extrude = output.position - projected_no_extrude;
#else
    float4 projected_extrude = mul(MLN_PROJECTION.matrix, float4(dist / ratio, 0.0, 0.0));
#ifdef LINE_HEIGHT
    float2 extrudedPos = pos + (offset2 + dist) / ratio;
    output.position = mul(MLN_PROJECTION.matrix, float4(pos + offset2 / ratio, raised.x, 1.0)) + projected_extrude;
#else
    output.position = applyLayerDepth(mul(MLN_PROJECTION.matrix, float4(pos + offset2 / ratio, 0.0, 1.0)) + projected_extrude);
#endif
#endif
#endif
#ifdef LINE_HEIGHT
    output.tile_at = extrudedPos;
    // High above the far side of a globe, the line is past the far plane, which is
    // not much farther than the horizon. It draws there too, behind all else.
    output.position.z = min(output.position.z, output.position.w * 0.999999);
    // In the shadow map, what is above all that a shadow can fall on is at the
    // near plane, where it casts as from its height.
    if (props.raised_opacity < 0.0) {
        output.position.z = max(output.position.z, 0.0);
    }
#ifdef SHADOWS
    float4 seen = float4(output.position.xyw, 1.0);
    output.shadow_coord = float3(dot(shadow.row0, seen), dot(shadow.row1, seen), dot(shadow.row2, seen));
#endif
#endif

    // calculate how much the perspective view squishes or stretches the extrude
    float extrude_length_without_perspective = length(dist);
    float extrude_length_with_perspective = length(projected_extrude.xy / output.position.w * paintParams.units_to_pixels);
    // The shadow map's pixels aren't the screen's: a line's edges don't fade there.
    if (props.raised_opacity < 0.0) {
        extrude_length_with_perspective = extrude_length_without_perspective;
    }
    output.gamma_scale = extrude_length_without_perspective / extrude_length_with_perspective;

    output.width2 = float2(outset, inset);
    return farther;
}
";

pub(crate) const LINE: HlslSource = HlslSource {
    shared: r"
struct Varyings {
    float4 position : SV_Position;
    float2 normal : TEXCOORD0;
    float2 width2 : TEXCOORD1;
    float gamma_scale : TEXCOORD2;
#ifdef LINE_GRADIENT
    float2 uv : TEXCOORD3;
#elif !defined(HAS_UNIFORM_u_color)
    float4 color : TEXCOORD3;
#endif
#if !defined(HAS_UNIFORM_u_blur)
    float blur : TEXCOORD4;
#endif
#if !defined(HAS_UNIFORM_u_opacity)
    float opacity : TEXCOORD5;
#endif
#ifdef PROJECTION_GLOBE
    float tile_x : TEXCOORD6;
    float3 globe_normal : TEXCOORD7;
#endif
#ifdef LINE_HEIGHT
    float2 tile_at : TEXCOORD8;
#ifdef SHADOWS
    float3 shadow_coord : TEXCOORD9;
#endif
#endif
};
",
    vertex: &[
        PROJECT_LINE,
        r"
Varyings main(VertexInput input) {
    Varyings output = (Varyings)0;
#ifdef LINE_GRADIENT
    // Along the row of the tile's color ramp that covers the clipped line.
    output.uv = float2(input.a_progress.x, (input.a_progress.y + 0.5) / drawableVector[ubo_index].ramp_height);
#elif !defined(HAS_UNIFORM_u_color)
    output.color = unpack_mix_color(input.a_color, drawableVector[ubo_index].color_t);
#endif

#ifndef HAS_UNIFORM_u_blur
    output.blur = unpack_mix_float(input.a_blur, drawableVector[ubo_index].blur_t);
#endif

#ifndef HAS_UNIFORM_u_opacity
    output.opacity = unpack_mix_float(input.a_opacity, drawableVector[ubo_index].opacity_t);
#endif

#ifndef HAS_UNIFORM_u_gapwidth
    float gapwidth = unpack_mix_float(input.a_gapwidth, drawableVector[ubo_index].gapwidth_t) / 2.0;
#else
    float gapwidth = props.gapwidth / 2.0;
#endif

#ifndef HAS_UNIFORM_u_offset
    float offset = unpack_mix_float(input.a_offset, drawableVector[ubo_index].offset_t) * -1.0;
#else
    float offset = props.offset * -1.0;
#endif

#ifndef HAS_UNIFORM_u_width
    float width = unpack_mix_float(input.a_width, drawableVector[ubo_index].width_t);
#else
    float width = props.width;
#endif

    project_line(input, output, gapwidth, offset, width);
    return output;
}
",
    ],
    fragment: &[
        "#ifdef SHADOWS\n",
        SHADOW_SAMPLE,
        "#endif\n",
        r"
float4 main(Varyings input) : SV_Target {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(input.tile_x)) {
        discard;
    }
#endif

#ifdef LINE_GRADIENT
    float4 color = color_ramp_texture.Sample(color_ramp_sampler, input.uv);
#elif defined(HAS_UNIFORM_u_color)
    float4 color = props.color;
#else
    float4 color = input.color;
#endif

#ifdef HAS_UNIFORM_u_blur
    float blur = props.blur;
#else
    float blur = input.blur;
#endif

#ifdef HAS_UNIFORM_u_opacity
    float opacity = props.opacity;
#else
    float opacity = input.opacity;
#endif

    // Calculate the distance of the pixel from the line in pixels.
    float dist = length(input.normal) * input.width2.x;

    // Calculate the antialiasing fade factor. This is either when fading in
    // the line in case of an offset line (input.width2.y) or when fading out
    // (input.width2.x)
    float blur2 = (blur + 1.0 / paintParams.pixel_ratio) * input.gamma_scale;
    float alpha = clamp(min(dist - (input.width2.y - blur2), input.width2.x - dist) / blur2, 0.0, 1.0);

#ifdef PROJECTION_GLOBE
    float ndotl = mln_globe_ndotl(input.globe_normal);
#else
    float ndotl = paintParams.light_ambient.w;
#endif
    float coverage = alpha;
    float4 drawn = mln_fog(mln_light(color * (alpha * opacity), ndotl, props.lighting_mix), input.position);
",
        FINISH_RAISED_LINE,
    ],
};

pub(crate) const LINE_PATTERN: HlslSource = HlslSource {
    shared: r"
struct Varyings {
    float4 position : SV_Position;
    float2 normal : TEXCOORD0;
    float2 width2 : TEXCOORD1;
    float gamma_scale : TEXCOORD2;
    float linesofar : TEXCOORD3;
#if !defined(HAS_UNIFORM_u_blur)
    float blur : TEXCOORD4;
#endif
#if !defined(HAS_UNIFORM_u_opacity)
    float opacity : TEXCOORD5;
#endif
#if !defined(HAS_UNIFORM_u_pattern_from)
    nointerpolation float4 pattern_from : TEXCOORD6;
#endif
#if !defined(HAS_UNIFORM_u_pattern_to)
    nointerpolation float4 pattern_to : TEXCOORD7;
#endif
#if !defined(HAS_UNIFORM_u_width)
    float floorwidth : TEXCOORD8;
#endif
#ifdef PROJECTION_GLOBE
    float tile_x : TEXCOORD9;
    float3 globe_normal : TEXCOORD10;
#endif
#ifdef LINE_HEIGHT
    float2 tile_at : TEXCOORD11;
#ifdef SHADOWS
    float3 shadow_coord : TEXCOORD12;
#endif
#endif
};
",
    vertex: &[
        PROJECT_LINE,
        r"
Varyings main(VertexInput input) {
    Varyings output = (Varyings)0;
#ifndef HAS_UNIFORM_u_blur
    output.blur = unpack_mix_float(input.a_blur, drawableVector[ubo_index].blur_t);
#endif

#ifndef HAS_UNIFORM_u_opacity
    output.opacity = unpack_mix_float(input.a_opacity, drawableVector[ubo_index].opacity_t);
#endif

#ifndef HAS_UNIFORM_u_gapwidth
    float gapwidth = unpack_mix_float(input.a_gapwidth, drawableVector[ubo_index].gapwidth_t) / 2.0;
#else
    float gapwidth = props.gapwidth / 2.0;
#endif

#ifndef HAS_UNIFORM_u_offset
    float offset = unpack_mix_float(input.a_offset, drawableVector[ubo_index].offset_t) * -1.0;
#else
    float offset = props.offset * -1.0;
#endif

#ifndef HAS_UNIFORM_u_width
    float width = unpack_mix_float(input.a_width, drawableVector[ubo_index].width_t);
#else
    float width = props.width;
#endif

#ifndef HAS_UNIFORM_u_pattern_from
    output.pattern_from = float4(input.a_pattern_from);
#endif

#ifndef HAS_UNIFORM_u_pattern_to
    output.pattern_to = float4(input.a_pattern_to);
#endif
#ifndef HAS_UNIFORM_u_width
    output.floorwidth = unpack_mix_float(input.a_width, drawableVector[ubo_index].floorwidth_t);
#endif

    const float LINE_DISTANCE_SCALE = 2.0;

    float4 data = float4(input.a_data);

    float farther = project_line(input, output, gapwidth, offset, width);
    output.linesofar = (floor(data.z / 4.0) + data.w * 64.0) * LINE_DISTANCE_SCALE + farther;
    return output;
}
",
    ],
    fragment: &[
        "#ifdef SHADOWS\n",
        SHADOW_SAMPLE,
        "#endif\n",
        r"
float4 main(Varyings input) : SV_Target {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(input.tile_x)) {
        discard;
    }
#endif

#ifdef HAS_UNIFORM_u_blur
    float blur = props.blur;
#else
    float blur = input.blur;
#endif

#ifdef HAS_UNIFORM_u_opacity
    float opacity = props.opacity;
#else
    float opacity = input.opacity;
#endif

#ifdef HAS_UNIFORM_u_pattern_from
    float4 pattern_from = tilePropsVector[ubo_index].pattern_from;
#else
    float4 pattern_from = input.pattern_from;
#endif

#ifdef HAS_UNIFORM_u_pattern_to
    float4 pattern_to = tilePropsVector[ubo_index].pattern_to;
#else
    float4 pattern_to = input.pattern_to;
#endif

    float2 pattern_tl_a = pattern_from.xy;
    float2 pattern_br_a = pattern_from.zw;
    float2 pattern_tl_b = pattern_to.xy;
    float2 pattern_br_b = pattern_to.zw;

    float4 tile_scale = tilePropsVector[ubo_index].scale;
    float pixelRatio = tile_scale.x;
    float tileZoomRatio = tile_scale.y;
    float fromScale = tile_scale.z;
    float toScale = tile_scale.w;

    float2 display_size_a = float2((pattern_br_a.x - pattern_tl_a.x) / pixelRatio, (pattern_br_a.y - pattern_tl_a.y) / pixelRatio);
    float2 display_size_b = float2((pattern_br_b.x - pattern_tl_b.x) / pixelRatio, (pattern_br_b.y - pattern_tl_b.y) / pixelRatio);

    float2 pattern_size_a = float2(display_size_a.x * fromScale / tileZoomRatio, display_size_a.y);
    float2 pattern_size_b = float2(display_size_b.x * toScale / tileZoomRatio, display_size_b.y);

#if defined(HAS_UNIFORM_u_width)
    float floorwidth = props.floorwidth;
#else
    float floorwidth = input.floorwidth;
#endif
    float aspect_a = display_size_a.y / floorwidth;
    float aspect_b = display_size_b.y / floorwidth;

    // Calculate the distance of the pixel from the line in pixels.
    float dist = length(input.normal) * input.width2.x;

    // Calculate the antialiasing fade factor. This is either when fading in
    // the line in case of an offset line (input.width2.y) or when fading out
    // (input.width2.x)
    float blur2 = (blur + 1.0 / paintParams.pixel_ratio) * input.gamma_scale;
    float alpha = clamp(min(dist - (input.width2.y - blur2), input.width2.x - dist) / blur2, 0.0, 1.0);

    float y = 0.5 * input.normal.y + 0.5;

    float2 texel_size = 1.0 / tilePropsVector[ubo_index].texsize;
    float2 half_texel = 0.5 * texel_size;
    float fade = tilePropsVector[ubo_index].fade;
    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    float4 color_a = (float4)0.0;
    if (fade < 1.0) {
        float x_a = modulo(input.linesofar / pattern_size_a.x * aspect_a, 1.0);
        float2 pos_a = atlas_pos((pattern_tl_a - 1.0) * texel_size, (pattern_br_a - pattern_tl_a + 2.0) * texel_size * float2(x_a, y));
        pos_a = clamp(pos_a, (pattern_tl_a - 1.0) * texel_size + half_texel, (pattern_br_a + 1.0) * texel_size - half_texel);
        color_a = image_texture.Sample(image_sampler, pos_a);
    }
    float4 color_b = (float4)0.0;
    if (fade > 0.0) {
        float x_b = modulo(input.linesofar / pattern_size_b.x * aspect_b, 1.0);
        float2 pos_b = atlas_pos((pattern_tl_b - 1.0) * texel_size, (pattern_br_b - pattern_tl_b + 2.0) * texel_size * float2(x_b, y));
        pos_b = clamp(pos_b, (pattern_tl_b - 1.0) * texel_size + half_texel, (pattern_br_b + 1.0) * texel_size - half_texel);
        color_b = image_texture.Sample(image_sampler, pos_b);
    }

    float4 color = lerp(color_a, color_b, fade);

#ifdef PROJECTION_GLOBE
    float ndotl = mln_globe_ndotl(input.globe_normal);
#else
    float ndotl = paintParams.light_ambient.w;
#endif
    float coverage = alpha * color.a;
    float4 drawn = mln_fog(mln_light(color * (alpha * opacity), ndotl, props.lighting_mix), input.position);
",
        FINISH_RAISED_LINE,
    ],
};

pub(crate) const LINE_SDF: HlslSource = HlslSource {
    shared: r"
struct Varyings {
    float4 position : SV_Position;
    float2 normal : TEXCOORD0;
    float2 width2 : TEXCOORD1;
    float gamma_scale : TEXCOORD2;
    float2 tex_a : TEXCOORD3;
    float2 tex_b : TEXCOORD4;
#ifdef LINE_GRADIENT
    float2 uv : TEXCOORD5;
#elif !defined(HAS_UNIFORM_u_color)
    float4 color : TEXCOORD5;
#endif
#if !defined(HAS_UNIFORM_u_blur)
    float blur : TEXCOORD6;
#endif
#if !defined(HAS_UNIFORM_u_opacity)
    float opacity : TEXCOORD7;
#endif
#if !defined(HAS_UNIFORM_u_floorwidth)
    float floorwidth : TEXCOORD8;
#endif
#ifdef PROJECTION_GLOBE
    float tile_x : TEXCOORD9;
    float3 globe_normal : TEXCOORD11;
#endif
#if !defined(HAS_UNIFORM_u_dasharray)
    nointerpolation float dash_width : TEXCOORD10;
#endif
#ifdef LINE_HEIGHT
    float2 tile_at : TEXCOORD12;
#ifdef SHADOWS
    float3 shadow_coord : TEXCOORD13;
#endif
#endif
};
",
    vertex: &[
        PROJECT_LINE,
        r"
Varyings main(VertexInput input) {
    Varyings output = (Varyings)0;
#ifdef LINE_GRADIENT
    // Along the row of the tile's color ramp that covers the clipped line.
    output.uv = float2(input.a_progress.x, (input.a_progress.y + 0.5) / drawableVector[ubo_index].ramp_height);
#elif !defined(HAS_UNIFORM_u_color)
    output.color = unpack_mix_color(input.a_color, drawableVector[ubo_index].color_t);
#endif

#ifndef HAS_UNIFORM_u_blur
    output.blur = unpack_mix_float(input.a_blur, drawableVector[ubo_index].blur_t);
#endif

#ifndef HAS_UNIFORM_u_opacity
    output.opacity = unpack_mix_float(input.a_opacity, drawableVector[ubo_index].opacity_t);
#endif

#ifndef HAS_UNIFORM_u_floorwidth
    float floorwidth = unpack_mix_float(input.a_floorwidth, drawableVector[ubo_index].floorwidth_t);
    output.floorwidth = floorwidth;
#else
    float floorwidth = props.floorwidth;
#endif

#ifndef HAS_UNIFORM_u_offset
    float offset = unpack_mix_float(input.a_offset, drawableVector[ubo_index].offset_t) * -1.0;
#else
    float offset = props.offset * -1.0;
#endif

#ifndef HAS_UNIFORM_u_width
    float width = unpack_mix_float(input.a_width, drawableVector[ubo_index].width_t);
#else
    float width = props.width;
#endif

#ifndef HAS_UNIFORM_u_gapwidth
    float gapwidth = unpack_mix_float(input.a_gapwidth, drawableVector[ubo_index].gapwidth_t) / 2.0;
#else
    float gapwidth = props.gapwidth / 2.0;
#endif

    const float LINE_DISTANCE_SCALE = 2.0;

    float4 data = float4(input.a_data);
    float linesofar = (floor(data.z / 4.0) + data.w * 64.0) * LINE_DISTANCE_SCALE;

    linesofar += project_line(input, output, gapwidth, offset, width);

#ifdef HAS_UNIFORM_u_dasharray
    float2 patternscale_a = drawableVector[ubo_index].patternscale_a;
    float2 patternscale_b = drawableVector[ubo_index].patternscale_b;
    float tex_y_a = drawableVector[ubo_index].tex_y_a;
    float tex_y_b = drawableVector[ubo_index].tex_y_b;
#else
    // The dash attribute: the pattern's middle row, row span and length.
    float atlas_height = drawableVector[ubo_index].atlas_height;
    float2 patternscale_a = float2(drawableVector[ubo_index].patternscale_a.x / input.a_dasharray.z, -input.a_dasharray.y / 2.0 / atlas_height);
    float2 patternscale_b = float2(drawableVector[ubo_index].patternscale_b.x / input.a_dasharray.z, patternscale_a.y);
    float tex_y_a = (input.a_dasharray.x + 0.5) / atlas_height;
    float tex_y_b = tex_y_a;
    output.dash_width = input.a_dasharray.z;
#endif
    output.tex_a = float2(linesofar * patternscale_a.x / floorwidth, output.normal.y * patternscale_a.y + tex_y_a);
    output.tex_b = float2(linesofar * patternscale_b.x / floorwidth, output.normal.y * patternscale_b.y + tex_y_b);
    return output;
}
",
    ],
    fragment: &[
        "#ifdef SHADOWS\n",
        SHADOW_SAMPLE,
        "#endif\n",
        r"
float4 main(Varyings input) : SV_Target {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(input.tile_x)) {
        discard;
    }
#endif

#ifdef LINE_GRADIENT
    float4 color = color_ramp_texture.Sample(color_ramp_sampler, input.uv);
#elif defined(HAS_UNIFORM_u_color)
    float4 color = props.color;
#else
    float4 color = input.color;
#endif

#ifdef HAS_UNIFORM_u_blur
    float blur = props.blur;
#else
    float blur = input.blur;
#endif

#ifdef HAS_UNIFORM_u_opacity
    float opacity = props.opacity;
#else
    float opacity = input.opacity;
#endif

#ifdef HAS_UNIFORM_u_floorwidth
    float floorwidth = props.floorwidth;
#else
    float floorwidth = input.floorwidth;
#endif

    // Calculate the distance of the pixel from the line in pixels.
    float dist = length(input.normal) * input.width2.x;

    // Calculate the antialiasing fade factor. This is either when fading in the
    // line in case of an offset line (`input.width2.y`) or when fading out (`input.width2.x`)
    float blur2 = (blur + 1.0 / paintParams.pixel_ratio) * input.gamma_scale;

    float fade = tilePropsVector[ubo_index].mix;
    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    float sdfdist_a = 0.0;
    if (fade < 1.0) {
        sdfdist_a = image_texture.Sample(image_sampler, input.tex_a).r;
    }
    float sdfdist_b = 0.0;
    if (fade > 0.0) {
        sdfdist_b = image_texture.Sample(image_sampler, input.tex_b).r;
    }
    float sdfdist = lerp(sdfdist_a, sdfdist_b, fade);
#ifdef HAS_UNIFORM_u_dasharray
    float sdfgamma = tilePropsVector[ubo_index].sdfgamma;
#else
    float sdfgamma = tilePropsVector[ubo_index].sdfgamma / input.dash_width;
#endif
    float alpha = clamp(min(dist - (input.width2.y - blur2), input.width2.x - dist) / blur2, 0.0, 1.0) *
                  smoothstep(0.5 - sdfgamma / floorwidth, 0.5 + sdfgamma / floorwidth, sdfdist);

#ifdef PROJECTION_GLOBE
    float ndotl = mln_globe_ndotl(input.globe_normal);
#else
    float ndotl = paintParams.light_ambient.w;
#endif
    float coverage = alpha;
    float4 drawn = mln_fog(mln_light(color * (alpha * opacity), ndotl, props.lighting_mix), input.position);
",
        FINISH_RAISED_LINE,
    ],
};
