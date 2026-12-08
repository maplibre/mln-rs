//! Shader program validation, creation, and lookup for the Plugin ABI.

use mln_gfx::gfx_types::AttributeDataType;
use mln_gfx::shaders::bindings::{BlockBinding, BufferBinding, MAX_ATTRIBUTES, MAX_TEXTURES, VerticesBinding};
use mln_gfx::shaders::block::{Block, Member, MemberType};
use mln_gfx::shaders::program::{
    Attribute, BufferKind, Program, ProgramBuffer, ProgramTexture, Projection, Property, Stages, TextureRead, Variants,
    VertexWord,
};
use mln_gfx::shaders::source::Sources;
#[cfg(any(not(target_family = "wasm"), feature = "webgpu"))]
use mln_gfx::shaders::source::WgslSource;
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
use mln_gfx::shaders::source::{GlslEsDeclarations, GlslEsSource, Precision};
#[cfg(not(target_family = "wasm"))]
use mln_gfx::shaders::source::{GlslSource, MslSource};
#[cfg(not(target_family = "wasm"))]
use mln_plugin_abi::decode_descriptor;
#[cfg(target_family = "wasm")]
use mln_plugin_abi::json::decode_program_desc;
use mln_plugin_abi::json::{
    AttributeDescJson, AttributeFormatJson, BlockDescJson, BlockMemberTypeJson, BufferDescJson, BufferKindJson,
    ProgramDescJson, ProjectionModeJson, ShaderStagesJson, TextureDescJson, TextureReadJson, VariantsJson,
};
#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
use mln_plugin_abi::json::{GlslEsSourceJson, GlslPrecisionJson};
use mln_plugin_abi::wire::WireAttributeFormat;

use crate::error::Error;
use crate::plugin_host::{
    GLOBAL_HANDLES, GlobalHandleKind, HandleOwner, HostReply, abi_error, decode_name_req, insert_global_reply,
    join_invalid_arg,
};

pub(crate) fn resolve(owner: HandleOwner, handle: u64) -> Result<&'static Program, Error> {
    if handle == 0 {
        return Err(crate::error::c_err!(InvalidArgument, "program handle must not be 0"));
    }
    GLOBAL_HANDLES
        .lock()
        .get::<&'static Program>(owner, handle, GlobalHandleKind::Program)
        .copied()
        .ok_or_else(|| crate::error::c_fmt!(InvalidArgument, "unknown program handle {handle}"))
}

/// Resolves an attribute name against `program`'s declared vertex and instance
/// attributes, returning its `&'static str` name without allocating or leaking.
pub(crate) fn resolve_attribute_name(program: &'static Program, name: &str) -> Result<&'static str, Error> {
    for attr in program.attributes {
        if attr.name == name {
            return Ok(attr.name);
        }
    }
    for attr in program.instance_attributes {
        if attr.name == name {
            return Ok(attr.name);
        }
    }
    Err(join_invalid_arg!(&["program '", program.name, "' has no attribute named '", name, "'"]))
}

/// Resolves a shared layer uniform block (`BufferKind::Uniform`) by buffer name
/// on `program`.
pub(crate) fn resolve_uniform_block(program: &'static Program, buffer_name: &str) -> Result<&'static Block, Error> {
    for buffer in program.buffers {
        if buffer.name == buffer_name {
            return match buffer.kind {
                BufferKind::Uniform(block) => Ok(block),
                _ => Err(join_invalid_arg!(&[
                    "buffer '",
                    buffer_name,
                    "' on program '",
                    program.name,
                    "' is not a shared layer uniform block",
                ])),
            };
        }
    }
    Err(join_invalid_arg!(&["program '", program.name, "' has no uniform buffer named '", buffer_name, "'"]))
}

const ATTRIBUTE_FORMATS: [AttributeDataType; 29] = [
    AttributeDataType::Byte,
    AttributeDataType::Byte2,
    AttributeDataType::Byte3,
    AttributeDataType::Byte4,
    AttributeDataType::UByte,
    AttributeDataType::UByte2,
    AttributeDataType::UByte3,
    AttributeDataType::UByte4,
    AttributeDataType::Short,
    AttributeDataType::Short2,
    AttributeDataType::Short3,
    AttributeDataType::Short4,
    AttributeDataType::UShort,
    AttributeDataType::UShort2,
    AttributeDataType::UShort3,
    AttributeDataType::UShort4,
    AttributeDataType::Int,
    AttributeDataType::Int2,
    AttributeDataType::Int3,
    AttributeDataType::Int4,
    AttributeDataType::UInt,
    AttributeDataType::UInt2,
    AttributeDataType::UInt3,
    AttributeDataType::UInt4,
    AttributeDataType::Float,
    AttributeDataType::Float2,
    AttributeDataType::Float3,
    AttributeDataType::Float4,
    AttributeDataType::UByte4Normalized,
];

pub(crate) fn wire_to_attribute_format(format: WireAttributeFormat) -> AttributeDataType {
    ATTRIBUTE_FORMATS[format as usize]
}

fn json_to_attribute_format(format: AttributeFormatJson) -> AttributeDataType {
    ATTRIBUTE_FORMATS[format as usize]
}

fn to_stages(stages: ShaderStagesJson) -> Stages {
    match stages {
        ShaderStagesJson::Vertex => Stages::Vertex,
        ShaderStagesJson::Fragment => Stages::Fragment,
        ShaderStagesJson::Both => Stages::Both,
    }
}

fn to_projection(mode: ProjectionModeJson) -> Projection {
    match mode {
        ProjectionModeJson::None => Projection::None,
        ProjectionModeJson::PerDraw => Projection::PerDraw,
        ProjectionModeJson::Own => Projection::Own,
    }
}

fn to_texture_read(read: TextureReadJson) -> TextureRead {
    match read {
        TextureReadJson::Filtered => TextureRead::Filtered,
        TextureReadJson::Unfiltered => TextureRead::Unfiltered,
        TextureReadJson::Texels => TextureRead::Texels,
    }
}

#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
fn to_precision(precision: GlslPrecisionJson) -> Precision {
    match precision {
        GlslPrecisionJson::Low => Precision::Low,
        GlslPrecisionJson::Medium => Precision::Medium,
        GlslPrecisionJson::High => Precision::High,
    }
}

fn to_member_type(ty: BlockMemberTypeJson) -> MemberType {
    match ty {
        BlockMemberTypeJson::Float => MemberType::Float,
        BlockMemberTypeJson::Int => MemberType::Int,
        BlockMemberTypeJson::Uint => MemberType::Uint,
        BlockMemberTypeJson::Vec2 => MemberType::Vec2,
        BlockMemberTypeJson::Vec3 => MemberType::Vec3,
        BlockMemberTypeJson::Vec4 => MemberType::Vec4,
        BlockMemberTypeJson::Mat4 => MemberType::Mat4,
        BlockMemberTypeJson::Vec4Array(n) => MemberType::Vec4Array(n as usize),
    }
}

fn member_layout(ty: BlockMemberTypeJson) -> Result<(usize, usize), Error> {
    match ty {
        BlockMemberTypeJson::Float | BlockMemberTypeJson::Int | BlockMemberTypeJson::Uint => Ok((4, 4)),
        BlockMemberTypeJson::Vec2 => Ok((8, 8)),
        BlockMemberTypeJson::Vec3 => Ok((16, 12)),
        BlockMemberTypeJson::Vec4 => Ok((16, 16)),
        BlockMemberTypeJson::Mat4 => Ok((16, 64)),
        BlockMemberTypeJson::Vec4Array(array_length) => {
            if array_length == 0 {
                return Err(crate::error::c_err!(InvalidArgument, "VEC4_ARRAY member must have array_length > 0"));
            }
            let len = usize::try_from(array_length)
                .map_err(|_| crate::error::c_err!(InvalidArgument, "VEC4_ARRAY array_length out of range"))?;
            let size = len
                .checked_mul(16)
                .ok_or_else(|| crate::error::c_err!(InvalidArgument, "VEC4_ARRAY member byte size overflow"))?;
            Ok((16, size))
        }
    }
}

// ---------------------------------------------------------------------------
// In-place validation of `ProgramDescJson` before leaking
// ---------------------------------------------------------------------------

macro_rules! program_err {
    ($name:expr, $msg:expr) => {
        join_invalid_arg!(&["program '", $name, "' ", $msg])
    };
}

macro_rules! program_item_err {
    ($name:expr, $what:expr, $item:expr) => {
        join_invalid_arg!(&["program '", $name, "' ", $what, " '", $item, "'"])
    };
}

macro_rules! block_err {
    ($name:expr, $msg:expr) => {
        join_invalid_arg!(&["block '", $name, "' ", $msg])
    };
}

#[inline]
fn validate_variants(variants: &VariantsJson, label: &str) -> Result<(), Error> {
    #[cfg(target_family = "wasm")]
    let _ = label;
    if let VariantsJson::Defined(text) = variants
        && text.is_empty()
    {
        return Err(join_invalid_arg!(&[label, " must not be empty for variants=defined"]));
    }
    Ok(())
}

/// The id a draw binds `b` at, or `None` for a slot out of range.
fn buffer_binding_id(b: &BufferDescJson) -> Option<BufferBinding> {
    match b.kind {
        BufferKindJson::Uniform => BlockBinding::uniform(b.slot as usize).map(Into::into),
        BufferKindJson::DrawUniform | BufferKindJson::Storage => Some(to_stages(b.stages).id().into()),
        BufferKindJson::VerticesUint | BufferKindJson::VerticesFloat => {
            VerticesBinding::slot(b.slot as usize).map(Into::into)
        }
    }
}

fn buffer_block(b: &BufferDescJson) -> Option<&BlockDescJson> {
    match b.kind {
        BufferKindJson::Uniform | BufferKindJson::DrawUniform | BufferKindJson::Storage => b.block.as_ref(),
        BufferKindJson::VerticesUint | BufferKindJson::VerticesFloat => None,
    }
}

fn find_block<'a>(buffers: &'a [BufferDescJson], name: &str) -> Option<&'a BlockDescJson> {
    for b in buffers {
        if let Some(block) = buffer_block(b)
            && block.name == name
        {
            return Some(block);
        }
    }
    None
}

#[inline]
fn validate_block(desc: Option<&BlockDescJson>, context: &str) -> Result<usize, Error> {
    #[cfg(target_family = "wasm")]
    let _ = context;
    validate_block_inner(
        desc,
        #[cfg(not(target_family = "wasm"))]
        context,
    )
}

#[inline(never)]
fn validate_block_inner(
    desc: Option<&BlockDescJson>,
    #[cfg(not(target_family = "wasm"))] context: &str,
) -> Result<usize, Error> {
    #[cfg(target_family = "wasm")]
    let context = "";
    let Some(desc) = desc else {
        return Err(join_invalid_arg!(&[context, " requires a block descriptor"]));
    };
    if desc.name.is_empty() {
        return Err(join_invalid_arg!(&[context, ": block name must not be empty"]));
    }
    let byte_size = desc.byte_size as usize;
    if byte_size == 0 || !byte_size.is_multiple_of(16) {
        return Err(block_err!(&desc.name, "byte_size must be non-zero and a multiple of 16"));
    }
    let mut running_offset = 0usize;

    for (i, raw) in desc.members.iter().enumerate() {
        if raw.name.is_empty() {
            return Err(block_err!(&desc.name, "has a member with an empty name"));
        }
        if desc.members[..i].iter().any(|m| m.name == raw.name) {
            return Err(join_invalid_arg!(&["block '", &desc.name, "' has duplicate member '", &raw.name, "'"]));
        }
        let (align, elem_size) = member_layout(raw.ty)?;
        let offset = raw.offset as usize;
        if offset != running_offset {
            return Err(join_invalid_arg!(&[
                "block '",
                &desc.name,
                "' member '",
                &raw.name,
                "' offset does not match expected contiguous offset",
            ]));
        }
        if !offset.is_multiple_of(align) {
            return Err(join_invalid_arg!(&[
                "block '",
                &desc.name,
                "' member '",
                &raw.name,
                "' offset is not aligned",
            ]));
        }
        running_offset =
            running_offset.checked_add(elem_size).ok_or_else(|| block_err!(&desc.name, "member offset overflow"))?;
    }

    if running_offset != byte_size {
        return Err(block_err!(&desc.name, "members do not match byte_size"));
    }

    Ok(byte_size)
}

#[inline(never)]
fn validate_attributes(
    raw_attrs: &[AttributeDescJson],
    program_name: &str,
    prior: &[AttributeDescJson],
) -> Result<(), Error> {
    for (i, a) in raw_attrs.iter().enumerate() {
        if a.name.is_empty() {
            return Err(program_err!(program_name, "has an empty attribute name"));
        }
        if prior.iter().any(|existing| existing.name == a.name)
            || raw_attrs[..i].iter().any(|existing| existing.name == a.name)
        {
            return Err(program_item_err!(program_name, "has duplicate attribute", &a.name));
        }
        validate_variants(&a.variants, "attribute.variants")?;
    }
    Ok(())
}

#[inline(never)]
fn validate_buffers(name: &str, raw_buffers: &[BufferDescJson]) -> Result<(), Error> {
    for (i, b) in raw_buffers.iter().enumerate() {
        if b.name.is_empty() {
            return Err(program_err!(name, "buffer name must not be empty"));
        }
        let prior = &raw_buffers[..i];
        if prior.iter().any(|existing| existing.name == b.name) {
            return Err(program_item_err!(name, "has duplicate buffer name", &b.name));
        }
        let stages = to_stages(b.stages);
        validate_variants(&b.variants, "buffer.variants")?;

        match b.kind {
            BufferKindJson::Uniform => {
                if BlockBinding::uniform(b.slot as usize).is_none() {
                    return Err(join_invalid_arg!(&["uniform buffer '", &b.name, "' slot exceeds maximum"]));
                }
                let _ = validate_block(b.block.as_ref(), &b.name)?;
            }
            BufferKindJson::DrawUniform => {
                let _ = validate_block(b.block.as_ref(), &b.name)?;
            }
            BufferKindJson::Storage => {
                let block_size = validate_block(b.block.as_ref(), &b.name)?;
                let stride = if b.storage_stride == 0 { block_size } else { b.storage_stride as usize };
                if stride < block_size || !stride.is_multiple_of(16) {
                    return Err(join_invalid_arg!(&[
                        "storage buffer '",
                        &b.name,
                        "' stride must be >= block byte_size and a multiple of 16",
                    ]));
                }
            }
            BufferKindJson::VerticesUint | BufferKindJson::VerticesFloat => {
                if VerticesBinding::slot(b.slot as usize).is_none() {
                    return Err(join_invalid_arg!(&["vertex storage buffer '", &b.name, "' slot exceeds maximum"]));
                }
                if stages != Stages::Vertex {
                    return Err(join_invalid_arg!(&[
                        "vertex storage buffer '",
                        &b.name,
                        "' must use vertex stage only",
                    ]));
                }
                if b.block.is_some() {
                    return Err(join_invalid_arg!(&["vertex storage buffer '", &b.name, "' must not declare a block"]));
                }
            }
        }

        let id = buffer_binding_id(b);
        if prior.iter().any(|existing| buffer_binding_id(existing) == id) {
            return Err(program_item_err!(name, "buffer collides on binding id", &b.name));
        }

        if let Some(block) = buffer_block(b)
            && let Some(existing) = find_block(prior, &block.name)
            && existing != block
        {
            return Err(program_item_err!(name, "declares conflicting layouts for block", &block.name));
        }
    }
    Ok(())
}

#[inline(never)]
fn validate_textures(name: &str, raw_textures: &[TextureDescJson]) -> Result<(), Error> {
    if raw_textures.len() > MAX_TEXTURES {
        return Err(program_err!(name, "declares too many textures"));
    }
    for (i, t) in raw_textures.iter().enumerate() {
        if t.name.is_empty() {
            continue;
        }
        if raw_textures[..i].iter().any(|existing| existing.name == t.name) {
            return Err(program_item_err!(name, "has duplicate texture name", &t.name));
        }
        validate_variants(&t.variants, "texture.variants")?;
    }
    Ok(())
}

#[cfg(any(not(target_family = "wasm"), feature = "gl"))]
#[inline(never)]
fn validate_glsl_es(
    name: &str,
    src: &GlslEsSourceJson,
    buffers: &[BufferDescJson],
    attributes: &[AttributeDescJson],
    instance_attributes: &[AttributeDescJson],
    textures: &[TextureDescJson],
) -> Result<(), Error> {
    if src.vertex.is_empty() || src.fragment.is_empty() {
        return Err(program_err!(name, "glsl_es source must provide non-empty vertex and fragment text"));
    }
    for mp in &src.member_precisions {
        let Some(block) = find_block(buffers, &mp.block_name) else {
            return Err(program_item_err!(name, "glsl_es references unknown block", &mp.block_name));
        };
        for m_name in &mp.member_names {
            if !block.members.iter().any(|m| m.name == *m_name) {
                return Err(join_invalid_arg!(&[
                    "program '",
                    name,
                    "' glsl_es references unknown member '",
                    m_name,
                    "' on block '",
                    &mp.block_name,
                    "'",
                ]));
            }
        }
    }

    for ap in &src.attribute_precisions {
        for a_name in &ap.attribute_names {
            if !attributes.iter().any(|a| a.name == *a_name) && !instance_attributes.iter().any(|a| a.name == *a_name) {
                return Err(program_item_err!(name, "glsl_es references unknown attribute", a_name));
            }
        }
    }

    for t_name in &src.highp_samplers {
        if !textures.iter().any(|t| !t.name.is_empty() && t.name == *t_name) {
            return Err(program_item_err!(name, "glsl_es references unknown texture", t_name));
        }
    }

    Ok(())
}

#[inline(never)]
fn validate_program(desc: &ProgramDescJson) -> Result<(), Error> {
    if desc.name.is_empty() {
        return Err(crate::error::c_err!(InvalidArgument, "program.name must not be empty"));
    }
    let name = &desc.name;
    validate_buffers(name, &desc.buffers)?;

    if desc.attributes.len().saturating_add(desc.instance_attributes.len()) > MAX_ATTRIBUTES {
        return Err(program_err!(name, "declares too many attributes"));
    }
    validate_attributes(&desc.attributes, name, &[])?;
    validate_attributes(&desc.instance_attributes, name, &desc.attributes)?;
    validate_textures(name, &desc.textures)?;

    for (i, p_name) in desc.properties.iter().enumerate() {
        if p_name.is_empty() {
            return Err(program_err!(name, "has an empty property name"));
        }
        if desc.properties[..i].iter().any(|existing| existing == p_name) {
            return Err(program_item_err!(name, "has duplicate property", p_name));
        }
    }

    #[cfg(any(not(target_family = "wasm"), feature = "webgpu"))]
    if let Some(src) = &desc.wgsl
        && src.vertex.is_empty()
        && src.fragment.is_empty()
    {
        return Err(program_err!(name, "wgsl source must provide vertex or fragment text"));
    }

    #[cfg(not(target_family = "wasm"))]
    if let Some(src) = &desc.msl
        && (src.vertex_main_function.is_empty() || src.fragment_main_function.is_empty() || src.source.is_empty())
    {
        return Err(program_err!(
            name,
            "msl source must provide non-empty vertex_main_function, fragment_main_function, and source"
        ));
    }

    #[cfg(not(target_family = "wasm"))]
    if let Some(src) = &desc.glsl
        && (src.vertex.is_empty() || src.fragment.is_empty())
    {
        return Err(program_err!(name, "glsl source must provide non-empty vertex and fragment text"));
    }

    #[cfg(any(not(target_family = "wasm"), feature = "gl"))]
    if let Some(src) = &desc.glsl_es {
        validate_glsl_es(name, src, &desc.buffers, &desc.attributes, &desc.instance_attributes, &desc.textures)?;
    }

    Ok(())
}

#[inline(never)]
pub(crate) fn leak_str(s: &mut String) -> &'static str {
    Box::leak(core::mem::take(s).into_boxed_str())
}

fn leak_slice<T>(v: Vec<T>) -> &'static [T] {
    Box::leak(v.into_boxed_slice())
}

#[inline(never)]
pub(crate) fn leak_strings(v: &mut [String]) -> &'static [&'static str] {
    let mut out = Vec::with_capacity(v.len());
    for s in v {
        out.push(leak_str(s));
    }
    leak_slice(out)
}

#[inline(never)]
fn leak_variants(v: &mut VariantsJson) -> Variants {
    match v {
        VariantsJson::All => Variants::All,
        VariantsJson::Standing => Variants::Standing,
        VariantsJson::PerVertex => Variants::PerVertex,
        VariantsJson::Defined(s) => Variants::Defined(leak_str(s)),
    }
}

#[inline(never)]
fn leak_block(block: &mut BlockDescJson, cache: &mut Vec<(&'static str, &'static Block)>) -> &'static Block {
    if let Some(&(_, existing)) = cache.iter().find(|&&(name, _)| name == block.name) {
        return existing;
    }
    let mut members = Vec::with_capacity(block.members.len());
    for m in &mut block.members {
        members.push(Member { name: leak_str(&mut m.name), ty: to_member_type(m.ty), offset: m.offset as usize });
    }
    let name = leak_str(&mut block.name);
    let leaked: &'static Block =
        Box::leak(Box::new(Block { name, size: block.byte_size as usize, members: leak_slice(members) }));
    cache.push((name, leaked));
    leaked
}

#[inline(never)]
fn leak_attrs(attrs: &mut [AttributeDescJson]) -> &'static [Attribute] {
    let mut out = Vec::with_capacity(attrs.len());
    for a in attrs {
        out.push(Attribute {
            name: leak_str(&mut a.name),
            format: json_to_attribute_format(a.format),
            variants: leak_variants(&mut a.variants),
        });
    }
    leak_slice(out)
}

#[inline(never)]
fn leak_program(mut desc: ProgramDescJson) -> &'static Program {
    let mut block_cache: Vec<(&'static str, &'static Block)> = Vec::new();

    let mut buffers = Vec::with_capacity(desc.buffers.len());
    for b in &mut desc.buffers {
        let Some(id) = buffer_binding_id(b) else {
            continue;
        };
        let stages = to_stages(b.stages);
        let kind = match b.kind {
            BufferKindJson::Uniform | BufferKindJson::DrawUniform | BufferKindJson::Storage => {
                let Some(block) = b.block.as_mut() else {
                    continue;
                };
                let leaked = leak_block(block, &mut block_cache);
                match b.kind {
                    BufferKindJson::Uniform => BufferKind::Uniform(leaked),
                    BufferKindJson::DrawUniform => BufferKind::DrawUniform(leaked),
                    _ => {
                        let stride = if b.storage_stride == 0 { leaked.size } else { b.storage_stride as usize };
                        BufferKind::Storage { block: leaked, stride }
                    }
                }
            }
            BufferKindJson::VerticesUint => BufferKind::Vertices(VertexWord::Uint),
            BufferKindJson::VerticesFloat => BufferKind::Vertices(VertexWord::Float),
        };
        buffers.push(ProgramBuffer {
            id,
            name: leak_str(&mut b.name),
            kind,
            stages,
            variants: leak_variants(&mut b.variants),
        });
    }

    let attributes = leak_attrs(&mut desc.attributes);
    let instance_attributes = leak_attrs(&mut desc.instance_attributes);

    let mut textures = Vec::with_capacity(desc.textures.len());
    for t in &mut desc.textures {
        if t.name.is_empty() {
            textures.push(ProgramTexture::UNUSED);
        } else {
            textures.push(ProgramTexture {
                name: leak_str(&mut t.name),
                read: to_texture_read(t.read),
                stages: to_stages(t.stages),
                variants: leak_variants(&mut t.variants),
            });
        }
    }

    let mut properties = Vec::with_capacity(desc.properties.len());
    for p in &mut desc.properties {
        properties.push(Property { name: leak_str(p) });
    }

    let mut sources = Sources::NONE;
    #[cfg(any(not(target_family = "wasm"), feature = "webgpu"))]
    if let Some(wgsl) = desc.wgsl.as_mut() {
        let opt_leak = |s: &mut String| (!s.is_empty()).then(|| leak_str(s));
        let leaked = Box::leak(Box::new(WgslSource {
            vertex: opt_leak(&mut wgsl.vertex),
            fragment: opt_leak(&mut wgsl.fragment),
            prelude: opt_leak(&mut wgsl.prelude),
        }));
        sources = sources.wgsl(leaked);
    }
    #[cfg(not(target_family = "wasm"))]
    if let Some(msl) = desc.msl.as_mut() {
        let leaked = Box::leak(Box::new(MslSource {
            vertex_main_function: leak_str(&mut msl.vertex_main_function),
            fragment_main_function: leak_str(&mut msl.fragment_main_function),
            source: leak_str(&mut msl.source),
            fast_math: msl.fast_math,
        }));
        sources = sources.msl(leaked);
    }
    #[cfg(not(target_family = "wasm"))]
    if let Some(glsl) = desc.glsl.as_mut() {
        let leaked = Box::leak(Box::new(GlslSource {
            vertex: leak_str(&mut glsl.vertex),
            fragment: leak_str(&mut glsl.fragment),
        }));
        sources = sources.glsl(leaked);
    }
    #[cfg(any(not(target_family = "wasm"), feature = "gl"))]
    if let Some(glsl_es) = desc.glsl_es.as_mut() {
        let mut member_decls = Vec::with_capacity(glsl_es.member_precisions.len());
        for mp in &mut glsl_es.member_precisions {
            if let Some(&(_, block)) = block_cache.iter().find(|&&(n, _)| n == mp.block_name) {
                member_decls.push((block, to_precision(mp.precision), leak_strings(&mut mp.member_names)));
            }
        }
        let mut attr_decls = Vec::with_capacity(glsl_es.attribute_precisions.len());
        for ap in &mut glsl_es.attribute_precisions {
            attr_decls.push((to_precision(ap.precision), leak_strings(&mut ap.attribute_names)));
        }
        let highp_samplers = leak_strings(&mut glsl_es.highp_samplers);
        let declarations: &'static GlslEsDeclarations = Box::leak(Box::new(GlslEsDeclarations {
            members: leak_slice(member_decls),
            attributes: leak_slice(attr_decls),
            highp_samplers,
        }));
        let leaked = Box::leak(Box::new(GlslEsSource {
            vertex: leak_str(&mut glsl_es.vertex),
            fragment: leak_str(&mut glsl_es.fragment),
            declarations,
        }));
        sources = sources.glsl_es(leaked);
    }

    Box::leak(Box::new(Program {
        name: leak_str(&mut desc.name),
        buffers: leak_slice(buffers),
        paint_params: desc.paint_params.map(to_stages),
        projection: to_projection(desc.projection),
        clip_layer_depth: false,
        attributes,
        instance_attributes,
        textures: leak_slice(textures),
        properties: leak_slice(properties),
        sources,
    }))
}

#[inline(never)]
pub(crate) fn create_program(owner: HandleOwner, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    #[cfg(not(target_family = "wasm"))]
    let desc: ProgramDescJson = decode_descriptor(req).map_err(abi_error)?;
    #[cfg(target_family = "wasm")]
    let desc: ProgramDescJson =
        decode_program_desc::<{ cfg!(feature = "webgpu") }, { cfg!(feature = "gl") }>(req).map_err(abi_error)?;
    validate_program(&desc)?;
    let program = leak_program(desc);
    insert_global_reply(owner, GlobalHandleKind::Program, program, out);
    Ok(())
}

pub(crate) fn buffer_id(owner: HandleOwner, handle: u64, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let program = resolve(owner, handle)?;
    let name = decode_name_req(req)?;
    for buf in program.buffers {
        if buf.name == name {
            return out.set_u32_wire(buf.id.index() as u32);
        }
    }
    Err(crate::error::c_fmt!(NotFound, "program '{}' has no buffer named '{name}'", program.name))
}

pub(crate) fn texture_slot(owner: HandleOwner, handle: u64, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let program = resolve(owner, handle)?;
    let name = decode_name_req(req)?;
    for (slot, tex) in program.textures.iter().enumerate() {
        if !tex.is_unused() && tex.name == name {
            return out.set_u32_wire(slot as u32);
        }
    }
    Err(crate::error::c_fmt!(NotFound, "program '{}' has no texture named '{name}'", program.name))
}
