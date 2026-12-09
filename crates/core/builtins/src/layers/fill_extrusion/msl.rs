//! The MSL of the fill extrusions' programs. Each vertex stage reads its
//! paint values from the layer's block or its feature's row
//! ([`mln_engine::draw::rows`]), and passes the fragment stage, flat, the
//! pattern's places in the atlas where they vary by feature.

use mln_engine::draw::rows::msl::feature_rows;
use mln_gfx::shaders::source::MslSource;

use crate::layers::pattern::msl::pattern_pos;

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

/// `wall_normal`, the normal at a wall's end from its outline vertex's
/// `decimals_ed.x`: the one the walls there share, or else `own`, the
/// wall's own.
macro_rules! wall_normal {
    () => {
        r"
// The normal at the end of a fill extrusion wall from its outline vertex's
// packed decimals_ed.x: the one the walls there share, whose angle from -pi
// its bits 2 to 15 hold where bit 1 is set, or else `own`, the wall's.
float2 wall_normal(const uint bits, const float2 own) {
    if ((bits & 2u) == 0u) {
        return own;
    }
    const float angle = float(bits >> 2) * (2.0 * M_PI_F / 16384.0) - M_PI_F;
    return float2(metal::cos(angle), metal::sin(angle));
}
"
    };
}

/// The paint values a vertex stage starts from, of its feature's row,
/// `rows`, or the props: `row`, the vertex's row, `base`, `height` and
/// `opacity`. The row of the vertex's feature is in a word of its own,
/// `feature`, where its bucket's vertices have one, and else in place of
/// its edge distance, which only the patterns read.
macro_rules! paint_values {
    () => {
        r"
#if defined(FEATURE_ROWS) && defined(FEATURE_WORD)
    const Row row = load_row(rows, vertx.feature, ROW_QUADS);
#elif defined(FEATURE_ROWS)
    const Row row = load_row(rows, vertx.decimals_ed.y, ROW_QUADS);
#else
    const uint row = 0;
#endif
    const auto base   = max(paint_float(rows, props.base, row, ROW_BASE, drawable.base_t), 0.0);
    const auto height = max(paint_float(rows, props.height, row, ROW_HEIGHT, drawable.height_t), 0.0);
#if defined(FEATURE_ROWS)
    const float opacity = clamp(paint_float(rows, 1.0, row, ROW_OPACITY, drawable.opacity_t), 0.0, 1.0) * props.opacity;
#else
    const float opacity = props.opacity;
#endif
"
    };
}

/// `translation`, the feature's own translation in tile units where the
/// draw reads it from the row (`ROW_TRANSLATE`), along the axes of the
/// layer's `fill-extrusion-translate-anchor` (the translate matrix of the
/// projection `$projection`), and else none, which moves the extrusion but
/// not its pattern. It follows [`paint_values`].
macro_rules! translation {
    ($projection:literal) => {
        concat!(
            r"
#if defined(ROW_TRANSLATE)
    // The feature's own translation, in pixels, to tile units.
    const float4 translate = row_quad(rows, row, ROW_TRANSLATE);
    const float4 translate_matrix = ",
            $projection,
            r".translate_matrix;
    const float2 translation = float2x2(translate_matrix.xy, translate_matrix.zw) *
                               mix(translate.xy, translate.zw, drawable.translate_t);
#else
    const float2 translation = float2(0.0);
#endif
"
        )
    };
}

/// `color`, the extrusion's color, of the row or the props, or in the
/// variants that color by elevation, its run of colors in the first two of
/// the color's words.
macro_rules! color {
    () => {
        r"
#if defined(ELEVATION_COLOR)
    const float4 color = paint_quad(rows, props.color, row, ROW_COLOR);
#else
    const float4 color = paint_color(rows, props.color, row, ROW_COLOR, drawable.color_t);
#endif
"
    };
}

/// The pattern positions in the atlas and the images' pixel ratios, of the
/// row or the tile props. A feature's pattern has one image, whose place
/// both the from and the to positions read, and a pixel ratio in the first
/// of its two words, which mixing at 0 reads alone.
macro_rules! patterns {
    () => {
        r"
#if defined(ROW_PATTERN_FROM)
    const float4 pattern_from = row_quad(rows, row, ROW_PATTERN_FROM);
#else
    const float4 pattern_from = tileProps.pattern_from;
#endif
#if defined(ROW_PATTERN_TO)
    const float4 pattern_to = row_quad(rows, row, ROW_PATTERN_TO);
#else
    const float4 pattern_to = tileProps.pattern_to;
#endif
    const float pixel_ratio_a = paint_float(rows, tileProps.pixel_ratio_from, row, ROW_PATTERN_PIXEL_RATIO, 0.0);
    const float pixel_ratio_b = paint_float(rows, tileProps.pixel_ratio_to, row, ROW_PATTERN_PIXEL_RATIO, 0.0);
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
float3 light_at(const float2 pos, device const ProjectionUBO& projection, device const FillExtrusionPropsUBO& props) {
#if defined(PROJECTION_GLOBE)
    const float3 up = projection.anchor.xyz + projectToSphere(pos + projection.translate, pos, projection);
    const float3 east = normalize(float3(up.z, 0.0, -up.x));
    const float3 south = cross(east, up);
    const float3 light = float3(props.globe_light_position);
    const float3 turned = float3(dot(light, east), dot(light, south), dot(light, up));
    return mix(float3(props.light_position), turned, projection.projection_transition);
#else
    return float3(props.light_position);
#endif
}
"
    };
}

/// The plain roofs' and walls' lighting, their fragment stage and
/// `plain_stage`, which sets a vertex's stage. The variants that color by
/// elevation read the color at the fragment's height above the ground from
/// its extrusion's run of colors ([`super::elevation`]) and light it.
macro_rules! plain_stage {
    () => {
        concat!(
            light_at!(),
            r"
// The directional light `light` (`light_at`) of a surface facing `normal`,
// at `t` (0 at the base, 1 at the top) of a wall: how much it faces the
// light, and the vertical gradient's factor.
float2 light_of(const float3 normal, const float3 light, const float t, const float base, const float height,
                device const FillExtrusionPropsUBO& props) {
    // Calculate cos(theta), where theta is the angle between surface normal and diffuse light ray
    const float directionalFraction = clamp(dot(normal, light), 0.0, 1.0);

    // Add gradient along z axis of side surfaces
    float gradient = 1.0;
    if (normal.z == 0.0) {
        const float fMin = mix(0.7, 0.98, 1.0 - props.light_intensity);
        const float factor = clamp((t + base) * pow(height / 150.0, 0.5), fMin, 1.0);
        gradient = (1.0 - props.vertical_gradient) + (props.vertical_gradient * factor);
    }
    return float2(directionalFraction, gradient);
}

// The color of a surface of `color` in the directional light `light`
// (`light_of`), at `opacity`.
float4 shade(float4 color, const float2 light, const float opacity, device const FillExtrusionPropsUBO& props) {
    // Relative luminance (how dark/bright is the surface color?)
    const float luminance = color.r * 0.2126 + color.g * 0.7152 + color.b * 0.0722;

    float4 vcolor = float4(0.0, 0.0, 0.0, 1.0);

    // Add slight ambient lighting so no extrusions are totally black
    color += min(float4(0.03, 0.03, 0.03, 1.0), float4(1.0));

    // Adjust directional so that the range of values for highlight/shading is
    // narrower with lower light intensity and with lighter/brighter surface colors
    const float minDirectional = 1.0 - props.light_intensity;
    const float maxDirectional = max(1.0 - luminance + props.light_intensity, 1.0);
    const float directional = mix(minDirectional, maxDirectional, light.x) * light.y;

    // Assign final color based on surface + ambient light color, diffuse light directional,
    // and light color with lower bounds adjusted to hue of light so that shading is tinted
    // with the complementary (opposite) color to the light color
    const float3 light_color = float3(props.light_color);
    const float3 minLight = mix(0.0, 0.3, 1.0 - light_color.rgb);
    vcolor += float4(clamp(color.rgb * directional * light_color.rgb, minLight, 1.0), 0.0);
    return vcolor * opacity;
}

struct FragmentStage {
    float4 position [[position, invariant]];
    half4 color;
#if defined(ELEVATION_COLOR)
    float elevation;
    float3 run [[flat]];
    float3 light;
#endif
};

struct FragmentOutput {
    half4 color [[color(0)]];
    //float depth [[depth(less)]]; // Write depth value if it's less than what's already there
};

// The stage of a vertex at `position` of a surface of `color` in the light
// `light`, `elevation` meters above the ground, at `opacity`: lit, or in
// the variants that color by elevation, what the fragment stage lights the
// color of its run at its elevation with.
FragmentStage plain_stage(const float4 position, const float4 color, const float2 light, const float opacity,
                          const float elevation, const float color_t, device const FillExtrusionPropsUBO& props) {
    FragmentStage out;
    out.position = position;
#if defined(ELEVATION_COLOR)
    out.color = half4(0.0);
    out.elevation = elevation;
    out.run = float3(color.xy, color_t);
    out.light = float3(light, opacity);
#else
    out.color = half4(shade(color, light, opacity, props));
#endif
    return out;
}

#if defined(ELEVATION_COLOR)
// The texel `index` of the runs of colors by elevation, whose rows follow on
// from each other.
float4 elevation_texel(texture2d<float, access::read> colors, const uint index) {
    const uint width = colors.get_width();
    return colors.read(uint2(index % width, index / width));
}

// The color `f` of the way from a step's color `here` to the next step's
// `next`: their blend, or one of them on either side of where `here`'s
// alpha says the color changes.
float4 elevation_step(const float4 here, const float4 next, const float f) {
    if (here.a < 1.0) {
        return f >= here.a * (255.0 / 254.0) ? next : here;
    }
    return mix(here, next, f);
}

// The color `elevation` meters up of the run that starts at the texel
// `run.x` and has `run.y` steps, a quarter of a meter apart, `run.z` of the
// way from the colors at its first zoom to those at its second.
float4 elevation_color(texture2d<float, access::read> colors, const float elevation, const float3 run) {
    const float last = run.y - 1.0;
    const float step = clamp(elevation * 4.0, 0.0, last);
    const float below = floor(step);
    const uint start = uint(run.x);
    const uint i = start + 2u * uint(below);
    const uint j = start + 2u * uint(min(below + 1.0, last));
    const float f = step - below;
    const float4 at_min = elevation_step(elevation_texel(colors, i), elevation_texel(colors, j), f);
    const float4 at_max = elevation_step(elevation_texel(colors, i + 1u), elevation_texel(colors, j + 1u), f);
    return mix(at_min, at_max, run.z);
}
#endif

fragment FragmentOutput fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {
#if defined(ELEVATION_COLOR)
    return { half4(shade(elevation_color(elevation_colors, in.elevation, in.run), in.light.xy, in.light.z, props)) };
#else
    return { in.color/*, in.position.z*/ };
#endif
}
"
        )
    };
}

// The walls' shared text, and `wall`, the vertex of a wall, which reads
// the instanced walls' attributes as the fields of `vertx`.
macro_rules! extrusion_wall {
    () => {
        concat!(
            r"
",
            plain_stage!(),
            r"

template <typename Vertex>
FragmentStage wall(thread const Vertex& vertx,
                   device const FillExtrusionDrawableUBO& drawable,
                   device const ProjectionUBO& projection,
                   device const FillExtrusionPropsUBO& props,
                   FEATURE_ROWS_PARAM) {

    bool isDiscarded = glMod(float(vertx.decimals_ed.x), 2.0) > 0.0;
    if (isDiscarded) {
        return {
            .position = float4(0.0),
            .color    = half4(0.0),
        };
    }
",
            paint_values!(),
            translation!("projection"),
            r"
    const float2 p1 = float2(vertx.outline_pos);
    const float2 p2 = float2(vertx.next_outline_pos);
    const float2 edgevector = normalize(p2 - p1);
    const float2 own = float2(-edgevector.y, edgevector.x);

    const float3 normal = float3(vertx.pos.x == 0 ? wall_normal(vertx.decimals_ed.x, own) : wall_normal(vertx.next_decimals_ed.x, own), 0.0);
    const float t = float(vertx.pos.y);
    // Over terrain, the extrusion stands on the ground under its polygon's
    // centroid, its base 10 m lower where it is at the ground, so that it
    // meets a slope.
#if defined(TERRAIN)
    const float ele = vertx.ground_height;
    const float z = (t != 0.0) ? height + ele : base + ele - (base > 0.0 ? 0.0 : 10.0);
#else
    const float ele = 0.0;
    const float z = (t != 0.0) ? height : base;
#endif

    // An extrusion at 0 draws nothing, so it hides nothing behind it.
    const float2 at = (vertx.pos.x == 0.0 ? p1 : p2) + translation;
    const float4 position = opacity > 0.0 ? projectTileFor3D(at, z, projection) : float4(0.0);
",
            color!(),
            r"
    const float3 light = light_at(at, projection, props);
    return plain_stage(position, color, light_of(normal, light, t, base, height, props), opacity, z - ele, drawable.color_t, props);
}
"
        )
    };
}

/// The instanced walls, which read the rows as `$rows` does. An instance
/// is an outline vertex, and the vertex after it.
macro_rules! walls {
    ($rows:tt) => {
        MslSource {
            vertex_main_function: r"vertexMain",
            fragment_main_function: r"fragmentMain",
            source: concat!(
                wall_normal!(),
                feature_rows!($rows),
                row_constants!(),
                extrusion_wall!(),
                r"
FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {
    return wall(vertx, drawableVector[uboIndex], projectionVector[uboIndex], props, FEATURE_ROWS_ARG);
}

"
            ),
            fast_math: true,
        }
    };
}

pub(crate) const FILL_EXTRUSION_INSTANCED: MslSource = walls!(texture);

pub(crate) const FILL_EXTRUSION_INSTANCED_ROW_BUFFER: MslSource = walls!(buffer);

// The pulled walls read the bucket's vertices by vertex index, four
// vertices a wall, and the rows, as storage buffers
// (`FILL_EXTRUSION_PULLED`'s `wallVertices` and on).
pub(crate) const FILL_EXTRUSION_PULLED: MslSource = MslSource {
    vertex_main_function: r"vertexMain",
    fragment_main_function: r"fragmentMain",
    source: concat!(
        wall_normal!(),
        feature_rows!(buffer),
        row_constants!(),
        r"

// A vertex of the bucket, which the walls read by index, with the row of
// its feature where it has a word of its own.
struct BucketVertex {
    short2 pos;
    ushort2 decimals_ed;
#if defined(FEATURE_WORD)
    uint feature;
#endif
};

// What the instanced walls read as attributes.
struct WallVertex {
    short2 pos;
    short2 outline_pos;
    ushort2 decimals_ed;
    short2 next_outline_pos;
    ushort2 next_decimals_ed;
#if defined(FEATURE_WORD)
    uint feature;
#endif
#if defined(TERRAIN)
    float ground_height;
#endif
};
",
        extrusion_wall!(),
        r"
FragmentStage vertex vertexMain(uint vertex_id [[vertex_id]], uint instance_id [[instance_id]] MLN_VERTEX_BINDINGS) {
    device const FillExtrusionDrawableUBO& drawable = drawableVector[uboIndex];

    // Four vertices a wall, in the order of the static quad's corners. The draw's
    // first wall is its instance index (`RenderStaticData::pulled_quads_segments`).
    const uint wall_index = instance_id + vertex_id / 4;
    const uint corner = vertex_id % 4;
    device const BucketVertex* bucket = (device const BucketVertex*)wallVertices;
    const BucketVertex outline = bucket[wall_index];
    const BucketVertex next = bucket[wall_index + 1];

    WallVertex vertx;
    vertx.pos = short2(corner < 2 ? 1 : 0, corner & 1);
    vertx.outline_pos = outline.pos;
    vertx.decimals_ed = outline.decimals_ed;
    vertx.next_outline_pos = next.pos;
    vertx.next_decimals_ed = next.decimals_ed;
#if defined(FEATURE_WORD)
    // The wall's paint values are its outline vertex's feature's.
    vertx.feature = outline.feature;
#endif
#if defined(TERRAIN)
    vertx.ground_height = wallHeights[wall_index];
#endif

    return wall(vertx, drawable, projectionVector[uboIndex], props, FEATURE_ROWS_ARG);
}
"
    ),
    fast_math: true,
};

/// The pattern roofs' and walls' stages, their lighting and their fragment
/// stage.
macro_rules! pattern_stage {
    () => {
        r"
struct FragmentStage {
    float4 position [[position, invariant]];
    float4 lighting;
    float2 pos_a;
    float2 pos_b;
    // The pattern's places in the atlas, where they vary by feature: the
    // same at each of the extrusion's vertices.
#if defined(ROW_PATTERN_FROM)
    float4 pattern_from [[flat]];
#endif
#if defined(ROW_PATTERN_TO)
    float4 pattern_to [[flat]];
#endif
};

struct FragmentOutput {
    half4 color [[color(0)]];
    //float depth [[depth(less)]]; // Write depth value if it's less than what's already there
};

// The lighting of a surface facing `normal` in the light `light`
// (`light_at`), at `t` (0 at the base, 1 at the top) of a wall, at
// `opacity`.
float4 pattern_lighting(const float3 normal, const float3 light, const float t, const float base, const float height,
                        const float opacity, device const FillExtrusionPropsUBO& props) {
    float4 lighting = float4(0.0, 0.0, 0.0, 1.0);
    float directional = clamp(dot(normal, light), 0.0, 1.0);
    directional = mix((1.0 - props.light_intensity), max((0.5 + props.light_intensity), 1.0), directional);

    if (normal.z == 0.0) {
        // This avoids another branching statement, but multiplies by a constant of 0.84 if no vertical gradient,
        // and otherwise calculates the gradient based on base + height
        // TODO: If we're optimizing to the level of avoiding branches, we should pre-compute
        //       the square root when height is a uniform.
        const float fMin = mix(0.7, 0.98, 1.0 - props.light_intensity);
        const float factor = clamp((t + base) * pow(height / 150.0, 0.5), fMin, 1.0);
        directional *= (1.0 - props.vertical_gradient) + (props.vertical_gradient * factor);
    }

    lighting.rgb += clamp(directional * float3(props.light_color), mix(float3(0.0), float3(0.3), 1.0 - float3(props.light_color)), float3(1.0));
    return lighting * opacity;
}

// The stage of a vertex at `position`, lit by `lighting`, at the point `pos`
// of the pattern's plane, whose patterns are at `pattern_from` and
// `pattern_to` in the atlas, of images of the pixel ratios `pixel_ratio_a`
// and `pixel_ratio_b`.
FragmentStage pattern_stage(const float4 position, const float4 lighting, const float2 pos,
                            const float4 pattern_from, const float4 pattern_to,
                            const float pixel_ratio_a, const float pixel_ratio_b,
                            device const FillExtrusionDrawableUBO& drawable,
                            device const FillExtrusionPropsUBO& props) {
    const float2 display_size_a = (pattern_from.zw - pattern_from.xy) / pixel_ratio_a;
    const float2 display_size_b = (pattern_to.zw - pattern_to.xy) / pixel_ratio_b;
    return {
        .position       = position,
        .lighting       = lighting,
        .pos_a          = get_pattern_pos(drawable.pixel_coord_upper, drawable.pixel_coord_lower, props.from_scale * display_size_a, drawable.tile_ratio, pos),
        .pos_b          = get_pattern_pos(drawable.pixel_coord_upper, drawable.pixel_coord_lower, props.to_scale * display_size_b, drawable.tile_ratio, pos),
#if defined(ROW_PATTERN_FROM)
        .pattern_from   = pattern_from,
#endif
#if defined(ROW_PATTERN_TO)
        .pattern_to     = pattern_to,
#endif
    };
}

fragment FragmentOutput fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {
    device const FillExtrusionTilePropsUBO& tileProps = tilePropsVector[uboIndex];

#if defined(ROW_PATTERN_FROM)
    const auto pattern_from = float4(in.pattern_from);
#else
    const auto pattern_from = float4(tileProps.pattern_from);
#endif
#if defined(ROW_PATTERN_TO)
    const auto pattern_to = float4(in.pattern_to);
#else
    const auto pattern_to = float4(tileProps.pattern_to);
#endif

    const float2 pattern_tl_a = pattern_from.xy;
    const float2 pattern_br_a = pattern_from.zw;
    const float2 pattern_tl_b = pattern_to.xy;
    const float2 pattern_br_b = pattern_to.zw;

    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    float4 color1 = float4(0.0);
    if (props.fade < 1.0) {
        const float2 imagecoord = glMod(in.pos_a, 1.0);
        const float2 pos = atlas_pos(pattern_tl_a / tileProps.texsize, (pattern_br_a - pattern_tl_a) / tileProps.texsize * imagecoord);
        color1 = image.sample(image_sampler, pos);
    }
    float4 color2 = float4(0.0);
    if (props.fade > 0.0) {
        const float2 imagecoord_b = glMod(in.pos_b, 1.0);
        const float2 pos2 = atlas_pos(pattern_tl_b / tileProps.texsize, (pattern_br_b - pattern_tl_b) / tileProps.texsize * imagecoord_b);
        color2 = image.sample(image_sampler, pos2);
    }

    return {half4(mix(color1, color2, props.fade) * in.lighting)/*, in.position.z*/};
}
"
    };
}

/// The pattern walls, which read the rows as `$rows` does.
macro_rules! pattern_walls {
    ($rows:tt) => {
        MslSource {
            vertex_main_function: r"vertexMain",
            fragment_main_function: r"fragmentMain",
            source: concat!(
                pattern_pos!(),
                light_at!(),
                wall_normal!(),
                feature_rows!($rows),
                row_constants!(),
                pattern_stage!(),
                r"
FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {

    bool isDiscarded = glMod(float(vertx.decimals_ed.x), 2.0) > 0.0;
    if (isDiscarded) {
        return {
            .position       = float4(0.0),
            .lighting       = float4(0.0),
            .pos_a          = float2(0.0),
            .pos_b          = float2(0.0),
#if defined(ROW_PATTERN_FROM)
            .pattern_from   = float4(0.0),
#endif
#if defined(ROW_PATTERN_TO)
            .pattern_to     = float4(0.0),
#endif
        };
    }

    device const FillExtrusionDrawableUBO& drawable = drawableVector[uboIndex];
    device const FillExtrusionTilePropsUBO& tileProps = tilePropsVector[uboIndex];
    FEATURE_ROWS_PARAM = FEATURE_ROWS_ARG;
",
                paint_values!(),
                translation!("projectionVector[uboIndex]"),
                r"
    const float2 p1 = float2(vertx.outline_pos);
    const float2 p2 = float2(vertx.next_outline_pos);
    const float2 edgevector = normalize(p2 - p1);
    const float2 own = float2(-edgevector.y, edgevector.x);

    const float3 normal = float3(vertx.pos.x == 0 ? wall_normal(vertx.decimals_ed.x, own) : wall_normal(vertx.next_decimals_ed.x, own), 0.0);
    const float edgedistance = vertx.pos.x == 0 ? vertx.next_decimals_ed.y : vertx.decimals_ed.y;
    const float t = float(vertx.pos.y);
    // Over terrain, the extrusion stands on the ground under its polygon's
    // centroid, its base 10 m lower where it is at the ground, so that it
    // meets a slope.
#if defined(TERRAIN)
    const float ele = vertx.ground_height;
    const float z = (t != 0.0) ? height + ele : base + ele - (base > 0.0 ? 0.0 : 10.0);
#else
    const float z = (t != 0.0) ? height : base;
#endif

    // An extrusion at 0 draws nothing, so it hides nothing behind it.
    const float2 at = (vertx.pos.x == 0.0 ? p1 : p2) + translation;
    const float4 position = opacity > 0.0 ? projectTileFor3D(at, z, projectionVector[uboIndex]) : float4(0.0);
",
                patterns!(),
                r"
    const float2 pos = float2(edgedistance, z * drawable.height_factor); // extrusion side
    const float4 lighting = pattern_lighting(normal, light_at(at, projectionVector[uboIndex], props), t, base, height, opacity, props);
    return pattern_stage(position, lighting, pos, pattern_from, pattern_to, pixel_ratio_a, pixel_ratio_b, drawable, props);
}
"
            ),
            fast_math: true,
        }
    };
}

pub(crate) const FILL_EXTRUSION_PATTERN_INSTANCED: MslSource = pattern_walls!(texture);

pub(crate) const FILL_EXTRUSION_PATTERN_INSTANCED_ROW_BUFFER: MslSource = pattern_walls!(buffer);

/// The pattern roofs, which read the rows as `$rows` does.
macro_rules! pattern_roofs {
    ($rows:tt) => {
        MslSource {
            vertex_main_function: r"vertexMain",
            fragment_main_function: r"fragmentMain",
            source: concat!(
                pattern_pos!(),
                light_at!(),
                feature_rows!($rows),
                row_constants!(),
                pattern_stage!(),
                r"
FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {

    device const FillExtrusionDrawableUBO& drawable = drawableVector[uboIndex];
    device const FillExtrusionTilePropsUBO& tileProps = tilePropsVector[uboIndex];
    FEATURE_ROWS_PARAM = FEATURE_ROWS_ARG;
",
                paint_values!(),
                translation!("projectionVector[uboIndex]"),
                r"
    const float3 normal = float3(0.0, 0.0, 1.0);
    const float t = 1.0;
    // Over terrain, the extrusion stands on the ground under its polygon's
    // centroid, its base 10 m lower where it is at the ground, so that it
    // meets a slope.
#if defined(TERRAIN)
    const float ele = vertx.ground_height;
    const float z = (t != 0.0) ? height + ele : base + ele - (base > 0.0 ? 0.0 : 10.0);
#else
    const float z = (t != 0.0) ? height : base;
#endif
    // An extrusion at 0 draws nothing, so it hides nothing behind it.
    const float4 position = opacity > 0.0 ? projectTileFor3D(float2(vertx.pos) + translation, z, projectionVector[uboIndex]) : float4(0.0);
",
                patterns!(),
                r"
    const float2 pos = float2(vertx.pos); // extrusion top
    const float4 lighting = pattern_lighting(normal, light_at(pos + translation, projectionVector[uboIndex], props), t, base, height, opacity, props);
    return pattern_stage(position, lighting, pos, pattern_from, pattern_to, pixel_ratio_a, pixel_ratio_b, drawable, props);
}
"
            ),
            fast_math: true,
        }
    };
}

pub(crate) const FILL_EXTRUSION_PATTERN: MslSource = pattern_roofs!(texture);

pub(crate) const FILL_EXTRUSION_PATTERN_ROW_BUFFER: MslSource = pattern_roofs!(buffer);

/// The roofs, which read the rows as `$rows` does.
macro_rules! roofs {
    ($rows:tt) => {
        MslSource {
            vertex_main_function: r"vertexMain",
            fragment_main_function: r"fragmentMain",
            source: concat!(
                feature_rows!($rows),
                row_constants!(),
                plain_stage!(),
                r"
FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {

    device const FillExtrusionDrawableUBO& drawable = drawableVector[uboIndex];
    FEATURE_ROWS_PARAM = FEATURE_ROWS_ARG;
",
                paint_values!(),
                translation!("projectionVector[uboIndex]"),
                r"
    const float3 normal = float3(0.0, 0.0, 1.0);
    const float t = 1.0;
    // Over terrain, the extrusion stands on the ground under its polygon's
    // centroid, its base 10 m lower where it is at the ground, so that it
    // meets a slope.
#if defined(TERRAIN)
    const float ele = vertx.ground_height;
    const float z = (t != 0.0) ? height + ele : base + ele - (base > 0.0 ? 0.0 : 10.0);
#else
    const float ele = 0.0;
    const float z = (t != 0.0) ? height : base;
#endif
    // An extrusion at 0 draws nothing, so it hides nothing behind it.
    const float4 position = opacity > 0.0 ? projectTileFor3D(float2(vertx.pos) + translation, z, projectionVector[uboIndex]) : float4(0.0);
",
                color!(),
                r"
    const float3 light = light_at(float2(vertx.pos) + translation, projectionVector[uboIndex], props);
    return plain_stage(position, color, light_of(normal, light, t, base, height, props), opacity, z - ele, drawable.color_t, props);
}
"
            ),
            fast_math: true,
        }
    };
}

pub(crate) const FILL_EXTRUSION: MslSource = roofs!(texture);

pub(crate) const FILL_EXTRUSION_ROW_BUFFER: MslSource = roofs!(buffer);
