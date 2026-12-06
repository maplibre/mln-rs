//! Metal Shading Language shader for `org.maplibre.building`.

pub(crate) const SOURCE: &str = r"
float3 light_at(const float2 pos, device const ProjectionUBO& projection, device const BuildingPropsUBO& props) {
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

struct FragmentStage {
    float4 position [[position, invariant]];
    half4 color;
};

FragmentStage vertex vertexMain(thread const VertexStage vertx [[stage_in]] MLN_VERTEX_BINDINGS) {
    device const BuildingDrawableUBO& drawable = drawableVector[uboIndex];
    device const ProjectionUBO& projection = projectionVector[uboIndex];

#if defined(HAS_UNIFORM_u_height)
    const float heightValue = max(props.height, 0.0);
#else
    const float heightValue = max(unpack_mix_float(vertx.height, drawable.height_t), 0.0);
#endif

#if defined(HAS_UNIFORM_u_base)
    const float baseValue = max(props.base, 0.0);
#else
    const float baseValue = max(unpack_mix_float(vertx.base, drawable.base_t), 0.0);
#endif

#if defined(HAS_UNIFORM_u_roof_height)
    const float roofHeightProp = max(props.roof_height, 0.0);
#else
    const float roofHeightProp = max(unpack_mix_float(vertx.roof_height, drawable.roof_height_t), 0.0);
#endif

#if defined(HAS_UNIFORM_u_roof_angle)
    const float roofAngleProp = clamp(props.roof_angle, 0.0, 89.0);
#else
    const float roofAngleProp = clamp(unpack_mix_float(vertx.roof_angle, drawable.roof_angle_t), 0.0, 89.0);
#endif

#if defined(HAS_UNIFORM_u_color)
    const float4 wallColor = props.color;
#else
    const float4 wallColor = unpack_mix_color(vertx.color, drawable.color_t);
#endif

#if defined(HAS_UNIFORM_u_roof_color)
    const float4 roofColor = props.roof_color;
#else
    const float4 roofColor = unpack_mix_color(vertx.roof_color, drawable.roof_color_t);
#endif

#if defined(HAS_UNIFORM_u_vertical_gradient)
    const float verticalGradient = clamp(props.vertical_gradient, 0.0, 1.0);
#else
    const float verticalGradient = clamp(unpack_mix_float(vertx.vertical_gradient, drawable.vertical_gradient_t), 0.0, 1.0);
#endif

    const float run = vertx.pos.z;
    const float mtu = drawable.meters_per_tile_unit;
    const float rawRoofHeight = roofAngleProp > 0.0
        ? tan(roofAngleProp * 0.017453292519943295) * run * mtu
        : roofHeightProp;
    const float roofHeight = clamp(rawRoofHeight, 0.0, max(heightValue - baseValue, 0.0));
    const float wallTop = max(baseValue, heightValue - roofHeight);

    const float n = vertx.roof.x;
    const float kind = vertx.roof.y;
    const bool isWallBottom = kind < 0.5;
    const bool isWall = kind < 1.5;
    const bool isUnderside = kind > 2.5;

#if defined(TERRAIN)
    const float ele = vertx.ground_height;
    const float baseZ = baseValue + ele - (baseValue > 0.0 ? 0.0 : 10.0);
    const float z = isWallBottom ? baseZ : (wallTop + n * roofHeight + ele);
#else
    const float z = isWallBottom ? baseValue : (wallTop + n * roofHeight);
#endif

    const float4 position = projectTileFor3D(vertx.pos.xy, z, projection);

    float3 normal;
    if (isWall) {
        normal = float3(vertx.roof.z, vertx.roof.w, 0.0);
    } else {
        const float rise = mtu > 0.0 ? (roofHeight / mtu) : 0.0;
        const float3 roofN = normalize(float3(-rise * vertx.roof.z, -rise * vertx.roof.w, 1.0));
        normal = isUnderside ? -roofN : roofN;
    }

    const float3 light = light_at(vertx.pos.xy, projection, props);
    const float3 mirroredLight = float3(-light.x, -light.y, light.z);
    const float directionalFraction = clamp(dot(normal, mirroredLight), 0.0, 1.0);

    float gradient = 1.0;
    if (isWall) {
        const float t = isWallBottom ? 0.0 : 1.0;
        const float fMin = mix(0.7, 0.98, 1.0 - props.light_intensity);
        const float factor = clamp((t + baseValue) * sqrt(heightValue / 150.0), fMin, 1.0);
        gradient = (1.0 - verticalGradient) + verticalGradient * factor;
    }

    const float4 surfaceColor = isWall ? wallColor : roofColor;
    const float luminance = surfaceColor.r * 0.2126 + surfaceColor.g * 0.7152 + surfaceColor.b * 0.0722;
    const float3 ambient = surfaceColor.rgb + float3(0.03, 0.03, 0.03);
    const float minDirectional = 1.0 - props.light_intensity;
    const float maxDirectional = max(1.0 - luminance + props.light_intensity, 1.0);
    const float directional = mix(minDirectional, maxDirectional, directionalFraction) * gradient;

    const float3 lightColor = float3(props.light_color);
    const float3 minLight = mix(0.0, 0.3, 1.0 - lightColor);
    const float3 lit = clamp(ambient * directional * lightColor, minLight, 1.0);

    return {
        .position = position,
        .color = half4(float4(lit, 1.0) * props.opacity),
    };
}

half4 fragment fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {
    return in.color;
}
";
