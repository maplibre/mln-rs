//! WGSL shaders for `org.maplibre.building` (WebGPU backend).

pub(crate) const PRELUDE: &str = r"
const BUILDING_PI: f32 = 3.141592653589793;
";

pub(crate) const VERTEX: &str = r"
struct VertexOutput {
    @builtin(position) @invariant position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

fn light_at(pos: vec2<f32>, projection: ProjectionUBO) -> vec3<f32> {
#ifdef PROJECTION_GLOBE
    let up = projection.anchor.xyz + projectToSphere(pos + projection.translate, pos, projection);
    let east = normalize(vec3<f32>(up.z, 0.0, -up.x));
    let south = cross(east, up);
    let glight = props.globe_light_position.xyz;
    let turned = vec3<f32>(dot(glight, east), dot(glight, south), dot(glight, up));
    return mix(props.light_position.xyz, turned, projection.projection_transition);
#else
    return props.light_position.xyz;
#endif
}

@vertex
fn main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let drawable = drawableVector[globalIndex.value];
    let projection = projectionVector[globalIndex.value];

#ifdef HAS_UNIFORM_u_height
    let heightValue = max(props.height, 0.0);
#else
    let heightValue = max(unpack_mix_float(in.height, drawable.height_t), 0.0);
#endif
#ifdef HAS_UNIFORM_u_base
    let baseValue = max(props.base, 0.0);
#else
    let baseValue = max(unpack_mix_float(in.base, drawable.base_t), 0.0);
#endif
#ifdef HAS_UNIFORM_u_roof_height
    let roofHeightProp = max(props.roof_height, 0.0);
#else
    let roofHeightProp = max(unpack_mix_float(in.roof_height, drawable.roof_height_t), 0.0);
#endif
#ifdef HAS_UNIFORM_u_roof_angle
    let roofAngleProp = max(props.roof_angle, 0.0);
#else
    let roofAngleProp = max(unpack_mix_float(in.roof_angle, drawable.roof_angle_t), 0.0);
#endif
#ifdef HAS_UNIFORM_u_color
    let wallColor = props.color;
#else
    let wallColor = unpack_mix_color(in.color, drawable.color_t);
#endif
#ifdef HAS_UNIFORM_u_roof_color
    let roofColor = props.roof_color;
#else
    let roofColor = unpack_mix_color(in.roof_color, drawable.roof_color_t);
#endif
#ifdef HAS_UNIFORM_u_vertical_gradient
    let verticalGradient = props.globe_light_position.w;
#else
    let verticalGradient = clamp(unpack_mix_float(in.vertical_gradient, drawable.vertical_gradient_t), 0.0, 1.0);
#endif

    let tilePos = in.pos.xy;
    let run = in.pos.z;
    let n = in.roof.x;
    let kind = in.roof.y;
    let gx = in.roof.z;
    let gy = in.roof.w;

    let isWallBottom = kind < 0.5;
    let isWall = kind < 1.5;
    let isUnderside = kind > 2.5;

    let mtu = drawable.meters_per_tile_unit;
    let rawRoofHeight = select(
        roofHeightProp,
        tan(min(roofAngleProp, 89.0) * (BUILDING_PI / 180.0)) * run * mtu,
        roofAngleProp > 0.0,
    );
    let roofHeight = clamp(rawRoofHeight, 0.0, max(heightValue - baseValue, 0.0));
    let wallTop = max(baseValue, heightValue - roofHeight);

#ifdef TERRAIN
    let ele = in.ground_height;
    let baseZ = baseValue + ele - select(10.0, 0.0, baseValue > 0.0);
    let z = select(wallTop + n * roofHeight + ele, baseZ, isWallBottom);
#else
    let z = select(wallTop + n * roofHeight, baseValue, isWallBottom);
#endif

    out.position = projectTileFor3D(tilePos, z, projection);

    var normal: vec3<f32>;
    if (isWall) {
        normal = vec3<f32>(gx, gy, 0.0);
    } else {
        let rise = select(0.0, roofHeight / mtu, mtu > 0.0);
        normal = normalize(vec3<f32>(-rise * gx, -rise * gy, 1.0));
        if (isUnderside) {
            normal = -normal;
        }
    }

    let light = light_at(tilePos, projection);
    let mirroredLight = vec3<f32>(-light.x, -light.y, light.z);
    let directionalFraction = clamp(dot(normal, mirroredLight), 0.0, 1.0);

    let lightIntensity = props.light_color.w;
    var gradient = 1.0;
    if (isWall) {
        let t = select(1.0, 0.0, isWallBottom);
        let gradientMin = mix(0.7, 0.98, 1.0 - lightIntensity);
        let factor = clamp((t + baseValue) * sqrt(heightValue / 150.0), gradientMin, 1.0);
        gradient = (1.0 - verticalGradient) + verticalGradient * factor;
    }

    let effectiveRoofColor = select(wallColor, roofColor, roofColor.a > 0.0);
    let inColor = select(effectiveRoofColor, wallColor, isWall);
    let luminance = dot(inColor.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let color = inColor + vec4<f32>(0.03, 0.03, 0.03, 1.0);

    let minDirectional = 1.0 - lightIntensity;
    let maxDirectional = max(1.0 - luminance + lightIntensity, 1.0);
    let directional = mix(minDirectional, maxDirectional, directionalFraction) * gradient;

    let lightColor = props.light_color.rgb;
    let minLight = mix(vec3<f32>(0.0), vec3<f32>(0.3), 1.0 - lightColor);
    let lit = clamp(color.rgb * directional * lightColor, minLight, vec3<f32>(1.0));

    let opacity = props.light_position.w;
    out.color = vec4<f32>(lit, 1.0) * opacity;
    return out;
}
";

pub(crate) const FRAGMENT: &str = r"
struct FragmentInput {
    @location(0) color: vec4<f32>,
};

@fragment
fn main(in: FragmentInput) -> @location(0) vec4<f32> {
    return in.color;
}
";
