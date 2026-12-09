// A program's HLSL declarations, written from the program at the sets and
// bindings of `mln_glsl::layout` (`[[vk::binding]]` for SPIR-V) and at the
// registers of the D3D12 root signature (`register(_, space<set>)`):
//
// - A uniform block is a `ConstantBuffer<Block>` of the buffer's name.
// - A storage buffer is a `StructuredBuffer` of the buffer's name, of its
//   block's struct padded to the buffer's stride; a vertex buffer one of its
//   words.
// - A texture is `<name>_texture`, and the sampler of one that a stage
//   samples `<name>_sampler`: on D3D12 an index into the sampler heap.
// - The draw's index into storage buffers is `mln_constants.ubo_index`, a
//   push constant on Vulkan and a root constant on D3D12.
// - An attribute is `a_<name>` of `VertexInput`, at its location (`LOC<n>`
//   on D3D12), in every variant.

use std::fmt::Write;

use mln_gfx::gfx_types::AttributeDataType;
use mln_gfx::gpu::ShaderKey;
use mln_gfx::shaders::bindings::TextureSlot;
use mln_gfx::shaders::block::{Block, MemberType, UniformBlock};
use mln_gfx::shaders::layer_ubo::ProjectionUBO;
use mln_gfx::shaders::program::{BufferKind, Program, ProgramBuffer, Projection, Stage, VertexWord};
use mln_glsl::layout::{
    DescriptorSetType, drawable_uniform_binding, drawable_vertex_binding, global_uniform_binding,
    image_sampler_binding, image_texture_binding, layer_storage_binding, layer_uniform_binding,
};

use crate::{Binding, ROOT_CONSTANT_SPACE, SAMPLER_HEAP_SIZE, SAMPLER_HEAP_SPACE, SAMPLER_INDEX_REGISTER, Target};

/// The set and binding of `buffer`.
fn buffer_binding(buffer: &ProgramBuffer) -> Result<(u32, u32), String> {
    let (set, binding) = match buffer.kind {
        BufferKind::Uniform(_) => match global_uniform_binding(buffer.id) {
            Some(binding) => (DescriptorSetType::Global, Some(binding)),
            None => (DescriptorSetType::Layer, layer_uniform_binding(buffer.id)),
        },
        BufferKind::DrawUniform(_) => (DescriptorSetType::DrawableUniform, drawable_uniform_binding(buffer.id)),
        BufferKind::Storage { .. } => (DescriptorSetType::Layer, layer_storage_binding(buffer.id)),
        BufferKind::Vertices(_) => (DescriptorSetType::DrawableUniform, drawable_vertex_binding(buffer.id)),
    };
    let binding = binding.ok_or_else(|| format!("the layout has no binding for buffer {}", buffer.name))?;
    Ok((set.set_index(), binding))
}

pub(crate) fn bindings(key: &ShaderKey) -> Result<Vec<Binding>, String> {
    let program = key.program();
    let mut out = Vec::new();
    for buffer in program.all_buffers() {
        if !key.includes(buffer.variants) {
            continue;
        }
        let (set, binding) = buffer_binding(&buffer)?;
        let size = match buffer.kind {
            BufferKind::Uniform(block) | BufferKind::DrawUniform(block) => block.size,
            BufferKind::Storage { stride, .. } => stride,
            BufferKind::Vertices(_) => 4,
        };
        out.push(Binding { set, binding, size: size as u64 });
    }
    let image_set = DescriptorSetType::DrawableImage.set_index();
    for (slot, texture) in TextureSlot::all().zip(program.textures) {
        if texture.is_unused() || !key.includes(texture.variants) {
            continue;
        }
        out.push(Binding { set: image_set, binding: image_texture_binding(slot), size: 0 });
        if texture.sampled() {
            out.push(Binding { set: image_set, binding: image_sampler_binding(slot), size: 0 });
        }
    }
    Ok(out)
}

/// The HLSL type that reads `attribute`'s format, a property's if
/// `property`.
fn input_type(format: AttributeDataType, property: bool) -> &'static str {
    use AttributeDataType::{
        Byte, Byte2, Byte3, Byte4, Float, Float2, Float3, Float4, Int, Int2, Int3, Int4, Short, Short2, Short3, Short4,
        UByte, UByte2, UByte3, UByte4, UByte4Normalized, UInt, UInt2, UInt3, UInt4, UShort, UShort2, UShort3, UShort4,
    };
    match format {
        Float if property => "float2",
        Float => "float",
        Float2 => "float2",
        Float3 => "float3",
        Float4 | UByte4Normalized => "float4",
        Byte | Short | Int => "int",
        Byte2 | Short2 | Int2 => "int2",
        Byte3 | Short3 | Int3 => "int3",
        Byte4 | Short4 | Int4 => "int4",
        UByte | UShort | UInt => "uint",
        UByte2 | UShort2 | UInt2 => "uint2",
        UByte3 | UShort3 | UInt3 => "uint3",
        UByte4 | UShort4 | UInt4 => "uint4",
    }
}

/// A resource's attributes and register, for `target`.
fn register(target: Target, set: u32, binding: u32, class: char, register: u32, space: u32) -> (String, String) {
    let vk = if target == Target::Spirv { format!("[[vk::binding({binding}, {set})]] ") } else { String::new() };
    (vk, format!(": register({class}{register}, space{space})"))
}

pub(crate) fn write(out: &mut String, program: &Program, stage: Stage, target: Target) -> Result<(), String> {
    // The structs of the blocks, each once.
    let mut structs: Vec<String> = Vec::new();
    let mut buffers: Vec<ProgramBuffer> = program.all_buffers().filter(|buffer| stage.reads(buffer.stages)).collect();
    buffers.sort_by_key(|buffer| buffer.id);
    if stage == Stage::Vertex {
        declare_struct(out, &mut structs, ProjectionUBO::BLOCK, ProjectionUBO::BLOCK.size);
    }
    if buffers.iter().any(|buffer| matches!(buffer.kind, BufferKind::Storage { .. })) {
        out.push_str("struct MlnConstants {\n    int ubo_index;\n};\n");
        let _ = writeln!(
            out,
            "[[vk::push_constant]] ConstantBuffer<MlnConstants> mln_constants : register(b0, space{ROOT_CONSTANT_SPACE});"
        );
        out.push_str("#define MLN_ELEM(buf) buf[mln_constants.ubo_index]\n");
    }
    for buffer in &buffers {
        let (set, binding) = buffer_binding(buffer)?;
        let name = buffer.name;
        match buffer.kind {
            BufferKind::Uniform(block) | BufferKind::DrawUniform(block) => {
                let ty = declare_struct(out, &mut structs, block, block.size);
                let (vk, reg) = register(target, set, binding, 'b', binding, set);
                let _ = writeln!(out, "{vk}ConstantBuffer<{ty}> {name} {reg};");
            }
            BufferKind::Storage { block, stride } => {
                let ty = declare_struct(out, &mut structs, block, stride);
                let (vk, reg) = register(target, set, binding, 't', binding, set);
                let _ = writeln!(out, "{vk}StructuredBuffer<{ty}> {name} {reg};");
            }
            BufferKind::Vertices(word) => {
                let word = match word {
                    VertexWord::Uint => "uint",
                    VertexWord::Float => "float",
                };
                let (vk, reg) = register(target, set, binding, 't', binding, set);
                let _ = writeln!(out, "{vk}StructuredBuffer<{word}> {name} {reg};");
            }
        }
    }
    if stage == Stage::Vertex {
        match program.projection {
            Projection::None => {}
            Projection::PerDraw => out.push_str("#define MLN_PROJECTION MLN_ELEM(projectionVector)\n"),
            Projection::Own => out.push_str("#define MLN_PROJECTION projection\n"),
        }
    }
    let image_set = DescriptorSetType::DrawableImage.set_index();
    let mut samplers = false;
    for (slot, texture) in TextureSlot::all().zip(program.textures) {
        if texture.is_unused() || !stage.reads(texture.stages) {
            continue;
        }
        let name = texture.name;
        let binding = image_texture_binding(slot);
        let (vk, reg) = register(target, image_set, binding, 't', binding, image_set);
        let _ = writeln!(out, "{vk}Texture2D<float4> {name}_texture {reg};");
        if texture.sampled() {
            match target {
                Target::Spirv => {
                    let binding = image_sampler_binding(slot);
                    let (vk, reg) = register(target, image_set, binding, 's', binding, image_set);
                    let _ = writeln!(out, "{vk}SamplerState {name}_sampler {reg};");
                }
                Target::Dxil => {
                    if !samplers {
                        let _ = writeln!(
                            out,
                            "SamplerState mln_sampler_heap[{SAMPLER_HEAP_SIZE}] : register(s0, space{SAMPLER_HEAP_SPACE});\nStructuredBuffer<uint> mln_sampler_indices : register(t{SAMPLER_INDEX_REGISTER}, space{image_set});"
                        );
                        samplers = true;
                    }
                    let _ =
                        writeln!(out, "#define {name}_sampler mln_sampler_heap[mln_sampler_indices[{}]]", slot.index());
                }
            }
        }
    }
    if stage == Stage::Vertex {
        out.push_str("struct VertexInput {\n");
        for (location, _, attribute) in program.locations() {
            let ty = input_type(attribute.format, program.is_property(attribute));
            let _ = writeln!(out, "    [[vk::location({location})]] {ty} a_{} : LOC{location};", attribute.name);
        }
        out.push_str("};\n");
    }
    Ok(())
}

/// Declares the struct of `block` padded to `stride` bytes, unless
/// `structs` has it, and returns its name.
fn declare_struct(out: &mut String, structs: &mut Vec<String>, block: &Block, stride: usize) -> String {
    let name = if stride > block.size { format!("{}_{stride}", block.name) } else { block.name.to_owned() };
    if structs.contains(&name) {
        return name;
    }
    let _ = writeln!(out, "struct {name} {{");
    for member in block.members {
        let field = member.name;
        let _ = match member.ty {
            MemberType::Float => writeln!(out, "    float {field};"),
            MemberType::Int => writeln!(out, "    int {field};"),
            MemberType::Uint => writeln!(out, "    uint {field};"),
            MemberType::Vec2 => writeln!(out, "    float2 {field};"),
            MemberType::Vec3 => writeln!(out, "    float3 {field};"),
            MemberType::Vec4 => writeln!(out, "    float4 {field};"),
            MemberType::Mat4 => writeln!(out, "    column_major float4x4 {field};"),
            MemberType::Vec4Array(count) => writeln!(out, "    float4 {field}[{count}];"),
        };
    }
    for pad in 0..stride.saturating_sub(block.size) / 16 {
        let _ = writeln!(out, "    float4 union_pad{pad};");
    }
    out.push_str("};\n");
    structs.push(name.clone());
    name
}
