//! The WGSL of the heatmaps' programs.

use mln_engine::draw::rows::wgsl::feature_rows;
use mln_gfx::shaders::source::WgslSource;

/// The row's layout, which a draw bakes into its pipeline: how many quads a
/// row has, and where each property's values are in it (`ROW_<NAME>`), or
/// `NOT_IN_ROW` where the property takes the layer's value. The draw's key
/// sets those of its layout (`layer::heatmap_rows`), which the stages
/// test for whether the property varies by feature.
macro_rules! row_constants {
    () => {
        r"
override ROW_QUADS: u32 = 1u;
override ROW_WEIGHT: u32 = 0xffffffffu;
override ROW_RADIUS: u32 = 0xffffffffu;
"
    };
}

/// The kernels' vertex stage, which reads the rows as `$rows` does.
macro_rules! vertex {
    ($rows:tt, $extrude:literal) => {
        concat!(
            feature_rows!($rows),
            row_constants!(),
            r"

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
#ifdef ROW_WEIGHT
    // The kernel's weight: the same at each of its corners.
    @location(0) @interpolate(flat) weight: f32,
#endif
    @location(1) extrude: vec2<f32>,
};

const ZERO: f32 = 1.0 / 255.0 / 16.0;
const GAUSS_COEF: f32 = 0.3989422804014327;

@vertex
fn main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;

    let drawable = drawableVector[globalIndex.value];

#ifdef ROW_INLINE
    let row = Row(0u, drawable.inline_row, drawable.inline_row);
#else
#ifdef FEATURE_ROWS
    let row = load_row(in.feature, ROW_QUADS);
#else
    let row = 0u;
#endif
#endif
    let weight = paint_float(props.weight, row, ROW_WEIGHT, drawable.weight_t);
    let radius = paint_float(props.radius, row, ROW_RADIUS, drawable.radius_t);

    let pos = vec2<f32>(f32(in.pos.x), f32(in.pos.y));
",
            $extrude,
            r"

    let S = sqrt(-2.0 * log(ZERO / (max(weight, ZERO) * max(props.intensity, ZERO) * GAUSS_COEF))) / 3.0;
    let extrude = S * unscaled_extrude;
    let scaled_extrude = extrude * radius * drawable.extrude_scale;

    let base = floor(pos * 0.5);
    let projection = projectionVector[globalIndex.value];
    // Over terrain, the kernel lies flat at the height of the ground under
    // its center. The ground in front of it doesn't hide it: its density
    // adds up in screen space.
#ifdef TERRAIN
    let ele = in.ground_height;
#else
    let ele = 0.0;
#endif
#ifdef PROJECTION_GLOBE
    let center_vector = projectToSphere(base, vec2<f32>(0.0, 0.0), projection);
    let corner_vector = globeRotateVector(center_vector, extrude * radius * drawable.globe_extrude_scale, projection);
    out.position = interpolateProjection(base + scaled_extrude, corner_vector, ele, projection);
#else
    out.position = drawable.matrix * vec4<f32>(base + scaled_extrude, ele, 1.0);
#endif
#ifdef ROW_WEIGHT
    out.weight = weight;
#endif
    out.extrude = extrude;

    return out;
}
"
        )
    };
}

const FRAGMENT: &str = r"
struct FragmentInput {
#ifdef ROW_WEIGHT
    @location(0) @interpolate(flat) weight: f32,
#endif
    @location(1) extrude: vec2<f32>,
};

const GAUSS_COEF: f32 = 0.3989422804014327;

@fragment
fn main(in: FragmentInput) -> @location(0) vec4<f32> {
    let d = -0.5 * 3.0 * 3.0 * dot(in.extrude, in.extrude);
#ifdef ROW_WEIGHT
    let weight = in.weight;
#else
    let weight = props.weight;
#endif
    let val = weight * props.intensity * GAUSS_COEF * exp(d);
    return vec4<f32>(val, 1.0, 1.0, 1.0);
}
";

pub(crate) const HEATMAP: WgslSource = WgslSource {
    vertex: Some(vertex!(
        texture,
        "    let unscaled_extrude = fma(vec2<f32>(f32(in.pos.x & 1), f32(in.pos.y & 1)), vec2<f32>(2.0, 2.0), vec2<f32>(-1.0, -1.0));"
    )),
    fragment: Some(FRAGMENT),
    prelude: None,
};

pub(crate) const HEATMAP_ROW_BUFFER: WgslSource = WgslSource {
    vertex: Some(vertex!(
        buffer,
        "    let unscaled_extrude = fma(vec2<f32>(f32(in.pos.x & 1), f32(in.pos.y & 1)), vec2<f32>(2.0, 2.0), vec2<f32>(-1.0, -1.0));"
    )),
    fragment: Some(FRAGMENT),
    prelude: None,
};

pub(crate) const HEATMAP_GRID: WgslSource = WgslSource {
    vertex: Some(vertex!(texture, "    let unscaled_extrude = in.extrude;")),
    fragment: Some(FRAGMENT),
    prelude: None,
};

pub(crate) const HEATMAP_GRID_ROW_BUFFER: WgslSource = WgslSource {
    vertex: Some(vertex!(buffer, "    let unscaled_extrude = in.extrude;")),
    fragment: Some(FRAGMENT),
    prelude: None,
};

pub(crate) const HEATMAP_TEXTURE: WgslSource = WgslSource {
    vertex: Some(
        r"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) tex_coord: vec2<f32>,
};

@vertex
fn main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;

    let quad_pos = vec2<f32>(f32(in.pos.x), f32(in.pos.y));
    let scaled = quad_pos * paintParams.world_size;

    out.position = ubo.matrix * vec4<f32>(scaled, 0.0, 1.0);
    out.tex_coord = quad_pos;

    return out;
}
",
    ),
    fragment: Some(
        r"
struct FragmentInput {
    @location(0) tex_coord: vec2<f32>,
};

@fragment
fn main(in: FragmentInput) -> @location(0) vec4<f32> {
    let t = textureSample(image, image_sampler, in.tex_coord).r;
    let color = textureSample(color_ramp, color_ramp_sampler, vec2<f32>(t, 0.5));
    return color * ubo.opacity;
}
",
    ),
    prelude: None,
};
