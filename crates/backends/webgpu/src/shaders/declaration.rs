//! A variant's WGSL declarations, written from its program: the structs of
//! the blocks it reads, its vertex input, and the variables of its buffers,
//! textures and samplers. Its bind group layouts follow from the same
//! bindings.

use mln_gfx::gfx_types::AttributeDataType;
use mln_gfx::gpu::{GpuError, ShaderKey};
use mln_gfx::shaders::bindings::{GLOBAL_INDEX_ID, TextureSlot};
use mln_gfx::shaders::block::{Block, MemberType, UniformBlock};
use mln_gfx::shaders::layer_ubo::{GlobalPaintParamsUBO, ProjectionUBO};
use mln_gfx::shaders::program::{Attribute, BufferKind, Stages, VertexWord};

/// Which kind of resource a shader binding expects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BindingType {
    UniformBuffer,
    ReadOnlyStorageBuffer,
    Sampler,
    /// The sampler of an unfilterable texture.
    NonFilteringSampler,
    Texture,
    /// A texture whose format can't be filtered, or that the shader only
    /// reads with `textureLoad`.
    UnfilterableTexture,
}

/// WebGPU `GPUShaderStage` visibility bitmask (`VERTEX = 1`, `FRAGMENT = 2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShaderStages(u32);

impl ShaderStages {
    pub(crate) const VERTEX: Self = Self(1);
    pub(crate) const FRAGMENT: Self = Self(2);
    pub(crate) const VERTEX_FRAGMENT: Self = Self(3);

    pub(crate) const fn bits(self) -> u32 {
        self.0
    }

    #[cfg(test)]
    pub(crate) const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
}

/// A single binding declared by a compiled shader variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BindingInfo {
    pub(crate) group: u32,
    pub(crate) binding: u32,
    pub(crate) kind: BindingType,
    pub(crate) visibility: ShaderStages,
    /// The bytes of a buffer that the shaders read: of one that ends in an
    /// array of any length, up to its first element. 0 for a texture or a
    /// sampler.
    pub(crate) min_size: u64,
}

/// The group of the buffers, each at the binding of its id.
const BUFFER_GROUP: u32 = 0;
/// The group of the textures: of the texture at slot `s`, its sampler at
/// binding `2s` and the texture at `2s + 1`.
const TEXTURE_GROUP: u32 = 1;

/// The slot of the texture whose texture, or whose sampler, binds at
/// `binding` of the texture group.
pub(crate) fn texture_slot(binding: u32) -> Option<TextureSlot> {
    TextureSlot::try_from(binding / 2).ok()
}

/// The struct of the draw's index, `globalIndex`, a `u32` padded to the
/// index table's entries (`index_table.rs`).
const GLOBAL_INDEX_STRUCT: &str = "struct GlobalIndexUBO {\n    value: u32,\n    pad0: vec3<u32>,\n};\n";

/// What a variant of a program declares: the WGSL of its stages'
/// declarations, and the bindings its layouts have.
pub(crate) struct Declaration {
    /// The structs and the variables, which both stages declare.
    pub(crate) declarations: String,
    /// The vertex stage's input, `VertexInput`; empty for a program
    /// without attributes.
    pub(crate) vertex_input: String,
    /// The bindings, by group and binding.
    pub(crate) bindings: Vec<BindingInfo>,
    /// The group of `globalIndex`, the index of the draw's elements in the
    /// storage buffers it reads, if it reads any: the group after the
    /// others, which holds only the index.
    pub(crate) index_group: Option<u32>,
}

impl Declaration {
    /// The declaration of the variant of `key`.
    ///
    /// A variant reads each of the program's buffers, textures and
    /// attributes that its [`Variants`] include, and of an attribute of a
    /// property, only where it reads the property per vertex, without its
    /// `HAS_UNIFORM_u_<name>`. It reads the paint parameters where the
    /// program does, its projection as the program's
    /// [`projection`](Program::projection) says, and `globalIndex` where it
    /// reads a storage buffer. Fails where a block's struct would differ
    /// between two of its buffers.
    #[inline(never)]
    pub(crate) fn new(key: &ShaderKey) -> Result<Declaration, GpuError> {
        let program = key.program();
        let mut structs = Structs::default();
        structs.add(GlobalPaintParamsUBO::BLOCK, None)?;
        // The prelude's functions take a projection.
        structs.add(ProjectionUBO::BLOCK, None)?;
        let mut bindings = Vec::new();
        let mut has_storage = false;
        for buffer in program.all_buffers() {
            if !key.includes(buffer.variants) {
                continue;
            }
            let (kind, space, ty, is_array, size) = match buffer.kind {
                BufferKind::Uniform(block) | BufferKind::DrawUniform(block) => {
                    structs.add(block, None)?;
                    (BindingType::UniformBuffer, "uniform", block.name, false, block.size)
                }
                BufferKind::Storage { block, stride } => {
                    has_storage = true;
                    structs.add(block, Some(stride))?;
                    (BindingType::ReadOnlyStorageBuffer, "storage, read", block.name, true, stride)
                }
                BufferKind::Vertices(word) => {
                    let word = match word {
                        VertexWord::Uint => "u32",
                        VertexWord::Float => "f32",
                    };
                    (BindingType::ReadOnlyStorageBuffer, "storage, read", word, true, 4)
                }
            };
            let binding = buffer.id.index() as u32;
            push_binding_head(&mut structs.text, BUFFER_GROUP, binding);
            structs.text.push_str("var<");
            structs.text.push_str(space);
            structs.text.push_str("> ");
            structs.text.push_str(buffer.name);
            structs.text.push_str(": ");
            if is_array {
                structs.text.push_str("array<");
                structs.text.push_str(ty);
                structs.text.push_str(
                    ">;
",
                );
            } else {
                structs.text.push_str(ty);
                structs.text.push_str(
                    ";
",
                );
            }
            bindings.push(BindingInfo {
                group: BUFFER_GROUP,
                binding,
                kind,
                visibility: visibility(buffer.stages),
                min_size: size as u64,
            });
        }
        let mut has_textures = false;
        for (slot, texture) in TextureSlot::all().zip(program.textures) {
            if texture.is_unused() || !key.includes(texture.variants) {
                continue;
            }
            has_textures = true;
            let visibility = visibility(texture.stages);
            let binding = 2 * slot.index() as u32;
            if texture.sampled() {
                push_binding_head(&mut structs.text, TEXTURE_GROUP, binding);
                structs.text.push_str("var ");
                structs.text.push_str(texture.name);
                structs.text.push_str("_sampler: sampler;\n");
                let kind = if texture.filterable() { BindingType::Sampler } else { BindingType::NonFilteringSampler };
                bindings.push(BindingInfo { group: TEXTURE_GROUP, binding, kind, visibility, min_size: 0 });
            }
            let binding = binding + 1;
            push_binding_head(&mut structs.text, TEXTURE_GROUP, binding);
            structs.text.push_str("var ");
            structs.text.push_str(texture.name);
            structs.text.push_str(": texture_2d<f32>;\n");
            let kind = if texture.filterable() { BindingType::Texture } else { BindingType::UnfilterableTexture };
            bindings.push(BindingInfo { group: TEXTURE_GROUP, binding, kind, visibility, min_size: 0 });
        }
        let index_group = has_storage.then(|| {
            let group = if has_textures { TEXTURE_GROUP + 1 } else { TEXTURE_GROUP };
            structs.text.push_str(GLOBAL_INDEX_STRUCT);
            push_binding_head(&mut structs.text, group, GLOBAL_INDEX_ID.index() as u32);
            structs.text.push_str("var<uniform> globalIndex: GlobalIndexUBO;\n");
            group
        });

        let mut vertex_input = String::new();
        for (location, _, attribute) in program.locations() {
            if !key.reads(attribute) {
                continue;
            }
            if vertex_input.is_empty() {
                vertex_input.push_str("struct VertexInput {\n");
            }
            let ty = input_type(attribute, program.is_property(attribute));
            vertex_input.push_str("    @location(");
            push_usize(&mut vertex_input, location);
            vertex_input.push_str(") ");
            vertex_input.push_str(attribute.name);
            vertex_input.push_str(": ");
            vertex_input.push_str(ty);
            vertex_input.push_str(",\n");
        }
        if !vertex_input.is_empty() {
            vertex_input.push_str("};\n");
        }

        Ok(Declaration { declarations: structs.text, vertex_input, bindings, index_group })
    }
}

/// The stages a binding is visible to.
fn visibility(stages: Stages) -> ShaderStages {
    match stages {
        Stages::Vertex => ShaderStages::VERTEX,
        Stages::Fragment => ShaderStages::FRAGMENT,
        Stages::Both => ShaderStages::VERTEX_FRAGMENT,
    }
}

/// The WGSL type that the vertex stage reads `attribute` as: of its
/// format, but a property's float values as a pair, to mix by zoom.
fn input_type(attribute: &Attribute, property: bool) -> &'static str {
    const _: () = {
        assert!(AttributeDataType::Byte as usize == 0);
        assert!(AttributeDataType::UByte as usize == 4);
        assert!(AttributeDataType::Float as usize == 24);
        assert!(AttributeDataType::UByte4Normalized as usize == 28);
    };
    const TYPES: [&str; 12] = [
        "i32",
        "vec2<i32>",
        "vec3<i32>",
        "vec4<i32>",
        "u32",
        "vec2<u32>",
        "vec3<u32>",
        "vec4<u32>",
        "f32",
        "vec2<f32>",
        "vec3<f32>",
        "vec4<f32>",
    ];
    let idx = attribute.format as usize;
    let slot = if idx == AttributeDataType::UByte4Normalized as usize {
        11
    } else if idx >= AttributeDataType::Float as usize {
        let comp = idx - AttributeDataType::Float as usize;
        8 + if comp == 0 && property { 1 } else { comp }
    } else {
        ((idx >> 2) & 1) * 4 + (idx & 3)
    };
    TYPES[slot]
}

/// The structs of the blocks a variant reads, each once.
#[derive(Default)]
struct Structs {
    /// Each block's name and size in WGSL.
    written: Vec<(&'static str, usize)>,
    text: String,
}

impl Structs {
    /// Adds the struct of `block`, the element of an array `stride` bytes
    /// apart if `stride` is given: one larger than the block ends in
    /// padding, its last member's `@size`. Fails if the struct is written
    /// already with another size.
    #[inline(never)]
    fn add(&mut self, block: &'static Block, stride: Option<usize>) -> Result<(), GpuError> {
        let size = stride.unwrap_or(block.size);
        if let Some(&(_, written)) = self.written.iter().find(|(name, _)| *name == block.name) {
            return if written == size {
                Ok(())
            } else {
                #[cfg(target_family = "wasm")]
                {
                    Err(GpuError::wasm_invalid())
                }
                #[cfg(not(target_family = "wasm"))]
                {
                    Err(GpuError::Invalid(format!("{} is read with strides of {written} and {size}", block.name)))
                }
            };
        }
        self.written.push((block.name, size));
        self.text.push_str("struct ");
        self.text.push_str(block.name);
        self.text.push_str(" {\n");
        let padding = size - block.size;
        for (index, member) in block.members.iter().enumerate() {
            self.text.push_str("    ");
            if index + 1 == block.members.len() && padding > 0 {
                let member_size = block.size - member.offset;
                self.text.push_str("@size(");
                push_usize(&mut self.text, member_size + padding);
                self.text.push_str(") ");
            }
            self.text.push_str(member.name);
            self.text.push_str(": ");
            match member.ty {
                MemberType::Vec4Array(n) => {
                    self.text.push_str("array<vec4<f32>, ");
                    push_usize(&mut self.text, n);
                    self.text.push_str(">,\n");
                }
                ty => {
                    let ty = match ty {
                        MemberType::Float => "f32",
                        MemberType::Int => "i32",
                        MemberType::Uint => "u32",
                        MemberType::Vec2 => "vec2<f32>",
                        MemberType::Vec3 => "vec3<f32>",
                        MemberType::Vec4 => "vec4<f32>",
                        MemberType::Mat4 => "mat4x4<f32>",
                        MemberType::Vec4Array(_) => "",
                    };
                    self.text.push_str(ty);
                    self.text.push_str(",\n");
                }
            }
        }
        self.text.push_str("};\n");
        Ok(())
    }
}

#[inline(never)]
fn push_binding_head(out: &mut String, group: u32, binding: u32) {
    out.push_str("@group(");
    push_usize(out, group as usize);
    out.push_str(") @binding(");
    push_usize(out, binding as usize);
    out.push_str(") ");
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

#[cfg(test)]
mod tests {
    use mln_builtins::layers::circle::programs::CIRCLE;
    use mln_builtins::layers::fill::ubo::FillDrawableUBO;
    use mln_builtins::layers::fill_extrusion::programs::FILL_EXTRUSION_PULLED;
    use mln_engine::shaders::programs::CLIPPING_MASK;
    use mln_gfx::projection_variant::ProjectionVariant;
    use mln_gfx::shaders::program::{Program, Property};
    use mln_gfx::shaders::program_parameters::ProgramParameters;

    use super::*;

    fn declaration(program: &'static Program, uniforms: &[Property], variant: ProjectionVariant) -> Declaration {
        let key = program.variant_key(&ProgramParameters::new(1.0), uniforms, variant);
        Declaration::new(&key).unwrap()
    }

    /// The lines of `text` that declare a variable or a vertex input.
    fn variables(text: &str) -> Vec<&str> {
        text.lines().filter(|line| line.trim_start().starts_with('@')).collect()
    }

    #[test]
    fn a_union_stride_pads_the_block_to_it() {
        let mut structs = Structs::default();
        structs.add(FillDrawableUBO::BLOCK, Some(112)).unwrap();
        assert!(
            structs.text.ends_with("    corner_distance: f32,\n    @size(36) pad2: f32,\n};\n"),
            "{}",
            structs.text
        );
        assert!(structs.add(FillDrawableUBO::BLOCK, Some(112)).is_ok());
        assert!(structs.add(FillDrawableUBO::BLOCK, None).is_err());
    }

    #[test]
    fn a_program_declares_its_buffers_at_their_ids() {
        let declaration = declaration(&CLIPPING_MASK, &[], ProjectionVariant::Mercator);
        assert_eq!(
            variables(&declaration.declarations),
            ["@group(0) @binding(4) var<uniform> projection: ProjectionUBO;"]
        );
        assert_eq!(variables(&declaration.vertex_input), ["    @location(0) pos: vec2<i32>,"]);
        assert_eq!(declaration.index_group, None);
    }

    #[test]
    fn a_variant_declares_what_it_reads() {
        let plain = declaration(&CIRCLE, &[], ProjectionVariant::Mercator);
        assert_eq!(
            variables(&plain.declarations),
            [
                "@group(0) @binding(0) var<uniform> paintParams: GlobalPaintParamsUBO;",
                "@group(0) @binding(4) var<storage, read> projectionVector: array<ProjectionUBO>;",
                "@group(0) @binding(2) var<storage, read> drawableVector: array<CircleDrawableUBO>;",
                "@group(0) @binding(5) var<uniform> props: CircleEvaluatedPropsUBO;",
                "@group(1) @binding(1) var<uniform> globalIndex: GlobalIndexUBO;",
            ]
        );
        assert!(plain.vertex_input.contains("    @location(1) color: vec4<f32>,\n"));
        assert!(!plain.vertex_input.contains("ground_height"));

        // Over terrain, with its color from its uniform.
        let standing = declaration(&CIRCLE, &[Property::new("color")], ProjectionVariant::Terrain);
        assert!(!standing.vertex_input.contains(" color:"));
        assert!(standing.vertex_input.contains("    @location(8) ground_height: f32,\n"));
        assert!(standing.declarations.contains("@group(1) @binding(3) var ground_depth: texture_2d<f32>;\n"));
        assert!(!standing.declarations.contains("ground_depth_sampler"));
        assert_eq!(standing.index_group, Some(2));
    }

    #[test]
    fn a_pulled_program_reads_its_vertices_as_words() {
        let declaration = declaration(&FILL_EXTRUSION_PULLED, &[], ProjectionVariant::Mercator);
        let vertices = "@group(0) @binding(7) var<storage, read> wallVertices: array<u32>;\n";
        assert!(declaration.declarations.contains(vertices));
        assert!(declaration.declarations.contains("var<storage, read> wallPaint: array<f32>;\n"));
        assert!(!declaration.declarations.contains("wallHeights"));
        assert_eq!(declaration.vertex_input, "");
    }
}
