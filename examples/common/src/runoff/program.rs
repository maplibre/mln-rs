//! The water's shader program and the uniform block its draws read.

use core::mem::offset_of;

use bytemuck::{Pod, Zeroable};
use mln_plugin::shaders::{GROUND_VISIBILITY_GLSL, GROUND_VISIBILITY_MSL, GROUND_VISIBILITY_WGSL};
use mln_plugin::{
    AttributeDesc, AttributeFormat, BlockDesc, BlockMember, BlockMemberType, BufferDesc, BufferKind, GlslEsSource,
    GlslSource, Host, MslSource, Program, ProgramDesc, ProjectionUniforms, Result, ShaderStages, TextureDesc,
    TextureRead, Variants, WgslSource,
};

use super::{glsl, msl, wgsl};

/// How many bursts of rain a frame draws the shade and the drops of.
pub(crate) const DRAWN_BURSTS: usize = 4;

/// The std140 uniform block of the water's draws.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct RunoffUbo {
    /// The first cell's place in its tile, a cell's width, both in tile
    /// units, and the cells on a side of the grid.
    pub(crate) grid: [f32; 4],
    /// The unit vector toward the eye, east, south and up, and how much it
    /// rains on the whole grid.
    pub(crate) eye: [f32; 4],
    /// The seconds the water has run, the layer's opacity, and the view's
    /// height in logical pixels.
    pub(crate) clock: [f32; 4],
    /// How many cells a second the streaks drift for each m/s of flow.
    pub(crate) rate: [f32; 4],
    /// The colors of shallow and of deep water, not premultiplied.
    pub(crate) shallow: [f32; 4],
    pub(crate) deep: [f32; 4],
    /// Each burst of rain: its column and row, its radius in cells and how
    /// hard it rains.
    pub(crate) bursts: [[f32; 4]; DRAWN_BURSTS],
}

/// Registers the water's program with `host`.
pub(crate) fn create_program(host: &Host<'_>) -> Result<Program> {
    let bursts = offset_of!(RunoffUbo, bursts) as u32;
    let members = [
        BlockMember::new("grid", BlockMemberType::Vec4, offset_of!(RunoffUbo, grid) as u32),
        BlockMember::new("eye", BlockMemberType::Vec4, offset_of!(RunoffUbo, eye) as u32),
        BlockMember::new("clock", BlockMemberType::Vec4, offset_of!(RunoffUbo, clock) as u32),
        BlockMember::new("rate", BlockMemberType::Vec4, offset_of!(RunoffUbo, rate) as u32),
        BlockMember::new("shallow", BlockMemberType::Vec4, offset_of!(RunoffUbo, shallow) as u32),
        BlockMember::new("deep", BlockMemberType::Vec4, offset_of!(RunoffUbo, deep) as u32),
        BlockMember::new("burst0", BlockMemberType::Vec4, bursts),
        BlockMember::new("burst1", BlockMemberType::Vec4, bursts + 16),
        BlockMember::new("burst2", BlockMemberType::Vec4, bursts + 32),
        BlockMember::new("burst3", BlockMemberType::Vec4, bursts + 48),
    ];
    let buffers = [BufferDesc {
        name: "props",
        kind: BufferKind::Uniform,
        slot: 0,
        stages: ShaderStages::Both,
        variants: Variants::All,
        block: Some(BlockDesc { name: "RunoffUBO", byte_size: size_of::<RunoffUbo>() as u32, members: &members }),
        storage_stride: 0,
    }];
    let attributes = [
        AttributeDesc::new("cell", AttributeFormat::Short2),
        AttributeDesc::new("water", AttributeFormat::Float4),
        AttributeDesc::new("slope", AttributeFormat::Float2),
        AttributeDesc::standing("ground_height", AttributeFormat::Float),
    ];
    let textures = [
        TextureDesc::UNUSED,
        TextureDesc {
            name: "ground_depth",
            read: TextureRead::Texels,
            stages: ShaderStages::Fragment,
            variants: Variants::Standing,
        },
    ];
    let highp_samplers = ["ground_depth"];

    let wgsl_frag = format!("{GROUND_VISIBILITY_WGSL}{}", wgsl::FRAGMENT);
    let msl_src = format!("{GROUND_VISIBILITY_MSL}{}", msl::SOURCE);
    let glsl_frag = format!("{GROUND_VISIBILITY_GLSL}{}", glsl::FRAGMENT);

    host.create_program(&ProgramDesc {
        name: "RunoffShader",
        buffers: &buffers,
        paint_params: None,
        projection: ProjectionUniforms::PerDraw,
        attributes: &attributes,
        instance_attributes: &[],
        textures: &textures,
        properties: &[],
        wgsl: Some(WgslSource { vertex: wgsl::VERTEX, fragment: &wgsl_frag, prelude: "" }),
        msl: Some(MslSource {
            vertex_main_function: "vertexMain",
            fragment_main_function: "fragmentMain",
            source: &msl_src,
            fast_math: true,
        }),
        glsl: Some(GlslSource { vertex: glsl::VERTEX, fragment: &glsl_frag }),
        glsl_es: Some(GlslEsSource {
            vertex: glsl::VERTEX,
            fragment: &glsl_frag,
            member_precisions: &[],
            attribute_precisions: &[],
            highp_samplers: &highp_samplers,
        }),
    })
}
