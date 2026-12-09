//! Spike: the HLSL of the lines' programs for Vulkan and D3D12, with their
//! variants as constants (`mln_hlsl`), and the stages that `tools/hlsl`
//! compiles from it ahead of time.

use mln_gfx::shaders::source::{CompiledStages, HlslSource};

/// The plain and dashed lines' shared vertex math: the extrusion, offset and
/// projection of a vertex, its gamma scale and its normal.
macro_rules! line_vertex_common {
    () => {
        r"
// The maximum allowed miter limit is 2.0 at the moment. The extrude normal is stored in a byte (-128..127). We scale
// regular normals up to length 63, but there are also special normals that have a bigger length (of up to 126 in this
// case).
#define LINE_NORMAL_SCALE (1.0 / 63.0)

struct LineVertex {
    float4 position;
    float2 normal;
    float2 width2;
    float gamma_scale;
    float tile_x;
};

LineVertex line_vertex(int2 a_pos_normal, uint4 a_data, int2 a_offset_normal, float gapwidth, float offset, float width,
                       float ratio, column_major float4x4 m) {
    LineVertex v = (LineVertex)0;
    // the distance over which the line edge fades out. Retina devices need a smaller distance to avoid aliasing.
    float ANTIALIASING = 1.0 / DEVICE_PIXEL_RATIO / 2.0;

    float2 a_extrude = float2(a_data.xy) - 128.0;
    float2 pos_normal = float2(a_pos_normal);
    float2 pos = floor(pos_normal * 0.5);

    // x is 1 if it's a round cap, 0 otherwise; y is 1 if the normal points up, and -1 if it points down. We store these
    // in the least significant bit of a_pos_normal.
    float2 normal = pos_normal - 2.0 * pos;
    normal.y = normal.y * 2.0 - 1.0;
    v.normal = normal;

    float halfwidth = width / 2.0;
    float inset = gapwidth + (gapwidth > 0.0 ? ANTIALIASING : 0.0);
    float outset = gapwidth + halfwidth * (gapwidth > 0.0 ? 2.0 : 1.0) + (halfwidth == 0.0 ? 0.0 : ANTIALIASING);

    // Scale the extrusion vector down to a normal and then up by the line width of this vertex.
    float2 dist = outset * a_extrude * LINE_NORMAL_SCALE;

    // Offset the line to the side: along the miter vector of a join, which every vertex of the join shares, and the
    // vertex's normal elsewhere.
    float2 offset2 = offset * float2(a_offset_normal) * LINE_NORMAL_SCALE * normal.y;

    float4 projected_extrude;
    if (PROJECTION_GLOBE) {
        float adjustedThickness = projectLineThickness(pos.y, MLN_PROJECTION);
        float4 projected_no_extrude = projectTile(pos + offset2 / ratio * adjustedThickness, MLN_PROJECTION);
        float2 extrudedPos = pos + (offset2 + dist) / ratio * adjustedThickness;
        v.position = projectTile(extrudedPos, MLN_PROJECTION);
        v.tile_x = antimeridianClipX(extrudedPos, MLN_PROJECTION);
        projected_extrude = v.position - projected_no_extrude;
    } else {
        projected_extrude = mul(m, float4(dist / ratio, 0.0, 0.0));
        v.position = applyLayerDepth(mul(m, float4(pos + offset2 / ratio, 0.0, 1.0)) + projected_extrude, MLN_PROJECTION);
    }

    // calculate how much the perspective view squishes or stretches the extrude
    float extrude_length_without_perspective = length(dist);
    float extrude_length_with_perspective = length(projected_extrude.xy / v.position.w * paintParams.units_to_pixels);
    v.gamma_scale = extrude_length_without_perspective / extrude_length_with_perspective;
    v.width2 = float2(outset, inset);
    return v;
}
"
    };
}

pub(crate) const LINE: HlslSource = HlslSource {
    shared: r"
struct VertexOutput {
    float4 position : SV_Position;
    [[vk::location(0)]] float2 v_normal : LOC0;
    [[vk::location(1)]] float2 v_width2 : LOC1;
    [[vk::location(2)]] float v_gamma_scale : LOC2;
    [[vk::location(3)]] float4 v_color : LOC3;
    [[vk::location(4)]] float v_blur : LOC4;
    [[vk::location(5)]] float v_opacity : LOC5;
    [[vk::location(6)]] float v_tile_x : LOC6;
};
",
    vertex: concat!(
        line_vertex_common!(),
        r"
VertexOutput main(VertexInput input) {
    VertexOutput output = (VertexOutput)0;
    if (!HAS_UNIFORM_u_color) {
        output.v_color = unpack_mix_color(input.a_color, MLN_ELEM(drawableVector).color_t);
    }
    if (!HAS_UNIFORM_u_blur) {
        output.v_blur = unpack_mix_float(input.a_blur, MLN_ELEM(drawableVector).blur_t);
    }
    if (!HAS_UNIFORM_u_opacity) {
        output.v_opacity = unpack_mix_float(input.a_opacity, MLN_ELEM(drawableVector).opacity_t);
    }
    float gapwidth = (HAS_UNIFORM_u_gapwidth ? props.gapwidth
                                             : unpack_mix_float(input.a_gapwidth, MLN_ELEM(drawableVector).gapwidth_t)) / 2.0;
    float offset = (HAS_UNIFORM_u_offset ? props.offset
                                         : unpack_mix_float(input.a_offset, MLN_ELEM(drawableVector).offset_t)) * -1.0;
    float width = HAS_UNIFORM_u_width ? props.width : unpack_mix_float(input.a_width, MLN_ELEM(drawableVector).width_t);

    LineVertex v = line_vertex(input.a_pos_normal, input.a_data, input.a_offset_normal, gapwidth, offset, width,
                               MLN_ELEM(drawableVector).ratio, MLN_ELEM(drawableVector).matrix);
    output.position = v.position;
    output.v_normal = v.normal;
    output.v_width2 = v.width2;
    output.v_gamma_scale = v.gamma_scale;
    output.v_tile_x = v.tile_x;
    return output;
}
"
    ),
    fragment: r"
float4 main(VertexOutput input) : SV_Target0 {
    if (PROJECTION_GLOBE && clippedAtAntimeridian(input.v_tile_x)) {
        discard;
    }
    float4 color = HAS_UNIFORM_u_color ? props.color : input.v_color;
    float blur = HAS_UNIFORM_u_blur ? props.blur : input.v_blur;
    float opacity = HAS_UNIFORM_u_opacity ? props.opacity : input.v_opacity;

    // Calculate the distance of the pixel from the line in pixels.
    float dist = length(input.v_normal) * input.v_width2.x;

    // Calculate the antialiasing fade factor. This is either when fading in the line in case of an offset line
    // (v_width2.y) or when fading out (v_width2.x).
    float blur2 = (blur + 1.0 / DEVICE_PIXEL_RATIO) * input.v_gamma_scale;
    float alpha = clamp(min(dist - (input.v_width2.y - blur2), input.v_width2.x - dist) / blur2, 0.0, 1.0);
    return color * (alpha * opacity);
}
",
    spirv: CompiledStages::spirv(
        include_bytes!("hlsl/LineShader.vert.spv"),
        include_bytes!("hlsl/LineShader.frag.spv"),
    ),
    dxil: CompiledStages::dxil(
        include_bytes!("hlsl/LineShader.vert.dxil"),
        include_bytes!("hlsl/LineShader.frag.dxil"),
    ),
};

pub(crate) const LINE_SDF: HlslSource = HlslSource {
    shared: r"
struct VertexOutput {
    float4 position : SV_Position;
    [[vk::location(0)]] float2 v_normal : LOC0;
    [[vk::location(1)]] float2 v_width2 : LOC1;
    [[vk::location(2)]] float v_gamma_scale : LOC2;
    [[vk::location(3)]] float2 v_tex_a : LOC3;
    [[vk::location(4)]] float2 v_tex_b : LOC4;
    [[vk::location(5)]] float4 v_color : LOC5;
    [[vk::location(6)]] float v_blur : LOC6;
    [[vk::location(7)]] float v_opacity : LOC7;
    [[vk::location(8)]] float v_floorwidth : LOC8;
    [[vk::location(9)]] float v_tile_x : LOC9;
    [[vk::location(10)]] nointerpolation float v_dash_width : LOC10;
};
",
    vertex: concat!(
        line_vertex_common!(),
        r"
VertexOutput main(VertexInput input) {
    VertexOutput output = (VertexOutput)0;
    if (!HAS_UNIFORM_u_color) {
        output.v_color = unpack_mix_color(input.a_color, MLN_ELEM(drawableVector).color_t);
    }
    if (!HAS_UNIFORM_u_blur) {
        output.v_blur = unpack_mix_float(input.a_blur, MLN_ELEM(drawableVector).blur_t);
    }
    if (!HAS_UNIFORM_u_opacity) {
        output.v_opacity = unpack_mix_float(input.a_opacity, MLN_ELEM(drawableVector).opacity_t);
    }
    float floorwidth = props.floorwidth;
    if (!HAS_UNIFORM_u_floorwidth) {
        floorwidth = unpack_mix_float(input.a_floorwidth, MLN_ELEM(drawableVector).floorwidth_t);
        output.v_floorwidth = floorwidth;
    }
    float gapwidth = (HAS_UNIFORM_u_gapwidth ? props.gapwidth
                                             : unpack_mix_float(input.a_gapwidth, MLN_ELEM(drawableVector).gapwidth_t)) / 2.0;
    float offset = (HAS_UNIFORM_u_offset ? props.offset
                                         : unpack_mix_float(input.a_offset, MLN_ELEM(drawableVector).offset_t)) * -1.0;
    float width = HAS_UNIFORM_u_width ? props.width : unpack_mix_float(input.a_width, MLN_ELEM(drawableVector).width_t);

    LineVertex v = line_vertex(input.a_pos_normal, input.a_data, input.a_offset_normal, gapwidth, offset, width,
                               MLN_ELEM(drawableVector).ratio, MLN_ELEM(drawableVector).matrix);
    output.position = v.position;
    output.v_normal = v.normal;
    output.v_width2 = v.width2;
    output.v_gamma_scale = v.gamma_scale;
    output.v_tile_x = v.tile_x;

    const float LINE_DISTANCE_SCALE = 2.0;
    float4 data = float4(input.a_data);
    float linesofar = (floor(data.z / 4.0) + data.w * 64.0) * LINE_DISTANCE_SCALE;

    float2 patternscale_a = MLN_ELEM(drawableVector).patternscale_a;
    float2 patternscale_b = MLN_ELEM(drawableVector).patternscale_b;
    float tex_y_a = MLN_ELEM(drawableVector).tex_y_a;
    float tex_y_b = MLN_ELEM(drawableVector).tex_y_b;
    if (!HAS_UNIFORM_u_dasharray) {
        // The dash attribute: the pattern's middle row, row span and length.
        float4 dasharray = input.a_dasharray;
        float atlas_height = MLN_ELEM(drawableVector).atlas_height;
        patternscale_a = float2(patternscale_a.x / dasharray.z, -dasharray.y / 2.0 / atlas_height);
        patternscale_b = float2(patternscale_b.x / dasharray.z, patternscale_a.y);
        tex_y_a = (dasharray.x + 0.5) / atlas_height;
        tex_y_b = tex_y_a;
        output.v_dash_width = dasharray.z;
    }
    output.v_tex_a = float2(linesofar * patternscale_a.x / floorwidth, v.normal.y * patternscale_a.y + tex_y_a);
    output.v_tex_b = float2(linesofar * patternscale_b.x / floorwidth, v.normal.y * patternscale_b.y + tex_y_b);
    return output;
}
"
    ),
    fragment: r"
float4 main(VertexOutput input) : SV_Target0 {
    if (PROJECTION_GLOBE && clippedAtAntimeridian(input.v_tile_x)) {
        discard;
    }
    float4 color = HAS_UNIFORM_u_color ? props.color : input.v_color;
    float blur = HAS_UNIFORM_u_blur ? props.blur : input.v_blur;
    float opacity = HAS_UNIFORM_u_opacity ? props.opacity : input.v_opacity;
    float floorwidth = HAS_UNIFORM_u_floorwidth ? props.floorwidth : input.v_floorwidth;

    // Calculate the distance of the pixel from the line in pixels.
    float dist = length(input.v_normal) * input.v_width2.x;

    // Calculate the antialiasing fade factor. This is either when fading in the line in case of an offset line
    // (v_width2.y) or when fading out (v_width2.x).
    float blur2 = (blur + 1.0 / DEVICE_PIXEL_RATIO) * input.v_gamma_scale;

    float sdfdist_a = mln_sample(image, input.v_tex_a).a;
    float sdfdist_b = mln_sample(image, input.v_tex_b).a;
    float sdfdist = lerp(sdfdist_a, sdfdist_b, MLN_ELEM(tilePropsVector).mix);
    float sdfgamma = MLN_ELEM(tilePropsVector).sdfgamma;
    if (!HAS_UNIFORM_u_dasharray) {
        sdfgamma /= input.v_dash_width;
    }
    float alpha = clamp(min(dist - (input.v_width2.y - blur2), input.v_width2.x - dist) / blur2, 0.0, 1.0) *
                  smoothstep(0.5 - sdfgamma / floorwidth, 0.5 + sdfgamma / floorwidth, sdfdist);
    return color * (alpha * opacity);
}
",
    spirv: CompiledStages::spirv(
        include_bytes!("hlsl/LineSDFShader.vert.spv"),
        include_bytes!("hlsl/LineSDFShader.frag.spv"),
    ),
    dxil: CompiledStages::dxil(
        include_bytes!("hlsl/LineSDFShader.vert.dxil"),
        include_bytes!("hlsl/LineSDFShader.frag.dxil"),
    ),
};
