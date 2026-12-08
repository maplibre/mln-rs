//! Renderer-thread GPU resources, meshes, ground heights, draw submission, and
//! `AfterGpu` lifecycle host calls (`0x0105..0x0107`, `0x0700..0x0812`).

use core::ffi::c_void;

use glam::Vec2;
use mln_engine::draw::ground::{GroundHeights, height_binding};
use mln_engine::draw::{
    Composite, Depth, Draw, DrawRange, Draws, GpuEnd, Group, IndexBuffer, LendAt, Mesh, MeshDesc, Resources,
    SendAfterGpu, Target, Texture, Textures, Uniforms, VertexAttribute, VertexBinding, VertexBuffer,
};
use mln_engine::layer::binders::PaintAttributes;
use mln_engine::layer::dynamic::{DynamicPrepareCx, DynamicTileCx};
use mln_gfx::color_mode::ColorMode;
use mln_gfx::cull_face_mode::CullFaceMode;
use mln_gfx::draw_mode::DrawMode;
use mln_gfx::gfx_types::DrawModeType;
use mln_gfx::gpu::TextureFormat;
use mln_gfx::shaders::bindings::{MAX_TEXTURES, TextureSlot};
use mln_gfx::shaders::program::Program;
use mln_gfx::texture2d::SamplerState;
use mln_gfx::types::{
    CullFaceSideType, CullFaceWindingType, DepthMaskType, TextureChannelDataType, TextureFilterType, TextureWrapType,
};
use mln_gfx::{Rgba, Size};
use mln_plugin_abi::pod::{GpuEndPod, LendAtPod};
use mln_plugin_abi::wire::{
    CreateTargetReq, CreateTextureReq, CreateVerticesReq, DrawsSetCompositeReq, GroundHeightsApplyReq,
    MeshBindVerticesReq, MeshInfoReply, MeshSetPaintReq, MeshSetSamplerReq, MeshSetTextureReq, TargetSetSizeReq,
    WireColorMode, WireCullFaceMode, WireCullFaceSide, WireCullFaceWinding, WireDepthMode, WireDrawMode,
    WireDrawOptions, WireLayerBlend, WireMeshDesc, WireSamplerState, WireTextureChannelType, WireTextureFilter,
    WireTextureFormat, WireTextureWrap, WireVertexBinding, WriteTextureReq, decode_draws_push_borrowed,
    decode_draws_set_block_req_borrowed,
};
use mln_plugin_abi::{GuestOp, pod};
use mln_style::types::LayerBlendType;

use crate::error::Error;
use crate::plugin_host::context::{borrow_frame, projection_ubo_from_wire};
use crate::plugin_host::program::{
    resolve as resolve_program, resolve_attribute_name, resolve_uniform_block, wire_to_attribute_format,
};
use crate::plugin_host::{
    BorrowedKind, GLOBAL_HANDLES, GlobalHandleKind, HandleOwner, HostReply, RenderHandleKind, abi_error, borrow_ptr,
    decode_handle_req, decode_req, insert_global_reply, insert_render, insert_render_reply, insert_texture_reply,
    lookup_borrowed, overscaled_tile_id, parse_registration_target, to_projection_variant_wire, unknown_handle,
    unwrapped_tile_id, with_render_handles,
};

// ---------------------------------------------------------------------------
// Scoped Resources & Draws wrappers
// ---------------------------------------------------------------------------

pub(crate) struct HostResources {
    owner: *mut c_void,
    is_prepare: bool,
}

impl HostResources {
    pub(crate) fn from_tile_cx(cx: *mut DynamicTileCx<'_, '_>) -> Self {
        Self { owner: cx.cast(), is_prepare: false }
    }

    pub(crate) fn from_prepare_cx(cx: *mut DynamicPrepareCx<'_, '_>) -> Self {
        Self { owner: cx.cast(), is_prepare: true }
    }
}

pub(crate) struct HostDraws<'a> {
    inner: &'a mut Draws,
}

impl<'a> HostDraws<'a> {
    pub(crate) fn new(draws: &'a mut Draws) -> Self {
        Self { inner: draws }
    }
}

#[inline(never)]
pub(crate) fn borrow_resources<'a>(handle: u64) -> Result<&'a mut Resources<'a>, Error> {
    let ptr = borrow_ptr(handle, BorrowedKind::Resources)?;
    // SAFETY: borrowed handle is valid for the enclosing synchronous `tile` or `prepare` call,
    // and each host call runs sequentially without aliasing other borrows of the context.
    unsafe {
        let hr = &*ptr.cast::<HostResources>();
        if hr.is_prepare {
            Ok(&mut (*hr.owner.cast::<DynamicPrepareCx<'a, 'a>>()).res)
        } else {
            Ok(&mut (*hr.owner.cast::<DynamicTileCx<'a, 'a>>()).res)
        }
    }
}

pub(crate) fn borrow_draws<'a>(handle: u64) -> Result<&'a mut Draws, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous `prepare` callback.
    Ok(unsafe { (*borrow_ptr(handle, BorrowedKind::Draws)?.cast::<HostDraws<'a>>()).inner })
}

// ---------------------------------------------------------------------------
// Conversion helpers
// ---------------------------------------------------------------------------

pub(crate) fn to_channel_type(ty: WireTextureChannelType) -> TextureChannelDataType {
    match ty {
        WireTextureChannelType::UnsignedByte => TextureChannelDataType::UnsignedByte,
        WireTextureChannelType::HalfFloat => TextureChannelDataType::HalfFloat,
        WireTextureChannelType::Float => TextureChannelDataType::Float,
    }
}

pub(crate) fn from_channel_type(ty: TextureChannelDataType) -> WireTextureChannelType {
    match ty {
        TextureChannelDataType::UnsignedByte => WireTextureChannelType::UnsignedByte,
        TextureChannelDataType::HalfFloat => WireTextureChannelType::HalfFloat,
        TextureChannelDataType::Float => WireTextureChannelType::Float,
    }
}

fn to_color_mode(mode: WireColorMode) -> ColorMode {
    match mode {
        WireColorMode::AlphaBlended => ColorMode::alpha_blended(),
        WireColorMode::Unblended => ColorMode::unblended(),
        WireColorMode::Additive => ColorMode::additive(),
        WireColorMode::Disabled => ColorMode::disabled(),
    }
}

fn to_cull_face_mode(mode: WireCullFaceMode) -> CullFaceMode {
    let side = match mode.side {
        WireCullFaceSide::Back => CullFaceSideType::Back,
        WireCullFaceSide::Front => CullFaceSideType::Front,
        WireCullFaceSide::FrontAndBack => CullFaceSideType::FrontAndBack,
    };
    let winding = match mode.winding {
        WireCullFaceWinding::Ccw => CullFaceWindingType::CounterClockwise,
        WireCullFaceWinding::Cw => CullFaceWindingType::Clockwise,
    };
    CullFaceMode { enabled: mode.enabled, side, winding }
}

fn to_draw_mode(mode: WireDrawMode) -> DrawMode {
    let clamped = |s: f32| if s > 0.0 { s } else { 1.0 };
    match mode {
        WireDrawMode::Triangles => DrawMode::Triangles(),
        WireDrawMode::TriangleStrip => DrawMode { kind: DrawModeType::TriangleStrip, size: 0.0 },
        WireDrawMode::TriangleFan => DrawMode { kind: DrawModeType::TriangleFan, size: 0.0 },
        WireDrawMode::Lines(s) => DrawMode { kind: DrawModeType::Lines, size: clamped(s) },
        WireDrawMode::LineLoop(s) => DrawMode { kind: DrawModeType::LineLoop, size: clamped(s) },
        WireDrawMode::LineStrip(s) => DrawMode { kind: DrawModeType::LineStrip, size: clamped(s) },
        WireDrawMode::Points(s) => DrawMode { kind: DrawModeType::Points, size: clamped(s) },
    }
}

fn to_texture_format(fmt: WireTextureFormat) -> TextureFormat {
    match fmt {
        WireTextureFormat::Rgba8Unorm => TextureFormat::Rgba8Unorm,
        WireTextureFormat::R8Unorm => TextureFormat::R8Unorm,
        WireTextureFormat::A8Unorm => TextureFormat::A8Unorm,
        WireTextureFormat::R16Float => TextureFormat::R16Float,
        WireTextureFormat::R32Float => TextureFormat::R32Float,
        WireTextureFormat::Rgba16Float => TextureFormat::Rgba16Float,
        WireTextureFormat::Rgba32Float => TextureFormat::Rgba32Float,
    }
}

fn to_sampler(s: WireSamplerState) -> SamplerState {
    let filter = match s.filter {
        WireTextureFilter::Nearest => TextureFilterType::Nearest,
        WireTextureFilter::Linear => TextureFilterType::Linear,
    };
    let wrap = |w: WireTextureWrap| match w {
        WireTextureWrap::Clamp => TextureWrapType::Clamp,
        WireTextureWrap::Repeat => TextureWrapType::Repeat,
    };
    SamplerState {
        filter,
        wrap_u: wrap(s.wrap_u),
        wrap_v: wrap(s.wrap_v),
        max_anisotropy: s.max_anisotropy.max(1),
        mipmapped: s.mipmapped,
    }
}

fn to_layer_blend(blend: WireLayerBlend) -> LayerBlendType {
    match blend {
        WireLayerBlend::Normal => LayerBlendType::Normal,
        WireLayerBlend::Multiply => LayerBlendType::Multiply,
        WireLayerBlend::Screen => LayerBlendType::Screen,
        WireLayerBlend::Overlay => LayerBlendType::Overlay,
        WireLayerBlend::Darken => LayerBlendType::Darken,
        WireLayerBlend::Lighten => LayerBlendType::Lighten,
        WireLayerBlend::ColorDodge => LayerBlendType::ColorDodge,
        WireLayerBlend::ColorBurn => LayerBlendType::ColorBurn,
        WireLayerBlend::HardLight => LayerBlendType::HardLight,
        WireLayerBlend::SoftLight => LayerBlendType::SoftLight,
        WireLayerBlend::Difference => LayerBlendType::Difference,
        WireLayerBlend::Exclusion => LayerBlendType::Exclusion,
        WireLayerBlend::Hue => LayerBlendType::Hue,
        WireLayerBlend::Saturation => LayerBlendType::Saturation,
        WireLayerBlend::Color => LayerBlendType::Color,
        WireLayerBlend::Luminosity => LayerBlendType::Luminosity,
        WireLayerBlend::PlusLighter => LayerBlendType::PlusLighter,
    }
}

fn to_draw_options(opts: WireDrawOptions) -> Draw {
    let depth = match opts.depth {
        WireDepthMode::Layer { sub_layer, write } => {
            let mask = if write { DepthMaskType::ReadWrite } else { DepthMaskType::ReadOnly };
            Depth::Layer { sub_layer, mask }
        }
        WireDepthMode::Off => Depth::Off,
        WireDepthMode::Volume { write } => {
            let mask = if write { DepthMaskType::ReadWrite } else { DepthMaskType::ReadOnly };
            Depth::Volume { mask }
        }
    };
    Draw { order: opts.order, opaque: opts.opaque, depth, clip: opts.clip }
}

fn convert_vertex_binding(
    owner: HandleOwner,
    program: &'static Program,
    binding: &WireVertexBinding,
) -> Result<VertexBinding, Error> {
    if binding.stride == 0 {
        return Err(crate::error::c_err!(InvalidArgument, "vertex_binding.stride must not be zero"));
    }
    let buf = with_render_handles(|tables| {
        tables.get::<VertexBuffer>(owner, binding.buffer_handle, RenderHandleKind::VertexBuffer).cloned()
    })
    .ok_or_else(|| unknown_handle!("vertex_buffer", binding.buffer_handle))?;
    let mut attrs = Vec::with_capacity(binding.attributes.len());
    for raw in &binding.attributes {
        let static_name = resolve_attribute_name(program, &raw.name)?;
        let format = wire_to_attribute_format(raw.format);
        attrs.push(VertexAttribute { name: static_name, format, offset: raw.offset });
    }
    Ok(VertexBinding::new(&buf, binding.stride, attrs).starting_at(binding.first_vertex))
}

// ---------------------------------------------------------------------------
// 0x0700: GPU Resources
// ---------------------------------------------------------------------------

#[inline(never)]
pub(crate) fn validate_vertex_payload(vertex_count: u32, stride: u32, payload_len: usize) -> Result<(), Error> {
    if stride == 0 {
        return Err(crate::error::c_err!(InvalidArgument, "stride must not be zero"));
    }
    let expected = (vertex_count as usize)
        .checked_mul(stride as usize)
        .ok_or_else(|| crate::error::c_err!(InvalidArgument, "vertex_count * stride overflow"))?;
    if payload_len != expected {
        return Err(crate::error::c_fmt!(
            InvalidArgument,
            "vertex bytes length {payload_len} does not match vertex_count ({vertex_count}) * stride ({stride})"
        ));
    }
    Ok(())
}

#[inline(never)]
fn validate_texture_slot(slot: u32) -> Result<TextureSlot, Error> {
    TextureSlot::try_from(slot).map_err(|error| crate::error::c_fmt!(InvalidArgument, "{error}"))
}

#[inline(never)]
fn get_texture(owner: HandleOwner, handle: u64) -> Result<Texture, Error> {
    with_render_handles(|tables| tables.get::<Texture>(owner, handle, RenderHandleKind::Texture).cloned())
        .ok_or_else(|| unknown_handle!("texture", handle))
}

#[inline(never)]
fn get_target(owner: HandleOwner, handle: u64) -> Result<Target, Error> {
    with_render_handles(|tables| tables.get::<Target>(owner, handle, RenderHandleKind::Target).cloned())
        .ok_or_else(|| unknown_handle!("target", handle))
}

#[inline(never)]
fn resolve_optional_target(owner: HandleOwner, target_handle: Option<u64>) -> Result<Option<Target>, Error> {
    target_handle.map(|th| get_target(owner, th)).transpose()
}

fn draw_group<'a>(draws: &'a mut Draws, target: Option<&Target>) -> &'a mut Group {
    match target {
        Some(t) => draws.target(t),
        None => draws.main(),
    }
}

#[inline(never)]
fn with_mesh(owner: HandleOwner, mesh_handle: u64, f: &mut dyn FnMut(&Mesh)) -> Result<(), Error> {
    with_render_handles(|tables| {
        let mesh = tables
            .get::<Mesh>(owner, mesh_handle, RenderHandleKind::Mesh)
            .ok_or_else(|| unknown_handle!("mesh", mesh_handle))?;
        f(mesh);
        Ok(())
    })
}

pub(crate) fn create_vertices(
    owner: HandleOwner,
    res: &mut Resources<'_>,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let CreateVerticesReq { vertex_count, stride, dynamic } = decode_req(req)?;
    validate_vertex_payload(vertex_count, stride, payload.len())?;
    let buf = if dynamic { res.dynamic_vertices(payload) } else { res.vertices(payload) };
    insert_render_reply(owner, RenderHandleKind::VertexBuffer, buf, out);
    Ok(())
}

pub(crate) fn update_vertices(
    owner: HandleOwner,
    res: &mut Resources<'_>,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let vb_handle = decode_handle_req(req)?;
    let updated = match with_render_handles(|tables| {
        tables.get::<VertexBuffer>(owner, vb_handle, RenderHandleKind::VertexBuffer).cloned()
    }) {
        Some(vb) => res.update_vertices(&vb, payload),
        None => false,
    };
    out.set_bool_wire(updated);
    Ok(())
}

pub(crate) fn create_indexes(
    owner: HandleOwner,
    res: &mut Resources<'_>,
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let indexes = pod::decode_u16_slice(payload).map_err(abi_error)?;
    let buf = res.indexes(&indexes);
    insert_render_reply(owner, RenderHandleKind::IndexBuffer, buf, out);
    Ok(())
}

pub(crate) fn quad_indexes(owner: HandleOwner, res: &mut Resources<'_>, out: &mut HostReply) {
    let buf = res.quad_indexes();
    insert_render_reply(owner, RenderHandleKind::IndexBuffer, buf, out);
}

pub(crate) fn create_texture(
    owner: HandleOwner,
    res: &mut Resources<'_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let CreateTextureReq { format, sampler } = decode_req(req)?;
    let tex = res.texture(to_texture_format(format), to_sampler(sampler));
    insert_texture_reply(owner, tex, false, out)
}

pub(crate) fn write_texture(
    owner: HandleOwner,
    res: &mut Resources<'_>,
    req: &[u8],
    payload: &[u8],
) -> Result<(), Error> {
    let WriteTextureReq { texture_handle, x, y, width, height, is_region } = decode_req(req)?;
    let tex = get_texture(owner, texture_handle)?;
    let outcome = if is_region {
        res.write_texture_region(&tex, payload, x, y, Size::new(width, height))
    } else {
        res.write_texture(&tex, payload, Size::new(width, height))
    };
    outcome.map_err(|e| crate::error::c_fmt!(Failed, "write_texture failed: {e}"))?;
    Ok(())
}

pub(crate) fn create_target(
    owner: HandleOwner,
    res: &mut Resources<'_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let CreateTargetReq { width, height, channel_type, clear_color } = decode_req(req)?;
    let clear = Rgba::new(clear_color.r, clear_color.g, clear_color.b, clear_color.a);
    let target = res.target(Size::new(width, height), to_channel_type(channel_type), clear);
    insert_render_reply(owner, RenderHandleKind::Target, target, out);
    Ok(())
}

pub(crate) fn target_set_size(owner: HandleOwner, res: &mut Resources<'_>, req: &[u8]) -> Result<(), Error> {
    let TargetSetSizeReq { target_handle, width, height } = decode_req(req)?;
    let target = get_target(owner, target_handle)?;
    target.set_size(res, Size::new(width, height));
    Ok(())
}

pub(crate) fn target_holds(
    owner: HandleOwner,
    res: &mut Resources<'_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let target_handle = decode_handle_req(req)?;
    let holds = match with_render_handles(|tables| {
        tables.get::<Target>(owner, target_handle, RenderHandleKind::Target).cloned()
    }) {
        Some(target) => target.holds(res),
        None => false,
    };
    out.set_bool_wire(holds);
    Ok(())
}

pub(crate) fn target_texture(owner: HandleOwner, handle: u64, out: &mut HostReply) -> Result<(), Error> {
    let Some(target) =
        with_render_handles(|tables| tables.get::<Target>(owner, handle, RenderHandleKind::Target).cloned())
    else {
        out.set_none_wire();
        return Ok(());
    };
    insert_texture_reply(owner, target.texture().clone(), true, out)
}

#[inline(never)]
fn convert_vertex_bindings(
    owner: HandleOwner,
    program: &'static Program,
    raw: &[WireVertexBinding],
    extra_cap: usize,
) -> Result<Vec<VertexBinding>, Error> {
    let mut out = Vec::with_capacity(raw.len() + extra_cap);
    for b in raw {
        out.push(convert_vertex_binding(owner, program, b)?);
    }
    Ok(out)
}

#[inline(never)]
pub(crate) fn create_mesh(
    owner: HandleOwner,
    res: &mut Resources<'_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let desc: WireMeshDesc = decode_req(req)?;
    let program = resolve_program(owner, desc.program_handle)?;
    let variant = to_projection_variant_wire(desc.projection_variant);
    let color_mode = to_color_mode(desc.color_mode);
    let cull_face_mode = to_cull_face_mode(desc.cull_face_mode);
    let mode = to_draw_mode(desc.draw_mode);

    let mut vertices = convert_vertex_bindings(owner, program, &desc.vertex_bindings, 1)?;
    let mut instances = if desc.instance_bindings.is_empty() {
        None
    } else {
        Some(convert_vertex_bindings(owner, program, &desc.instance_bindings, 1)?)
    };

    if desc.texture_handles.len() > MAX_TEXTURES {
        return Err(crate::error::c_fmt!(
            InvalidArgument,
            "mesh_desc.texture_handles length ({}) exceeds maximum ({MAX_TEXTURES})",
            desc.texture_handles.len()
        ));
    }

    let (indexes, uniforms, paint_binding, textures) = with_render_handles(|tables| -> Result<_, Error> {
        let indexes = tables
            .get::<IndexBuffer>(owner, desc.indexes_handle, RenderHandleKind::IndexBuffer)
            .cloned()
            .ok_or_else(|| unknown_handle!("index_buffer", desc.indexes_handle))?;
        let (uniforms, paint_binding) = match desc.paint_attributes_handle {
            Some(paint_handle) => tables
                .get::<PaintAttributes>(owner, paint_handle, RenderHandleKind::PaintAttributes)
                .map(|p| (p.uniforms, p.vertices.clone()))
                .ok_or_else(|| unknown_handle!("paint_attributes", paint_handle))?,
            None => (Uniforms::default(), None),
        };
        let mut textures = Textures::default();
        for (slot, maybe_handle) in TextureSlot::all().zip(&desc.texture_handles) {
            if let Some(tex_handle) = maybe_handle {
                let tex = tables
                    .get::<Texture>(owner, *tex_handle, RenderHandleKind::Texture)
                    .ok_or_else(|| unknown_handle!("texture", *tex_handle))?;
                textures[slot] = Some(tex.clone());
            }
        }
        Ok((indexes, uniforms, paint_binding, textures))
    })?;

    if let Some(binding) = paint_binding {
        if let Some(ref mut inst) = instances {
            inst.push(binding);
        } else {
            vertices.push(binding);
        }
    }

    let mut shader = res.shader_key(program, uniforms, variant);
    for define in &desc.extra_defines {
        if !define.is_empty() {
            shader = shader.with_define(define);
        }
    }

    let mut ranges = Vec::with_capacity(desc.ranges.len());
    for r in &desc.ranges {
        ranges.push(DrawRange {
            first_index: r.first_index,
            index_count: r.index_count,
            base_vertex: r.base_vertex,
            first_instance: r.first_instance,
            instance_count: r.instance_count,
        });
    }

    let mesh = res.mesh(MeshDesc {
        shader,
        color_mode,
        cull_face_mode,
        mode,
        vertices,
        vertex_count: desc.vertex_count as usize,
        instances,
        indexes,
        ranges,
        textures,
    });
    let seq = mesh.seq();
    let id = insert_render(owner, RenderHandleKind::Mesh, mesh);
    out.set_wire(&MeshInfoReply { handle: id, seq })
}

pub(crate) fn mesh_set_texture(owner: HandleOwner, res: &mut Resources<'_>, req: &[u8]) -> Result<(), Error> {
    let MeshSetTextureReq { mesh_handle, slot, texture_handle } = decode_req(req)?;
    let slot = validate_texture_slot(slot)?;
    let tex = texture_handle.map(|th| get_texture(owner, th)).transpose()?;
    with_mesh(owner, mesh_handle, &mut |mesh| mesh.set_texture(res, slot, tex.as_ref()))
}

pub(crate) fn mesh_set_sampler(owner: HandleOwner, res: &mut Resources<'_>, req: &[u8]) -> Result<(), Error> {
    let MeshSetSamplerReq { mesh_handle, slot, sampler } = decode_req(req)?;
    let slot = validate_texture_slot(slot)?;
    let state = to_sampler(sampler);
    with_mesh(owner, mesh_handle, &mut |mesh| mesh.set_sampler(res, slot, Some(state)))
}

pub(crate) fn mesh_set_paint(owner: HandleOwner, res: &mut Resources<'_>, req: &[u8]) -> Result<(), Error> {
    let MeshSetPaintReq { mesh_handle, paint_handle } = decode_req(req)?;
    let binding = with_render_handles(|tables| {
        tables
            .get::<PaintAttributes>(owner, paint_handle, RenderHandleKind::PaintAttributes)
            .map(|p| p.vertices.clone())
            .ok_or_else(|| unknown_handle!("paint_attributes", paint_handle))
    })?;
    if let Some(binding) = binding {
        with_mesh(owner, mesh_handle, &mut |mesh| mesh.set_paint(res, &binding))?;
    }
    Ok(())
}

#[inline(never)]
fn get_mesh_program(owner: HandleOwner, mesh_handle: u64) -> Result<&'static Program, Error> {
    with_render_handles(|tables| {
        tables
            .get::<Mesh>(owner, mesh_handle, RenderHandleKind::Mesh)
            .map(Mesh::program)
            .ok_or_else(|| unknown_handle!("mesh", mesh_handle))
    })
}

pub(crate) fn mesh_bind_vertices(owner: HandleOwner, res: &mut Resources<'_>, req: &[u8]) -> Result<(), Error> {
    let MeshBindVerticesReq { mesh_handle, binding } = decode_req(req)?;
    let program = get_mesh_program(owner, mesh_handle)?;
    let vb = convert_vertex_binding(owner, program, &binding)?;
    with_mesh(owner, mesh_handle, &mut |mesh| mesh.bind_vertices(res, &vb))
}

pub(crate) fn texture_clone(owner: HandleOwner, handle: u64, out: &mut HostReply) -> Result<(), Error> {
    insert_texture_reply(owner, get_texture(owner, handle)?, false, out)
}

// ---------------------------------------------------------------------------
// 0x0105..0x0107: GroundHeights
// ---------------------------------------------------------------------------

pub(crate) fn ground_heights_create(owner: HandleOwner, out: &mut HostReply) {
    insert_render_reply(owner, RenderHandleKind::GroundHeights, GroundHeights::default(), out);
}

pub(crate) fn ground_heights_apply(owner: HandleOwner, handle: u64, req: &[u8], payload: &[u8]) -> Result<(), Error> {
    let GroundHeightsApplyReq { mesh_handle, resources_handle, frame_handle, tile_id, attribute_name } =
        decode_req(req)?;
    let res = borrow_resources(resources_handle)?;
    let frame = borrow_frame(frame_handle)?;
    let tile = unwrapped_tile_id(tile_id)?;
    let program = get_mesh_program(owner, mesh_handle)?;
    let static_attr = resolve_attribute_name(program, &attribute_name)?;
    let Some(ground) = frame.inner.ground.as_deref() else {
        return Ok(());
    };
    with_render_handles(|tables| -> Result<(), Error> {
        let already = tables
            .get::<GroundHeights>(owner, handle, RenderHandleKind::GroundHeights)
            .ok_or_else(|| unknown_handle!("ground_heights", handle))?
            .are_of(ground);
        if already {
            return Ok(());
        }
        let (chunks, rem) = payload.as_chunks::<4>();
        if !rem.is_empty() {
            return Err(crate::error::c_err!(InvalidArgument, "invalid ground_heights centers payload stride"));
        }
        let tile_ground = ground.tile(tile);
        let mut sampled = Vec::with_capacity(chunks.len());
        for c in chunks {
            let x = i16::from_le_bytes([c[0], c[1]]);
            let y = i16::from_le_bytes([c[2], c[3]]);
            sampled.push(tile_ground.height(Vec2::new(f32::from(x), f32::from(y))));
        }
        let vb = {
            let heights = tables
                .get_mut::<GroundHeights>(owner, handle, RenderHandleKind::GroundHeights)
                .ok_or_else(|| unknown_handle!("ground_heights", handle))?;
            heights.write(res, ground, &sampled)
        };
        if let Some(vb) = vb {
            let mesh = tables
                .get::<Mesh>(owner, mesh_handle, RenderHandleKind::Mesh)
                .ok_or_else(|| unknown_handle!("mesh", mesh_handle))?;
            let binding = height_binding(&vb, static_attr);
            mesh.set_paint(res, &binding);
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 0x0800: Draws & AfterGpu
// ---------------------------------------------------------------------------

#[inline(never)]
pub(crate) fn draws_push(owner: HandleOwner, draws: &mut Draws, req: &[u8], payload: &[u8]) -> Result<(), Error> {
    decode_draws_push_borrowed(req, payload, |target_handle, mesh_handle, tile, options, slices| {
        let draw = to_draw_options(options);
        let target = resolve_optional_target(owner, target_handle)?;
        with_render_handles(|tables| -> Result<(), Error> {
            let mesh = tables
                .get::<Mesh>(owner, mesh_handle, RenderHandleKind::Mesh)
                .ok_or_else(|| unknown_handle!("mesh", mesh_handle))?;
            let group = draw_group(draws, target.as_ref());
            if let Some(tile_at) = tile {
                let tile_id = overscaled_tile_id(tile_at.tile_id)?;
                let ubo = projection_ubo_from_wire(tile_at.projection);
                group.push_at_raw(mesh, tile_id, &ubo, draw, slices)?;
            } else {
                group.push_raw(mesh, draw, slices)?;
            }
            Ok(())
        })
    })
    .map_err(abi_error)?
}

pub(crate) fn draws_set_block(owner: HandleOwner, draws: &mut Draws, req: &[u8], payload: &[u8]) -> Result<(), Error> {
    let (target_handle, program_handle, buffer_name) = decode_draws_set_block_req_borrowed(req).map_err(abi_error)?;
    let program = resolve_program(owner, program_handle)?;
    let block = resolve_uniform_block(program, buffer_name)?;
    let target = resolve_optional_target(owner, target_handle)?;
    draw_group(draws, target.as_ref()).block_raw(block, payload)?;
    Ok(())
}

pub(crate) fn draws_set_composite(owner: HandleOwner, draws: &mut Draws, req: &[u8]) -> Result<(), Error> {
    let DrawsSetCompositeReq { target_handle, composite } = decode_req(req)?;
    let target = resolve_optional_target(owner, target_handle)?;
    let composite =
        composite.map(|c| Composite { opacity: c.opacity, blend: to_layer_blend(c.blend), frame_depth: c.frame_depth });
    draw_group(draws, target.as_ref()).composite(composite);
    Ok(())
}

pub(crate) fn draws_lend(owner: HandleOwner, handle: u64, req: &[u8]) -> Result<(), Error> {
    #[cfg(target_family = "wasm")]
    if matches!(owner, HandleOwner::Wasm(_)) {
        return Err(crate::error::c_err!(
            Unsupported,
            "Draws::lend is not supported for standalone WebAssembly plugins"
        ));
    }
    #[cfg(not(target_family = "wasm"))]
    let _ = owner;
    let draws = borrow_draws(handle)?;
    let at = match LendAtPod::from_bytes(req).map_err(abi_error)? {
        LendAtPod::BeforePasses => LendAt::BeforePasses,
        LendAtPod::Pass => LendAt::Pass,
    };
    draws.lend(at);
    Ok(())
}

fn resolve_after_gpu(owner: HandleOwner, handle: u64) -> Result<SendAfterGpu, Error> {
    if let Some(entry) = lookup_borrowed(handle)
        && entry.kind == BorrowedKind::AfterGpu
    {
        // SAFETY: borrowed handle is valid for the enclosing synchronous `LayerLend` call.
        return Ok(unsafe { &*entry.ptr.cast::<mln_engine::draw::AfterGpu>() }.send_handle());
    }
    GLOBAL_HANDLES
        .lock()
        .get::<SendAfterGpu>(owner, handle, GlobalHandleKind::AfterGpu)
        .cloned()
        .ok_or_else(|| unknown_handle!("after_gpu", handle))
}

pub(crate) fn after_gpu_clone(owner: HandleOwner, handle: u64, out: &mut HostReply) -> Result<(), Error> {
    let cloned = resolve_after_gpu(owner, handle)?;
    insert_global_reply(owner, GlobalHandleKind::AfterGpu, cloned, out);
    Ok(())
}

pub(crate) fn after_gpu_push(
    owner: HandleOwner,
    handle: u64,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let after_gpu = resolve_after_gpu(owner, handle)?;
    let callback_id = pod::decode_u64(req).map_err(abi_error)?;
    let target = parse_registration_target(owner, payload, callback_id, false)?;
    out.set_on_commit(move || {
        target.accept();
        after_gpu.push(move |end| {
            let gpu_end = match end {
                GpuEnd::Finished => GpuEndPod::Completed,
                GpuEnd::Lost => GpuEndPod::ContextLost,
            };
            if !crate::process_exit::exiting() {
                let _ = target.invoke_isolated_void(GuestOp::GpuEnd, callback_id, &gpu_end.to_bytes(), &[]);
            }
            drop(target);
        });
        Ok(())
    });
    Ok(())
}
