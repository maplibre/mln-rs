//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the fills'
//! programs.
//!
//! A draw passes the fragment stage, flat, each value that varies by
//! feature in its row layout (`ROW_<NAME>`), and the fragment stage reads
//! the others from the layer's block.

use mln_engine::draw::rows::glsl::feature_rows;
use mln_gfx::shaders::block::UniformBlock;
use mln_gfx::shaders::source::Precision::Low;
use mln_gfx::shaders::source::{GlslEsDeclarations, GlslEsSource, GlslSource};

use super::ubo::FillPatternTilePropsUBO;
use crate::layers::pattern::glsl::pattern_pos;

/// The precisions of the fills' values.
const FILL_DECLARATIONS: GlslEsDeclarations =
    GlslEsDeclarations { highp_samplers: &["feature_rows"], ..GlslEsDeclarations::DEFAULT };

/// The precisions of the pattern fills' values.
const FILL_PATTERN_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[(FillPatternTilePropsUBO::BLOCK, Low, &["sdf"])],
    highp_samplers: &["feature_rows"],
    ..GlslEsDeclarations::DEFAULT
};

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

/// `round_corner`, where a vertex of a fill with rounded corners is.
macro_rules! round_corner {
    () => {
        r"
// Where the vertex at `pos` is with the corners rounded `distance` tile units
// from them: `arc` is how it moves with the distance (`FillArcVertex`).
highp vec2 round_corner(highp vec2 pos, highp vec4 arc, highp float distance) {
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
#ifdef ROW_TRANSLATE
    // The feature's own translation, in pixels, to tile units.
    highp vec4 translate = row_quad(row, ROW_TRANSLATE);
    highp vec4 translate_matrix = MLN_PROJECTION.translate_matrix;
    highp vec2 translation = mat2(translate_matrix.xy, translate_matrix.zw) *
                             mix(translate.xy, translate.zw, MLN_ELEM(drawableVector).translate_t);
#else
    highp vec2 translation = vec2(0.0);
#endif
"
    };
}

/// The position of a fill's vertex, `rounded_pos`, rounded where its
/// corners are, and its `translation`, after its row.
macro_rules! rounded_pos {
    () => {
        concat!(
            r"
#ifdef ROUNDED_CORNERS
    highp vec2 rounded_pos = round_corner(vec2(a_pos), vec4(a_arc), MLN_ELEM(drawableVector).corner_distance);
#else
    highp vec2 rounded_pos = vec2(a_pos);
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
#ifdef ROUNDED_CORNERS
    highp vec2 start = round_corner(vec2(a_outline_pos), vec4(a_outline_pos_arc), MLN_ELEM(drawableVector).corner_distance);
    highp vec2 end = round_corner(vec2(a_outline_end), vec4(a_outline_end_arc), MLN_ELEM(drawableVector).corner_distance);
#else
    highp vec2 start = vec2(a_outline_pos);
    highp vec2 end = vec2(a_outline_end);
#endif
",
            translation!()
        )
    };
}

/// `row`, the row of the vertex's feature, where the draw reads rows.
macro_rules! load_row {
    () => {
        r"
#ifdef FEATURE_ROWS
    Row row = load_row(a_feature, ROW_QUADS);
#endif
"
    };
}

/// The outline's color and opacity, of the row, where each varies by
/// feature.
macro_rules! outline_paint {
    () => {
        concat!(
            load_row!(),
            r"
#ifdef FEATURE_ROWS
    // How far each value is from its first zoom's to its second's.
    highp float outline_color_t = MLN_ELEM(drawableVector).outline_color_t;
    highp float opacity_t = MLN_ELEM(drawableVector).opacity_t;
#endif
#ifdef ROW_OUTLINE_COLOR
    v_color = unpack_mix_color(row_quad(row, ROW_OUTLINE_COLOR), outline_color_t);
#endif
#ifdef ROW_OPACITY
    v_opacity = unpack_mix_float(row_pair(row, ROW_OPACITY), opacity_t);
#endif
"
        )
    };
}

/// The outputs of an outline's color and opacity, where each varies by
/// feature: the same at each of its vertices.
macro_rules! outline_outputs {
    () => {
        r"
#ifdef ROW_OUTLINE_COLOR
MLN_LOC(0) flat out highp vec4 v_color;
#endif
#ifdef ROW_OPACITY
MLN_LOC(1) flat out lowp float v_opacity;
#endif
"
    };
}

/// The pattern's place in the atlas at either zoom and its pixel ratios,
/// the feature's where they vary by feature, which then pass on with its
/// color and opacity where those do.
macro_rules! pattern_values {
    () => {
        concat!(
            load_row!(),
            r"
    highp vec4 pattern_from = MLN_ELEM(tilePropsVector).pattern_from;
    highp vec4 pattern_to = MLN_ELEM(tilePropsVector).pattern_to;
    float pixel_ratio_a = MLN_ELEM(tilePropsVector).pixel_ratio_from;
    float pixel_ratio_b = MLN_ELEM(tilePropsVector).pixel_ratio_to;
#ifdef ROW_PATTERN
    // A feature's pattern is one image at either zoom.
    pattern_from = row_quad(row, ROW_PATTERN);
    pattern_to = pattern_from;
    v_pattern_from = pattern_from;
    v_pattern_to = pattern_to;
#endif
#ifdef ROW_PATTERN_PIXEL_RATIO
    pixel_ratio_a = row_pair(row, ROW_PATTERN_PIXEL_RATIO).x;
    pixel_ratio_b = pixel_ratio_a;
#endif
#ifdef ROW_COLOR
    v_color = unpack_mix_color(row_quad(row, ROW_COLOR), MLN_ELEM(drawableVector).color_t);
#endif
#ifdef ROW_OPACITY
    v_opacity = unpack_mix_float(row_pair(row, ROW_OPACITY), MLN_ELEM(drawableVector).opacity_t);
#endif
"
        )
    };
}

/// The values a pattern's fragment stage reads: the feature's where they
/// vary by feature, else the layer's.
macro_rules! pattern_inputs {
    () => {
        r"
#ifdef ROW_PATTERN
    highp vec4 pattern_from = v_pattern_from;
    highp vec4 pattern_to = v_pattern_to;
#else
    highp vec4 pattern_from = MLN_ELEM(tilePropsVector).pattern_from;
    highp vec4 pattern_to = MLN_ELEM(tilePropsVector).pattern_to;
#endif
#ifdef ROW_OPACITY
    lowp float opacity = v_opacity;
#else
    lowp float opacity = props.opacity;
#endif
#ifdef ROW_COLOR
    highp vec4 color = v_color;
#else
    highp vec4 color = props.color;
#endif
"
    };
}

/// The vertex stage of the fills, which reads the rows as `$rows` does.
macro_rules! fill_vertex {
    ($rows:tt) => {
        concat!(
            round_corner!(),
            feature_rows!($rows),
            row_constants!(),
            r"
// The fill's color and opacity, where each varies by feature: the same at
// each of its vertices.
#ifdef ROW_COLOR
MLN_LOC(0) flat out highp vec4 v_color;
#endif
#ifdef ROW_OPACITY
MLN_LOC(1) flat out lowp float v_opacity;
#endif

void main() {
",
            load_row!(),
            r"
#ifdef ROW_COLOR
    v_color = unpack_mix_color(row_quad(row, ROW_COLOR), MLN_ELEM(drawableVector).color_t);
#endif
#ifdef ROW_OPACITY
    v_opacity = unpack_mix_float(row_pair(row, ROW_OPACITY), MLN_ELEM(drawableVector).opacity_t);
#endif
",
            rounded_pos!(),
            r"
    gl_Position = projectTile(rounded_pos + translation, rounded_pos);
}
"
        )
    };
}

const FILL_FRAGMENT: &str = r"

#ifdef ROW_COLOR
MLN_LOC(0) flat in highp vec4 v_color;
#endif
#ifdef ROW_OPACITY
MLN_LOC(1) flat in lowp float v_opacity;
#endif

void main() {
#ifdef ROW_COLOR
    highp vec4 color = v_color;
#else
    highp vec4 color = props.color;
#endif
#ifdef ROW_OPACITY
    lowp float opacity = v_opacity;
#else
    lowp float opacity = props.opacity;
#endif
    fragColor = color * opacity;
}
";

pub(crate) const FILL: GlslSource = GlslSource { vertex: fill_vertex!(texture), fragment: FILL_FRAGMENT };

pub(crate) const FILL_ES: GlslEsSource = FILL.es(&FILL_DECLARATIONS);

pub(crate) const FILL_ROW_BUFFER: GlslSource = GlslSource { vertex: fill_vertex!(buffer), fragment: FILL_FRAGMENT };

/// The vertex stage of the outlines drawn as lines, which reads the rows as
/// `$rows` does.
macro_rules! fill_outline_vertex {
    ($rows:tt) => {
        concat!(
            round_corner!(),
            feature_rows!($rows),
            row_constants!(),
            outline_outputs!(),
            r"
MLN_LOC(2) out highp vec2 v_pos;

void main() {
",
            outline_paint!(),
            rounded_pos!(),
            r"
    gl_Position = projectTile(rounded_pos + translation, rounded_pos);

#ifdef MLN_GL
    v_pos = (gl_Position.xy / gl_Position.w + 1.0) / 2.0 * paintParams.world_size;
#else
    // From the top left, as gl_FragCoord is.
    v_pos = (vec2(1.0, -1.0) * gl_Position.xy / gl_Position.w + 1.0) / 2.0 * paintParams.world_size;
#endif
}
"
        )
    };
}

/// The outlines' fragment stage, without a pattern.
const FILL_OUTLINE_FRAGMENT: &str = r"

#ifdef ROW_OUTLINE_COLOR
MLN_LOC(0) flat in highp vec4 v_color;
#endif
#ifdef ROW_OPACITY
MLN_LOC(1) flat in lowp float v_opacity;
#endif

MLN_LOC(2) in highp vec2 v_pos;

void main() {
#ifdef ROW_OUTLINE_COLOR
    highp vec4 color = v_color;
#else
    highp vec4 color = props.outline_color;
#endif
#ifdef ROW_OPACITY
    lowp float opacity = v_opacity;
#else
    lowp float opacity = props.opacity;
#endif
    float dist = length(v_pos - gl_FragCoord.xy);
    float alpha = 1.0 - smoothstep(0.0, 1.0, dist);
    fragColor = color * (alpha * opacity);
}
";

pub(crate) const FILL_OUTLINE: GlslSource =
    GlslSource { vertex: fill_outline_vertex!(texture), fragment: FILL_OUTLINE_FRAGMENT };

pub(crate) const FILL_OUTLINE_ES: GlslEsSource = FILL_OUTLINE.es(&FILL_DECLARATIONS);

pub(crate) const FILL_OUTLINE_ROW_BUFFER: GlslSource =
    GlslSource { vertex: fill_outline_vertex!(buffer), fragment: FILL_OUTLINE_FRAGMENT };

/// The vertex stage of the fills of a pattern, which reads the rows as
/// `$rows` does.
macro_rules! fill_pattern_vertex {
    ($rows:tt) => {
        concat!(
            pattern_pos!(),
            round_corner!(),
            feature_rows!($rows),
            row_constants!(),
            r"

MLN_LOC(0) out vec2 v_pos_a;
MLN_LOC(1) out vec2 v_pos_b;

// The feature's color, pattern and opacity, where each varies by feature:
// the same at each of its vertices.
#ifdef ROW_COLOR
MLN_LOC(2) flat out highp vec4 v_color;
#endif
#ifdef ROW_PATTERN
MLN_LOC(3) flat out highp vec4 v_pattern_from;
MLN_LOC(4) flat out highp vec4 v_pattern_to;
#endif
#ifdef ROW_OPACITY
MLN_LOC(5) flat out lowp float v_opacity;
#endif

void main() {
",
            pattern_values!(),
            r"
    vec2 pattern_tl_a = pattern_from.xy;
    vec2 pattern_br_a = pattern_from.zw;
    vec2 pattern_tl_b = pattern_to.xy;
    vec2 pattern_br_b = pattern_to.zw;

    float tileZoomRatio = MLN_ELEM(drawableVector).tile_ratio;
    float fromScale = props.from_scale;
    float toScale = props.to_scale;

    vec2 display_size_a = (pattern_br_a - pattern_tl_a) / pixel_ratio_a;
    vec2 display_size_b = (pattern_br_b - pattern_tl_b) / pixel_ratio_b;
",
            rounded_pos!(),
            r"
    v_pos_a = get_pattern_pos(MLN_ELEM(drawableVector).pixel_coord_upper, MLN_ELEM(drawableVector).pixel_coord_lower, fromScale * display_size_a, tileZoomRatio, rounded_pos);
    v_pos_b = get_pattern_pos(MLN_ELEM(drawableVector).pixel_coord_upper, MLN_ELEM(drawableVector).pixel_coord_lower, toScale * display_size_b, tileZoomRatio, rounded_pos);

    gl_Position = projectTile(rounded_pos + translation, rounded_pos);
}
",
        )
    };
}

const FILL_PATTERN_FRAGMENT: &str = concat!(
    r"#ifdef GL_ES
precision highp float;
#endif

MLN_LOC(0) in vec2 v_pos_a;
MLN_LOC(1) in vec2 v_pos_b;

#ifdef ROW_COLOR
MLN_LOC(2) flat in highp vec4 v_color;
#endif
#ifdef ROW_PATTERN
MLN_LOC(3) flat in highp vec4 v_pattern_from;
MLN_LOC(4) flat in highp vec4 v_pattern_to;
#endif
#ifdef ROW_OPACITY
MLN_LOC(5) flat in lowp float v_opacity;
#endif

void main() {
",
    pattern_inputs!(),
    r"
    vec2 pattern_tl_a = pattern_from.xy;
    vec2 pattern_br_a = pattern_from.zw;
    vec2 pattern_tl_b = pattern_to.xy;
    vec2 pattern_br_b = pattern_to.zw;
    vec2 texsize = MLN_ELEM(tilePropsVector).texsize;

    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    vec4 color1 = vec4(0.0);
    if (props.fade < 1.0) {
        vec2 imagecoord = mod(v_pos_a, 1.0);
        highp vec2 pos = atlas_pos(pattern_tl_a / texsize, (pattern_br_a - pattern_tl_a) / texsize * imagecoord);
        color1 = texture(u_image, pos);
    }
    vec4 color2 = vec4(0.0);
    if (props.fade > 0.0) {
        vec2 imagecoord_b = mod(v_pos_b, 1.0);
        highp vec2 pos2 = atlas_pos(pattern_tl_b / texsize, (pattern_br_b - pattern_tl_b) / texsize * imagecoord_b);
        color2 = texture(u_image, pos2);
    }

    if (MLN_ELEM(tilePropsVector).sdf > 0.5) {
        highp float sdf_edge = (256.0 - 64.0) / 256.0;
        highp float sdf_gamma_a = max(fwidth(color1.a) * 0.5, 1.0 / 255.0 / 16.0);
        highp float sdf_gamma_b = max(fwidth(color2.a) * 0.5, 1.0 / 255.0 / 16.0);
        float sdf_alpha_a = smoothstep(sdf_edge - sdf_gamma_a, sdf_edge + sdf_gamma_a, color1.a);
        float sdf_alpha_b = smoothstep(sdf_edge - sdf_gamma_b, sdf_edge + sdf_gamma_b, color2.a);
        fragColor = mix(color * sdf_alpha_a, color * sdf_alpha_b, props.fade) * opacity;
    } else {
        fragColor = mix(color1, color2, props.fade) * opacity;
    }
}
",
);

pub(crate) const FILL_PATTERN: GlslSource =
    GlslSource { vertex: fill_pattern_vertex!(texture), fragment: FILL_PATTERN_FRAGMENT };

pub(crate) const FILL_PATTERN_ES: GlslEsSource = FILL_PATTERN.es(&FILL_PATTERN_DECLARATIONS);

pub(crate) const FILL_PATTERN_ROW_BUFFER: GlslSource =
    GlslSource { vertex: fill_pattern_vertex!(buffer), fragment: FILL_PATTERN_FRAGMENT };

/// The vertex stage of the outlines of a pattern drawn as lines, which
/// reads the rows as `$rows` does.
macro_rules! fill_outline_pattern_vertex {
    ($rows:tt) => {
        concat!(
            pattern_pos!(),
            round_corner!(),
            feature_rows!($rows),
            row_constants!(),
            r"

MLN_LOC(0) out vec2 v_pos_a;
MLN_LOC(1) out vec2 v_pos_b;
MLN_LOC(2) out vec2 v_pos;

// The feature's color, pattern and opacity, where each varies by feature:
// the same at each of its vertices.
#ifdef ROW_COLOR
MLN_LOC(3) flat out highp vec4 v_color;
#endif
#ifdef ROW_PATTERN
MLN_LOC(4) flat out highp vec4 v_pattern_from;
MLN_LOC(5) flat out highp vec4 v_pattern_to;
#endif
#ifdef ROW_OPACITY
MLN_LOC(6) flat out lowp float v_opacity;
#endif

void main() {
",
            pattern_values!(),
            r"
    vec2 pattern_tl_a = pattern_from.xy;
    vec2 pattern_br_a = pattern_from.zw;
    vec2 pattern_tl_b = pattern_to.xy;
    vec2 pattern_br_b = pattern_to.zw;

    float tileZoomRatio = MLN_ELEM(drawableVector).tile_ratio;
    float fromScale = props.from_scale;
    float toScale = props.to_scale;

    vec2 display_size_a = (pattern_br_a - pattern_tl_a) / pixel_ratio_a;
    vec2 display_size_b = (pattern_br_b - pattern_tl_b) / pixel_ratio_b;
",
            rounded_pos!(),
            r"
    gl_Position = projectTile(rounded_pos + translation, rounded_pos);

    v_pos_a = get_pattern_pos(MLN_ELEM(drawableVector).pixel_coord_upper, MLN_ELEM(drawableVector).pixel_coord_lower, fromScale * display_size_a, tileZoomRatio, rounded_pos);
    v_pos_b = get_pattern_pos(MLN_ELEM(drawableVector).pixel_coord_upper, MLN_ELEM(drawableVector).pixel_coord_lower, toScale * display_size_b, tileZoomRatio, rounded_pos);
#ifdef MLN_GL
    v_pos = (gl_Position.xy / gl_Position.w + 1.0) / 2.0 * paintParams.world_size;
#else
    // From the top left, as gl_FragCoord is.
    v_pos = (vec2(1.0, -1.0) * gl_Position.xy / gl_Position.w + 1.0) / 2.0 * paintParams.world_size;
#endif
}
",
        )
    };
}

const FILL_OUTLINE_PATTERN_FRAGMENT: &str = concat!(
    r"#ifdef GL_ES
precision highp float;
#endif

MLN_LOC(0) in vec2 v_pos_a;
MLN_LOC(1) in vec2 v_pos_b;
MLN_LOC(2) in vec2 v_pos;

#ifdef ROW_COLOR
MLN_LOC(3) flat in highp vec4 v_color;
#endif
#ifdef ROW_PATTERN
MLN_LOC(4) flat in highp vec4 v_pattern_from;
MLN_LOC(5) flat in highp vec4 v_pattern_to;
#endif
#ifdef ROW_OPACITY
MLN_LOC(6) flat in lowp float v_opacity;
#endif

void main() {
",
    pattern_inputs!(),
    r"
    vec2 pattern_tl_a = pattern_from.xy;
    vec2 pattern_br_a = pattern_from.zw;
    vec2 pattern_tl_b = pattern_to.xy;
    vec2 pattern_br_b = pattern_to.zw;
    vec2 texsize = MLN_ELEM(tilePropsVector).texsize;

    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    vec4 color1 = vec4(0.0);
    if (props.fade < 1.0) {
        vec2 imagecoord = mod(v_pos_a, 1.0);
        highp vec2 pos = atlas_pos(pattern_tl_a / texsize, (pattern_br_a - pattern_tl_a) / texsize * imagecoord);
        color1 = texture(u_image, pos);
    }
    vec4 color2 = vec4(0.0);
    if (props.fade > 0.0) {
        vec2 imagecoord_b = mod(v_pos_b, 1.0);
        highp vec2 pos2 = atlas_pos(pattern_tl_b / texsize, (pattern_br_b - pattern_tl_b) / texsize * imagecoord_b);
        color2 = texture(u_image, pos2);
    }

    float dist = length(v_pos - gl_FragCoord.xy);
    float alpha = 1.0 - smoothstep(0.0, 1.0, dist);

    if (MLN_ELEM(tilePropsVector).sdf > 0.5) {
        highp float sdf_edge = (256.0 - 64.0) / 256.0;
        highp float sdf_gamma_a = max(fwidth(color1.a) * 0.5, 1.0 / 255.0 / 16.0);
        highp float sdf_gamma_b = max(fwidth(color2.a) * 0.5, 1.0 / 255.0 / 16.0);
        float sdf_alpha_a = smoothstep(sdf_edge - sdf_gamma_a, sdf_edge + sdf_gamma_a, color1.a);
        float sdf_alpha_b = smoothstep(sdf_edge - sdf_gamma_b, sdf_edge + sdf_gamma_b, color2.a);
        fragColor = mix(color * sdf_alpha_a, color * sdf_alpha_b, props.fade) * alpha * opacity;
    } else {
        fragColor = mix(color1, color2, props.fade) * alpha * opacity;
    }
}
",
);

pub(crate) const FILL_OUTLINE_PATTERN: GlslSource =
    GlslSource { vertex: fill_outline_pattern_vertex!(texture), fragment: FILL_OUTLINE_PATTERN_FRAGMENT };

pub(crate) const FILL_OUTLINE_PATTERN_ES: GlslEsSource = FILL_OUTLINE_PATTERN.es(&FILL_PATTERN_DECLARATIONS);

pub(crate) const FILL_OUTLINE_PATTERN_ROW_BUFFER: GlslSource =
    GlslSource { vertex: fill_outline_pattern_vertex!(buffer), fragment: FILL_OUTLINE_PATTERN_FRAGMENT };

/// `outline_corner`, the corner of an instanced outline's quad, in OpenGL's
/// clip space.
macro_rules! outline_corner {
    () => {
        r"
// The width of the outline in pixels.
const float LINE_WIDTH = 2.0;

// A corner of the quad that draws the segment from `start` to `end`, of clip
// space, as a wide line covers it: LINE_WIDTH pixels across its minor axis
// (vertically when it runs more across the screen than up it), from one end
// to the other, with the attributes of its end as a wide line's fragments get
// them: `pos`, the end in pixels from the bottom left, and `t`, how far along
// the segment that is, from 0 at its start to 1 at its end.
vec4 outline_corner(highp vec4 start, highp vec4 end, vec2 corner, out highp vec2 pos, out highp float t) {
    pos = vec2(0.0);
    t = 0.0;
    // The part of the segment in front of the camera, which the GPU clips
    // further: its ends have to be on screen to widen it.
    highp float near_w = max(start.w, end.w) * 1e-4;
    if (start.w <= near_w && end.w <= near_w) {
        return vec4(0.0);
    }
    highp vec4 a = start;
    highp vec4 b = end;
    highp float ta = 0.0;
    highp float tb = 1.0;
    if (a.w < near_w) {
        ta = (a.w - near_w) / (a.w - b.w);
        a = mix(start, end, ta);
    }
    if (b.w < near_w) {
        tb = (start.w - near_w) / (start.w - b.w);
        b = mix(start, end, tb);
    }

    highp vec2 world = paintParams.world_size;
    highp vec2 sa = (a.xy / a.w + 1.0) / 2.0 * world;
    highp vec2 sb = (b.xy / b.w + 1.0) / 2.0 * world;
    highp vec2 d = sb - sa;
    if (d == vec2(0.0)) {
        return vec4(0.0);
    }
    highp vec2 across = abs(d.x) >= abs(d.y) ? vec2(0.0, 1.0) : vec2(1.0, 0.0);
    highp vec2 offset = across * (corner.y - 0.5) * LINE_WIDTH;

    bool at_end = corner.x != 0.0;
    highp vec4 clip = at_end ? b : a;
    pos = at_end ? sb : sa;
    t = at_end ? tb : ta;
    return clip + vec4(offset * 2.0 / world * clip.w, 0.0, 0.0);
}
"
    };
}

/// The vertex stage of the instanced fill outlines, which reads the rows as
/// `$rows` does.
macro_rules! fill_outline_instanced_vertex {
    ($rows:tt) => {
        concat!(
            outline_outputs!(),
            r"
MLN_LOC(2) out highp vec2 v_pos;
",
            outline_corner!(),
            round_corner!(),
            feature_rows!($rows),
            row_constants!(),
            r"
void main() {
",
            outline_paint!(),
            rounded_ends!(),
            r"
    highp vec2 pos;
    highp float t;
    gl_Position = outline_corner(projectTile(start + translation, start), projectTile(end + translation, end), vec2(a_pos), pos, t);

#ifdef MLN_GL
    v_pos = pos;
#else
    // From the top left, as gl_FragCoord is.
    v_pos = vec2(pos.x, paintParams.world_size.y - pos.y);
#endif
}
"
        )
    };
}

pub(crate) const FILL_OUTLINE_INSTANCED: GlslSource =
    GlslSource { vertex: fill_outline_instanced_vertex!(texture), fragment: FILL_OUTLINE_FRAGMENT };

pub(crate) const FILL_OUTLINE_INSTANCED_ES: GlslEsSource = FILL_OUTLINE_INSTANCED.es(&FILL_DECLARATIONS);

pub(crate) const FILL_OUTLINE_INSTANCED_ROW_BUFFER: GlslSource =
    GlslSource { vertex: fill_outline_instanced_vertex!(buffer), fragment: FILL_OUTLINE_FRAGMENT };

/// The vertex stage of the instanced fill outlines of a pattern, which
/// reads the rows as `$rows` does.
macro_rules! fill_outline_pattern_instanced_vertex {
    ($rows:tt) => {
        concat!(
            pattern_pos!(),
            r"

MLN_LOC(0) out vec2 v_pos_a;
MLN_LOC(1) out vec2 v_pos_b;
MLN_LOC(2) out vec2 v_pos;

// The feature's color, pattern and opacity, where each varies by feature:
// the same at each of its segments' vertices.
#ifdef ROW_COLOR
MLN_LOC(3) flat out highp vec4 v_color;
#endif
#ifdef ROW_PATTERN
MLN_LOC(4) flat out highp vec4 v_pattern_from;
MLN_LOC(5) flat out highp vec4 v_pattern_to;
#endif
#ifdef ROW_OPACITY
MLN_LOC(6) flat out lowp float v_opacity;
#endif
",
            outline_corner!(),
            round_corner!(),
            feature_rows!($rows),
            row_constants!(),
            r"
void main() {
",
            pattern_values!(),
            r"
    vec2 display_size_a = (pattern_from.zw - pattern_from.xy) / pixel_ratio_a;
    vec2 display_size_b = (pattern_to.zw - pattern_to.xy) / pixel_ratio_b;
",
            rounded_ends!(),
            r"
    highp vec2 pos;
    highp float t;
    gl_Position = outline_corner(projectTile(start + translation, start), projectTile(end + translation, end), vec2(a_pos), pos, t);

    vec2 position = mix(start, end, t);
    v_pos_a = get_pattern_pos(MLN_ELEM(drawableVector).pixel_coord_upper, MLN_ELEM(drawableVector).pixel_coord_lower, props.from_scale * display_size_a, MLN_ELEM(drawableVector).tile_ratio, position);
    v_pos_b = get_pattern_pos(MLN_ELEM(drawableVector).pixel_coord_upper, MLN_ELEM(drawableVector).pixel_coord_lower, props.to_scale * display_size_b, MLN_ELEM(drawableVector).tile_ratio, position);
#ifdef MLN_GL
    v_pos = pos;
#else
    // From the top left, as gl_FragCoord is.
    v_pos = vec2(pos.x, paintParams.world_size.y - pos.y);
#endif
}
"
        )
    };
}

pub(crate) const FILL_OUTLINE_PATTERN_INSTANCED: GlslSource =
    GlslSource { vertex: fill_outline_pattern_instanced_vertex!(texture), fragment: FILL_OUTLINE_PATTERN_FRAGMENT };

pub(crate) const FILL_OUTLINE_PATTERN_INSTANCED_ES: GlslEsSource =
    FILL_OUTLINE_PATTERN_INSTANCED.es(&FILL_PATTERN_DECLARATIONS);

pub(crate) const FILL_OUTLINE_PATTERN_INSTANCED_ROW_BUFFER: GlslSource =
    GlslSource { vertex: fill_outline_pattern_instanced_vertex!(buffer), fragment: FILL_OUTLINE_PATTERN_FRAGMENT };

/// The outlines of the instanced outlines as quads without vertex
/// inputs. A vertex reads its segment's ends, with its start's feature's
/// row, and the rows from storage buffers, by its index. (Vulkan and D3D12
/// only; GL ES vertex stages read no storage buffers.)
pub(crate) const FILL_OUTLINE_PULLED: GlslSource = GlslSource {
    vertex: concat!(
        outline_outputs!(),
        r"
MLN_LOC(2) out vec2 v_pos;

vec2 tile_position(const uint word) {
    return vec2(int(word << 16u) >> 16, int(word) >> 16);
}
",
        outline_corner!(),
        feature_rows!(buffer),
        row_constants!(),
        r"
#ifdef FEATURE_WORD
#define VERTEX_WORDS 2u
#else
#define VERTEX_WORDS 1u
#endif

void main() {
    // Four vertices a segment, in the order of the instanced quad's corners. The draw's
    // first segment is its instance index (`RenderStaticData::pulled_quads_segments`).
    const uint segment = uint(gl_InstanceIndex) + uint(gl_VertexIndex) / 4u;
    const uint quad_corner = uint(gl_VertexIndex) % 4u;

    // The fill's vertices, VERTEX_WORDS words each: x and y in the halves of
    // the first, and where the bucket's vertices have rows, the row of its
    // feature in the second; and the ends of the outline segments that start
    // at them, a word each.
    const vec2 start = tile_position(outlineVertices.words[VERTEX_WORDS * segment]);
    const vec2 end = tile_position(outlineEnds.words[segment]);
#ifdef FEATURE_ROWS
    // The segment's paint values are its start's feature's.
    const uint a_feature = outlineVertices.words[VERTEX_WORDS * segment + 1u];
#endif
",
        outline_paint!(),
        translation!(),
        r"
    const vec2 corner = vec2(float(quad_corner >> 1u), float(quad_corner & 1u));
    vec2 pos;
    float t;
    gl_Position = outline_corner(projectTile(start + translation, start), projectTile(end + translation, end), corner, pos, t);

    // From the top left, as gl_FragCoord is.
    v_pos = vec2(pos.x, paintParams.world_size.y - pos.y);
}
"
    ),
    fragment: FILL_OUTLINE_FRAGMENT,
};
