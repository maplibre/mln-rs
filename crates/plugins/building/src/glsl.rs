//! GLSL 450 and GLSL ES 3.00 shaders for `org.maplibre.building`
//! (Vulkan, D3D12, OpenGL, OpenGL ES, and WebGL2 backends).

pub(crate) const VERTEX: &str = r"
const highp float BUILDING_PI = 3.141592653589793;

invariant gl_Position;

MLN_LOC(0) out highp vec4 v_color;

highp vec3 light_at(highp vec2 pos) {
#ifdef PROJECTION_GLOBE
    highp vec3 up = MLN_PROJECTION.anchor.xyz + projectToSphere(pos + MLN_PROJECTION.translate, pos);
    highp vec3 east = normalize(vec3(up.z, 0.0, -up.x));
    highp vec3 south = cross(east, up);
    highp vec3 glight = props.globe_light_position.xyz;
    highp vec3 turned = vec3(dot(glight, east), dot(glight, south), dot(glight, up));
    return mix(props.light_position.xyz, turned, MLN_PROJECTION.projection_transition);
#else
    return props.light_position.xyz;
#endif
}

void main() {
#if defined(HAS_UNIFORM_u_height)
    highp float heightValue = max(props.height, 0.0);
#else
    highp float heightValue = max(unpack_mix_float(a_height, MLN_ELEM(drawableVector).height_t), 0.0);
#endif
#if defined(HAS_UNIFORM_u_base)
    highp float baseValue = max(props.base, 0.0);
#else
    highp float baseValue = max(unpack_mix_float(a_base, MLN_ELEM(drawableVector).base_t), 0.0);
#endif
#if defined(HAS_UNIFORM_u_roof_height)
    highp float roofHeightProp = max(props.roof_height, 0.0);
#else
    highp float roofHeightProp = max(unpack_mix_float(a_roof_height, MLN_ELEM(drawableVector).roof_height_t), 0.0);
#endif
#if defined(HAS_UNIFORM_u_roof_angle)
    highp float roofAngleProp = max(props.roof_angle, 0.0);
#else
    highp float roofAngleProp = max(unpack_mix_float(a_roof_angle, MLN_ELEM(drawableVector).roof_angle_t), 0.0);
#endif
#if defined(HAS_UNIFORM_u_color)
    highp vec4 wallColor = props.color;
#else
    highp vec4 wallColor = unpack_mix_color(a_color, MLN_ELEM(drawableVector).color_t);
#endif
#if defined(HAS_UNIFORM_u_roof_color)
    highp vec4 roofColor = props.roof_color;
#else
    highp vec4 roofColor = unpack_mix_color(a_roof_color, MLN_ELEM(drawableVector).roof_color_t);
#endif
#if defined(HAS_UNIFORM_u_vertical_gradient)
    highp float verticalGradient = props.globe_light_position.w;
#else
    highp float verticalGradient = clamp(unpack_mix_float(a_vertical_gradient, MLN_ELEM(drawableVector).vertical_gradient_t), 0.0, 1.0);
#endif

    highp vec2 tilePos = a_pos.xy;
    highp float run = a_pos.z;
    highp float n = a_roof.x;
    highp float kind = a_roof.y;
    highp float gx = a_roof.z;
    highp float gy = a_roof.w;

    bool isWallBottom = kind < 0.5;
    bool isWall = kind < 1.5;
    bool isUnderside = kind > 2.5;

    highp float mtu = MLN_ELEM(drawableVector).meters_per_tile_unit;
    highp float rawRoofHeight = roofAngleProp > 0.0
        ? tan(min(roofAngleProp, 89.0) * (BUILDING_PI / 180.0)) * run * mtu
        : roofHeightProp;
    highp float roofHeight = clamp(rawRoofHeight, 0.0, max(heightValue - baseValue, 0.0));
    highp float wallTop = max(baseValue, heightValue - roofHeight);

#ifdef TERRAIN
    highp float ele = a_ground_height;
    highp float baseZ = baseValue + ele - (baseValue > 0.0 ? 0.0 : 10.0);
    highp float z = isWallBottom ? baseZ : (wallTop + n * roofHeight + ele);
#else
    highp float z = isWallBottom ? baseValue : (wallTop + n * roofHeight);
#endif

    gl_Position = projectTileFor3D(tilePos, z);

    highp vec3 normal;
    if (isWall) {
        normal = vec3(gx, gy, 0.0);
    } else {
        highp float rise = mtu > 0.0 ? roofHeight / mtu : 0.0;
        normal = normalize(vec3(-rise * gx, -rise * gy, 1.0));
        if (isUnderside) {
            normal = -normal;
        }
    }

    highp vec3 light = light_at(tilePos);
    highp vec3 mirroredLight = vec3(-light.x, -light.y, light.z);
    highp float directionalFraction = clamp(dot(normal, mirroredLight), 0.0, 1.0);

    highp float lightIntensity = props.light_color.w;
    highp float gradient = 1.0;
    if (isWall) {
        highp float t = isWallBottom ? 0.0 : 1.0;
        highp float gradientMin = mix(0.7, 0.98, 1.0 - lightIntensity);
        highp float factor = clamp((t + baseValue) * sqrt(heightValue / 150.0), gradientMin, 1.0);
        gradient = (1.0 - verticalGradient) + verticalGradient * factor;
    }

    highp vec4 effectiveRoofColor = roofColor.a > 0.0 ? roofColor : wallColor;
    highp vec4 inColor = isWall ? wallColor : effectiveRoofColor;
    highp float luminance = dot(inColor.rgb, vec3(0.2126, 0.7152, 0.0722));
    highp vec4 color = inColor + vec4(0.03, 0.03, 0.03, 1.0);

    highp float minDirectional = 1.0 - lightIntensity;
    highp float maxDirectional = max(1.0 - luminance + lightIntensity, 1.0);
    highp float directional = mix(minDirectional, maxDirectional, directionalFraction) * gradient;

    highp vec3 lightColor = props.light_color.rgb;
    highp vec3 minLight = mix(vec3(0.0), vec3(0.3), 1.0 - lightColor);
    highp vec3 lit = clamp(color.rgb * directional * lightColor, minLight, vec3(1.0));

    highp float opacity = props.light_position.w;
    v_color = vec4(lit, 1.0) * opacity;
}
";

pub(crate) const FRAGMENT: &str = r"
MLN_LOC(0) in highp vec4 v_color;

void main() {
    fragColor = v_color;
}
";
