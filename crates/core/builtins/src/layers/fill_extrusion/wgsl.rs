//! The fill extrusions' WGSL: the roofs, and the walls instanced as on
//! Metal, one instance per outline vertex.
//!
//! A wall instance reads its outline vertex and the next one as attributes,
//! the same buffer bound twice, one vertex apart. Where the lowest bit of the
//! vertex's `decimals_ed.x` is set, it ends a ring and the instance draws
//! nothing. Where its next bit is set, the walls on either side of the vertex
//! share the normal whose angle the remaining bits hold. The static quad's x picks the vertex (0) or the next one (1), its y
//! the base (0) or the top (1). The wall shaders run the same vertex stages
//! with every input per vertex, for walls whose quads are in the vertex
//! buffer.
//!
//! The pulled walls draw four vertices a wall without vertex attributes. A
//! vertex's index picks its wall and its corner of the quad, and the wall's
//! outline vertex and the next one come from the buffer that holds them for
//! the roofs, bound as a storage buffer.
//!
//! Each vertex stage reads its paint values from the layer's block or its
//! feature's row ([`mln_engine::draw::rows`]), and passes the fragment
//! stage, flat, the pattern's places in the atlas where they vary by
//! feature.

use mln_engine::draw::rows::wgsl::feature_rows;
use mln_gfx::shaders::source::WgslSource;

use crate::layers::pattern::wgsl::pattern_pos;

/// The pattern roofs' and walls' fragment stage.
const FILL_EXTRUSION_PATTERN_FRAGMENT: &str = r"
struct FragmentInput {
    @location(0) lighting: vec4<f32>,
    @location(1) pos_a: vec2<f32>,
    @location(2) pos_b: vec2<f32>,
#ifdef ROW_PATTERN_FROM
    @location(3) @interpolate(flat) pattern_from: vec4<f32>,
#endif
#ifdef ROW_PATTERN_TO
    @location(4) @interpolate(flat) pattern_to: vec4<f32>,
#endif
};

@fragment
fn main(in: FragmentInput) -> @location(0) vec4<f32> {
    let tileProps = tilePropsVector[globalIndex.value];

#ifdef ROW_PATTERN_FROM
    let pattern_from = in.pattern_from;
#else
    let pattern_from = tileProps.pattern_from;
#endif
#ifdef ROW_PATTERN_TO
    let pattern_to = in.pattern_to;
#else
    let pattern_to = tileProps.pattern_to;
#endif

    let pattern_tl_a = pattern_from.xy;
    let pattern_br_a = pattern_from.zw;
    let pattern_tl_b = pattern_to.xy;
    let pattern_br_b = pattern_to.zw;

    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    var color_a = vec4<f32>(0.0);
    if (props.fade < 1.0) {
        let imagecoord_a = gl_mod(in.pos_a, vec2<f32>(1.0));
        let pos_a = atlas_pos(pattern_tl_a / tileProps.texsize, (pattern_br_a - pattern_tl_a) / tileProps.texsize * imagecoord_a);
        color_a = textureSample(image, image_sampler, pos_a);
    }
    var color_b = vec4<f32>(0.0);
    if (props.fade > 0.0) {
        let imagecoord_b = gl_mod(in.pos_b, vec2<f32>(1.0));
        let pos_b = atlas_pos(pattern_tl_b / tileProps.texsize, (pattern_br_b - pattern_tl_b) / tileProps.texsize * imagecoord_b);
        color_b = textureSample(image, image_sampler, pos_b);
    }

    let pattern_color = mix(color_a, color_b, props.fade);
    return pattern_color * in.lighting;
}
";

/// The plain roofs' and walls' fragment stage. The variants that color by
/// elevation read the color at the fragment's height above the ground from
/// its extrusion's run of colors ([`super::elevation`]), whose steps are a
/// quarter of a meter apart, and light it.
const FILL_EXTRUSION_FRAGMENT: &str = r"
struct FragmentInput {
    @location(0) color: vec4<f32>,
#ifdef ELEVATION_COLOR
    @location(1) elevation: f32,
    @location(2) @interpolate(flat) run: vec3<f32>,
    @location(3) light: vec3<f32>,
#endif
};

#ifdef ELEVATION_COLOR
// The texel `index` of the runs, whose rows follow on from each other.
fn elevation_texel(index: u32) -> vec4<f32> {
    let width = textureDimensions(elevation_colors).x;
    return textureLoad(elevation_colors, vec2<u32>(index % width, index / width), 0);
}

// The color `f` of the way from a step's color `here` to the next step's
// `next`: their blend, or one of them on either side of where `here`'s
// alpha says the color changes.
fn elevation_step(here: vec4<f32>, next: vec4<f32>, f: f32) -> vec4<f32> {
    if (here.a < 1.0) {
        return select(here, next, f >= here.a * (255.0 / 254.0));
    }
    return mix(here, next, f);
}

// The color `elevation` meters up of the run that starts at the texel
// `run.x` and has `run.y` steps, `run.z` of the way from the colors at
// its first zoom to those at its second.
fn elevation_color(elevation: f32, run: vec3<f32>) -> vec4<f32> {
    let last = run.y - 1.0;
    let step = clamp(elevation * 4.0, 0.0, last);
    let below = floor(step);
    let start = u32(run.x);
    let i = start + 2u * u32(below);
    let j = start + 2u * u32(min(below + 1.0, last));
    let f = step - below;
    let at_min = elevation_step(elevation_texel(i), elevation_texel(j), f);
    let at_max = elevation_step(elevation_texel(i + 1u), elevation_texel(j + 1u), f);
    return mix(at_min, at_max, run.z);
}
#endif

@fragment
fn main(in: FragmentInput) -> @location(0) vec4<f32> {
#ifdef ELEVATION_COLOR
    return shade(elevation_color(in.elevation, in.run), in.light.xy, in.light.z);
#else
    return in.color;
#endif
}
";

/// The shading of the plain shaders, which the vertex stages and the
/// fragment stages of the variants that color by elevation read.
const PLAIN_PRELUDE: &str = r"
// The color of a surface of `in_color` in the directional light `light`
// ([`light_of`]), at `opacity`.
fn shade(in_color: vec4<f32>, light: vec2<f32>, opacity: f32) -> vec4<f32> {
    // The surface's own luminance, before the ambient light that keeps it
    // from going black.
    let luminance = dot(in_color.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let color = in_color + vec4<f32>(0.03, 0.03, 0.03, 1.0);

    let minDirectional = 1.0 - props.light_intensity;
    let maxDirectional = max(1.0 - luminance + props.light_intensity, 1.0);
    let directional = mix(minDirectional, maxDirectional, light.x) * light.y;

    let lightColor = props.light_color;
    let minLight = mix(vec3<f32>(0.0), vec3<f32>(0.3), 1.0 - lightColor);
    let lit = clamp(color.rgb * directional * lightColor, minLight, vec3<f32>(1.0));

    var vcolor = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    vcolor += vec4<f32>(lit, 0.0);
    return vcolor * opacity;
}
";

/// The row's layout, which a draw bakes into its pipeline: how many quads a
/// row has, and where each property's values are in it (`ROW_<NAME>`), or
/// `NOT_IN_ROW` where the property takes the layer's value. The draw's key
/// sets those of its layout (`layer::row_layout_defines`).
macro_rules! row_constants {
    () => {
        r"
override ROW_QUADS: u32 = 1u;
override ROW_BASE: u32 = 0xffffffffu;
override ROW_HEIGHT: u32 = 0xffffffffu;
override ROW_COLOR: u32 = 0xffffffffu;
override ROW_OPACITY: u32 = 0xffffffffu;
override ROW_PATTERN_FROM: u32 = 0xffffffffu;
override ROW_PATTERN_TO: u32 = 0xffffffffu;
override ROW_PATTERN_PIXEL_RATIO: u32 = 0xffffffffu;
override ROW_TRANSLATE: u32 = 0xffffffffu;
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
fn light_at(pos: vec2<f32>, projection: ProjectionUBO) -> vec3<f32> {
#ifdef PROJECTION_GLOBE
    let up = projection.anchor.xyz + projectToSphere(pos + projection.translate, pos, projection);
    let east = normalize(vec3<f32>(up.z, 0.0, -up.x));
    let south = cross(east, up);
    let light = props.globe_light_position;
    let turned = vec3<f32>(dot(light, east), dot(light, south), dot(light, up));
    return mix(props.light_position, turned, projection.projection_transition);
#else
    return props.light_position;
#endif
}
"
    };
}

/// The vertex output and the lighting of the plain shaders.
macro_rules! plain_declarations {
    () => {
        concat!(
            r#"
struct VertexOutput {
    @builtin(position) @invariant position: vec4<f32>,
    @location(0) color: vec4<f32>,
#ifdef ELEVATION_COLOR
    @location(1) elevation: f32,
    @location(2) @interpolate(flat) run: vec3<f32>,
    @location(3) light: vec3<f32>,
#endif
};
"#,
            light_at!(),
            r#"
// The directional light `light` ([`light_at`]) of a surface facing
// `normal`, at `t` (0 at the base, 1 at the top) of a wall: how much it
// faces the light, and the vertical gradient's factor.
fn light_of(normal: vec3<f32>, light: vec3<f32>, t: f32, baseValue: f32, heightValue: f32) -> vec2<f32> {
    let directionalFraction = clamp(dot(normal, light), 0.0, 1.0);
    var gradient = 1.0;
    if (normal.z == 0.0) {
        let gradientMin = mix(0.7, 0.98, 1.0 - props.light_intensity);
        let factor = clamp((t + baseValue) * pow(heightValue / 150.0, 0.5), gradientMin, 1.0);
        gradient = (1.0 - props.vertical_gradient) + props.vertical_gradient * factor;
    }
    return vec2<f32>(directionalFraction, gradient);
}

// Sets the output's color of a surface facing `normal` in the light
// `lightPosition`, at `t` of a wall, `elevation` meters above the ground, at
// `opacity`: lit from `color`, or in the variants that color by elevation,
// what the fragment stage lights the color of its run at its elevation with.
fn set_color(out: ptr<function, VertexOutput>, color: vec4<f32>, normal: vec3<f32>, lightPosition: vec3<f32>,
             t: f32, baseValue: f32, heightValue: f32, opacity: f32, elevation: f32, colorT: f32) {
    let light = light_of(normal, lightPosition, t, baseValue, heightValue);
#ifdef ELEVATION_COLOR
    (*out).color = vec4<f32>(0.0);
    (*out).elevation = elevation;
    (*out).run = vec3<f32>(color.xy, colorT);
    (*out).light = vec3<f32>(light, opacity);
#else
    (*out).color = shade(color, light, opacity);
#endif
}
"#
        )
    };
}

/// The vertex output, the lighting and the pattern of the pattern shaders.
macro_rules! pattern_declarations {
    () => {
        concat!(
            r#"
struct VertexOutput {
    @builtin(position) @invariant position: vec4<f32>,
    @location(0) lighting: vec4<f32>,
    @location(1) pos_a: vec2<f32>,
    @location(2) pos_b: vec2<f32>,
    // The pattern's places in the atlas, where they vary by feature: the
    // same at each of the extrusion's vertices.
#ifdef ROW_PATTERN_FROM
    @location(3) @interpolate(flat) pattern_from: vec4<f32>,
#endif
#ifdef ROW_PATTERN_TO
    @location(4) @interpolate(flat) pattern_to: vec4<f32>,
#endif
};
"#,
            light_at!(),
            r#"
// The lighting of a surface facing `normal` in the light `light`
// ([`light_at`]), at `t` (0 at the base, 1 at the top) of a wall, at
// `opacity`.
fn lighting_of(normal: vec3<f32>, light: vec3<f32>, t: f32, baseValue: f32, heightValue: f32, opacity: f32) -> vec4<f32> {
    var lighting = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    var directional = clamp(dot(normal, light), 0.0, 1.0);
    directional = mix(1.0 - props.light_intensity, max(0.5 + props.light_intensity, 1.0), directional);

    if (normal.z == 0.0) {
        let gradientMin = mix(0.7, 0.98, 1.0 - props.light_intensity);
        let factor = clamp((t + baseValue) * pow(heightValue / 150.0, 0.5), gradientMin, 1.0);
        directional *= (1.0 - props.vertical_gradient) + props.vertical_gradient * factor;
    }

    let lightColor = props.light_color;
    let lit = clamp(directional * lightColor,
                    mix(vec3<f32>(0.0), vec3<f32>(0.3), 1.0 - lightColor),
                    vec3<f32>(1.0));
    lighting = vec4<f32>(lighting.rgb + lit, lighting.a);
    return lighting * opacity;
}

// Sets the output's pattern positions, and the patterns' places where they
// vary by feature, for the point `patternPos` of the pattern's plane, with
// the from and to images' pixel ratios `pixelRatios`.
fn set_pattern(out: ptr<function, VertexOutput>, drawable: FillExtrusionDrawableUBO,
               patternFrom: vec4<f32>, patternTo: vec4<f32>, pixelRatios: vec2<f32>,
               patternPos: vec2<f32>) {
#ifdef ROW_PATTERN_FROM
    (*out).pattern_from = patternFrom;
#endif
#ifdef ROW_PATTERN_TO
    (*out).pattern_to = patternTo;
#endif

    let display_size_a = (patternFrom.zw - patternFrom.xy) / pixelRatios.x;
    let display_size_b = (patternTo.zw - patternTo.xy) / pixelRatios.y;

    (*out).pos_a = get_pattern_pos(drawable.pixel_coord_upper,
                                   drawable.pixel_coord_lower,
                                   props.from_scale * display_size_a,
                                   drawable.tile_ratio,
                                   patternPos);
    (*out).pos_b = get_pattern_pos(drawable.pixel_coord_upper,
                                   drawable.pixel_coord_lower,
                                   props.to_scale * display_size_b,
                                   drawable.tile_ratio,
                                   patternPos);
}
"#
        )
    };
}

/// The paint values a vertex shader starts from: `row`, its feature's row,
/// and `baseValue` and `heightValue`, of the row or the props, and
/// `translation`, the feature's own translation in tile units where the draw
/// reads it from the row (`ROW_TRANSLATE`), along the axes of the layer's
/// `fill-extrusion-translate-anchor` (the projection's `translate_matrix`),
/// and else none, which moves the extrusion but not its pattern. The row of
/// the vertex's feature is in a word of its own, `in.feature`, where its
/// bucket's vertices have one, and else in place of its edge distance,
/// which only the patterns read.
macro_rules! base_and_height {
    () => {
        r#"
#ifdef FEATURE_ROWS
#ifdef FEATURE_WORD
    let row = load_row(in.feature, ROW_QUADS);
#else
    let row = load_row(in.decimals_ed.y, ROW_QUADS);
#endif
#else
    let row = 0u;
#endif
    let baseValue = max(paint_float(props.base, row, ROW_BASE, drawable.base_t), 0.0);
    let heightValue = max(paint_float(props.height, row, ROW_HEIGHT, drawable.height_t), 0.0);
#ifdef ROW_TRANSLATE
    // The feature's own translation, in pixels, to tile units.
    let translate = row_quad(row, ROW_TRANSLATE);
    let translate_matrix = projectionVector[globalIndex.value].translate_matrix;
    let translation = mat2x2<f32>(translate_matrix.xy, translate_matrix.zw) *
                      mix(translate.xy, translate.zw, drawable.translate_t);
#else
    let translation = vec2<f32>(0.0);
#endif
"#
    };
}

/// `opacity`, the extrusion's opacity times the props', of the row or the
/// props. Returns `out` for an extrusion at 0, which draws nothing, so that
/// it hides nothing behind it.
macro_rules! opacity {
    () => {
        r#"
#ifdef FEATURE_ROWS
    let opacity = clamp(paint_float(1.0, row, ROW_OPACITY, drawable.opacity_t), 0.0, 1.0) * props.opacity;
    if (opacity <= 0.0) {
        return out;
    }
#else
    let opacity = props.opacity;
#endif
"#
    };
}

/// `color`, the extrusion's color, of the row or the props, or in the
/// variants that color by elevation, its run of colors in the first two of
/// the color's words.
macro_rules! color {
    () => {
        r#"
#ifdef ELEVATION_COLOR
    let color = paint_quad(props.color, row, ROW_COLOR);
#else
    let color = paint_color(props.color, row, ROW_COLOR, drawable.color_t);
#endif
"#
    };
}

/// The heights the extrusion's base and roof stand at, `baseZ` and
/// `heightZ`, above `ele`: over terrain, raised by `in.ground_height`, the
/// ground's under its polygon's centroid, and its base 10 m lower where it is
/// at the ground, so that it meets a slope; else `baseValue` and
/// `heightValue`.
macro_rules! stand {
    () => {
        r#"
#ifdef TERRAIN
    let ele = in.ground_height;
    let baseZ = baseValue + ele - select(10.0, 0.0, baseValue > 0.0);
    let heightZ = heightValue + ele;
#else
    let ele = 0.0;
    let baseZ = baseValue;
    let heightZ = heightValue;
#endif
"#
    };
}

/// The pattern positions in the atlas and the images' pixel ratios, of the
/// row or the tile props. A feature's pattern has one image, whose place
/// both the from and the to positions read, and a pixel ratio in the first
/// of its two words, which mixing at 0 reads alone.
macro_rules! patterns {
    () => {
        r#"
    let tileProps = tilePropsVector[globalIndex.value];
    let patternFrom = paint_quad(tileProps.pattern_from, row, ROW_PATTERN_FROM);
    let patternTo = paint_quad(tileProps.pattern_to, row, ROW_PATTERN_TO);
    let patternPixelRatios = vec2<f32>(
        paint_float(tileProps.pixel_ratio_from, row, ROW_PATTERN_PIXEL_RATIO, 0.0),
        paint_float(tileProps.pixel_ratio_to, row, ROW_PATTERN_PIXEL_RATIO, 0.0));
"#
    };
}

/// `wall_normal`, the normal at a wall's end from its outline vertex's
/// `decimals_ed.x`: the one the walls there share, or else `own`, the
/// wall's own.
macro_rules! wall_normal {
    () => {
        r#"
fn wall_normal(bits: u32, own: vec2<f32>) -> vec2<f32> {
    if ((bits & 2u) == 0u) {
        return own;
    }
    let angle = f32(bits >> 2u) * (6.28318530718 / 16384.0) - 3.14159265359;
    return vec2<f32>(cos(angle), sin(angle));
}
"#
    };
}

/// Returns `out` for a wall instance whose outline vertex ends a ring, which
/// draws no wall, before the stage reads its paint values.
macro_rules! discarded {
    () => {
        r#"
    if (glMod(f32(in.decimals_ed.x), 2.0) > 0.0) {
        return out;
    }
"#
    };
}

/// A wall instance's two outline vertices, `p1` and `p2`, the corner's
/// outline vertex `at`, `normal`, `t` and `z`.
macro_rules! wall {
    () => {
        r#"
    let p1 = vec2<f32>(in.outline_pos);
    let p2 = vec2<f32>(in.next_outline_pos);
    let edge = normalize(p2 - p1);
    let own = vec2<f32>(-edge.y, edge.x);
    let normal = vec3<f32>(
        select(wall_normal(in.next_decimals_ed.x, own), wall_normal(in.decimals_ed.x, own), in.pos.x == 0),
        0.0,
    );

    let at = select(p2, p1, in.pos.x == 0) + translation;
    let t = f32(in.pos.y);
    let z = select(baseZ, heightZ, t > 0.0);

    out.position = projectTileFor3D(at, z, projectionVector[globalIndex.value]);
"#
    };
}

/// The roofs' vertex stage, which reads the rows as `$rows` does.
macro_rules! roofs {
    ($rows:tt) => {
        concat!(
            feature_rows!($rows),
            row_constants!(),
            plain_declarations!(),
            r#"
@vertex
fn main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let drawable = drawableVector[globalIndex.value];
"#,
            base_and_height!(),
            opacity!(),
            stand!(),
            r#"
    out.position = projectTileFor3D(vec2<f32>(in.pos) + translation, heightZ, projectionVector[globalIndex.value]);
"#,
            color!(),
            r#"
    let light = light_at(vec2<f32>(in.pos) + translation, projectionVector[globalIndex.value]);
    set_color(&out, color, vec3<f32>(0.0, 0.0, 1.0), light, 1.0, baseValue, heightValue, opacity, heightValue, drawable.color_t);
    return out;
}
"#
        )
    };
}

/// The walls' vertex stage, instanced or with every input per vertex, which
/// reads the rows as `$rows` does.
macro_rules! walls {
    ($rows:tt) => {
        concat!(
            feature_rows!($rows),
            row_constants!(),
            plain_declarations!(),
            wall_normal!(),
            r#"
@vertex
fn main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let drawable = drawableVector[globalIndex.value];
"#,
            discarded!(),
            base_and_height!(),
            opacity!(),
            stand!(),
            wall!(),
            color!(),
            r#"
    let light = light_at(at, projectionVector[globalIndex.value]);
    set_color(&out, color, normal, light, t, baseValue, heightValue, opacity, z - ele, drawable.color_t);
    return out;
}
"#
        )
    };
}

/// The pattern roofs' vertex stage, which reads the rows as `$rows` does.
macro_rules! pattern_roofs {
    ($rows:tt) => {
        concat!(
            pattern_pos!(),
            feature_rows!($rows),
            row_constants!(),
            pattern_declarations!(),
            r#"
@vertex
fn main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let drawable = drawableVector[globalIndex.value];
"#,
            base_and_height!(),
            opacity!(),
            patterns!(),
            stand!(),
            r#"
    out.position = projectTileFor3D(vec2<f32>(in.pos) + translation, heightZ, projectionVector[globalIndex.value]);

    let light = light_at(vec2<f32>(in.pos) + translation, projectionVector[globalIndex.value]);
    out.lighting = lighting_of(vec3<f32>(0.0, 0.0, 1.0), light, 1.0, baseValue, heightValue, opacity);
    set_pattern(&out, drawable, patternFrom, patternTo, patternPixelRatios, vec2<f32>(in.pos));
    return out;
}
"#
        )
    };
}

/// The pattern walls' vertex stage, as [`walls`].
macro_rules! pattern_walls {
    ($rows:tt) => {
        concat!(
            pattern_pos!(),
            feature_rows!($rows),
            row_constants!(),
            pattern_declarations!(),
            wall_normal!(),
            r#"
@vertex
fn main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let drawable = drawableVector[globalIndex.value];
"#,
            discarded!(),
            base_and_height!(),
            opacity!(),
            patterns!(),
            stand!(),
            wall!(),
            r#"
    // The pattern runs along the outline: p1's side is at the next vertex's
    // edge distance.
    let edgedistance = f32(select(in.decimals_ed.y, in.next_decimals_ed.y, in.pos.x == 0));

    out.lighting = lighting_of(normal, light_at(at, projectionVector[globalIndex.value]), t, baseValue, heightValue, opacity);
    set_pattern(&out, drawable, patternFrom, patternTo, patternPixelRatios, vec2<f32>(edgedistance, z * drawable.height_factor));
    return out;
}
"#
        )
    };
}

/// The fill extrusion roofs.
pub(crate) const FILL_EXTRUSION: WgslSource =
    WgslSource { vertex: Some(roofs!(texture)), fragment: Some(FILL_EXTRUSION_FRAGMENT), prelude: Some(PLAIN_PRELUDE) };

pub(crate) const FILL_EXTRUSION_ROW_BUFFER: WgslSource =
    WgslSource { vertex: Some(roofs!(buffer)), fragment: Some(FILL_EXTRUSION_FRAGMENT), prelude: Some(PLAIN_PRELUDE) };

/// The instanced fill extrusion walls.
pub(crate) const FILL_EXTRUSION_INSTANCED: WgslSource =
    WgslSource { vertex: Some(walls!(texture)), fragment: Some(FILL_EXTRUSION_FRAGMENT), prelude: Some(PLAIN_PRELUDE) };

pub(crate) const FILL_EXTRUSION_INSTANCED_ROW_BUFFER: WgslSource =
    WgslSource { vertex: Some(walls!(buffer)), fragment: Some(FILL_EXTRUSION_FRAGMENT), prelude: Some(PLAIN_PRELUDE) };

/// The pulled fill extrusion walls.
pub(crate) const FILL_EXTRUSION_PULLED: WgslSource = WgslSource {
    vertex: Some(concat!(
        r#"
// What the instanced walls read as attributes.
struct VertexInput {
    pos: vec2<i32>,
    outline_pos: vec2<i32>,
    decimals_ed: vec2<u32>,
    next_outline_pos: vec2<i32>,
    next_decimals_ed: vec2<u32>,
#ifdef FEATURE_WORD
    feature: u32,
#endif
#ifdef TERRAIN
    ground_height: f32,
#endif
};

#ifdef FEATURE_WORD
const VERTEX_WORDS: u32 = 3u;
#else
const VERTEX_WORDS: u32 = 2u;
#endif
"#,
        feature_rows!(buffer),
        row_constants!(),
        plain_declarations!(),
        wall_normal!(),
        r#"
// `wallVertices` holds the bucket's vertices, `VERTEX_WORDS` words each:
// the position's x and y in the halves of the first, `decimals_ed`'s in
// those of the second, and where the vertices have words of their rows, the
// row of its feature in the third. Over
// terrain, `wallHeights` holds the height of the ground under each of the
// bucket's vertices' polygon's centroid.
@vertex
fn main(@builtin(vertex_index) vertex_index: u32, @builtin(instance_index) instance_index: u32) -> VertexOutput {
    var out: VertexOutput;
    let drawable = drawableVector[globalIndex.value];

    // Four vertices a wall, in the order of the static quad's corners. The draw's
    // first wall is its instance index (`RenderStaticData::pulled_quads_segments`).
    let wall = instance_index + vertex_index / 4u;
    let corner = vertex_index % 4u;
    let vertex = VERTEX_WORDS * wall;
    let pos = wallVertices[vertex];
    let decimals_ed = wallVertices[vertex + 1u];
    let next_pos = wallVertices[vertex + VERTEX_WORDS];
    let next_decimals_ed = wallVertices[vertex + VERTEX_WORDS + 1u];

    var in: VertexInput;
    in.pos = vec2<i32>(i32(corner < 2u), i32(corner & 1u));
    in.outline_pos = vec2<i32>(i32(pos << 16u) >> 16u, i32(pos) >> 16u);
    in.decimals_ed = vec2<u32>(decimals_ed & 0xffffu, decimals_ed >> 16u);
    in.next_outline_pos = vec2<i32>(i32(next_pos << 16u) >> 16u, i32(next_pos) >> 16u);
    in.next_decimals_ed = vec2<u32>(next_decimals_ed & 0xffffu, next_decimals_ed >> 16u);
#ifdef FEATURE_WORD
    // The wall's paint values are its outline vertex's feature's.
    in.feature = wallVertices[vertex + 2u];
#endif
#ifdef TERRAIN
    in.ground_height = wallHeights[wall];
#endif
"#,
        discarded!(),
        base_and_height!(),
        opacity!(),
        stand!(),
        wall!(),
        color!(),
        r#"
    let light = light_at(at, projectionVector[globalIndex.value]);
    set_color(&out, color, normal, light, t, baseValue, heightValue, opacity, z - ele, drawable.color_t);
    return out;
}
"#
    )),
    fragment: Some(FILL_EXTRUSION_FRAGMENT),
    prelude: Some(PLAIN_PRELUDE),
};

/// The fill extrusion pattern roofs.
pub(crate) const FILL_EXTRUSION_PATTERN: WgslSource = WgslSource {
    vertex: Some(pattern_roofs!(texture)),
    fragment: Some(FILL_EXTRUSION_PATTERN_FRAGMENT),
    prelude: None,
};

pub(crate) const FILL_EXTRUSION_PATTERN_ROW_BUFFER: WgslSource =
    WgslSource { vertex: Some(pattern_roofs!(buffer)), fragment: Some(FILL_EXTRUSION_PATTERN_FRAGMENT), prelude: None };

/// The instanced fill extrusion pattern walls.
pub(crate) const FILL_EXTRUSION_PATTERN_INSTANCED: WgslSource = WgslSource {
    vertex: Some(pattern_walls!(texture)),
    fragment: Some(FILL_EXTRUSION_PATTERN_FRAGMENT),
    prelude: None,
};

pub(crate) const FILL_EXTRUSION_PATTERN_INSTANCED_ROW_BUFFER: WgslSource =
    WgslSource { vertex: Some(pattern_walls!(buffer)), fragment: Some(FILL_EXTRUSION_PATTERN_FRAGMENT), prelude: None };
