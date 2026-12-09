//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the fill extrusions'
//! programs. Each vertex stage reads its paint values from the layer's block
//! or its feature's row ([`mln_engine::draw::rows`]), and passes the fragment
//! stage, flat, the pattern's places in the atlas where they vary by feature.

use mln_engine::draw::rows::glsl::feature_rows;
use mln_gfx::shaders::source::{GlslEsDeclarations, GlslEsSource, GlslSource};

use crate::layers::pattern::glsl::pattern_pos;

/// The precisions of the fill extrusions' values: every one `highp`, and
/// the rows' texture, of `f32`s, sampled at `highp`.
const FILL_EXTRUSION_DECLARATIONS: GlslEsDeclarations =
    GlslEsDeclarations { members: &[], attributes: &[], highp_samplers: &["feature_rows"] };

/// The row's layout, which a draw bakes into its pipeline: how many quads a
/// row has, and where each property's values are in it (`ROW_<NAME>`), or
/// `NOT_IN_ROW` where the property takes the layer's value. The draw's key
/// sets those of its layout (`layer::row_layout_defines`). The pattern's
/// places, which pass to the fragment stage where they vary by feature, have
/// no default: the stages test whether the key defines them.
macro_rules! row_constants {
    () => {
        r"
#ifndef ROW_QUADS
#define ROW_QUADS 1u
#endif
#ifndef ROW_BASE
#define ROW_BASE 0xffffffffu
#endif
#ifndef ROW_HEIGHT
#define ROW_HEIGHT 0xffffffffu
#endif
#ifndef ROW_COLOR
#define ROW_COLOR 0xffffffffu
#endif
#ifndef ROW_OPACITY
#define ROW_OPACITY 0xffffffffu
#endif
#ifndef ROW_PATTERN_PIXEL_RATIO
#define ROW_PATTERN_PIXEL_RATIO 0xffffffffu
#endif
"
    };
}

/// The paint values a vertex stage starts from, of its feature's row or the
/// props: `row`, the vertex's row, `base`, `height`, `opacity` and
/// `translation`, the feature's own translation in tile units where the draw
/// reads it from the row (`ROW_TRANSLATE`), along the axes of the layer's
/// `fill-extrusion-translate-anchor` (the projection's `translate_matrix`),
/// and else none, which moves the extrusion but not its pattern. Ends
/// the stage of an extrusion at 0, which draws nothing, so that it hides
/// nothing behind it. The row of the vertex's feature is in a word of its
/// own, `a_feature`, where its bucket's vertices have one, and else in place
/// of its edge distance, which only the patterns read.
macro_rules! paint_values {
    () => {
        r"
#if defined(FEATURE_ROWS) && defined(FEATURE_WORD)
    Row row = load_row(a_feature, ROW_QUADS);
#elif defined(FEATURE_ROWS)
    Row row = load_row(uint(a_decimals_ed.y), ROW_QUADS);
#else
    highp uint row = 0u;
#endif
    highp float base = max(paint_float(props.base, row, ROW_BASE,
                                       MLN_ELEM(drawableVector).base_t), 0.0);
    highp float height = max(paint_float(props.height, row, ROW_HEIGHT,
                                         MLN_ELEM(drawableVector).height_t), 0.0);
#ifdef FEATURE_ROWS
    highp float opacity = clamp(paint_float(1.0, row, ROW_OPACITY,
                                            MLN_ELEM(drawableVector).opacity_t), 0.0, 1.0) * props.opacity;
    if (opacity <= 0.0) {
        gl_Position = vec4(0.0);
        return;
    }
#else
    highp float opacity = props.opacity;
#endif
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

/// `color`, the extrusion's color, of the row or the props, or in the
/// variants that color by elevation, its run of colors in the first two of
/// the color's words.
macro_rules! color {
    () => {
        r"
#if defined(ELEVATION_COLOR)
    highp vec4 color = paint_quad(props.color, row, ROW_COLOR);
#else
    highp vec4 color = paint_color(props.color, row, ROW_COLOR,
                                   MLN_ELEM(drawableVector).color_t);
#endif
"
    };
}

/// The pattern positions in the atlas and the images' pixel ratios, of the
/// row or the tile props, and the outputs of the positions that vary by
/// feature. A feature's pattern has one image, whose place both
/// the from and the to positions read, and a pixel ratio in the first of its
/// two words, which mixing at 0 reads alone.
macro_rules! patterns {
    () => {
        r"
#ifdef ROW_PATTERN_FROM
    highp vec4 pattern_from = row_quad(row, ROW_PATTERN_FROM);
    v_pattern_from = pattern_from;
#else
    highp vec4 pattern_from = MLN_ELEM(tilePropsVector).pattern_from;
#endif
#ifdef ROW_PATTERN_TO
    highp vec4 pattern_to = row_quad(row, ROW_PATTERN_TO);
    v_pattern_to = pattern_to;
#else
    highp vec4 pattern_to = MLN_ELEM(tilePropsVector).pattern_to;
#endif

    vec2 pattern_tl_a = pattern_from.xy;
    vec2 pattern_br_a = pattern_from.zw;
    vec2 pattern_tl_b = pattern_to.xy;
    vec2 pattern_br_b = pattern_to.zw;

    float pixel_ratio_a = paint_float(MLN_ELEM(tilePropsVector).pixel_ratio_from, row,
                                      ROW_PATTERN_PIXEL_RATIO, 0.0);
    float pixel_ratio_b = paint_float(MLN_ELEM(tilePropsVector).pixel_ratio_to, row,
                                      ROW_PATTERN_PIXEL_RATIO, 0.0);
"
    };
}

/// The pattern roofs' and walls' vertex outputs.
macro_rules! pattern_outputs {
    () => {
        r"
invariant gl_Position;

MLN_LOC(0) out vec4 v_lighting;
MLN_LOC(1) out vec2 v_pos_a;
MLN_LOC(2) out vec2 v_pos_b;

// The pattern's places in the atlas, where they vary by feature: the same
// at each of the extrusion's vertices.
#ifdef ROW_PATTERN_FROM
MLN_LOC(3) flat out highp vec4 v_pattern_from;
#endif
#ifdef ROW_PATTERN_TO
MLN_LOC(4) flat out highp vec4 v_pattern_to;
#endif
"
    };
}

/// `wall_normal`, the normal at a wall's end from its outline vertex's
/// `decimals_ed.x`: the one the walls there share, or else `own`, the
/// wall's own.
macro_rules! wall_normal {
    () => {
        r"
// The normal at the end of a fill extrusion wall from its outline vertex's
// packed decimals_ed.x: the one the walls there share, whose angle from -pi
// its bits 2 to 15 hold where bit 1 is set, or else `own`, the wall's.
vec2 wall_normal(highp uint bits, vec2 own) {
    if ((bits & 2u) == 0u) {
        return own;
    }
    highp float angle = float(bits >> 2u) * (6.283185307179586 / 16384.0) - 3.141592653589793;
    return vec2(cos(angle), sin(angle));
}
"
    };
}

/// `light_at`, the light on a surface at a point of the tile.
macro_rules! light_at {
    () => {
        r"
// The light on a surface at `pos` of the tile, in the frame of the map
// there, x east, y south and z up: on the flat map, the map's light; on the
// globe, the light in the unit sphere's frame turned into the frame of the
// sphere's surface at `pos`, blended in by the projection's transition.
vec3 light_at(vec2 pos) {
#ifdef PROJECTION_GLOBE
    vec3 up = MLN_PROJECTION.anchor.xyz + projectToSphere(pos + MLN_PROJECTION.translate, pos);
    vec3 east = normalize(vec3(up.z, 0.0, -up.x));
    vec3 south = cross(east, up);
    vec3 light = props.globe_light_position;
    vec3 turned = vec3(dot(light, east), dot(light, south), dot(light, up));
    return mix(props.light_position, turned, MLN_PROJECTION.projection_transition);
#else
    return props.light_position;
#endif
}
"
    };
}

/// The plain roofs' and walls' lighting, which both their stages read.
macro_rules! plain_shading {
    () => {
        r"
// The color of a surface of `color` in the directional light `light`
// (`light_of`), at `opacity`.
highp vec4 shade(highp vec4 color, highp vec2 light, highp float opacity) {
    // Relative luminance (how dark/bright is the surface color?)
    highp float luminance = color.r * 0.2126 + color.g * 0.7152 + color.b * 0.0722;

    highp vec4 vcolor = vec4(0.0, 0.0, 0.0, 1.0);

    // Add slight ambient lighting so no extrusions are totally black
    color += vec4(0.03, 0.03, 0.03, 1.0);

    // Adjust directional so that the range of values for highlight/shading is
    // narrower with lower light intensity and with lighter/brighter surface colors
    highp float minDirectional = 1.0 - props.light_intensity;
    highp float maxDirectional = max(1.0 - luminance + props.light_intensity, 1.0);
    highp float directional = mix(minDirectional, maxDirectional, light.x) * light.y;

    // Assign final color based on surface + ambient light color, diffuse light directional,
    // and light color with lower bounds adjusted to hue of light so that shading is tinted
    // with the complementary (opposite) color to the light color
    highp vec3 light_color = props.light_color;
    highp vec3 minLight = mix(vec3(0.0), vec3(0.3), 1.0 - light_color.rgb);
    vcolor += vec4(clamp(color.rgb * directional * light_color.rgb, minLight, vec3(1.0)), 0.0);
    return vcolor * opacity;
}
"
    };
}

/// The plain roofs' and walls' vertex outputs, their lighting, and
/// `set_plain_color`, which sets them. The variants that color by elevation
/// pass the fragment stage what it lights the color of its run at its
/// elevation with.
macro_rules! plain_vertex {
    () => {
        concat!(
            r"
invariant gl_Position;

MLN_LOC(0) out vec4 v_color;
#ifdef ELEVATION_COLOR
MLN_LOC(1) out highp float v_elevation;
MLN_LOC(2) flat out highp vec3 v_run;
MLN_LOC(3) out highp vec3 v_light;
#endif
",
            plain_shading!(),
            light_at!(),
            r"
// The directional light `light` (`light_at`) of a surface facing `normal`,
// at `t` (0 at the base, 1 at the top) of a wall: how much it faces the
// light, and the vertical gradient's factor.
vec2 light_of(vec3 normal, vec3 light, float t, float base, float height) {
    // Calculate cos(theta), where theta is the angle between surface normal and diffuse light ray
    float directionalFraction = clamp(dot(normal, light), 0.0, 1.0);

    // Add gradient along z axis of side surfaces
    float gradient = 1.0;
    if (normal.z == 0.0) {
        float fMin = mix(0.7, 0.98, 1.0 - props.light_intensity);
        float factor = clamp((t + base) * pow(height / 150.0, 0.5), fMin, 1.0);
        gradient = (1.0 - props.vertical_gradient) + (props.vertical_gradient * factor);
    }
    return vec2(directionalFraction, gradient);
}

// Sets the outputs of a surface of `color` in the light `light`,
// `elevation` meters above the ground, at `opacity`.
void set_plain_color(vec4 color, vec2 light, float opacity, float elevation, float color_t) {
#ifdef ELEVATION_COLOR
    v_color = vec4(0.0);
    v_elevation = elevation;
    v_run = vec3(color.xy, color_t);
    v_light = vec3(light, opacity);
#else
    v_color = shade(color, light, opacity);
#endif
}
"
        )
    };
}

/// The plain roofs' and walls' fragment stage. The variants that color by
/// elevation read the color at the fragment's height above the ground from
/// its extrusion's run of colors ([`super::elevation`]) and light it.
const PLAIN_FRAGMENT: &str = concat!(
    r"
MLN_LOC(0) in vec4 v_color;
#ifdef ELEVATION_COLOR
MLN_LOC(1) in highp float v_elevation;
MLN_LOC(2) flat in highp vec3 v_run;
MLN_LOC(3) in highp vec3 v_light;
",
    plain_shading!(),
    r"
// The texel `index` of the runs, whose rows follow on from each other.
highp vec4 elevation_texel(highp uint index) {
    highp uint width = uint(textureSize(u_elevation_colors, 0).x);
    return texelFetch(u_elevation_colors, ivec2(index % width, index / width), 0);
}

// The color `f` of the way from a step's color `here` to the next step's
// `next`: their blend, or one of them on either side of where `here`'s
// alpha says the color changes.
highp vec4 elevation_step(highp vec4 here, highp vec4 next, highp float f) {
    if (here.a < 1.0) {
        return f >= here.a * (255.0 / 254.0) ? next : here;
    }
    return mix(here, next, f);
}

// The color `elevation` meters up of the run that starts at the texel
// `run.x` and has `run.y` steps, a quarter of a meter apart, `run.z` of the
// way from the colors at its first zoom to those at its second.
highp vec4 elevation_color(highp float elevation, highp vec3 run) {
    highp float last = run.y - 1.0;
    highp float step = clamp(elevation * 4.0, 0.0, last);
    highp float below = floor(step);
    highp uint start = uint(run.x);
    highp uint i = start + 2u * uint(below);
    highp uint j = start + 2u * uint(min(below + 1.0, last));
    highp float f = step - below;
    highp vec4 at_min = elevation_step(elevation_texel(i), elevation_texel(j), f);
    highp vec4 at_max = elevation_step(elevation_texel(i + 1u), elevation_texel(j + 1u), f);
    return mix(at_min, at_max, run.z);
}
#endif

void main() {
#ifdef ELEVATION_COLOR
    fragColor = shade(elevation_color(v_elevation, v_run), v_light.xy, v_light.z);
#else
    fragColor = v_color;
#endif
}
"
);

/// The roofs' vertex stage, which reads the rows as `$rows` does.
macro_rules! roofs {
    ($rows:tt) => {
        concat!(
            feature_rows!($rows),
            row_constants!(),
            plain_vertex!(),
            r"
void main() {
",
            paint_values!(),
            color!(),
            r"
    vec3 normal = vec3(0.0, 0.0, 1.0);
    float t = 1.0;
    // Over terrain, the extrusion stands on the ground under its polygon's
    // centroid, its base 10 m lower where it is at the ground, so that it
    // meets a slope.
#ifdef TERRAIN
    float ele = a_ground_height;
    float z = t > 0.0 ? height + ele : base + ele - (base > 0.0 ? 0.0 : 10.0);
#else
    float ele = 0.0;
    float z = t > 0.0 ? height : base;
#endif
    gl_Position = projectTileFor3D(vec2(a_pos) + translation, z);

    set_plain_color(color, light_of(normal, light_at(vec2(a_pos) + translation), t, base, height), opacity, z - ele, MLN_ELEM(drawableVector).color_t);
}
"
        )
    };
}

pub(crate) const FILL_EXTRUSION: GlslSource = GlslSource { vertex: roofs!(texture), fragment: PLAIN_FRAGMENT };

pub(crate) const FILL_EXTRUSION_ES: GlslEsSource = FILL_EXTRUSION.es(&FILL_EXTRUSION_DECLARATIONS);

pub(crate) const FILL_EXTRUSION_ROW_BUFFER: GlslSource =
    GlslSource { vertex: roofs!(buffer), fragment: PLAIN_FRAGMENT };

/// The body of the fill extrusion walls' vertex stages, which reads its
/// wall's corner, outline vertices and feature's row from `a_pos`,
/// `a_outline_pos`, `a_decimals_ed`, `a_next_outline_pos`,
/// `a_next_decimals_ed` and `a_feature`.
macro_rules! fill_extrusion_wall_main {
    () => {
        concat!(
            r"

    vec2 instancePos = vec2(a_outline_pos);
    vec2 instanceDecimalsEd = vec2(a_decimals_ed);
    // An outline vertex that ends a ring draws no wall.
    bool isDiscarded = mod(instanceDecimalsEd.x, 2.0) > 0.0;
    if (isDiscarded) {
        gl_Position = vec4(0.0);
        v_color = vec4(0.0);
        return;
    }
",
            paint_values!(),
            color!(),
            r"
    vec2 nextInstancePos = vec2(a_next_outline_pos);
    vec2 p1 = instancePos;
    vec2 p2 = nextInstancePos;
    vec2 edgevector = normalize(p2 - p1);
    vec2 own = vec2(-edgevector.y, edgevector.x);

    vec2 pos_xy = vec2(a_pos);
    vec3 normal = vec3(pos_xy.x == 0.0 ? wall_normal(uint(a_decimals_ed.x), own) : wall_normal(uint(a_next_decimals_ed.x), own), 0.0);
    float t = pos_xy.y;
    // Over terrain, the extrusion stands on the ground under its polygon's
    // centroid, its base 10 m lower where it is at the ground, so that it
    // meets a slope.
#ifdef TERRAIN
    float ele = a_ground_height;
    float z = t > 0.0 ? height + ele : base + ele - (base > 0.0 ? 0.0 : 10.0);
#else
    float ele = 0.0;
    float z = t > 0.0 ? height : base;
#endif

    vec2 at = (pos_xy.x == 0.0 ? p1 : p2) + translation;
    gl_Position = projectTileFor3D(at, z);

    set_plain_color(color, light_of(normal, light_at(at), t, base, height), opacity, z - ele, MLN_ELEM(drawableVector).color_t);
"
        )
    };
}

/// The walls' vertex stage, instanced or with every input per vertex, which
/// reads the rows as `$rows` does.
macro_rules! walls {
    ($rows:tt) => {
        concat!(
            wall_normal!(),
            feature_rows!($rows),
            row_constants!(),
            plain_vertex!(),
            r"
void main() {
",
            fill_extrusion_wall_main!(),
            r"}
"
        )
    };
}

pub(crate) const FILL_EXTRUSION_INSTANCED: GlslSource =
    GlslSource { vertex: walls!(texture), fragment: PLAIN_FRAGMENT };

pub(crate) const FILL_EXTRUSION_INSTANCED_ES: GlslEsSource = FILL_EXTRUSION_INSTANCED.es(&FILL_EXTRUSION_DECLARATIONS);

pub(crate) const FILL_EXTRUSION_INSTANCED_ROW_BUFFER: GlslSource =
    GlslSource { vertex: walls!(buffer), fragment: PLAIN_FRAGMENT };

/// The walls of the instanced walls as quads without vertex
/// inputs. A vertex reads its wall's outline vertices, with their feature's
/// row, and the rows from storage buffers, by its index. (Vulkan and D3D12
/// only; GL ES vertex stages read no storage buffers.)
pub(crate) const FILL_EXTRUSION_PULLED: GlslSource = GlslSource {
    vertex: concat!(
        wall_normal!(),
        feature_rows!(buffer),
        row_constants!(),
        plain_vertex!(),
        r"
#ifdef FEATURE_WORD
#define VERTEX_WORDS 3u
#else
#define VERTEX_WORDS 2u
#endif

void main() {
    // Four vertices a wall, in the order of the static quad's corners. The draw's
    // first wall is its instance index (`RenderStaticData::pulled_quads_segments`).
    const uint wall = uint(gl_InstanceIndex) + uint(gl_VertexIndex) / 4u;
    const uint corner = uint(gl_VertexIndex) % 4u;
    // The bucket's vertices, VERTEX_WORDS words each: the position's x and y
    // in the halves of the first, decimals_ed's in those of the second, and
    // where the bucket's vertices have words of their rows, the row of its
    // feature in the third.
    const uint vertex = VERTEX_WORDS * wall;
    const uint pos = wallVertices.words[vertex];
    const uint decimals_ed = wallVertices.words[vertex + 1u];
    const uint next_pos = wallVertices.words[vertex + VERTEX_WORDS];
    const uint next_decimals_ed = wallVertices.words[vertex + VERTEX_WORDS + 1u];

    // What the instanced walls read as vertex inputs.
    const ivec2 a_pos = ivec2(corner < 2u ? 1 : 0, int(corner & 1u));
    const ivec2 a_outline_pos = ivec2(int(pos << 16u) >> 16, int(pos) >> 16);
    const uvec2 a_decimals_ed = uvec2(decimals_ed & 0xffffu, decimals_ed >> 16u);
    const ivec2 a_next_outline_pos = ivec2(int(next_pos << 16u) >> 16, int(next_pos) >> 16);
    const uvec2 a_next_decimals_ed = uvec2(next_decimals_ed & 0xffffu, next_decimals_ed >> 16u);
#ifdef FEATURE_WORD
    // The wall's paint values are its outline vertex's feature's.
    const uint a_feature = wallVertices.words[vertex + 2u];
#endif
#ifdef TERRAIN
    // The height of the ground under the wall's polygon's centroid.
    const float a_ground_height = wallHeights.words[wall];
#endif
",
        fill_extrusion_wall_main!(),
        r"}
"
    ),
    fragment: PLAIN_FRAGMENT,
};

/// The patterned roofs' and walls' fragment stage.
const PATTERN_FRAGMENT: &str = r"#ifdef GL_ES
precision highp float;
#endif

MLN_LOC(0) in vec4 v_lighting;
MLN_LOC(1) in vec2 v_pos_a;
MLN_LOC(2) in vec2 v_pos_b;

#ifdef ROW_PATTERN_FROM
MLN_LOC(3) flat in highp vec4 v_pattern_from;
#endif
#ifdef ROW_PATTERN_TO
MLN_LOC(4) flat in highp vec4 v_pattern_to;
#endif

void main() {
#ifdef ROW_PATTERN_FROM
    highp vec4 pattern_from = v_pattern_from;
#else
    highp vec4 pattern_from = MLN_ELEM(tilePropsVector).pattern_from;
#endif
#ifdef ROW_PATTERN_TO
    highp vec4 pattern_to = v_pattern_to;
#else
    highp vec4 pattern_to = MLN_ELEM(tilePropsVector).pattern_to;
#endif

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

    fragColor = mix(color1, color2, props.fade) * v_lighting;
}
";

/// The pattern roofs' vertex stage, which reads the rows as `$rows` does.
macro_rules! pattern_roofs {
    ($rows:tt) => {
        concat!(
            pattern_pos!(),
            feature_rows!($rows),
            row_constants!(),
            pattern_outputs!(),
            light_at!(),
            r"
void main() {
",
            paint_values!(),
            r"
    vec3 normal = vec3(0.0, 0.0, 1.0);
    float t = 1.0;
    // Over terrain, the extrusion stands on the ground under its polygon's
    // centroid, its base 10 m lower where it is at the ground, so that it
    // meets a slope.
#ifdef TERRAIN
    float ele = a_ground_height;
    float z = t > 0.0 ? height + ele : base + ele - (base > 0.0 ? 0.0 : 10.0);
#else
    float z = t > 0.0 ? height : base;
#endif
    gl_Position = projectTileFor3D(vec2(a_pos) + translation, z);
",
            patterns!(),
            r"
    float tileZoomRatio = MLN_ELEM(drawableVector).tile_ratio;
    float fromScale = props.from_scale;
    float toScale = props.to_scale;

    vec2 display_size_a = (pattern_br_a - pattern_tl_a) / pixel_ratio_a;
    vec2 display_size_b = (pattern_br_b - pattern_tl_b) / pixel_ratio_b;

    vec2 pos = vec2(a_pos); // extrusion top

    vec4 lighting = vec4(0.0, 0.0, 0.0, 1.0);
    float directional = clamp(dot(normal, light_at(pos + translation)), 0.0, 1.0);
    directional = mix((1.0 - props.light_intensity), max((0.5 + props.light_intensity), 1.0), directional);

    if (normal.z == 0.0) {
        float fMin = mix(0.7, 0.98, 1.0 - props.light_intensity);
        float factor = clamp((t + base) * pow(height / 150.0, 0.5), fMin, 1.0);
        directional *= (1.0 - props.vertical_gradient) + (props.vertical_gradient * factor);
    }

    lighting.rgb += clamp(directional * props.light_color, mix(vec3(0.0), vec3(0.3), 1.0 - props.light_color), vec3(1.0));
    lighting *= opacity;

    v_lighting = lighting;
    v_pos_a = get_pattern_pos(MLN_ELEM(drawableVector).pixel_coord_upper, MLN_ELEM(drawableVector).pixel_coord_lower, fromScale * display_size_a, tileZoomRatio, pos);
    v_pos_b = get_pattern_pos(MLN_ELEM(drawableVector).pixel_coord_upper, MLN_ELEM(drawableVector).pixel_coord_lower, toScale * display_size_b, tileZoomRatio, pos);
}
"
        )
    };
}

pub(crate) const FILL_EXTRUSION_PATTERN: GlslSource =
    GlslSource { vertex: pattern_roofs!(texture), fragment: PATTERN_FRAGMENT };

pub(crate) const FILL_EXTRUSION_PATTERN_ES: GlslEsSource = FILL_EXTRUSION_PATTERN.es(&FILL_EXTRUSION_DECLARATIONS);

pub(crate) const FILL_EXTRUSION_PATTERN_ROW_BUFFER: GlslSource =
    GlslSource { vertex: pattern_roofs!(buffer), fragment: PATTERN_FRAGMENT };

/// The pattern walls' vertex stage, instanced or with every input per
/// vertex, which reads the rows as `$rows` does.
macro_rules! pattern_walls {
    ($rows:tt) => {
        concat!(
            pattern_pos!(),
            wall_normal!(),
            feature_rows!($rows),
            row_constants!(),
            pattern_outputs!(),
            light_at!(),
            r"
void main() {
    vec2 instancePos = vec2(a_outline_pos);
    vec2 instanceDecimalsEd = vec2(a_decimals_ed);
    // An outline vertex that ends a ring draws no wall.
    bool isDiscarded = mod(instanceDecimalsEd.x, 2.0) > 0.0;
    if (isDiscarded) {
        gl_Position = vec4(0.0);
        return;
    }
",
            paint_values!(),
            r"
    vec2 nextInstancePos = vec2(a_next_outline_pos);
    vec2 nextInstanceDecimalsEd = vec2(a_next_decimals_ed);

    vec2 p1 = instancePos;
    vec2 p2 = nextInstancePos;
    vec2 edgevector = normalize(p2 - p1);
    vec2 own = vec2(-edgevector.y, edgevector.x);

    vec2 pos_xy = vec2(a_pos);
    vec3 normal = vec3(pos_xy.x == 0.0 ? wall_normal(uint(a_decimals_ed.x), own) : wall_normal(uint(a_next_decimals_ed.x), own), 0.0);
    float edgedistance = pos_xy.x == 0.0 ? nextInstanceDecimalsEd.y : instanceDecimalsEd.y;
    float t = pos_xy.y;
    // Over terrain, the extrusion stands on the ground under its polygon's
    // centroid, its base 10 m lower where it is at the ground, so that it
    // meets a slope.
#ifdef TERRAIN
    float ele = a_ground_height;
    float z = t > 0.0 ? height + ele : base + ele - (base > 0.0 ? 0.0 : 10.0);
#else
    float z = t > 0.0 ? height : base;
#endif

    vec2 at = (pos_xy.x == 0.0 ? p1 : p2) + translation;
    gl_Position = projectTileFor3D(at, z);
",
            patterns!(),
            r"
    float tileZoomRatio = MLN_ELEM(drawableVector).tile_ratio;
    float fromScale = props.from_scale;
    float toScale = props.to_scale;

    vec2 display_size_a = (pattern_br_a - pattern_tl_a) / pixel_ratio_a;
    vec2 display_size_b = (pattern_br_b - pattern_tl_b) / pixel_ratio_b;

    vec2 pos = vec2(edgedistance, z * MLN_ELEM(drawableVector).height_factor); // extrusion side

    vec4 lighting = vec4(0.0, 0.0, 0.0, 1.0);
    float directional = clamp(dot(normal, light_at(at)), 0.0, 1.0);
    directional = mix((1.0 - props.light_intensity), max((0.5 + props.light_intensity), 1.0), directional);

    if (normal.z == 0.0) {
        float fMin = mix(0.7, 0.98, 1.0 - props.light_intensity);
        float factor = clamp((t + base) * pow(height / 150.0, 0.5), fMin, 1.0);
        directional *= (1.0 - props.vertical_gradient) + (props.vertical_gradient * factor);
    }

    lighting.rgb += clamp(directional * props.light_color, mix(vec3(0.0), vec3(0.3), 1.0 - props.light_color), vec3(1.0));
    lighting *= opacity;

    v_lighting = lighting;
    v_pos_a = get_pattern_pos(MLN_ELEM(drawableVector).pixel_coord_upper, MLN_ELEM(drawableVector).pixel_coord_lower, fromScale * display_size_a, tileZoomRatio, pos);
    v_pos_b = get_pattern_pos(MLN_ELEM(drawableVector).pixel_coord_upper, MLN_ELEM(drawableVector).pixel_coord_lower, toScale * display_size_b, tileZoomRatio, pos);
}
"
        )
    };
}

pub(crate) const FILL_EXTRUSION_PATTERN_INSTANCED: GlslSource =
    GlslSource { vertex: pattern_walls!(texture), fragment: PATTERN_FRAGMENT };

pub(crate) const FILL_EXTRUSION_PATTERN_INSTANCED_ES: GlslEsSource =
    FILL_EXTRUSION_PATTERN_INSTANCED.es(&FILL_EXTRUSION_DECLARATIONS);

pub(crate) const FILL_EXTRUSION_PATTERN_INSTANCED_ROW_BUFFER: GlslSource =
    GlslSource { vertex: pattern_walls!(buffer), fragment: PATTERN_FRAGMENT };
