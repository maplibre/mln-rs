//! GLSL 450 (Vulkan / D3D12) and GLSL ES 3.00 (OpenGL / WebGL2) shaders for
//! `org.maplibre.building`.

pub(crate) const VERTEX: &str = r"
invariant gl_Position;

MLN_LOC(0) out vec4 v_color;

vec3 light_at(vec2 pos) {
#ifdef PROJECTION_GLOBE
    vec3 up = MLN_PROJECTION.anchor.xyz + projectToSphere(pos + MLN_PROJECTION.translate, pos);
    vec3 east = normalize(vec3(up.z, 0.0, -up.x));
    vec3 south = cross(east, up);
    vec3 light = props.globe_light_position;
    vec3 turned = vec3(dot(light, east), dot(light, south), dot(light, up));
    return mix(props.light_position, turned, MLN_PROJECTION.projection_transition);
#else
    return props.light_position;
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
    highp float roofAngleProp = clamp(props.roof_angle, 0.0, 89.0);
#else
    highp float roofAngleProp = clamp(unpack_mix_float(a_roof_angle, MLN_ELEM(drawableVector).roof_angle_t), 0.0, 89.0);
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
    highp float verticalGradient = clamp(props.vertical_gradient, 0.0, 1.0);
#else
    highp float verticalGradient = clamp(unpack_mix_float(a_vertical_gradient, MLN_ELEM(drawableVector).vertical_gradient_t), 0.0, 1.0);
#endif

    highp float run = a_pos.z;
    highp float mtu = MLN_ELEM(drawableVector).meters_per_tile_unit;
    highp float rawRoofHeight = roofAngleProp > 0.0
        ? tan(roofAngleProp * 0.017453292519943295) * run * mtu
        : roofHeightProp;
    highp float roofHeight = clamp(rawRoofHeight, 0.0, max(heightValue - baseValue, 0.0));
    highp float wallTop = max(baseValue, heightValue - roofHeight);

    highp float n = a_roof.x;
    highp float kind = a_roof.y;
    bool isWallBottom = kind < 0.5;
    bool isWall = kind < 1.5;
    bool isUnderside = kind > 2.5;

#ifdef TERRAIN
    highp float ele = a_ground_height;
    highp float baseZ = baseValue + ele - (baseValue > 0.0 ? 0.0 : 10.0);
    highp float z = isWallBottom ? baseZ : (wallTop + n * roofHeight + ele);
#else
    highp float z = isWallBottom ? baseValue : (wallTop + n * roofHeight);
#endif

    gl_Position = projectTileFor3D(a_pos.xy, z);

    vec3 normal;
    if (isWall) {
        normal = vec3(a_roof.z, a_roof.w, 0.0);
    } else {
        highp float rise = mtu > 0.0 ? (roofHeight / mtu) : 0.0;
        vec3 roofN = normalize(vec3(-rise * a_roof.z, -rise * a_roof.w, 1.0));
        normal = isUnderside ? -roofN : roofN;
    }

    vec3 light = light_at(a_pos.xy);
    vec3 mirroredLight = vec3(-light.x, -light.y, light.z);
    highp float directionalFraction = clamp(dot(normal, mirroredLight), 0.0, 1.0);

    highp float gradient = 1.0;
    if (isWall) {
        highp float t = isWallBottom ? 0.0 : 1.0;
        highp float fMin = mix(0.7, 0.98, 1.0 - props.light_intensity);
        highp float factor = clamp((t + baseValue) * sqrt(heightValue / 150.0), fMin, 1.0);
        gradient = (1.0 - verticalGradient) + verticalGradient * factor;
    }

    highp vec4 surfaceColor = isWall ? wallColor : roofColor;
    highp float luminance = surfaceColor.r * 0.2126 + surfaceColor.g * 0.7152 + surfaceColor.b * 0.0722;
    highp vec3 ambient = surfaceColor.rgb + vec3(0.03, 0.03, 0.03);
    highp float minDirectional = 1.0 - props.light_intensity;
    highp float maxDirectional = max(1.0 - luminance + props.light_intensity, 1.0);
    highp float directional = mix(minDirectional, maxDirectional, directionalFraction) * gradient;

    highp vec3 lightColor = props.light_color;
    highp vec3 minLight = mix(vec3(0.0), vec3(0.3), vec3(1.0) - lightColor);
    highp vec3 lit = clamp(ambient * directional * lightColor, minLight, vec3(1.0));

    v_color = vec4(lit, 1.0) * props.opacity;
}
";

pub(crate) const FRAGMENT: &str = r"
MLN_LOC(0) in vec4 v_color;

void main() {
    fragColor = v_color;
}
";
