//! The engine's HLSL helpers, which every program's stages start with: the
//! GLSL prelude's, with its `#ifdef`s as branches on the variant's
//! constants. The spike ports what the line programs call.

/// The helpers of both stages.
pub(crate) const COMMON: &str = r"
static const float PI = 3.141592653589793;
#define M_PI 3.1415926535897932384626433832795

// GLSL's mod, x - y * floor(x / y), where HLSL's fmod truncates.
float glsl_mod(float x, float y) {
    return x - y * floor(x / y);
}

// Samples with an explicit LOD bias of 0 in SPIR-V: Adreno 6xx drivers can
// lose the device on implicit-LOD sampling.
#ifdef MLN_SPIRV
#define mln_sample(name, uv) name##_texture.SampleBias(name##_sampler, uv, 0.0)
#else
#define mln_sample(name, uv) name##_texture.Sample(name##_sampler, uv)
#endif

// The line fragments beyond the zoom 0 tile's X extent; see antimeridianClipX.
bool clippedAtAntimeridian(float tileX) {
    return tileX < 0.0 || tileX >= 8192.0;
}
";

/// The helpers of vertex stages.
pub(crate) const VERTEX: &str = r"
// Unpack a pair of values that have been packed into a single float: floor(input[0]) * 256 + input[1].
float2 unpack_float(const float packedValue) {
    int packedIntValue = int(packedValue);
    int v0 = packedIntValue / 256;
    return float2(v0, packedIntValue - v0 * 256);
}

float4 decode_color(const float2 encodedColor) {
    return float4(unpack_float(encodedColor[0]) / 255.0, unpack_float(encodedColor[1]) / 255.0);
}

float unpack_mix_float(const float2 packedValue, const float t) {
    return lerp(packedValue[0], packedValue[1], t);
}

float4 unpack_mix_color(const float4 packedColors, const float t) {
    float4 minColor = decode_color(float2(packedColors[0], packedColors[1]));
    float4 maxColor = decode_color(float2(packedColors[2], packedColors[3]));
    return lerp(minColor, maxColor, t);
}

#define GLOBE_POLE_NORTH_Y -32767.5
#define GLOBE_POLE_SOUTH_Y 32766.5
#define GLOBE_RADIUS 6371008.8
#define GLOBE_ANCHOR 4096.0

float globeExpm1(float x) {
    return abs(x) < 0.01 ? x * (1.0 + x * (0.5 + x * (1.0 / 6.0 + x * (1.0 / 24.0)))) : exp(x) - 1.0;
}

float2 globeSinVersin(float a) {
    float a2 = a * a;
    float sin_a = a * (1.0 - a2 / 6.0 * (1.0 - a2 / 20.0));
    float versin_a = a2 * 0.5 * (1.0 - a2 / 12.0 * (1.0 - a2 / 30.0));
    if (abs(a) >= 0.1) {
        float half_sin = sin(a * 0.5);
        sin_a = sin(a);
        versin_a = 2.0 * half_sin * half_sin;
    }
    return float2(sin_a, versin_a);
}

float2 globeHalfTangentSinVersin(float t) {
    return float2(2.0 * t, 2.0 * t * t) / (1.0 + t * t);
}

float2 globeTurn(float2 sc, float2 turn) {
    return float2(sc.y * turn.x - sc.x * turn.y, -sc.x * turn.x - sc.y * turn.y);
}

float3 projectToSphere(float2 translatedPos, float2 rawPos, ProjectionUBO projection) {
    float2 d = translatedPos - GLOBE_ANCHOR;
    float4 anchor = projection.anchor_angles;
    float d_lng = d.x * projection.tile_mercator_coords.z * (2.0 * M_PI);
    float e = globeExpm1(d.y * projection.tile_mercator_coords.w * (-2.0 * M_PI));
    float half_d_lat_tan = anchor.w * e / (2.0 + (1.0 + anchor.z) * e);
    float2 lng = globeTurn(anchor.xy, globeSinVersin(d_lng));
    float2 lat = globeTurn(anchor.zw, globeHalfTangentSinVersin(half_d_lat_tan));
    float cos_lat = anchor.w + lat.y;
    float3 offset = float3(lng.x * cos_lat + anchor.x * lat.y, lat.x, lng.y * cos_lat + anchor.y * lat.y);
    if (rawPos.y < GLOBE_POLE_NORTH_Y) {
        offset = float3(0.0, 1.0, 0.0) - projection.anchor.xyz;
    }
    if (rawPos.y > GLOBE_POLE_SOUTH_Y) {
        offset = float3(0.0, -1.0, 0.0) - projection.anchor.xyz;
    }
    return offset;
}

float circumferenceRatioAtTileY(float tileY, ProjectionUBO projection) {
    float mercator_pos_y = projection.tile_mercator_coords.y + projection.tile_mercator_coords.w * tileY;
    float t = exp(M_PI - (mercator_pos_y * M_PI * 2.0));
    return (2.0 * t) / (t * t + 1.0);
}

float globeComputeClippingZ(float3 offset, ProjectionUBO projection) {
    return 1.0 - (dot(offset, projection.clipping_plane.xyz) + projection.anchor.w);
}

float3 globeElevate(float3 offset, float elevation, ProjectionUBO projection) {
    return offset + (projection.anchor.xyz + offset) * (elevation / GLOBE_RADIUS);
}

float4 interpolateProjection(float2 posInTile, float3 sphereOffset, float elevation, ProjectionUBO projection) {
    float3 elevatedOffset = globeElevate(sphereOffset, elevation, projection);
    float4 globePosition = mul(projection.matrix, float4(elevatedOffset, 1.0));
    globePosition.z = globeComputeClippingZ(elevatedOffset, projection) * globePosition.w - projection.depth_offset;
    if (projection.projection_transition > 0.999) {
        return globePosition;
    }
    float4 flatPosition = mul(projection.fallback_matrix, float4(posInTile, elevation, 1.0));
    const float z_globeness_threshold = 0.2;
    float4 result = globePosition;
    result.z = lerp(0.0, globePosition.z, clamp((projection.projection_transition - z_globeness_threshold) / (1.0 - z_globeness_threshold), 0.0, 1.0));
    result.xyw = lerp(flatPosition.xyw, globePosition.xyw, projection.projection_transition);
    if ((posInTile.y < GLOBE_POLE_NORTH_Y) || (posInTile.y > GLOBE_POLE_SOUTH_Y)) {
        result = globePosition;
        const float poles_hidden_anim_percentage = 0.02;
        result.z = lerp(globePosition.z, 100.0, pow(max((1.0 - projection.projection_transition) / poles_hidden_anim_percentage, 0.0), 8.0));
    }
    return result;
}

// On non-globe projections, `projection.depth_offset` carries a 2D read-only layer's depth in (0, 1) when the draw
// uses a fixed [0, 1] viewport instead of a per-layer depth range, and 0.0 when the projection matrix's own Z stays.
float4 applyLayerDepth(float4 position, ProjectionUBO projection) {
    if (!PROJECTION_GLOBE && CLIP_LAYER_DEPTH && projection.depth_offset > 0.0) {
        position.z = projection.depth_offset * position.w;
    }
    return position;
}

float4 projectTile(float2 pos, ProjectionUBO projection) {
    if (PROJECTION_GLOBE) {
        return interpolateProjection(pos, projectToSphere(pos + projection.translate, float2(0.0, 0.0), projection), 0.0, projection);
    }
    return applyLayerDepth(mul(projection.matrix, float4(pos, 0.0, 1.0)), projection);
}

float projectLineThickness(float tileY, ProjectionUBO projection) {
    if (!PROJECTION_GLOBE) {
        return 1.0;
    }
    float thickness = 1.0 / circumferenceRatioAtTileY(tileY, projection);
    if (projection.projection_transition < 0.999) {
        return lerp(1.0, thickness, projection.projection_transition);
    }
    return thickness;
}

// The zoom 0 tile's buffer wraps around the planet onto the tile itself, so the line shaders discard the fragments
// beyond its X extent; every other tile hands on a value inside it.
float antimeridianClipX(float2 posInTile, ProjectionUBO projection) {
    return projection.tile_mercator_coords.z * 8192.0 >= 1.0 ? posInTile.x : 0.0;
}
";
