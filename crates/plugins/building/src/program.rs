//! Shader program and uniform block layouts for `org.maplibre.building`.

use core::mem::offset_of;

use bytemuck::{Pod, Zeroable};
use mln_plugin::{
    AttributeDesc, AttributeFormat, BlockDesc, BlockMember, BlockMemberType, BufferDesc, BufferKind, GlslEsSource,
    GlslSource, Host, MslSource, Program, ProgramDesc, ProjectionMode, Result, ShaderStages, Variants, WgslSource,
};

use crate::{glsl, msl, wgsl};

/// Per-draw storage block (`drawableVector`, read by the vertex stage).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct BuildingDrawableUbo {
    /// Ground meters per tile unit at the tile's center latitude.
    pub(crate) meters_per_tile_unit: f32,
    /// Zoom interpolation factors for the data-driven paint binders.
    pub(crate) height_t: f32,
    pub(crate) base_t: f32,
    pub(crate) roof_height_t: f32,
    pub(crate) roof_angle_t: f32,
    pub(crate) color_t: f32,
    pub(crate) roof_color_t: f32,
    pub(crate) vertical_gradient_t: f32,
}

/// Layer-wide uniform block (`props`, shared by every draw of the layer in a frame).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct BuildingPropsUbo {
    /// Premultiplied RGBA color from constant `building-color`.
    pub(crate) color: [f32; 4],
    /// Premultiplied RGBA color from constant `building-roof-color` (`a == 0` inherits wall color).
    pub(crate) roof_color: [f32; 4],
    /// `xyz` = premultiplied light RGB, `w` = light intensity.
    pub(crate) light_color: [f32; 4],
    /// `xyz` = light direction in the map frame (matching `fill-extrusion`), `w` = effective opacity.
    pub(crate) light_position: [f32; 4],
    /// `xyz` = light direction in the globe unit-sphere frame, `w` = constant vertical gradient (`1.0` or `0.0`).
    pub(crate) globe_light_position: [f32; 4],
    pub(crate) height: f32,
    pub(crate) base: f32,
    pub(crate) roof_height: f32,
    pub(crate) roof_angle: f32,
}

const _: () = {
    assert!(size_of::<BuildingDrawableUbo>() == 32);
    assert!(size_of::<BuildingPropsUbo>() == 96);
};

pub(crate) fn create_program(host: &Host<'_>) -> Result<Program> {
    let drawable_members = [
        BlockMember::new(
            "meters_per_tile_unit",
            BlockMemberType::Float,
            offset_of!(BuildingDrawableUbo, meters_per_tile_unit) as u32,
        ),
        BlockMember::new("height_t", BlockMemberType::Float, offset_of!(BuildingDrawableUbo, height_t) as u32),
        BlockMember::new("base_t", BlockMemberType::Float, offset_of!(BuildingDrawableUbo, base_t) as u32),
        BlockMember::new(
            "roof_height_t",
            BlockMemberType::Float,
            offset_of!(BuildingDrawableUbo, roof_height_t) as u32,
        ),
        BlockMember::new("roof_angle_t", BlockMemberType::Float, offset_of!(BuildingDrawableUbo, roof_angle_t) as u32),
        BlockMember::new("color_t", BlockMemberType::Float, offset_of!(BuildingDrawableUbo, color_t) as u32),
        BlockMember::new("roof_color_t", BlockMemberType::Float, offset_of!(BuildingDrawableUbo, roof_color_t) as u32),
        BlockMember::new(
            "vertical_gradient_t",
            BlockMemberType::Float,
            offset_of!(BuildingDrawableUbo, vertical_gradient_t) as u32,
        ),
    ];

    let props_members = [
        BlockMember::new("color", BlockMemberType::Vec4, offset_of!(BuildingPropsUbo, color) as u32),
        BlockMember::new("roof_color", BlockMemberType::Vec4, offset_of!(BuildingPropsUbo, roof_color) as u32),
        BlockMember::new("light_color", BlockMemberType::Vec4, offset_of!(BuildingPropsUbo, light_color) as u32),
        BlockMember::new("light_position", BlockMemberType::Vec4, offset_of!(BuildingPropsUbo, light_position) as u32),
        BlockMember::new(
            "globe_light_position",
            BlockMemberType::Vec4,
            offset_of!(BuildingPropsUbo, globe_light_position) as u32,
        ),
        BlockMember::new("height", BlockMemberType::Float, offset_of!(BuildingPropsUbo, height) as u32),
        BlockMember::new("base", BlockMemberType::Float, offset_of!(BuildingPropsUbo, base) as u32),
        BlockMember::new("roof_height", BlockMemberType::Float, offset_of!(BuildingPropsUbo, roof_height) as u32),
        BlockMember::new("roof_angle", BlockMemberType::Float, offset_of!(BuildingPropsUbo, roof_angle) as u32),
    ];

    let buffers = [
        BufferDesc {
            name: "drawableVector",
            kind: BufferKind::Storage,
            slot: 0,
            stages: ShaderStages::Vertex,
            variants: Variants::All,
            block: Some(BlockDesc {
                name: "BuildingDrawableUBO",
                byte_size: size_of::<BuildingDrawableUbo>() as u32,
                members: &drawable_members,
            }),
            storage_stride: size_of::<BuildingDrawableUbo>() as u32,
        },
        BufferDesc {
            name: "props",
            kind: BufferKind::Uniform,
            slot: 0,
            stages: ShaderStages::Vertex,
            variants: Variants::All,
            block: Some(BlockDesc {
                name: "BuildingPropsUBO",
                byte_size: size_of::<BuildingPropsUbo>() as u32,
                members: &props_members,
            }),
            storage_stride: 0,
        },
    ];

    let attributes = [
        AttributeDesc::new("pos", AttributeFormat::Float3),
        AttributeDesc::new("roof", AttributeFormat::Float4),
        AttributeDesc::new("height", AttributeFormat::Float2),
        AttributeDesc::new("base", AttributeFormat::Float2),
        AttributeDesc::new("roof_height", AttributeFormat::Float2),
        AttributeDesc::new("roof_angle", AttributeFormat::Float2),
        AttributeDesc::new("color", AttributeFormat::Float4),
        AttributeDesc::new("roof_color", AttributeFormat::Float4),
        AttributeDesc::new("vertical_gradient", AttributeFormat::Float2),
        AttributeDesc::standing("ground_height", AttributeFormat::Float),
    ];

    let properties = ["height", "base", "roof_height", "roof_angle", "color", "roof_color", "vertical_gradient"];

    host.create_program(&ProgramDesc {
        name: "BuildingShader",
        buffers: &buffers,
        paint_params: None,
        projection: ProjectionMode::PerDraw,
        attributes: &attributes,
        instance_attributes: &[],
        textures: &[],
        properties: &properties,
        wgsl: Some(WgslSource { vertex: wgsl::VERTEX, fragment: wgsl::FRAGMENT, prelude: wgsl::PRELUDE }),
        msl: Some(MslSource {
            vertex_main_function: "vertexMain",
            fragment_main_function: "fragmentMain",
            source: msl::SOURCE,
            fast_math: true,
        }),
        glsl: Some(GlslSource { vertex: glsl::VERTEX, fragment: glsl::FRAGMENT }),
        glsl_es: Some(GlslEsSource {
            vertex: glsl::VERTEX,
            fragment: glsl::FRAGMENT,
            member_precisions: &[],
            attribute_precisions: &[],
            highp_samplers: &[],
        }),
    })
}
