// A program's GL ES declarations, written from the program: the std140
// uniform blocks of the engine's and the program's buffers that each stage
// reads, its textures' samplers and its attributes, in the variants that
// read each, at the precisions of `precision`, which the program's GL ES
// declarations (`GlslEsDeclarations`) give.
//
// - Each uniform block has an instance of the buffer's name, so shared GLSL
//   reads `<buffer>.<member>` across OpenGL and Vulkan without member-name
//   collisions. A program reads the engine's projection through
//   `MLN_PROJECTION`, which only a program with a projection defines.
// - A storage buffer's block is a window of its elements ([`ElementArray`]):
//   an array of structs of the block's members, which the buffer's name, a
//   macro, indexes at the draw's element. A draw binds the window that holds
//   its element and sets `mln_global_index`, the draw's global index, and
//   `mln_<buffer>_offset`, the element of the window at global index 0.
// - The blocks that both stages read come first, in both stages: SwiftShader
//   misreads a fragment stage whose blocks shared with the vertex stage
//   don't come first, in the vertex stage's order
//   (maplibre/maplibre-native#4625).
// - A texture is the sampler `u_<name>`, which samples the texture unit of
//   its slot.
// - An attribute is `a_<name>`, at its location, of floats, which GL
//   converts its format to. A property's attribute is in the variants that
//   read the property per vertex, as the pair of values that its
//   zoom-dependent values are: a `vec2` of a property of one value.

use mln_gfx::shaders::block::{Block, Member, MemberType, UniformBlock};
use mln_gfx::shaders::layer_ubo::ProjectionUBO;
pub(crate) use mln_gfx::shaders::program::Stage;
use mln_gfx::shaders::program::{
    Attribute, BufferKind, PAINT_PARAMS, PROJECTION, Program, ProgramBuffer, Projection, Stages, push_endifs,
};
use mln_gfx::shaders::source::GlslEsDeclarations;

use super::precision;
#[cfg(target_family = "wasm")]
use super::shader_source::shader_err;
use super::shader_source::{ElementArray, ShaderError};
use crate::enums::attribute_format;

/// The uniform that holds a draw's global index, in a stage that reads
/// elements of a storage buffer.
pub(crate) const GLOBAL_INDEX: &str = "mln_global_index";

/// The uniform that holds the element of the storage buffer `buffer` that
/// the window a draw binds holds at global index 0.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn element_offset(buffer: &str) -> String {
    let mut out = String::with_capacity(11 + buffer.len());
    out.push_str("mln_");
    out.push_str(buffer);
    out.push_str("_offset");
    out
}

#[inline(never)]
fn declare_uniform_block(out: &mut String, declarations: &GlslEsDeclarations, block: &Block, instance: &str) {
    out.push_str("layout(std140) uniform ");
    out.push_str(block.name);
    out.push_str(" {\n");
    for member in block.members {
        declare_member(out, declarations, block, member);
    }
    out.push_str("} ");
    out.push_str(instance);
    out.push_str(";\n");
}

/// The engine's declarations that `stage`'s prelude reads: in a stage that
/// reads elements of storage buffers, the draw's global index, and in the
/// vertex stage of a program with a projection, its block and
/// `MLN_PROJECTION`. GL binds windows of storage buffers at multiples of
/// `alignment` bytes.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(crate) fn write_engine(
    out: &mut String,
    program: &Program,
    stage: Stage,
    alignment: usize,
    packed: bool,
) -> Result<(), ShaderError> {
    if reads_windowed_elements(program, stage, alignment, packed)? {
        out.push_str("uniform highp int ");
        out.push_str(GLOBAL_INDEX);
        out.push_str(";\n");
    }
    if stage == Stage::Vertex && program.projection != Projection::None {
        let block = ProjectionUBO::BLOCK;
        let declarations = &GlslEsDeclarations::DEFAULT;
        let window = if program.projection == Projection::PerDraw {
            let elements = ElementArray::for_context(block.size, alignment, packed)?;
            elements.is_window().then_some(elements)
        } else {
            None
        };
        if let Some(elements) = window {
            declare_elements(out, declarations, block, PROJECTION.name, elements);
            out.push_str("#define MLN_PROJECTION ");
            out.push_str(PROJECTION.name);
            out.push('\n');
        } else {
            declare_uniform_block(out, declarations, block, "projection");
            out.push_str("#define MLN_PROJECTION projection\n");
        }
    }
    Ok(())
}

/// Whether `stage` of `program` indexes any storage buffer through a packed
/// window (requiring `mln_global_index`).
fn reads_windowed_elements(
    program: &Program,
    stage: Stage,
    alignment: usize,
    packed: bool,
) -> Result<bool, ShaderError> {
    #[cfg(target_arch = "wasm32")]
    let _ = packed;
    #[cfg(not(target_arch = "wasm32"))]
    if !packed {
        return Ok(false);
    }
    if stage == Stage::Vertex
        && program.projection == Projection::PerDraw
        && ElementArray::for_context(ProjectionUBO::BLOCK.size, alignment, true)?.is_window()
    {
        return Ok(true);
    }
    for (buffer, stages) in blocks(program) {
        if stage.reads(stages)
            && let BufferKind::Storage { stride, .. } = buffer.kind
            && ElementArray::for_context(stride, alignment, true)?.is_window()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The declarations of what `stage` of `program` reads: its attributes, its
/// blocks, with the paint parameters', and its textures' samplers, as the
/// program's GL ES `declarations` qualify them. GL binds windows of storage
/// buffers at multiples of `alignment` bytes. Fails for a vertex buffer,
/// which GL ES binds as attributes, and a storage buffer whose elements no
/// window holds.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(crate) fn write_program(
    out: &mut String,
    program: &Program,
    declarations: &GlslEsDeclarations,
    stage: Stage,
    alignment: usize,
    packed: bool,
) -> Result<(), ShaderError> {
    if stage == Stage::Vertex {
        for (location, _, attribute) in program.locations() {
            let ty = input_type(program, attribute);
            let precision = precision::attribute(declarations, attribute).qualifier();
            let depth = program.push_attribute_guard(out, attribute);
            out.push_str("layout(location = ");
            push_usize(out, location);
            out.push_str(") in ");
            out.push_str(precision);
            out.push(' ');
            out.push_str(ty);
            out.push_str(" a_");
            out.push_str(attribute.name);
            out.push_str(";\n");
            push_endifs(out, depth);
        }
    }
    for shared_pass in [true, false] {
        for (buffer, stages) in blocks(program) {
            if (stages == Stages::Both) != shared_pass || (!shared_pass && !stage.reads(stages)) {
                continue;
            }
            let block = block(buffer)?;
            let elements = match buffer.kind {
                BufferKind::Storage { stride, .. } => {
                    let array = ElementArray::for_context(stride, alignment, packed)?;
                    array.is_window().then_some(array)
                }
                _ => None,
            };
            let depth = program.push_variant_guard(out, buffer.variants);
            if let Some(elements) = elements {
                declare_elements(out, declarations, block, buffer.name, elements);
            } else {
                declare_uniform_block(out, declarations, block, buffer.name);
            }
            push_endifs(out, depth);
        }
    }
    for texture in program.textures {
        if texture.is_unused() || !stage.reads(texture.stages) {
            continue;
        }
        let precision = precision::sampler(declarations, texture);
        let depth = program.push_variant_guard(out, texture.variants);
        out.push_str("uniform ");
        if let Some(precision) = precision {
            out.push_str(precision.qualifier());
            out.push(' ');
        }
        out.push_str("sampler2D u_");
        out.push_str(texture.name);
        out.push_str(";\n");
        push_endifs(out, depth);
    }
    Ok(())
}

struct BlocksIter<'a> {
    paint_params: Option<Stages>,
    buffers: &'a [ProgramBuffer],
}

impl<'a> Iterator for BlocksIter<'a> {
    type Item = (&'a ProgramBuffer, Stages);

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(stages) = self.paint_params.take() {
            return Some((&PAINT_PARAMS, stages));
        }
        let (first, rest) = self.buffers.split_first()?;
        self.buffers = rest;
        Some((first, first.stages))
    }
}

/// The buffers whose blocks `program`'s stages declare, but the
/// projection's, with the stages that read each: the paint parameters, if
/// the program reads them, and the program's own.
pub(crate) fn blocks(program: &Program) -> impl Iterator<Item = (&ProgramBuffer, Stages)> {
    BlocksIter { paint_params: program.paint_params, buffers: program.buffers }
}

/// The block of `buffer`. Fails for a vertex buffer, which GL ES binds as
/// attributes.
fn block(buffer: &ProgramBuffer) -> Result<&'static Block, ShaderError> {
    buffer.block().ok_or_else(|| {
        #[cfg(target_family = "wasm")]
        {
            shader_err("vertex buffer")
        }
        #[cfg(not(target_family = "wasm"))]
        {
            format!("GL ES binds vertex buffer {} as attributes", buffer.name)
        }
    })
}

/// Writes the declarations of the storage buffer `name` of elements of
/// `block`, a window of `elements` of them: the struct of an element, padded
/// to the elements' stride, the block of the window, the uniform of the
/// window's offset, and `name`, which reads the draw's element.
#[inline(never)]
fn declare_elements(
    out: &mut String,
    declarations: &GlslEsDeclarations,
    block: &Block,
    name: &str,
    elements: ElementArray,
) {
    out.push_str("struct ");
    out.push_str(block.name);
    out.push_str("Element {\n");
    for member in block.members {
        declare_member(out, declarations, block, member);
    }
    // `ElementArray::new` makes the stride a multiple of 16 past the block.
    let padding = elements.stride.saturating_sub(block.size) / 16;
    if padding > 0 {
        out.push_str("    highp vec4 mln_padding[");
        push_usize(out, padding);
        out.push_str("];\n");
    }
    out.push_str("};\nlayout(std140) uniform ");
    out.push_str(block.name);
    out.push_str(" {\n    ");
    out.push_str(block.name);
    out.push_str("Element elements[");
    push_usize(out, elements.len);
    out.push_str("];\n} ");
    out.push_str(name);
    out.push_str("_window;\nuniform highp int mln_");
    out.push_str(name);
    out.push_str("_offset;\n#define ");
    out.push_str(name);
    out.push(' ');
    out.push_str(name);
    out.push_str("_window.elements[");
    out.push_str(GLOBAL_INDEX);
    out.push_str(" + mln_");
    out.push_str(name);
    out.push_str("_offset]\n");
}

/// Writes the declaration of `member` of `block`, of a program of
/// `declarations`.
#[inline(never)]
fn declare_member(out: &mut String, declarations: &GlslEsDeclarations, block: &Block, member: &Member) {
    let precision = precision::member(declarations, block, member).qualifier();
    let ty = match member.ty {
        MemberType::Float => "float",
        MemberType::Int => "int",
        MemberType::Uint => "uint",
        MemberType::Vec2 => "vec2",
        MemberType::Vec3 => "vec3",
        MemberType::Vec4 | MemberType::Vec4Array(_) => "vec4",
        MemberType::Mat4 => "mat4",
    };
    out.push_str("    ");
    out.push_str(precision);
    out.push(' ');
    out.push_str(ty);
    out.push(' ');
    out.push_str(member.name);
    if let MemberType::Vec4Array(count) = member.ty {
        out.push('[');
        push_usize(out, count);
        out.push(']');
    }
    out.push_str(";\n");
}

#[inline(never)]
fn push_usize(out: &mut String, mut value: usize) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    if let Ok(s) = std::str::from_utf8(&buf[i..]) {
        out.push_str(s);
    }
}

/// The GLSL type that reads `program`'s `attribute`: floats, as many as its
/// format has, or two of a property of one.
fn input_type(program: &Program, attribute: &Attribute) -> &'static str {
    let format = attribute_format(attribute.format);
    match format.components {
        1 if program.is_property(attribute) => "vec2",
        1 => "float",
        2 => "vec2",
        3 => "vec3",
        _ => "vec4",
    }
}
