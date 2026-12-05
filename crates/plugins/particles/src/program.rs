//! Shader program descriptors and std140 uniform/drawable block layouts for
//! `org.maplibre.particles` and `org.maplibre.particle-volume`.

use core::mem::offset_of;

use bytemuck::{Pod, Zeroable};
use mln_plugin::shaders::{GROUND_VISIBILITY_GLSL, GROUND_VISIBILITY_MSL, GROUND_VISIBILITY_WGSL};
use mln_plugin::{
    AttributeDesc, AttributeFormat, BlockDesc, BlockMember, BlockMemberType, BufferDesc, BufferKind, GlslEsSource,
    GlslSource, Host, MslSource, Program, ProgramDesc, ProjectionMode, Result, ShaderStages, TextureDesc, TextureRead,
    Variants, WgslSource,
};

use crate::schema::{SharedProps, SpriteMode};
use crate::{glsl, msl, wgsl};

/// Per-layer evaluated particle parameters shared by both shader programs
/// (14 `vec4` lanes = 224 bytes, strictly 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct ParticlePropsUbo {
    /// Premultiplied `particle-color` (without `particle-opacity`).
    pub(crate) color: [f32; 4],
    /// Premultiplied `particle-color-end` (without `particle-opacity`).
    pub(crate) color_end: [f32; 4],
    /// `(size.min, size.max, growth, stretch)`.
    pub(crate) size: [f32; 4],
    /// `(size_clamp.min, size_clamp.max, spin.min, spin.max)`.
    pub(crate) size_spin: [f32; 4],
    /// `(fade.in, fade.out, additive.start, additive.end)`.
    pub(crate) fade_add: [f32; 4],
    /// `(twinkle.amount, twinkle.hz, color_var.particle, color_var.burst)`.
    pub(crate) sparkle: [f32; 4],
    /// `(lifetime.min, lifetime.max, burst_interval.s, burst_interval.jitter)`.
    pub(crate) timing: [f32; 4],
    /// `(count_or_density, explosiveness, pad, time_s)`.
    pub(crate) emission: [f32; 4],
    /// `(speed.min, speed.max, direction.azimuth_deg, direction.elevation_deg)`.
    pub(crate) launch: [f32; 4],
    /// `(spread.angle_deg, spread.flatness, gravity, drag)`.
    pub(crate) cone: [f32; 4],
    /// `(wind.east, wind.north, wander.amplitude, wander.hz)`.
    pub(crate) air: [f32; 4],
    /// `(emit_radius, height.min, height.max, center_thinning)`.
    pub(crate) area: [f32; 4],
    /// `(seed, blur, space_index, pitch_alignment_index)`.
    pub(crate) config: [f32; 4],
    /// `(sprite_mode, opacity, scale, pad)`.
    pub(crate) sprite: [f32; 4],
}

impl ParticlePropsUbo {
    /// Builds the shared UBO block from evaluated shared paint properties plus
    /// layer-specific emission/area fields.
    #[must_use]
    pub(crate) fn from_shared(
        shared: &SharedProps,
        count_or_density: f32,
        emit_radius: f32,
        center_thinning: f32,
        sprite_mode: SpriteMode,
    ) -> Self {
        Self {
            color: shared.color.to_premultiplied(),
            color_end: shared.color_end.to_premultiplied(),
            size: [shared.size[0], shared.size[1], shared.growth, shared.stretch],
            size_spin: [shared.size_clamp[0], shared.size_clamp[1], shared.spin[0], shared.spin[1]],
            fade_add: [shared.fade[0], shared.fade[1], shared.additive[0], shared.additive[1]],
            sparkle: [shared.twinkle[0], shared.twinkle[1], shared.color_variation[0], shared.color_variation[1]],
            timing: [shared.lifetime[0], shared.lifetime[1], shared.burst_interval[0], shared.burst_interval[1]],
            emission: [count_or_density, shared.explosiveness, 0.0, shared.time_s],
            launch: [shared.speed[0], shared.speed[1], shared.direction[0], shared.direction[1]],
            cone: [shared.spread[0], shared.spread[1], shared.gravity, shared.drag],
            air: [shared.wind[0], shared.wind[1], shared.wander[0], shared.wander[1]],
            area: [emit_radius, shared.height[0], shared.height[1], center_thinning],
            config: [shared.seed, shared.blur, shared.space as u32 as f32, shared.pitch_alignment as u32 as f32],
            sprite: [f32::from(sprite_mode as u8), shared.opacity, shared.scale, 0.0],
        }
    }
}

/// Per-draw block for `org.maplibre.particle-volume` (12 `vec4` lanes = 192 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct VolumeDrawUbo {
    pub(crate) frame_c: [f32; 4],
    pub(crate) frame_x: [f32; 4],
    pub(crate) frame_y: [f32; 4],
    pub(crate) frame_z: [f32; 4],
    /// `(pixels_to_gl_units.x, pixels_to_gl_units.y, viewport_w, viewport_h)`.
    pub(crate) screen: [f32; 4],
    /// `(camera_to_center_distance, pixel_ratio, size_unit, perspective)`.
    pub(crate) view: [f32; 4],
    /// `(forward_enu.x, forward_enu.y, forward_enu.z, box_units_unscaled)`.
    pub(crate) volume_eye: [f32; 4],
    /// `(phase_e, phase_n, phase_u, scale0)`.
    pub(crate) volume_pool0: [f32; 4],
    /// `(phase_e, phase_n, phase_u, scale1)`.
    pub(crate) volume_pool1: [f32; 4],
    /// `(weight0, weight1, eye_alt_unscaled, ground_floor_unscaled)`.
    pub(crate) volume_weights: [f32; 4],
    /// `(eye_tile_x, eye_tile_y, eye_alt_m, tu_per_unit)`.
    pub(crate) anchor_geo: [f32; 4],
    /// `(m_per_unit, globe_tile_proj, 0, 0)`.
    pub(crate) anchor_scale: [f32; 4],
}

/// Per-tile draw block for `org.maplibre.particles` (6 `vec4` lanes = 96 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct ParticlesDrawUbo {
    /// Roll-aware screen-up clip vector per ground-space unit.
    pub(crate) up_clip: [f32; 4],
    /// `(pixels_to_gl_units.x, pixels_to_gl_units.y, viewport_w, viewport_h)`.
    pub(crate) screen: [f32; 4],
    /// `(camera_to_center_distance, pixel_ratio, scale, 0)`.
    pub(crate) view: [f32; 4],
    /// `(pixels_to_tile_units, canonical_ptu, eq_tu_per_meter, eq_px_per_meter)`.
    pub(crate) tile_scale: [f32; 4],
    /// `(tile_y_origin, tile_y_step, use_cos_lat, 0)`.
    pub(crate) tile_geo: [f32; 4],
    /// `(density_t, color_t, size_t, blur_t)`.
    pub(crate) interp: [f32; 4],
}

fn props_members() -> [BlockMember<'static>; 14] {
    [
        BlockMember::new("color", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, color) as u32),
        BlockMember::new("color_end", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, color_end) as u32),
        BlockMember::new("size", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, size) as u32),
        BlockMember::new("size_spin", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, size_spin) as u32),
        BlockMember::new("fade_add", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, fade_add) as u32),
        BlockMember::new("sparkle", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, sparkle) as u32),
        BlockMember::new("timing", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, timing) as u32),
        BlockMember::new("emission", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, emission) as u32),
        BlockMember::new("launch", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, launch) as u32),
        BlockMember::new("cone", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, cone) as u32),
        BlockMember::new("air", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, air) as u32),
        BlockMember::new("area", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, area) as u32),
        BlockMember::new("config", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, config) as u32),
        BlockMember::new("sprite", BlockMemberType::Vec4, offset_of!(ParticlePropsUbo, sprite) as u32),
    ]
}

fn particle_textures() -> [TextureDesc<'static>; 2] {
    [
        TextureDesc {
            name: "sprite_tex",
            read: TextureRead::Filtered,
            stages: ShaderStages::Fragment,
            variants: Variants::All,
        },
        TextureDesc {
            name: "ground_depth",
            read: TextureRead::Texels,
            stages: ShaderStages::Vertex,
            variants: Variants::Standing,
        },
    ]
}

/// Registers the multi-backend shader program for `org.maplibre.particle-volume`.
pub(crate) fn create_volume_program(host: &Host<'_>) -> Result<Program> {
    let draw_members = [
        BlockMember::new("frame_c", BlockMemberType::Vec4, offset_of!(VolumeDrawUbo, frame_c) as u32),
        BlockMember::new("frame_x", BlockMemberType::Vec4, offset_of!(VolumeDrawUbo, frame_x) as u32),
        BlockMember::new("frame_y", BlockMemberType::Vec4, offset_of!(VolumeDrawUbo, frame_y) as u32),
        BlockMember::new("frame_z", BlockMemberType::Vec4, offset_of!(VolumeDrawUbo, frame_z) as u32),
        BlockMember::new("screen", BlockMemberType::Vec4, offset_of!(VolumeDrawUbo, screen) as u32),
        BlockMember::new("view", BlockMemberType::Vec4, offset_of!(VolumeDrawUbo, view) as u32),
        BlockMember::new("volume_eye", BlockMemberType::Vec4, offset_of!(VolumeDrawUbo, volume_eye) as u32),
        BlockMember::new("volume_pool0", BlockMemberType::Vec4, offset_of!(VolumeDrawUbo, volume_pool0) as u32),
        BlockMember::new("volume_pool1", BlockMemberType::Vec4, offset_of!(VolumeDrawUbo, volume_pool1) as u32),
        BlockMember::new("volume_weights", BlockMemberType::Vec4, offset_of!(VolumeDrawUbo, volume_weights) as u32),
        BlockMember::new("anchor_geo", BlockMemberType::Vec4, offset_of!(VolumeDrawUbo, anchor_geo) as u32),
        BlockMember::new("anchor_scale", BlockMemberType::Vec4, offset_of!(VolumeDrawUbo, anchor_scale) as u32),
    ];
    let p_members = props_members();
    let buffers = [
        BufferDesc {
            name: "drawableVector",
            kind: BufferKind::Storage,
            slot: 0,
            stages: ShaderStages::Vertex,
            variants: Variants::All,
            block: Some(BlockDesc {
                name: "VolumeDrawUBO",
                byte_size: size_of::<VolumeDrawUbo>() as u32,
                members: &draw_members,
            }),
            storage_stride: size_of::<VolumeDrawUbo>() as u32,
        },
        BufferDesc {
            name: "props",
            kind: BufferKind::Uniform,
            slot: 0,
            stages: ShaderStages::Both,
            variants: Variants::All,
            block: Some(BlockDesc {
                name: "ParticlePropsUBO",
                byte_size: size_of::<ParticlePropsUbo>() as u32,
                members: &p_members,
            }),
            storage_stride: 0,
        },
    ];
    let attributes = [AttributeDesc::new("corner", AttributeFormat::Short2)];
    let instance_attributes = [AttributeDesc::new("slot", AttributeFormat::Float)];
    let textures = particle_textures();
    let highp_samplers = ["ground_depth"];

    let wgsl_vert = format!("{GROUND_VISIBILITY_WGSL}{}{}", wgsl::CORE, wgsl::VOLUME_VERTEX);
    let msl_src = format!("{GROUND_VISIBILITY_MSL}{}{}{}", msl::CORE, msl::VOLUME_VERTEX, msl::FRAGMENT);
    let glsl_vert = format!("{GROUND_VISIBILITY_GLSL}{}{}", glsl::CORE, glsl::VOLUME_VERTEX);

    host.create_program(&ProgramDesc {
        name: "ParticleVolumeShader",
        buffers: &buffers,
        paint_params: Some(ShaderStages::Vertex),
        projection: ProjectionMode::PerDraw,
        attributes: &attributes,
        instance_attributes: &instance_attributes,
        textures: &textures,
        properties: &[],
        wgsl: Some(WgslSource { vertex: &wgsl_vert, fragment: wgsl::FRAGMENT, prelude: "" }),
        msl: Some(MslSource {
            vertex_main_function: "vertexMain",
            fragment_main_function: "fragmentMain",
            source: &msl_src,
            fast_math: true,
        }),
        glsl: Some(GlslSource { vertex: &glsl_vert, fragment: glsl::FRAGMENT }),
        glsl_es: Some(GlslEsSource {
            vertex: &glsl_vert,
            fragment: glsl::FRAGMENT,
            member_precisions: &[],
            attribute_precisions: &[],
            highp_samplers: &highp_samplers,
        }),
    })
}

/// Registers the multi-backend shader program for `org.maplibre.particles`.
pub(crate) fn create_particles_program(host: &Host<'_>) -> Result<Program> {
    let draw_members = [
        BlockMember::new("up_clip", BlockMemberType::Vec4, offset_of!(ParticlesDrawUbo, up_clip) as u32),
        BlockMember::new("screen", BlockMemberType::Vec4, offset_of!(ParticlesDrawUbo, screen) as u32),
        BlockMember::new("view", BlockMemberType::Vec4, offset_of!(ParticlesDrawUbo, view) as u32),
        BlockMember::new("tile_scale", BlockMemberType::Vec4, offset_of!(ParticlesDrawUbo, tile_scale) as u32),
        BlockMember::new("tile_geo", BlockMemberType::Vec4, offset_of!(ParticlesDrawUbo, tile_geo) as u32),
        BlockMember::new("interp", BlockMemberType::Vec4, offset_of!(ParticlesDrawUbo, interp) as u32),
    ];
    let p_members = props_members();
    let buffers = [
        BufferDesc {
            name: "drawableVector",
            kind: BufferKind::Storage,
            slot: 0,
            stages: ShaderStages::Vertex,
            variants: Variants::All,
            block: Some(BlockDesc {
                name: "ParticlesDrawUBO",
                byte_size: size_of::<ParticlesDrawUbo>() as u32,
                members: &draw_members,
            }),
            storage_stride: size_of::<ParticlesDrawUbo>() as u32,
        },
        BufferDesc {
            name: "props",
            kind: BufferKind::Uniform,
            slot: 0,
            stages: ShaderStages::Both,
            variants: Variants::All,
            block: Some(BlockDesc {
                name: "ParticlePropsUBO",
                byte_size: size_of::<ParticlePropsUbo>() as u32,
                members: &p_members,
            }),
            storage_stride: 0,
        },
    ];
    let attributes = [AttributeDesc::new("corner", AttributeFormat::Short2)];
    let instance_attributes = [
        AttributeDesc::new("emit_pos", AttributeFormat::Float4),
        AttributeDesc::new("emit_meta", AttributeFormat::Float2),
        AttributeDesc::new("density", AttributeFormat::Float2),
        AttributeDesc::new("color", AttributeFormat::Float4),
        AttributeDesc::new("size", AttributeFormat::Float4),
        AttributeDesc::new("blur", AttributeFormat::Float2),
        AttributeDesc::standing("ground_height", AttributeFormat::Float),
    ];
    let textures = particle_textures();
    let properties = ["density", "color", "size", "blur"];
    let highp_samplers = ["ground_depth"];

    let wgsl_vert = format!("{GROUND_VISIBILITY_WGSL}{}{}", wgsl::CORE, wgsl::PARTICLES_VERTEX);
    let msl_src = format!("{GROUND_VISIBILITY_MSL}{}{}{}", msl::CORE, msl::PARTICLES_VERTEX, msl::FRAGMENT);
    let glsl_vert = format!("{GROUND_VISIBILITY_GLSL}{}{}", glsl::CORE, glsl::PARTICLES_VERTEX);

    host.create_program(&ProgramDesc {
        name: "ParticlesShader",
        buffers: &buffers,
        paint_params: Some(ShaderStages::Vertex),
        projection: ProjectionMode::PerDraw,
        attributes: &attributes,
        instance_attributes: &instance_attributes,
        textures: &textures,
        properties: &properties,
        wgsl: Some(WgslSource { vertex: &wgsl_vert, fragment: wgsl::FRAGMENT, prelude: "" }),
        msl: Some(MslSource {
            vertex_main_function: "vertexMain",
            fragment_main_function: "fragmentMain",
            source: &msl_src,
            fast_math: true,
        }),
        glsl: Some(GlslSource { vertex: &glsl_vert, fragment: glsl::FRAGMENT }),
        glsl_es: Some(GlslEsSource {
            vertex: &glsl_vert,
            fragment: glsl::FRAGMENT,
            member_precisions: &[],
            attribute_precisions: &[],
            highp_samplers: &highp_samplers,
        }),
    })
}
