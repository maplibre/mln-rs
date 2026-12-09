//! The GLSL (for Vulkan, D3D12, OpenGL, and OpenGL ES) of the heatmaps'
//! programs.

use mln_engine::draw::rows::glsl::feature_rows;
use mln_gfx::shaders::block::UniformBlock;
use mln_gfx::shaders::source::Precision::Low;
use mln_gfx::shaders::source::{GlslEsDeclarations, GlslEsSource, GlslSource};

use super::ubo::HeatmapDrawableUBO;

/// The precisions of the heatmaps' values.
const HEATMAP_DECLARATIONS: GlslEsDeclarations = GlslEsDeclarations {
    members: &[(HeatmapDrawableUBO::BLOCK, Low, &["weight_t", "radius_t"])],
    attributes: &[],
    highp_samplers: &["feature_rows"],
};

/// The row's layout, which a draw bakes into its pipeline: how many quads a
/// row has, and where each property's values are in it, the key's
/// `ROW_<NAME>`, as `<NAME>_OFFSET`, or `NOT_IN_ROW` where the property takes
/// the layer's value. The draw's key sets the `ROW_<NAME>` of its layout
/// (`layer::heatmap_rows`), which the stages test for whether the
/// property varies by feature.
macro_rules! row_constants {
    () => {
        r"
#ifndef ROW_QUADS
#define ROW_QUADS 1u
#endif
#ifdef ROW_WEIGHT
#define WEIGHT_OFFSET ROW_WEIGHT
#else
#define WEIGHT_OFFSET 0xffffffffu
#endif
#ifdef ROW_RADIUS
#define RADIUS_OFFSET ROW_RADIUS
#else
#define RADIUS_OFFSET 0xffffffffu
#endif
"
    };
}

/// The kernels' vertex stage, which reads the rows as `$rows` does.
macro_rules! vertex {
    ($rows:tt, $extrude:literal) => {
        concat!(
            feature_rows!($rows),
            row_constants!(),
            r#"

// Effective "0" in the kernel density texture to adjust the kernel size to;
// this empirically chosen number minimizes artifacts on overlapping kernels
// for typical heatmap cases (assuming clustered source)
const highp float ZERO = 1.0 / 255.0 / 16.0;

// Gaussian kernel coefficient: 1 / sqrt(2 * PI)
#define GAUSS_COEF 0.3989422804014327

#ifdef ROW_WEIGHT
// The kernel's weight: the same at each of its corners.
MLN_LOC(0) flat out highp float v_weight;
#endif
MLN_LOC(1) out vec2 v_extrude;

void main() {
#if defined(ROW_INLINE)
    Row row = Row(0u, MLN_ELEM(drawableVector).inline_row, MLN_ELEM(drawableVector).inline_row);
#elif defined(FEATURE_ROWS)
    Row row = load_row(a_feature, ROW_QUADS);
#else
    highp uint row = 0u;
#endif
    highp float weight = paint_float(props.weight, row, WEIGHT_OFFSET,
                                     MLN_ELEM(drawableVector).weight_t);
    mediump float radius = paint_float(props.radius, row, RADIUS_OFFSET,
                                       MLN_ELEM(drawableVector).radius_t);

"#,
            $extrude,
            r#"

    // This 'extrude' comes in ranging from [-1, -1], to [1, 1].  We'll use
    // it to produce the vertices of a square mesh framing the point feature
    // we're adding to the kernel density texture.  We'll also pass it as
    // a varying, so that the fragment shader can determine the distance of
    // each fragment from the point feature.
    // Before we do so, we need to scale it up sufficiently so that the
    // kernel falls effectively to zero at the edge of the mesh.
    // That is, we want to know S such that
    // weight * intensity * GAUSS_COEF * exp(-0.5 * 3.0^2 * S^2) == ZERO
    // Which solves to:
    // S = sqrt(-2.0 * log(ZERO / (weight * intensity * GAUSS_COEF))) / 3.0
    float S = sqrt(-2.0 * log(ZERO / (max(weight, ZERO) * max(props.intensity, ZERO) * GAUSS_COEF))) / 3.0;

    // Pass the varying in units of radius
    vec2 extrude = S * unscaled_extrude;

    // Scale by radius and the zoom-based scale factor to produce actual
    // mesh position
    vec2 scaled_extrude = extrude * radius * MLN_ELEM(drawableVector).extrude_scale;

    // multiply a_pos by 0.5, since we had it * 2 in order to sneak
    // in extrusion data
    vec2 circle_center = floor(vec2(a_pos) * 0.5);
    // Over terrain, the kernel lies flat at the height of the ground under
    // its center. The ground in front of it doesn't hide it: its density
    // adds up in screen space.
#ifdef TERRAIN
    highp float ele = a_ground_height;
#else
    highp float ele = 0.0;
#endif
#ifdef PROJECTION_GLOBE
    vec3 center_vector = projectToSphere(circle_center, vec2(0.0, 0.0));
    vec3 corner_vector = globeRotateVector(center_vector, extrude * radius * MLN_ELEM(drawableVector).globe_extrude_scale);
    gl_Position = interpolateProjection(circle_center + scaled_extrude, corner_vector, ele);
#else
    gl_Position = MLN_ELEM(drawableVector).matrix * vec4(circle_center + scaled_extrude, ele, 1.0);
#endif

#ifdef ROW_WEIGHT
    v_weight = weight;
#endif
    v_extrude = extrude;
}
"#
        )
    };
}

const FRAGMENT: &str = r"

// Gaussian kernel coefficient: 1 / sqrt(2 * PI)
#define GAUSS_COEF 0.3989422804014327

#ifdef ROW_WEIGHT
MLN_LOC(0) flat in highp float v_weight;
#endif
MLN_LOC(1) in vec2 v_extrude;

void main() {
    // Kernel density estimation with a Gaussian kernel of size 5x5
    float d = -0.5 * 3.0 * 3.0 * dot(v_extrude, v_extrude);
#ifdef ROW_WEIGHT
    highp float weight = v_weight;
#else
    highp float weight = props.weight;
#endif
    float val = weight * props.intensity * GAUSS_COEF * exp(d);

    fragColor = vec4(val, 1.0, 1.0, 1.0);
}
";

pub(crate) const HEATMAP: GlslSource = GlslSource {
    vertex: vertex!(texture, "    vec2 unscaled_extrude = mod(vec2(a_pos), 2.0) * 2.0 - 1.0;"),
    fragment: FRAGMENT,
};

pub(crate) const HEATMAP_ES: GlslEsSource = HEATMAP.es(&HEATMAP_DECLARATIONS);

pub(crate) const HEATMAP_ROW_BUFFER: GlslSource = GlslSource {
    vertex: vertex!(buffer, "    vec2 unscaled_extrude = mod(vec2(a_pos), 2.0) * 2.0 - 1.0;"),
    fragment: FRAGMENT,
};

pub(crate) const HEATMAP_GRID: GlslSource =
    GlslSource { vertex: vertex!(texture, "    vec2 unscaled_extrude = a_extrude;"), fragment: FRAGMENT };

pub(crate) const HEATMAP_GRID_ES: GlslEsSource = HEATMAP_GRID.es(&HEATMAP_DECLARATIONS);

pub(crate) const HEATMAP_GRID_ROW_BUFFER: GlslSource =
    GlslSource { vertex: vertex!(buffer, "    vec2 unscaled_extrude = a_extrude;"), fragment: FRAGMENT };

pub(crate) const HEATMAP_TEXTURE: GlslSource = GlslSource {
    vertex: r"

MLN_LOC(0) out highp vec2 v_pos;

void main() {
    vec2 pos = vec2(a_pos);
    gl_Position = ubo.matrix * vec4(pos * paintParams.world_size, 0.0, 1.0);

#ifdef MLN_GL
    v_pos = vec2(pos.x, 1.0 - pos.y);
#else
    v_pos = pos;
#endif
}
",
    fragment: r"

MLN_LOC(0) in highp vec2 v_pos;

void main() {
    float t = texture(u_image, v_pos).r;
    vec4 color = texture(u_color_ramp, vec2(t, 0.5));
    fragColor = color * ubo.opacity;
}
",
};

pub(crate) const HEATMAP_TEXTURE_ES: GlslEsSource = HEATMAP_TEXTURE.es(&GlslEsDeclarations::DEFAULT);
