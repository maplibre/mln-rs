//! MSL shaders for `org.maplibre.building` (Metal backend).

pub(crate) const SOURCE: &str = r"
constant float BUILDING_PI = 3.141592653589793;

struct FragmentStage {
    float4 position [[position, invariant]];
    float4 color;
};

static float3 light_at(const float2 pos, device const ProjectionUBO& projection, device const BuildingPropsUBO& props) {
#if defined(PROJECTION_GLOBE)
    const float3 up = projection.anchor.xyz + projectToSphere(pos + projection.translate, pos, projection);
    const float3 east = normalize(float3(up.z, 0.0, -up.x));
    const float3 south = cross(east, up);
    const float3 glight = props.globe_light_position.xyz;
    const float3 turned = float3(dot(glight, east), dot(glight, south), dot(glight, up));
    return mix(props.light_position.xyz, turned, projection.projection_transition);
#else
    return props.light_position.xyz;
#endif
}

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
    const float roofAngleProp = max(props.roof_angle, 0.0);
#else
    const float roofAngleProp = max(unpack_mix_float(vertx.roof_angle, drawable.roof_angle_t), 0.0);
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
    const float verticalGradient = props.globe_light_position.w;
#else
    const float verticalGradient = clamp(unpack_mix_float(vertx.vertical_gradient, drawable.vertical_gradient_t), 0.0, 1.0);
#endif

    const float2 tilePos = vertx.pos.xy;
    const float run = vertx.pos.z;
    const float n = vertx.roof.x;
    const float kind = vertx.roof.y;
    const float gx = vertx.roof.z;
    const float gy = vertx.roof.w;

    const bool isWallBottom = kind < 0.5;
    const bool isWall = kind < 1.5;
    const bool isUnderside = kind > 2.5;

    const float mtu = drawable.meters_per_tile_unit;
    const float rawRoofHeight = roofAngleProp > 0.0
        ? tan(min(roofAngleProp, 89.0) * (BUILDING_PI / 180.0)) * run * mtu
        : roofHeightProp;
    const float roofHeight = clamp(rawRoofHeight, 0.0, max(heightValue - baseValue, 0.0));
    const float wallTop = max(baseValue, heightValue - roofHeight);

#if defined(TERRAIN)
    const float ele = vertx.ground_height;
    const float baseZ = baseValue + ele - (baseValue > 0.0 ? 0.0 : 10.0);
    const float z = isWallBottom ? baseZ : (wallTop + n * roofHeight + ele);
#else
    const float z = isWallBottom ? baseValue : (wallTop + n * roofHeight);
#endif

    const float4 position = projectTileFor3D(tilePos, z, projection);

    float3 normal;
    if (isWall) {
        normal = float3(gx, gy, 0.0);
    } else {
        const float rise = mtu > 0.0 ? roofHeight / mtu : 0.0;
        normal = normalize(float3(-rise * gx, -rise * gy, 1.0));
        if (isUnderside) {
            normal = -normal;
        }
    }

    const float3 light = light_at(tilePos, projection, props);
    const float3 mirroredLight = float3(-light.x, -light.y, light.z);
    const float directionalFraction = clamp(dot(normal, mirroredLight), 0.0, 1.0);

    const float lightIntensity = props.light_color.w;
    float gradient = 1.0;
    if (isWall) {
        const float t = isWallBottom ? 0.0 : 1.0;
        const float gradientMin = mix(0.7, 0.98, 1.0 - lightIntensity);
        const float factor = clamp((t + baseValue) * sqrt(heightValue / 150.0), gradientMin, 1.0);
        gradient = (1.0 - verticalGradient) + verticalGradient * factor;
    }

    const float4 effectiveRoofColor = roofColor.a > 0.0 ? roofColor : wallColor;
    const float4 inColor = isWall ? wallColor : effectiveRoofColor;
    const float luminance = dot(inColor.rgb, float3(0.2126, 0.7152, 0.0722));
    const float4 color = inColor + float4(0.03, 0.03, 0.03, 1.0);

    const float minDirectional = 1.0 - lightIntensity;
    const float maxDirectional = max(1.0 - luminance + lightIntensity, 1.0);
    const float directional = mix(minDirectional, maxDirectional, directionalFraction) * gradient;

    const float3 lightColor = props.light_color.rgb;
    const float3 minLight = mix(float3(0.0), float3(0.3), 1.0 - lightColor);
    const float3 lit = clamp(color.rgb * directional * lightColor, minLight, float3(1.0));

    const float opacity = props.light_position.w;
    return {
        .position = position,
        .color = float4(lit, 1.0) * opacity,
    };
}

half4 fragment fragmentMain(FragmentStage in [[stage_in]] MLN_FRAGMENT_BINDINGS) {
    return half4(in.color);
}
";
