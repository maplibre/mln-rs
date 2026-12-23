//! The WGSL of the lines' programs.

use mln_engine::draw::shadow::wgsl::shadow_sample;
use mln_gfx::shaders::source::WgslSource;

/// The line programs' `LINE_NORMAL_SCALE`.
macro_rules! line_constants {
    () => {
        r"
const LINE_NORMAL_SCALE: f32 = 1.0 / 63.0;  // 1.0 / (127 / 2)

#ifdef LINE_VIEWPORT
// Which way is to the right of a line on the screen, in pixels, y down, at a
// vertex of it at `at`, whose segments come from `before` and go to `after`. A
// miter no longer than `miter_limit` joins them; past it, the vertex is `turn`
// of the way from the one to the other. On the inside of the turn, which `side`,
// 1 to the right and -1 to the left, is on or not, a longer one still does.
// Then how much farther along the line a pixel that way is, for segments of
// `lengths`, in tile units at a distance from the camera of `focal`.
fn line_right(at: vec4<f32>, before: vec4<f32>, after: vec4<f32>, units: vec2<f32>, side: f32, turn: f32, miter_limit: f32, lengths: vec2<f32>, focal: f32) -> vec3<f32> {
    // Which way a point moves, however far it goes, even from behind the camera.
    var arrives = (at.xy * before.w - before.xy * at.w) * units;
    var leaves = (after.xy * at.w - at.xy * after.w) * units;
    let shortest = 1e-4 * at.w * at.w;
    if (length(leaves) <= shortest) {
        leaves = select(vec2<f32>(1.0, 0.0), arrives, length(arrives) > shortest);
    }
    if (length(arrives) <= shortest) {
        arrives = leaves;
    }
    let per_pixel = lengths * focal * at.w / max(vec2<f32>(length(arrives), length(leaves)), vec2<f32>(shortest));
    arrives = normalize(arrives);
    leaves = normalize(leaves);
    let cos_angle = dot(arrives, leaves);
    let cos_half_angle = sqrt(max(0.5 + 0.5 * cos_angle, 0.0));
    var way = (arrives + leaves) / max(2.0 * cos_half_angle * cos_half_angle, 1e-6);
    let sin_angle = arrives.x * leaves.y - arrives.y * leaves.x;
    if (cos_half_angle * select(miter_limit, 2.0, sin_angle * side > 0.0) < 1.0) {
        let angle = atan2(sin_angle, cos_angle) * turn;
        way = vec2<f32>(arrives.x * cos(angle) - arrives.y * sin(angle), arrives.x * sin(angle) + arrives.y * cos(angle));
    }
    let right = vec2<f32>(-way.y, way.x);
    let along = mix(dot(right, arrives) * per_pixel.x, dot(right, leaves) * per_pixel.y, turn);
    return vec3<f32>(right, along);
}
#endif
"
    };
}

macro_rules! project_line {
    () => {
        r"
    let ratio = max(drawable.ratio, 1e-6);
#ifdef LINE_HEIGHT
    let raised = in.raised;
#else
    let raised = vec4<f32>(0.0);
#endif
#ifdef LINE_VIEWPORT
    // The line faces the viewport, as wide as at the map's center there. The
    // extrusion is how far along the line a cap goes, and the offset where in its
    // join the vertex is and how long a miter joins it.
    let projection = projectionVector[globalIndex.value];
    let center = projectTileFor3D(pos, raised.x, projection);
    let before = projectTileFor3D(raised.yz, raised.w, projection);
    let after = projectTileFor3D(in.after.xy, in.after.z, projection);
    let join = -v_normal.y * vec2<f32>(in.offset_normal) * LINE_NORMAL_SCALE;
    let lengths = vec2<f32>(
        length(vec3<f32>(pos - raised.yz, (raised.x - raised.w) * in.after.w)),
        length(vec3<f32>(in.after.xy - pos, (in.after.z - raised.x) * in.after.w)),
    );
    let sideways = line_right(center, before, after, paintParams.units_to_pixels, -v_normal.y, join.x, join.y, lengths, paintParams.camera_to_center_distance);
    let right = sideways.xy;
    // Along the line, the vertex is as far as where it draws, not where its corner is.
    let farther = (-v_normal.y * outset - offset) * sideways.z;
    let dist = -v_normal.y * outset * (right + vec2<f32>(right.y, -right.x) * a_extrude.x * LINE_NORMAL_SCALE);
    let to_clip = paintParams.camera_to_center_distance / paintParams.units_to_pixels;
    let projected_extrude = vec4<f32>(dist * to_clip, 0.0, 0.0);
    let position = center + vec4<f32>(-offset * right * to_clip, 0.0, 0.0) + projected_extrude;
    let extrudedPos = pos;
#ifdef PROJECTION_GLOBE
    out.v_tile_x = antimeridianClipX(pos, projection);
    out.v_globe_normal = globeSurfaceNormal(pos, vec2<f32>(0.0, 0.0), projection);
#endif
#else
    let farther = 0.0;
    let dist = outset * a_extrude * LINE_NORMAL_SCALE;

    // Offset the line to the side: along the miter vector of a join, which
    // every vertex of the join shares, and the vertex's normal elsewhere.
    let offset2 = offset * vec2<f32>(in.offset_normal) * LINE_NORMAL_SCALE * v_normal.y;

#ifdef PROJECTION_GLOBE
    let projection = projectionVector[globalIndex.value];
    let adjustedThickness = projectLineThickness(pos.y, projection);
    let extrudedPos = pos + (offset2 + dist) / ratio * adjustedThickness;
#ifdef LINE_HEIGHT
    let projected_no_extrude = projectTileFor3D(pos + offset2 / ratio * adjustedThickness, raised.x, projection);
    let position_globe = projectTileFor3D(extrudedPos, raised.x, projection);
#else
    let projected_no_extrude = projectTile(pos + offset2 / ratio * adjustedThickness, projection);
    let position_globe = projectTile(extrudedPos, projection);
#endif
    out.v_tile_x = antimeridianClipX(extrudedPos, projection);
    out.v_globe_normal = globeSurfaceNormal(extrudedPos, vec2<f32>(0.0, 0.0), projection);
    let projected_extrude = position_globe - projected_no_extrude;
    let position = position_globe;
#else
    let projection = projectionVector[globalIndex.value];
    let projected_extrude = projection.matrix * vec4<f32>(dist / ratio, 0.0, 0.0);
    let projected_offset = projection.matrix * vec4<f32>(offset2 / ratio, 0.0, 0.0);
#ifdef LINE_HEIGHT
    let extrudedPos = pos + (offset2 + dist) / ratio;
    let position = projection.matrix * vec4<f32>(pos, raised.x, 1.0) + projected_offset + projected_extrude;
#else
    let position = applyLayerDepth(projection.matrix * vec4<f32>(pos, 0.0, 1.0) + projected_offset + projected_extrude, projection);
#endif
#ifdef TILE_CLIP
    let d = (offset2 + dist) / ratio + projection.translate;
    out.v_tile_clip = vec4<f32>(pos.x + d.x, (8192.0 - pos.x) - d.x, pos.y + d.y, (8192.0 - pos.y) - d.y);
#endif
#endif
#endif

#ifdef LINE_HEIGHT
    out.v_tile_at = extrudedPos;
    // High above the far side of a globe, the line is past the far plane, which is
    // not much farther than the horizon. It draws there too, behind all else.
    var clip_z = min(position.z, position.w * 0.999999);
    // In the shadow map, what is above all that a shadow can fall on is at the
    // near plane, where it casts as from its height.
    if (props.raised_opacity < 0.0) {
        clip_z = max(clip_z, 0.0);
    }
    let clip_position = vec4<f32>(position.xy, clip_z, position.w);
#ifdef SHADOWS
    let seen = vec4<f32>(position.xyw, 1.0);
    out.v_shadow_coord = vec3<f32>(dot(shadow.row0, seen), dot(shadow.row1, seen), dot(shadow.row2, seen));
#endif
#else
    let clip_position = position;
#endif

    // Calculate gamma scale
    let extrude_length_without_perspective = length(dist);
    var extrude_length_with_perspective = length(projected_extrude.xy / position.w * paintParams.units_to_pixels);
    // The shadow map's pixels aren't the screen's: a line's edges don't fade there.
    if (props.raised_opacity < 0.0) {
        extrude_length_with_perspective = extrude_length_without_perspective;
    }
    let gamma_scale = extrude_length_without_perspective / max(extrude_length_with_perspective, 1e-6);
"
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
    let tile_at = in.v_tile_at + fwidth(in.v_tile_at) * 0.01;
    if (any(tile_at < vec2<f32>(0.0)) || any(tile_at >= vec2<f32>(8192.0)) || (props.raised_opacity <= 0.0 && (coverage < 0.5 || drawn.a == 0.0))) {
        discard;
    }
#ifdef SHADOWS
    // As the ground takes a shadow, so that a bridge matches its road.
    let darkening = shadow.params.rgb * shadow_occluded(in.v_shadow_coord, shadow.params.w);
    return vec4<f32>(drawn.rgb * (1.0 - darkening), drawn.a) * props.raised_opacity;
#else
    return drawn * props.raised_opacity;
#endif
#else
    return drawn;
#endif
"
    };
}

macro_rules! clip_line_to_tile {
    () => {
        r"
#ifdef TILE_CLIP
    // Shift the half-open tile box [0, 8192) by 0.01 px via fwidth so pixel
    // centers on a tile seam land on the right/bottom tile rather than both
    // tiles discarding on f32 interpolation noise.
    let tile_clip_eps = fwidth(in.v_tile_clip) * 0.01;
    if (in.v_tile_clip.x < -tile_clip_eps.x || in.v_tile_clip.y <= tile_clip_eps.y
        || in.v_tile_clip.z < -tile_clip_eps.z || in.v_tile_clip.w <= tile_clip_eps.w) {
        discard;
    }
#endif
"
    };
}

pub(crate) const LINE_PATTERN: WgslSource = WgslSource {
    vertex: Some(concat!(
        line_constants!(),
        r"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) v_width2: vec2<f32>,
    @location(1) v_normal: vec2<f32>,
    @location(2) v_gamma_scale: f32,
    @location(3) v_linesofar: f32,
#ifndef HAS_UNIFORM_u_blur
    @location(4) v_blur: f32,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(5) v_opacity: f32,
#endif
#ifndef HAS_UNIFORM_u_pattern_from
    @location(6) @interpolate(flat) v_pattern_from: vec4<f32>,
#endif
#ifndef HAS_UNIFORM_u_pattern_to
    @location(7) @interpolate(flat) v_pattern_to: vec4<f32>,
#endif
#ifndef HAS_UNIFORM_u_width
    @location(8) v_floorwidth: f32,
#endif
#ifdef PROJECTION_GLOBE
    @location(9) v_tile_x: f32,
    @location(10) v_globe_normal: vec3<f32>,
#else
#ifdef TILE_CLIP
    @location(9) v_tile_clip: vec4<f32>,
#endif
#endif
#ifdef LINE_HEIGHT
    @location(11) v_tile_at: vec2<f32>,
#ifdef SHADOWS
    @location(12) v_shadow_coord: vec3<f32>,
#endif
#endif
};

@vertex
fn main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let index = globalIndex.value;
    let drawable = drawableVector[index];

    let antialiasing = 0.5 / paintParams.pixel_ratio;
    let lineDistanceScale = 2.0;

    let a_extrude = vec2<f32>(f32(in.data.x), f32(in.data.y)) - 128.0;
    let v_linesofar = (floor(f32(in.data.z) * 0.25) + f32(in.data.w) * 64.0) * lineDistanceScale;

    let raw_pos = vec2<f32>(f32(in.pos_normal.x), f32(in.pos_normal.y));
    let pos = floor(raw_pos * 0.5);
    let normal = raw_pos - 2.0 * pos;
    let v_normal = vec2<f32>(normal.x, normal.y * 2.0 - 1.0);

#ifndef HAS_UNIFORM_u_blur
    out.v_blur = unpack_mix_float(in.blur, drawable.blur_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    out.v_opacity = unpack_mix_float(in.opacity, drawable.opacity_t);
#endif
#ifdef HAS_UNIFORM_u_gapwidth
    let gapwidth = props.gapwidth * 0.5;
#else
    let gapwidth = unpack_mix_float(in.gapwidth, drawable.gapwidth_t) * 0.5;
#endif
#ifdef HAS_UNIFORM_u_offset
    let offset = -props.offset;
#else
    let offset = -unpack_mix_float(in.offset, drawable.offset_t);
#endif
    // The floor width comes from the width's attribute.
#ifdef HAS_UNIFORM_u_width
    let width = props.width;
#else
    let width = unpack_mix_float(in.width, drawable.width_t);
    out.v_floorwidth = unpack_mix_float(in.width, drawable.floorwidth_t);
#endif
#ifndef HAS_UNIFORM_u_pattern_from
    out.v_pattern_from = vec4<f32>(in.pattern_from);
#endif
#ifndef HAS_UNIFORM_u_pattern_to
    out.v_pattern_to = vec4<f32>(in.pattern_to);
#endif

    let halfwidth = width * 0.5;
    let inset = gapwidth + select(0.0, antialiasing, gapwidth > 0.0);
    let outset = gapwidth + halfwidth * select(1.0, 2.0, gapwidth > 0.0) + select(0.0, antialiasing, halfwidth != 0.0);
",
        project_line!(),
        r"
    out.position = clip_position;
    out.v_width2 = vec2<f32>(outset, inset);
    out.v_normal = v_normal;
    out.v_gamma_scale = gamma_scale;
    out.v_linesofar = v_linesofar + farther;

    return out;
}
",
    )),
    fragment: Some(concat!(
        shadow_sample!(),
        r"
struct FragmentInput {
    @builtin(position) position: vec4<f32>,
    @location(0) v_width2: vec2<f32>,
    @location(1) v_normal: vec2<f32>,
    @location(2) v_gamma_scale: f32,
    @location(3) v_linesofar: f32,
#ifndef HAS_UNIFORM_u_blur
    @location(4) v_blur: f32,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(5) v_opacity: f32,
#endif
#ifndef HAS_UNIFORM_u_pattern_from
    @location(6) @interpolate(flat) v_pattern_from: vec4<f32>,
#endif
#ifndef HAS_UNIFORM_u_pattern_to
    @location(7) @interpolate(flat) v_pattern_to: vec4<f32>,
#endif
#ifndef HAS_UNIFORM_u_width
    @location(8) v_floorwidth: f32,
#endif
#ifdef PROJECTION_GLOBE
    @location(9) v_tile_x: f32,
    @location(10) v_globe_normal: vec3<f32>,
#else
#ifdef TILE_CLIP
    @location(9) v_tile_clip: vec4<f32>,
#endif
#endif
#ifdef LINE_HEIGHT
    @location(11) v_tile_at: vec2<f32>,
#ifdef SHADOWS
    @location(12) v_shadow_coord: vec3<f32>,
#endif
#endif
};

@fragment
fn main(in: FragmentInput) -> @location(0) vec4<f32> {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(in.v_tile_x)) {
        discard;
    }
#endif
    let tileProps = tilePropsVector[globalIndex.value];

#ifdef HAS_UNIFORM_u_pattern_from
    let pattern_from = tileProps.pattern_from;
#else
    let pattern_from = in.v_pattern_from;
#endif
#ifdef HAS_UNIFORM_u_pattern_to
    let pattern_to = tileProps.pattern_to;
#else
    let pattern_to = in.v_pattern_to;
#endif
#ifdef HAS_UNIFORM_u_blur
    let blur = props.blur;
#else
    let blur = in.v_blur;
#endif
#ifdef HAS_UNIFORM_u_opacity
    let opacity = props.opacity;
#else
    let opacity = in.v_opacity;
#endif
#ifdef HAS_UNIFORM_u_width
    let floorwidth = max(props.floorwidth, 1e-6);
#else
    let floorwidth = max(in.v_floorwidth, 1e-6);
#endif

    let pattern_tl_a = pattern_from.xy;
    let pattern_br_a = pattern_from.zw;
    let pattern_tl_b = pattern_to.xy;
    let pattern_br_b = pattern_to.zw;

    let pixelRatio = tileProps.scale.x;
    let tileZoomRatio = max(tileProps.scale.y, 1e-6);
    let fromScale = tileProps.scale.z;
    let toScale = tileProps.scale.w;

    let display_size_a = vec2<f32>((pattern_br_a.x - pattern_tl_a.x) / pixelRatio,
                                   (pattern_br_a.y - pattern_tl_a.y) / pixelRatio);
    let display_size_b = vec2<f32>((pattern_br_b.x - pattern_tl_b.x) / pixelRatio,
                                   (pattern_br_b.y - pattern_tl_b.y) / pixelRatio);

    let pattern_size_a = vec2<f32>(display_size_a.x * fromScale / tileZoomRatio, display_size_a.y);
    let pattern_size_b = vec2<f32>(display_size_b.x * toScale / tileZoomRatio, display_size_b.y);

    let aspect_a = display_size_a.y / floorwidth;
    let aspect_b = display_size_b.y / floorwidth;

    let dist = length(in.v_normal) * in.v_width2.x;
    let invPixelRatio = 1.0 / max(paintParams.pixel_ratio, 1e-6);
    let blur2 = (blur + invPixelRatio) * in.v_gamma_scale;
    let alpha = clamp(min(dist - (in.v_width2.y - blur2), in.v_width2.x - dist) / blur2, 0.0, 1.0);

    let patternSizeAX = max(pattern_size_a.x, 1e-6);
    let patternSizeBX = max(pattern_size_b.x, 1e-6);

    let y = 0.5 * in.v_normal.y + 0.5;

    let texel_size = 1.0 / tileProps.texsize;
    let half_texel = 0.5 * texel_size;
    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    var color_a = vec4<f32>(0.0);
    if (tileProps.fade < 1.0) {
        let x_a = glMod(in.v_linesofar / patternSizeAX * aspect_a, 1.0);
        var pos_a = atlas_pos((pattern_tl_a - 1.0) * texel_size, (pattern_br_a - pattern_tl_a + 2.0) * texel_size * vec2<f32>(x_a, y));
        pos_a = clamp(pos_a, (pattern_tl_a - 1.0) * texel_size + half_texel, (pattern_br_a + 1.0) * texel_size - half_texel);
        color_a = textureSample(image, image_sampler, pos_a);
    }
    var color_b = vec4<f32>(0.0);
    if (tileProps.fade > 0.0) {
        let x_b = glMod(in.v_linesofar / patternSizeBX * aspect_b, 1.0);
        var pos_b = atlas_pos((pattern_tl_b - 1.0) * texel_size, (pattern_br_b - pattern_tl_b + 2.0) * texel_size * vec2<f32>(x_b, y));
        pos_b = clamp(pos_b, (pattern_tl_b - 1.0) * texel_size + half_texel, (pattern_br_b + 1.0) * texel_size - half_texel);
        color_b = textureSample(image, image_sampler, pos_b);
    }

    let pattern_color = mix(color_a, color_b, tileProps.fade);

#ifndef PROJECTION_GLOBE",
        clip_line_to_tile!(),
        r"#endif
#ifdef PROJECTION_GLOBE
    let ndotl = mln_globe_ndotl(in.v_globe_normal);
#else
    let ndotl = paintParams.light_ambient.w;
#endif
    let coverage = alpha * pattern_color.a;
    let drawn = mln_fog(mln_light(pattern_color * (alpha * opacity), ndotl, props.lighting_mix), in.position.w);
",
        finish_raised_line!(),
        r"}
",
    )),
    prelude: None,
};

pub(crate) const LINE_SDF: WgslSource = WgslSource {
    vertex: Some(concat!(
        line_constants!(),
        r"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) v_width2: vec2<f32>,
    @location(1) v_normal: vec2<f32>,
    @location(2) v_gamma_scale: f32,
    @location(3) v_tex_a: vec2<f32>,
    @location(4) v_tex_b: vec2<f32>,
#ifdef LINE_GRADIENT
    @location(5) v_uv: vec2<f32>,
#else
#ifndef HAS_UNIFORM_u_color
    @location(5) v_color: vec4<f32>,
#endif
#endif
#ifndef HAS_UNIFORM_u_blur
    @location(6) v_blur: f32,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(7) v_opacity: f32,
#endif
#ifndef HAS_UNIFORM_u_floorwidth
    @location(8) v_floorwidth: f32,
#endif
#ifdef PROJECTION_GLOBE
    @location(9) v_tile_x: f32,
    @location(11) v_globe_normal: vec3<f32>,
#else
#ifdef TILE_CLIP
    @location(9) v_tile_clip: vec4<f32>,
#endif
#endif
#ifndef HAS_UNIFORM_u_dasharray
    @location(10) @interpolate(flat) v_dash_width: f32,
#endif
#ifdef LINE_HEIGHT
    @location(12) v_tile_at: vec2<f32>,
#ifdef SHADOWS
    @location(13) v_shadow_coord: vec3<f32>,
#endif
#endif
};

@vertex
fn main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let index = globalIndex.value;
    let drawable = drawableVector[index];

    // Constants
    let LINE_DISTANCE_SCALE = 2.0;

    // Unpack vertex data
    let a_extrude = vec2<f32>(f32(in.data.x), f32(in.data.y)) - 128.0;
    let v_linesofar = (floor(f32(in.data.z) * 0.25) + f32(in.data.w) * 64.0) * LINE_DISTANCE_SCALE;

    // Unpack position and normal
    let pos = floor(vec2<f32>(f32(in.pos_normal.x), f32(in.pos_normal.y)) * 0.5);
    let normal = vec2<f32>(f32(in.pos_normal.x), f32(in.pos_normal.y)) - 2.0 * pos;
    let v_normal = vec2<f32>(normal.x, normal.y * 2.0 - 1.0);

    // Unpack attributes using helper functions
#ifdef LINE_GRADIENT
    // Along the row of the tile's color ramp that covers the clipped line.
    out.v_uv = vec2<f32>(in.progress.x, (in.progress.y + 0.5) / drawable.ramp_height);
#else
#ifndef HAS_UNIFORM_u_color
    out.v_color = unpack_mix_color(in.color, drawable.color_t);
#endif
#endif
#ifndef HAS_UNIFORM_u_blur
    out.v_blur = unpack_mix_float(in.blur, drawable.blur_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    out.v_opacity = unpack_mix_float(in.opacity, drawable.opacity_t);
#endif
#ifdef HAS_UNIFORM_u_gapwidth
    let gapwidth = props.gapwidth / 2.0;
#else
    let gapwidth = unpack_mix_float(in.gapwidth, drawable.gapwidth_t) / 2.0;
#endif
#ifdef HAS_UNIFORM_u_offset
    let offset = -props.offset;
#else
    let offset = -unpack_mix_float(in.offset, drawable.offset_t);
#endif
#ifdef HAS_UNIFORM_u_width
    let width = props.width;
#else
    let width = unpack_mix_float(in.width, drawable.width_t);
#endif
#ifdef HAS_UNIFORM_u_floorwidth
    let floorwidth = props.floorwidth;
#else
    let floorwidth = unpack_mix_float(in.floorwidth, drawable.floorwidth_t);
    out.v_floorwidth = floorwidth;
#endif

    let pixel_ratio = max(paintParams.pixel_ratio, 1e-6);
    let antialiasing = 0.5 / pixel_ratio;

    let halfwidth = width / 2.0;
    let inset = gapwidth + select(0.0, antialiasing, gapwidth > 0.0);
    let outset = gapwidth + halfwidth * select(1.0, 2.0, gapwidth > 0.0) +
                 select(0.0, antialiasing, halfwidth != 0.0);

    // Scale the extrusion vector",
        project_line!(),
        r"
    // Calculate texture coordinates
    var patternscale_a = drawable.patternscale_a;
    var patternscale_b = drawable.patternscale_b;
    var tex_y_a = drawable.tex_y_a;
    var tex_y_b = drawable.tex_y_b;
#ifndef HAS_UNIFORM_u_dasharray
    // The dash attribute: the pattern's middle row, row span and length.
    patternscale_a = vec2<f32>(drawable.patternscale_a.x / in.dasharray.z, -in.dasharray.y / 2.0 / drawable.atlas_height);
    patternscale_b = vec2<f32>(drawable.patternscale_b.x / in.dasharray.z, patternscale_a.y);
    tex_y_a = (in.dasharray.x + 0.5) / drawable.atlas_height;
    tex_y_b = tex_y_a;
    out.v_dash_width = in.dasharray.z;
#endif
    let tex_a = vec2<f32>(
        (v_linesofar + farther) * patternscale_a.x / floorwidth,
        v_normal.y * patternscale_a.y + tex_y_a
    );
    let tex_b = vec2<f32>(
        (v_linesofar + farther) * patternscale_b.x / floorwidth,
        v_normal.y * patternscale_b.y + tex_y_b
    );

    out.position = clip_position;
    out.v_width2 = vec2<f32>(outset, inset);
    out.v_normal = v_normal;
    out.v_gamma_scale = gamma_scale;
    out.v_tex_a = tex_a;
    out.v_tex_b = tex_b;

    return out;
}
",
    )),
    fragment: Some(concat!(
        shadow_sample!(),
        r"
struct FragmentInput {
    @builtin(position) position: vec4<f32>,
    @location(0) v_width2: vec2<f32>,
    @location(1) v_normal: vec2<f32>,
    @location(2) v_gamma_scale: f32,
    @location(3) v_tex_a: vec2<f32>,
    @location(4) v_tex_b: vec2<f32>,
#ifdef LINE_GRADIENT
    @location(5) v_uv: vec2<f32>,
#else
#ifndef HAS_UNIFORM_u_color
    @location(5) v_color: vec4<f32>,
#endif
#endif
#ifndef HAS_UNIFORM_u_blur
    @location(6) v_blur: f32,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(7) v_opacity: f32,
#endif
#ifndef HAS_UNIFORM_u_floorwidth
    @location(8) v_floorwidth: f32,
#endif
#ifdef PROJECTION_GLOBE
    @location(9) v_tile_x: f32,
    @location(11) v_globe_normal: vec3<f32>,
#else
#ifdef TILE_CLIP
    @location(9) v_tile_clip: vec4<f32>,
#endif
#endif
#ifndef HAS_UNIFORM_u_dasharray
    @location(10) @interpolate(flat) v_dash_width: f32,
#endif
#ifdef LINE_HEIGHT
    @location(12) v_tile_at: vec2<f32>,
#ifdef SHADOWS
    @location(13) v_shadow_coord: vec3<f32>,
#endif
#endif
};

@fragment
fn main(in: FragmentInput) -> @location(0) vec4<f32> {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(in.v_tile_x)) {
        discard;
    }
#endif
    let tileProps = tilePropsVector[globalIndex.value];
#ifdef HAS_UNIFORM_u_blur
    let blur = props.blur;
#else
    let blur = in.v_blur;
#endif
#ifdef HAS_UNIFORM_u_opacity
    let opacity = props.opacity;
#else
    let opacity = in.v_opacity;
#endif
#ifdef HAS_UNIFORM_u_floorwidth
    let floorwidth = props.floorwidth;
#else
    let floorwidth = in.v_floorwidth;
#endif

    // Calculate the distance of the pixel from the line
    let dist = length(in.v_normal) * in.v_width2.x;

    // Calculate the antialiasing fade factor
    let pixel_ratio = max(paintParams.pixel_ratio, 1e-6);
    let blur2 = (blur + 1.0 / pixel_ratio) * in.v_gamma_scale;
    let alpha = clamp(min(dist - (in.v_width2.y - blur2), in.v_width2.x - dist) / blur2, 0.0, 1.0);

    // A crossfade at 0 or 1 shows one pattern, so skip the other.
    var dist_a = 0.0;
    if (tileProps.mix < 1.0) {
        dist_a = textureSample(image, image_sampler, in.v_tex_a).r;
    }
    var dist_b = 0.0;
    if (tileProps.mix > 0.0) {
        dist_b = textureSample(image, image_sampler, in.v_tex_b).r;
    }
    let sdfdist = mix(dist_a, dist_b, tileProps.mix);
    var sdfgamma = tileProps.sdfgamma;
#ifndef HAS_UNIFORM_u_dasharray
    sdfgamma = sdfgamma / in.v_dash_width;
#endif

    // Calculate SDF alpha
    let sdf_alpha = smoothstep(0.5 - sdfgamma / floorwidth, 0.5 + sdfgamma / floorwidth, sdfdist);

#ifdef LINE_GRADIENT
    let color = textureSample(color_ramp, color_ramp_sampler, in.v_uv);
#else
#ifdef HAS_UNIFORM_u_color
    let color = props.color;
#else
    let color = in.v_color;
#endif
#endif

#ifndef PROJECTION_GLOBE",
        clip_line_to_tile!(),
        r"#endif
#ifdef PROJECTION_GLOBE
    let ndotl = mln_globe_ndotl(in.v_globe_normal);
#else
    let ndotl = paintParams.light_ambient.w;
#endif
    let coverage = alpha * sdf_alpha;
    let drawn = mln_fog(mln_light(color * (alpha * opacity * sdf_alpha), ndotl, props.lighting_mix), in.position.w);
",
        finish_raised_line!(),
        r"}
",
    )),
    prelude: None,
};

pub(crate) const LINE: WgslSource = WgslSource {
    vertex: Some(concat!(
        line_constants!(),
        r"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) v_width2: vec2<f32>,
    @location(1) v_normal: vec2<f32>,
    @location(2) v_gamma_scale: f32,
#ifdef LINE_GRADIENT
    @location(3) v_uv: vec2<f32>,
#else
#ifndef HAS_UNIFORM_u_color
    @location(3) v_color: vec4<f32>,
#endif
#endif
#ifndef HAS_UNIFORM_u_blur
    @location(4) v_blur: f32,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(5) v_opacity: f32,
#endif
#ifdef PROJECTION_GLOBE
    @location(6) v_tile_x: f32,
    @location(7) v_globe_normal: vec3<f32>,
#else
#ifdef TILE_CLIP
    @location(6) v_tile_clip: vec4<f32>,
#endif
#endif
#ifdef LINE_HEIGHT
    @location(8) v_tile_at: vec2<f32>,
#ifdef SHADOWS
    @location(9) v_shadow_coord: vec3<f32>,
#endif
#endif
};

@vertex
fn main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let drawable = drawableVector[globalIndex.value];
    let pixel_ratio = max(paintParams.pixel_ratio, 1e-6);
    let antialiasing = 0.5 / pixel_ratio;

    // Unpack vertex data
    let a_extrude = vec2<f32>(f32(in.data.x), f32(in.data.y)) - 128.0;
    let raw_pos = vec2<f32>(f32(in.pos_normal.x), f32(in.pos_normal.y));
    let pos = floor(raw_pos * 0.5);
    let normal = raw_pos - 2.0 * pos;
    let v_normal = vec2<f32>(normal.x, normal.y * 2.0 - 1.0);

#ifdef LINE_GRADIENT
    // Along the row of the tile's color ramp that covers the clipped line.
    out.v_uv = vec2<f32>(in.progress.x, (in.progress.y + 0.5) / drawable.ramp_height);
#else
#ifndef HAS_UNIFORM_u_color
    out.v_color = unpack_mix_color(in.color, drawable.color_t);
#endif
#endif
#ifndef HAS_UNIFORM_u_blur
    out.v_blur = unpack_mix_float(in.blur, drawable.blur_t);
#endif
#ifndef HAS_UNIFORM_u_opacity
    out.v_opacity = unpack_mix_float(in.opacity, drawable.opacity_t);
#endif

#ifdef HAS_UNIFORM_u_gapwidth
    let gapwidth = props.gapwidth / 2.0;
#else
    let gapwidth = unpack_mix_float(in.gapwidth, drawable.gapwidth_t) / 2.0;
#endif
#ifdef HAS_UNIFORM_u_offset
    let offset = -props.offset;
#else
    let offset = -unpack_mix_float(in.offset, drawable.offset_t);
#endif
#ifdef HAS_UNIFORM_u_width
    let width = props.width;
#else
    let width = unpack_mix_float(in.width, drawable.width_t);
#endif

    let halfwidth = width * 0.5;
    let inset = gapwidth + select(0.0, antialiasing, gapwidth > 0.0);
    let outset = gapwidth + halfwidth * select(1.0, 2.0, gapwidth > 0.0) +
                 select(0.0, antialiasing, halfwidth != 0.0);

    // Scale the extrusion vector down to a normal and then up by the line width",
        project_line!(),
        r"
    out.position = clip_position;
    out.v_width2 = vec2<f32>(outset, inset);
    out.v_normal = v_normal;
    out.v_gamma_scale = gamma_scale;

    return out;
}
",
    )),
    fragment: Some(concat!(
        shadow_sample!(),
        r"
struct FragmentInput {
    @builtin(position) position: vec4<f32>,
    @location(0) v_width2: vec2<f32>,
    @location(1) v_normal: vec2<f32>,
    @location(2) v_gamma_scale: f32,
#ifdef LINE_GRADIENT
    @location(3) v_uv: vec2<f32>,
#else
#ifndef HAS_UNIFORM_u_color
    @location(3) v_color: vec4<f32>,
#endif
#endif
#ifndef HAS_UNIFORM_u_blur
    @location(4) v_blur: f32,
#endif
#ifndef HAS_UNIFORM_u_opacity
    @location(5) v_opacity: f32,
#endif
#ifdef PROJECTION_GLOBE
    @location(6) v_tile_x: f32,
    @location(7) v_globe_normal: vec3<f32>,
#else
#ifdef TILE_CLIP
    @location(6) v_tile_clip: vec4<f32>,
#endif
#endif
#ifdef LINE_HEIGHT
    @location(8) v_tile_at: vec2<f32>,
#ifdef SHADOWS
    @location(9) v_shadow_coord: vec3<f32>,
#endif
#endif
};

@fragment
fn main(in: FragmentInput) -> @location(0) vec4<f32> {
#ifdef PROJECTION_GLOBE
    if (clippedAtAntimeridian(in.v_tile_x)) {
        discard;
    }
#endif
#ifdef HAS_UNIFORM_u_blur
    let blur = props.blur;
#else
    let blur = in.v_blur;
#endif
#ifdef HAS_UNIFORM_u_opacity
    let opacity = props.opacity;
#else
    let opacity = in.v_opacity;
#endif

    // Calculate the distance of the pixel from the line in pixels
    let dist = length(in.v_normal) * in.v_width2.x;

    // Calculate the antialiasing fade factor
    let pixel_ratio = max(paintParams.pixel_ratio, 1e-6);
    let blur2 = (blur + 1.0 / pixel_ratio) * in.v_gamma_scale;
    let denom = max(blur2, 1e-6);
    let alpha = clamp(min(dist - (in.v_width2.y - blur2), in.v_width2.x - dist) / denom, 0.0, 1.0);

#ifdef LINE_GRADIENT
    let color = textureSample(color_ramp, color_ramp_sampler, in.v_uv);
#else
#ifdef HAS_UNIFORM_u_color
    let color = props.color;
#else
    let color = in.v_color;
#endif
#endif

#ifndef PROJECTION_GLOBE",
        clip_line_to_tile!(),
        r"#endif
#ifdef PROJECTION_GLOBE
    let ndotl = mln_globe_ndotl(in.v_globe_normal);
#else
    let ndotl = paintParams.light_ambient.w;
#endif
    let coverage = alpha;
    let drawn = mln_fog(mln_light(color * (alpha * opacity), ndotl, props.lighting_mix), in.position.w);
",
        finish_raised_line!(),
        r"}
",
    )),
    prelude: None,
};
