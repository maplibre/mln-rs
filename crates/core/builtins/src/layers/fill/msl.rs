//! The MSL of the fills' programs.
//!
//! A draw passes the fragment stage, flat, each value that varies by
//! feature in its row layout (`ROW_<NAME>`), and the fragment stage reads
//! the others from the layer's block.

use mln_engine::draw::rows::msl::feature_rows;
use mln_gfx::shaders::source::MslSource;

use crate::layers::pattern::msl::pattern_pos;

/// The row's layout, which a draw bakes into its pipeline: how many quads a
/// row has, and where each property that varies by feature has its values
/// in it (`ROW_<NAME>`), defined only for those. The draw's key sets them
/// (`layer::row_layout_defines`).
macro_rules! row_constants {
    () => {
        r"
#ifndef ROW_QUADS
#define ROW_QUADS 1u
#endif
"
    };
}

/// `row`, the row of the vertex's feature, where the draw reads rows.
macro_rules! load_row {
    () => {
        r"
#if defined(FEATURE_ROWS)
    const Row row = load_row(FEATURE_ROWS_ARG, vertx.feature, ROW_QUADS);
#endif
"
    };
}

/// `round_corner`, where a vertex of a fill with rounded corners is.
macro_rules! round_corner {
    () => {
        r"
// Where the vertex at `pos` is with the corners rounded `distance` tile units
// from them: `arc` is how it moves with the distance (`FillArcVertex`).
float2 round_corner(float2 pos, float4 arc, float distance) {
    return pos + arc.xy / 16384.0 * clamp(distance, arc.w, arc.z);
}
"
    };
}

/// `translation`, the feature's own translation, in tile units, where the
/// draw reads it from the row (`ROW_TRANSLATE`), along the axes of the
/// layer's `fill-translate-anchor` (the projection's `translate_matrix`), and
/// else none: the draw moves its vertices by it, and their pattern with them.
macro_rules! translation {
    () => {
        r"
#if defined(ROW_TRANSLATE)
    // The feature's own translation, in pixels, to tile units.
    const float4 translate = row_quad(FEATURE_ROWS_ARG, row, ROW_TRANSLATE);
    const float4 translate_matrix = projectionVector[uboIndex].translate_matrix;
    const float2 translation = float2x2(translate_matrix.xy, translate_matrix.zw) *
                               mix(translate.xy, translate.zw, drawable.translate_t);
#else
    const float2 translation = float2(0.0);
#endif
"
    };
}

/// The position of a fill's vertex, `position`, rounded where its corners
/// are, and its `translation`, after its row.
macro_rules! rounded_pos {
    () => {
        concat!(
            r"
#if defined(ROUNDED_CORNERS)
    const float2 position = round_corner(float2(vertx.pos), float4(vertx.arc), drawable.corner_distance);
#else
    const float2 position = float2(vertx.pos);
#endif
",
            translation!()
        )
    };
}

/// The ends of an instanced outline's segment, `start` and `end`, rounded
/// where the fill's corners are, and its feature's `translation`, after its
/// row.
macro_rules! rounded_ends {
    () => {
        concat!(
            r"
#if defined(ROUNDED_CORNERS)
    const float2 start = round_corner(float2(vertx.outline_pos), float4(vertx.outline_pos_arc), drawable.corner_distance);
    const float2 end = round_corner(float2(vertx.outline_end), float4(vertx.outline_end_arc), drawable.corner_distance);
#else
    const float2 start = float2(vertx.outline_pos);
    const float2 end = float2(vertx.outline_end);
#endif
",
            translation!()
        )
    };
}

/// The pattern's place in the atlas at either zoom and its pixel ratios,
/// the feature's where they vary by feature, with its color and opacity
/// where those do.
macro_rules! pattern_values {
    () => {
        concat!(
            load_row!(),
            r"
    float4 pattern_from = tileProps.pattern_from;
    float4 pattern_to = tileProps.pattern_to;
    float pixel_ratio_a = tileProps.pixel_ratio_from;
    float pixel_ratio_b = tileProps.pixel_ratio_to;
#if defined(ROW_PATTERN)
    // A feature's pattern is one image at either zoom.
    pattern_from = row_quad(FEATURE_ROWS_ARG, row, ROW_PATTERN);
    pattern_to = pattern_from;
#endif
#if defined(ROW_PATTERN_PIXEL_RATIO)
    pixel_ratio_a = row_pair(FEATURE_ROWS_ARG, row, ROW_PATTERN_PIXEL_RATIO).x;
    pixel_ratio_b = pixel_ratio_a;
#endif
#if defined(ROW_COLOR)
    const float4 color = unpack_mix_color(row_quad(FEATURE_ROWS_ARG, row, ROW_COLOR), drawable.color_t);
#endif
#if defined(ROW_OPACITY)
    const float opacity = unpack_mix_float(row_pair(FEATURE_ROWS_ARG, row, ROW_OPACITY), drawable.opacity_t);
#endif
"
        )
    };
}

/// The pattern stages' outputs of the feature's color, pattern and
/// opacity, where each varies by feature: the same at each of its vertices.
macro_rules! pattern_outputs {
    () => {
        r"
#if defined(ROW_COLOR)
    half4 color [[flat]];
#endif
#if defined(ROW_PATTERN)
    float4 pattern_from [[flat]];
    float4 pattern_to [[flat]];
#endif
#if defined(ROW_OPACITY)
    half opacity [[flat]];
#endif
"
    };
}

/// The pattern vertex stages' values of [`pattern_outputs`].
macro_rules! pattern_output_values {
    () => {
        r"
#if defined(ROW_COLOR)
        .color          = half4(color),
#endif
#if defined(ROW_PATTERN)
        .pattern_from   = pattern_from,
        .pattern_to     = pattern_to,
#endif
#if defined(ROW_OPACITY)
        .opacity        = half(opacity),
#endif
"
    };
}

/// The values a pattern's fragment stage reads: the feature's where they
/// vary by feature, else the layer's.
macro_rules! pattern_inputs {
    () => {
        r"
#if defined(ROW_PATTERN)
    const auto pattern_from   = in.pattern_from;
    const auto pattern_to     = in.pattern_to;
#else
    const auto pattern_from   = float4(tileProps.pattern_from);
    const auto pattern_to     = float4(tileProps.pattern_to);
#endif
#if defined(ROW_OPACITY)
    const auto opacity        = in.opacity;
#else
    const auto opacity        = props.opacity;
#endif
#if defined(ROW_COLOR)
    const auto color          = in.color;
#else
    const auto color          = half4(props.color);
#endif
"
    };
}

/// `outline_corner`, the corner of an instanced fill outline's quad.
macro_rules! outline_corner {
    () => {
        r"
// The width of the outline in pixels.
constant float LINE_WIDTH = 2.0;

struct OutlineCorner {
    float4 position;
    // The corner's end of the segment, from the top left in pixels, and how
    // far along the segment that is, from 0 at its start to 1 at its end.
    float2 pos;
    float t;
};

// A corner of the quad that draws the segment from `start` to `end`, of clip
// space, as a wide line covers it: LINE_WIDTH pixels across its minor axis
// (vertically when it runs more across the screen than down it), from one
// end to the other, with the attributes of its end as a wide line's
// fragments get them.
OutlineCorner outline_corner(float4 start, float4 end, short2 corner, float2 world) {
    OutlineCorner result = {float4(0.0), float2(0.0), 0.0};
    // The part of the segment in front of the camera, which the GPU clips
    // further: its ends have to be on screen to widen it.
    const float near_w = max(start.w, end.w) * 1e-4;
    if (start.w <= near_w && end.w <= near_w) {
        return result;
    }
    float4 a = start;
    float4 b = end;
    float ta = 0.0;
    float tb = 1.0;
    if (a.w < near_w) {
        ta = (a.w - near_w) / (a.w - b.w);
        a = mix(start, end, ta);
    }
    if (b.w < near_w) {
        tb = (start.w - near_w) / (start.w - b.w);
        b = mix(start, end, tb);
    }

    const float2 sa = (a.xy / a.w * float2(1.0, -1.0) + 1.0) / 2.0 * world;
    const float2 sb = (b.xy / b.w * float2(1.0, -1.0) + 1.0) / 2.0 * world;
    const float2 d = sb - sa;
    if (all(d == float2(0.0))) {
        return result;
    }
    const float2 across = abs(d.x) >= abs(d.y) ? float2(0.0, 1.0) : float2(1.0, 0.0);
    const float2 offset = across * (float(corner.y) - 0.5) * LINE_WIDTH;

    const bool at_end = corner.x != 0;
    const float4 clip = at_end ? b : a;
    result.position = clip + float4(offset * float2(2.0, -2.0) / world * clip.w, 0.0, 0.0);
    result.pos = at_end ? sb : sa;
    result.t = at_end ? tb : ta;
    return result;
}
"
    };
}

/// The pattern fill outline, drawn as an instance of a quad per segment,
/// which reads the rows as `$rows` does.
macro_rules! fill_outline_pattern_instanced {
    ($rows:tt) => {
        MslSource {
            vertex_main_function: r"vertexMain",
            fragment_main_function: r"fragmentMain",
            source: concat!(
                pattern_pos!(),
                round_corner!(),
                feature_rows!($rows),
                row_constants!(),
                r"

struct FragmentStage {
    float4 position [[position, invariant]];
    float2 v_pos_a;
    float2 v_pos_b;
    float2 v_pos;
",
                pattern_outputs!(),
                r"
};
",
                outline_corner!(),
                r"
FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {

    device const FillPatternDrawableUBO& drawable = drawableVector[uboIndex];
    device const FillPatternTilePropsUBO& tileProps = tilePropsVector[uboIndex];
",
                pattern_values!(),
                r"
    const float2 pattern_tl_a = pattern_from.xy;
    const float2 pattern_br_a = pattern_from.zw;
    const float2 pattern_tl_b = pattern_to.xy;
    const float2 pattern_br_b = pattern_to.zw;

    const float tileZoomRatio = drawable.tile_ratio;
    const float fromScale = props.from_scale;
    const float toScale = props.to_scale;

    const float2 display_size_a = (pattern_br_a - pattern_tl_a) / pixel_ratio_a;
    const float2 display_size_b = (pattern_br_b - pattern_tl_b) / pixel_ratio_b;
",
                rounded_ends!(),
                r"
    const OutlineCorner corner = outline_corner(projectTile(start + translation, start, projectionVector[uboIndex]),
                                                projectTile(end + translation, end, projectionVector[uboIndex]),
                                                vertx.pos, paintParams.world_size);
    const float2 pos2 = mix(start, end, corner.t);

    return {
        .position       = corner.position,
        .v_pos_a        = get_pattern_pos(drawable.pixel_coord_upper, drawable.pixel_coord_lower, fromScale * display_size_a, tileZoomRatio, pos2),
        .v_pos_b        = get_pattern_pos(drawable.pixel_coord_upper, drawable.pixel_coord_lower, toScale * display_size_b, tileZoomRatio, pos2),
        .v_pos          = corner.pos,
",
                pattern_output_values!(),
                r"
    };
}

half4 fragment fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {
    device const FillPatternTilePropsUBO& tileProps = tilePropsVector[uboIndex];
",
                pattern_inputs!(),
                r"
    const float2 pattern_tl_a = pattern_from.xy;
    const float2 pattern_br_a = pattern_from.zw;
    const float2 pattern_tl_b = pattern_to.xy;
    const float2 pattern_br_b = pattern_to.zw;

    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    float4 color1 = float4(0.0);
    if (props.fade < 1.0) {
        const float2 imagecoord = glMod(in.v_pos_a, 1.0);
        const float2 pos = atlas_pos(pattern_tl_a / tileProps.texsize, (pattern_br_a - pattern_tl_a) / tileProps.texsize * imagecoord);
        color1 = image.sample(image_sampler, pos);
    }
    float4 color2 = float4(0.0);
    if (props.fade > 0.0) {
        const float2 imagecoord_b = glMod(in.v_pos_b, 1.0);
        const float2 pos2 = atlas_pos(pattern_tl_b / tileProps.texsize, (pattern_br_b - pattern_tl_b) / tileProps.texsize * imagecoord_b);
        color2 = image.sample(image_sampler, pos2);
    }

    const float dist = length(in.v_pos - in.position.xy);
    const float alpha = 1.0 - smoothstep(0.0, 1.0, dist);

    if (tileProps.sdf > 0.5) {
        const float sdf_edge = (256.0 - 64.0) / 256.0;
        const float sdf_gamma_a = max(fwidth(color1.a) * 0.5, 1.0 / 255.0 / 16.0);
        const float sdf_gamma_b = max(fwidth(color2.a) * 0.5, 1.0 / 255.0 / 16.0);
        const float sdf_alpha_a = smoothstep(sdf_edge - sdf_gamma_a, sdf_edge + sdf_gamma_a, color1.a);
        const float sdf_alpha_b = smoothstep(sdf_edge - sdf_gamma_b, sdf_edge + sdf_gamma_b, color2.a);
        return half4(mix(color * sdf_alpha_a, color * sdf_alpha_b, props.fade) * alpha * opacity);
    }
    // The outline fades over a pixel from the line, as in the GL and Vulkan
    // shaders.
    return half4(mix(color1, color2, props.fade) * alpha * opacity);
}
"
            ),
            fast_math: true,
        }
    };
}

pub(crate) const FILL_OUTLINE_PATTERN_INSTANCED: MslSource = fill_outline_pattern_instanced!(texture);

pub(crate) const FILL_OUTLINE_PATTERN_INSTANCED_ROW_BUFFER: MslSource = fill_outline_pattern_instanced!(buffer);

/// The outlines' fragment stage, and the corner of a segment's quad
/// (`outline_corner`).
macro_rules! outline_stages {
    () => {
        concat!(
            r"
struct FragmentStage {
    float4 position [[position, invariant]];
    float2 pos;
    // The outline's color and opacity, where each varies by feature: the
    // same at each of its segment's vertices.
#if defined(ROW_OUTLINE_COLOR)
    half4 outline_color [[flat]];
#endif
#if defined(ROW_OPACITY)
    half opacity [[flat]];
#endif
};
",
            outline_corner!(),
            r"
half4 fragment fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {
    // The outline fades over a pixel from the line, as in the GLSL shaders.
    const float dist = length(in.pos - in.position.xy);
    const float alpha = 1.0 - smoothstep(0.0, 1.0, dist);

#if defined(ROW_OUTLINE_COLOR)
    const half4 color = in.outline_color;
#else
    const half4 color = half4(props.outline_color);
#endif
#if defined(ROW_OPACITY)
    const half opacity = in.opacity;
#else
    const half opacity = props.opacity;
#endif
    return half4(color * opacity * half(alpha));
}
"
        )
    };
}

/// Returns the outline's stage at `corner`, with its color and opacity, of
/// `row`, where each varies by feature.
macro_rules! outline_return {
    () => {
        r"
    return {
        .position       = corner.position,
        .pos            = corner.pos,
#if defined(ROW_OUTLINE_COLOR)
        .outline_color  = half4(unpack_mix_color(row_quad(FEATURE_ROWS_ARG, row, ROW_OUTLINE_COLOR), drawable.outline_color_t)),
#endif
#if defined(ROW_OPACITY)
        .opacity        = half(unpack_mix_float(row_pair(FEATURE_ROWS_ARG, row, ROW_OPACITY), drawable.opacity_t)),
#endif
    };
"
    };
}

/// The fill outline, drawn as an instance of a quad per segment, which
/// reads the rows as `$rows` does.
// An instance of the outline shaders is a segment of an outline: a vertex
// and the end of its segment, which the same vertices and a buffer of the
// ends provide. The quad's corner is the vertex. Metal draws no lines wider
// than 1 px, so it draws every outline with these.
macro_rules! fill_outline_instanced {
    ($rows:tt) => {
        MslSource {
            vertex_main_function: r"vertexMain",
            fragment_main_function: r"fragmentMain",
            source: concat!(
                outline_stages!(),
                round_corner!(),
                feature_rows!($rows),
                row_constants!(),
                r"
FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {

    device const FillOutlineDrawableUBO& drawable = drawableVector[uboIndex];
",
                load_row!(),
                rounded_ends!(),
                r"
    const OutlineCorner corner = outline_corner(projectTile(start + translation, start, projectionVector[uboIndex]),
                                                projectTile(end + translation, end, projectionVector[uboIndex]),
                                                vertx.pos, paintParams.world_size);
",
                outline_return!(),
                r"}
"
            ),
            fast_math: true,
        }
    };
}

pub(crate) const FILL_OUTLINE_INSTANCED: MslSource = fill_outline_instanced!(texture);

pub(crate) const FILL_OUTLINE_INSTANCED_ROW_BUFFER: MslSource = fill_outline_instanced!(buffer);

// The pulled outlines read the same vertices, with their features' rows
// where they have them, and ends by vertex index, four vertices a segment,
// and the rows, as storage buffers (`FILL_OUTLINE_PULLED`'s
// `outlineVertices` and on).
pub(crate) const FILL_OUTLINE_PULLED: MslSource = MslSource {
    vertex_main_function: r"vertexMain",
    fragment_main_function: r"fragmentMain",
    source: concat!(
        outline_stages!(),
        feature_rows!(buffer),
        row_constants!(),
        r"
// The words of a vertex of the fill: its position, and where the bucket's
// vertices have rows, the row of its feature.
#if defined(FEATURE_WORD)
constant uint VERTEX_WORDS = 2;
#else
constant uint VERTEX_WORDS = 1;
#endif

FragmentStage vertex vertexMain(uint vertex_id [[vertex_id]], uint instance_id [[instance_id]] MLN_VERTEX_BINDINGS) {

    // Four vertices a segment, in the order of the instanced quad's corners:
    // a vertex of the fill and the end of the segment that starts there. The draw's
    // first segment is its instance index (`RenderStaticData::pulled_quads_segments`).
    const uint segment = instance_id + vertex_id / 4;
    const uint quad_corner = vertex_id % 4;
    const float2 start = float2(as_type<short2>(outlineVertices[VERTEX_WORDS * segment]));
    const float2 end = float2(as_type<short2>(outlineEnds[segment]));
#if defined(FEATURE_ROWS)
    // The segment's paint values are its start's feature's.
    device const FillOutlineDrawableUBO& drawable = drawableVector[uboIndex];
    const Row row = load_row(FEATURE_ROWS_ARG, outlineVertices[VERTEX_WORDS * segment + 1], ROW_QUADS);
#endif
",
        translation!(),
        r"
    const OutlineCorner corner = outline_corner(projectTile(start + translation, start, projectionVector[uboIndex]),
                                                projectTile(end + translation, end, projectionVector[uboIndex]),
                                                short2(quad_corner >> 1, quad_corner & 1), paintParams.world_size);
",
        outline_return!(),
        r"}
"
    ),
    fast_math: true,
};

/// The fill of a pattern, which reads the rows as `$rows` does.
macro_rules! fill_pattern {
    ($rows:tt) => {
        MslSource {
            vertex_main_function: r"vertexMain",
            fragment_main_function: r"fragmentMain",
            source: concat!(
                pattern_pos!(),
                round_corner!(),
                feature_rows!($rows),
                row_constants!(),
                r"

struct FragmentStage {
    float4 position [[position, invariant]];
    float2 v_pos_a;
    float2 v_pos_b;
",
                pattern_outputs!(),
                r"
};

FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {

    device const FillPatternDrawableUBO& drawable = drawableVector[uboIndex];
    device const FillPatternTilePropsUBO& tileProps = tilePropsVector[uboIndex];
",
                pattern_values!(),
                r"
    const float2 pattern_tl_a = pattern_from.xy;
    const float2 pattern_br_a = pattern_from.zw;
    const float2 pattern_tl_b = pattern_to.xy;
    const float2 pattern_br_b = pattern_to.zw;

    const float tileZoomRatio = drawable.tile_ratio;
    const float fromScale = props.from_scale;
    const float toScale = props.to_scale;

    const float2 display_size_a = (pattern_br_a - pattern_tl_a) / pixel_ratio_a;
    const float2 display_size_b = (pattern_br_b - pattern_tl_b) / pixel_ratio_b;
",
                rounded_pos!(),
                r"
    return {
        .position       = projectTile(position + translation, position, projectionVector[uboIndex]),
        .v_pos_a        = get_pattern_pos(drawable.pixel_coord_upper, drawable.pixel_coord_lower, fromScale * display_size_a, tileZoomRatio, position),
        .v_pos_b        = get_pattern_pos(drawable.pixel_coord_upper, drawable.pixel_coord_lower, toScale * display_size_b, tileZoomRatio, position),
",
                pattern_output_values!(),
                r"
    };
}

half4 fragment fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {
    device const FillPatternTilePropsUBO& tileProps = tilePropsVector[uboIndex];
",
                pattern_inputs!(),
                r"
    const float2 pattern_tl_a = pattern_from.xy;
    const float2 pattern_br_a = pattern_from.zw;
    const float2 pattern_tl_b = pattern_to.xy;
    const float2 pattern_br_b = pattern_to.zw;

    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    float4 color1 = float4(0.0);
    if (props.fade < 1.0) {
        const float2 imagecoord = glMod(in.v_pos_a, 1.0);
        const float2 pos = atlas_pos(pattern_tl_a / tileProps.texsize, (pattern_br_a - pattern_tl_a) / tileProps.texsize * imagecoord);
        color1 = image.sample(image_sampler, pos);
    }
    float4 color2 = float4(0.0);
    if (props.fade > 0.0) {
        const float2 imagecoord_b = glMod(in.v_pos_b, 1.0);
        const float2 pos2 = atlas_pos(pattern_tl_b / tileProps.texsize, (pattern_br_b - pattern_tl_b) / tileProps.texsize * imagecoord_b);
        color2 = image.sample(image_sampler, pos2);
    }

    if (tileProps.sdf > 0.5) {
        const float sdf_edge = (256.0 - 64.0) / 256.0;
        const float sdf_gamma_a = max(fwidth(color1.a) * 0.5, 1.0 / 255.0 / 16.0);
        const float sdf_gamma_b = max(fwidth(color2.a) * 0.5, 1.0 / 255.0 / 16.0);
        const float sdf_alpha_a = smoothstep(sdf_edge - sdf_gamma_a, sdf_edge + sdf_gamma_a, color1.a);
        const float sdf_alpha_b = smoothstep(sdf_edge - sdf_gamma_b, sdf_edge + sdf_gamma_b, color2.a);
        return half4(mix(color * sdf_alpha_a, color * sdf_alpha_b, props.fade) * opacity);
    }
    return half4(mix(color1, color2, props.fade) * opacity);
}
"
            ),
            fast_math: true,
        }
    };
}

pub(crate) const FILL_PATTERN: MslSource = fill_pattern!(texture);

pub(crate) const FILL_PATTERN_ROW_BUFFER: MslSource = fill_pattern!(buffer);

/// The fill, which reads the rows as `$rows` does.
macro_rules! fill {
    ($rows:tt) => {
        MslSource {
            vertex_main_function: r"vertexMain",
            fragment_main_function: r"fragmentMain",
            source: concat!(
                round_corner!(),
                feature_rows!($rows),
                row_constants!(),
                r"

struct FragmentStage {
    float4 position [[position, invariant]];
    // The fill's color and opacity, where each varies by feature: the same
    // at each of its vertices.
#if defined(ROW_COLOR)
    half4 color [[flat]];
#endif
#if defined(ROW_OPACITY)
    half opacity [[flat]];
#endif
};

FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {

    device const FillDrawableUBO& drawable = drawableVector[uboIndex];
",
                load_row!(),
                rounded_pos!(),
                r"
    return {
        .position = projectTile(position + translation, position, projectionVector[uboIndex]),
#if defined(ROW_COLOR)
        .color    = half4(unpack_mix_color(row_quad(FEATURE_ROWS_ARG, row, ROW_COLOR), drawable.color_t)),
#endif
#if defined(ROW_OPACITY)
        .opacity  = half(unpack_mix_float(row_pair(FEATURE_ROWS_ARG, row, ROW_OPACITY), drawable.opacity_t)),
#endif
    };
}

half4 fragment fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {
#if defined(ROW_COLOR)
    const half4 color = in.color;
#else
    const half4 color = half4(props.color);
#endif
#if defined(ROW_OPACITY)
    const half opacity = in.opacity;
#else
    const half opacity = props.opacity;
#endif
    return half4(color * opacity);
}
"
            ),
            fast_math: true,
        }
    };
}

pub(crate) const FILL: MslSource = fill!(texture);

pub(crate) const FILL_ROW_BUFFER: MslSource = fill!(buffer);
