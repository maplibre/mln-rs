//! Direct browser WebGL2 [`Gpu`] implementation, context lifecycle, custom
//! layer lending, and [`RendererBackend`].

use std::any::Any;
use std::ops::{Deref, DerefMut, Range, RangeInclusive};
use std::sync::atomic::{AtomicBool, Ordering};

use mln_gfx::color_mode::BlendFunction;
use mln_gfx::frame::FrameImage;
use mln_gfx::gpu::validation::{
    self, BindingsTags, BufferInfo, GeometryTags, LayoutTags, Lookup, PipelineTags, ShaderBinding, TextureInfo,
    no_pass, open_pass,
};
use mln_gfx::gpu::{
    BindingsDesc, BindingsId, BufferDesc, BufferId, BufferRange, BufferUsage, Caps, ClipDepthRange,
    DepthStencilAttachment, Draw, DrawOffsets, DynamicState, FixedState, GeometryDesc, GeometryId, Gpu, GpuError,
    LoadOp, PassDesc, PassState, PipelineDesc, PipelineId, ReadbackId, ResourceId, SamplerId, ShaderId, ShaderKey,
    SlotMap, StencilClearMethod, StoreOp, TargetFormats, TextureDesc, TextureFormat, TextureId, TextureRegion,
    TextureUsage, VertexBufferLayout, VertexStep, destroy_unused,
};
use mln_gfx::shaders::bindings::{BlockBinding, TextureSlot};
use mln_gfx::stencil_mode::Test;
use mln_gfx::texture2d::{MAX_ACTIVE_TEXTURE_UNITS, SamplerState};
use mln_gfx::types::{CompareFunction, CullFaceWindingType, TextureFilterType, TextureWrapType};
use mln_gfx::{Size, renderer_backend};
use wasm_bindgen::{JsCast as _, JsValue};

use super::js::{self, attachment, cmd, ctx_kind as ck, obj_kind as ok, open_kind, prog_kind as pk, target};
use crate::shaders::declarations::{GLOBAL_INDEX, Stage};
use crate::shaders::shader_source::{ElementArray, compose, uniform_block};
use crate::{enums, gl_invalid, gl_unsupported, log_target};

/// The format the frames of a framebuffer made elsewhere are named by.
pub(crate) const COLOR: TextureFormat = TextureFormat::Rgba8Unorm;
pub(crate) const DEPTH_STENCIL: TextureFormat = TextureFormat::Depth24PlusStencil8;

/// The session's WebGL2 context, current, outside the map's framebuffer, for
/// a custom layer's prerender.
pub struct CustomLayerEncoder {
    webgl2: web_sys::WebGl2RenderingContext,
}

impl CustomLayerEncoder {
    /// The session's WebGL2 context on the web.
    #[must_use]
    pub fn webgl2(&self) -> &web_sys::WebGl2RenderingContext {
        &self.webgl2
    }
}

/// The map's framebuffer at a custom layer's place in the style, bound, with
/// the viewport covering it.
pub struct CustomLayerPass {
    webgl2: web_sys::WebGl2RenderingContext,
    web_framebuffer: Option<web_sys::WebGlFramebuffer>,
    /// Its size in pixels.
    pub size: Size,
}

impl CustomLayerPass {
    /// The session's WebGL2 context on the web.
    #[must_use]
    pub fn webgl2(&self) -> &web_sys::WebGl2RenderingContext {
        &self.webgl2
    }

    /// The `WebGLFramebuffer` the map draws into on the web, or `None` for the
    /// default framebuffer (the canvas).
    #[must_use]
    pub fn web_framebuffer(&self) -> Option<&web_sys::WebGlFramebuffer> {
        self.web_framebuffer.as_ref()
    }
}

/// A WebGL2 context entry in the JS handle table, tracking nested
/// `make_current` depth so outermost entries synchronize shared context state.
pub(crate) struct GlContext {
    id: u32,
    depth: u32,
}

impl GlContext {
    pub(crate) fn new(id: u32) -> Self {
        Self { id, depth: 0 }
    }

    pub(crate) fn id(&self) -> u32 {
        self.id
    }

    pub(crate) fn make_current(&mut self) {
        self.depth += 1;
        if self.depth == 1 {
            js::ctx_op(self.id, ck::ENTER);
        }
    }

    pub(crate) fn done_current(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }
}

impl Drop for GlContext {
    fn drop(&mut self) {
        js::ctx_op(self.id, ck::CLOSE);
    }
}

/// A renderer's [`GlGpu`], which owns its WebGL2 context handle.
pub struct RendererBackend {
    gpu: GlGpu,
}

impl RendererBackend {
    pub(crate) fn from_context(ctx: u32) -> Self {
        Self { gpu: GlGpu::on(GlContext::new(ctx)) }
    }

    /// A backend on a private `OffscreenCanvas`'s WebGL2 context, for
    /// offscreen rendering and readback.
    pub fn offscreen_web_gl() -> Result<Self, mln_gfx::Error> {
        super::canvas_target::offscreen_webgl2_backend()
    }

    /// A backend on the host's wrapped WebGL2 context.
    #[must_use]
    pub fn from_web_gl(device: &super::web_borrowed::WebGlDevice) -> Self {
        let ctx = js::open_ctx(open_kind::WRAP, device.context().as_ref(), 0, 0);
        Self::from_context(ctx)
    }

    /// `GL_RENDERER`: the name of the GL implementation.
    #[must_use]
    pub fn renderer_name(&self) -> String {
        self.gpu.renderer_name().to_owned()
    }
}

/// The backend's [`GlGpu`], lent with its context current.
pub struct GlScope<'a> {
    gpu: &'a mut GlGpu,
}

impl Deref for GlScope<'_> {
    type Target = GlGpu;

    fn deref(&self) -> &GlGpu {
        self.gpu
    }
}

impl DerefMut for GlScope<'_> {
    fn deref_mut(&mut self) -> &mut GlGpu {
        self.gpu
    }
}

impl Drop for GlScope<'_> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.gpu.end_frame();
        }
        self.gpu.context.done_current();
    }
}

impl renderer_backend::RendererBackend for RendererBackend {
    type Gpu = GlGpu;
    type Scope<'a> = GlScope<'a>;

    fn gpu(&mut self) -> GlScope<'_> {
        self.gpu.context.make_current();
        GlScope { gpu: &mut self.gpu }
    }
}

/// The textures of the frame begun, imported into `GlGpu` until it ends.
#[derive(Default)]
pub(crate) struct FrameImports(Option<(FrameImage, bool)>);

impl FrameImports {
    pub(crate) fn get_or_import(&mut self, import: impl FnOnce() -> Option<(FrameImage, bool)>) -> Option<FrameImage> {
        if let Some((image, _)) = self.0 {
            return Some(image);
        }
        Some(self.0.insert(import()?).0)
    }

    pub(crate) fn release(&mut self, gpu: &mut GlGpu) -> bool {
        let Some((image, depth_imported)) = self.0.take() else {
            return false;
        };
        destroy_unused(gpu, [ResourceId::Texture(image.color)]);
        if depth_imported && let Some(depth_stencil) = image.depth_stencil {
            destroy_unused(gpu, [ResourceId::Texture(depth_stencil)]);
        }
        true
    }
}

/// The default framebuffer of the canvas context, of `size`, with its depth
/// and stencil, imported into `gpu`.
pub(crate) fn default_framebuffer(gpu: &mut GlGpu, size: Size) -> Option<(FrameImage, bool)> {
    if size.width == 0 || size.height == 0 {
        return None;
    }
    let imported = gpu.import_framebuffer(0, size, Some(COLOR), Some(DEPTH_STENCIL));
    let image = FrameImage {
        size,
        color: imported.color?,
        depth_stencil: imported.depth_stencil,
        keeps_depth: false,
        targets: TargetFormats { color: Some(COLOR), depth_stencil: Some(DEPTH_STENCIL) },
    };
    Some((image, true))
}

struct Buffer {
    /// GL buffer handle (`0` for storage buffers before first upload).
    object: u32,
    usage: BufferUsage,
    size: u64,
    /// CPU shadow bytes for `Uniform` (dedup) and `Storage` (window source).
    data: Vec<u8>,
    /// Uploaded range for `Uniform`, or dirty range for `Storage`.
    range: Range<usize>,
    /// Element size and window layout for `Storage`.
    layout: Option<(usize, ElementArray)>,
    /// Allocated GL buffer capacity for `Storage`.
    capacity: usize,
}

impl Buffer {
    fn write_uniform(&mut self, offset: usize, bytes: &[u8]) -> bool {
        let end = offset + bytes.len();
        if self.range.start <= offset && end <= self.range.end && self.data[offset..end] == *bytes {
            return false;
        }
        self.data[offset..end].copy_from_slice(bytes);
        self.range = if self.range.is_empty() || end < self.range.start || self.range.end < offset {
            offset..end
        } else {
            self.range.start.min(offset)..self.range.end.max(end)
        };
        true
    }

    fn write_storage(&mut self, offset: usize, bytes: &[u8]) -> bool {
        let end = offset + bytes.len();
        if self.data[offset..end] == *bytes {
            return false;
        }
        self.data[offset..end].copy_from_slice(bytes);
        self.range =
            if self.range.is_empty() { offset..end } else { self.range.start.min(offset)..self.range.end.max(end) };
        true
    }

    #[inline(never)]
    fn upload_storage(
        &mut self,
        ctx: u32,
        cmds: &mut Vec<u32>,
        spaced: &mut Vec<u8>,
        element_size: usize,
        windows: ElementArray,
    ) -> Result<u32, GpuError> {
        let layout = Some((element_size, windows));
        if self.object != 0 && self.layout == layout && self.range.is_empty() {
            return Ok(self.object);
        }
        if !cmds.is_empty() {
            js::exec(ctx, cmds);
            cmds.clear();
        }
        let count = self.data.len() / element_size;
        let size = windows.buffer_size(count).ok_or_else(|| gl_unsupported!("buffer overflow"))?;
        let gl_size = i32::try_from(size).map_err(|_| gl_unsupported!("buffer overflow"))?;
        let allocate = self.object == 0 || self.capacity < size;
        let whole = count * element_size;
        let dirty = if allocate || self.layout != layout {
            0..whole
        } else {
            self.range.start.min(whole)..self.range.end.min(whole)
        };
        let (offset, bytes): (usize, &[u8]) = if windows.stride == element_size {
            (dirty.start, &self.data[dirty])
        } else {
            let first = dirty.start / element_size;
            let elems = &self.data[first * element_size..dirty.end.next_multiple_of(element_size).min(whole)];
            let len = elems.len() / element_size * windows.stride;
            if spaced.len() < len {
                spaced.resize(len, 0);
            }
            let out = &mut spaced[..len];
            let mut d = 0;
            let mut s = 0;
            while s + element_size <= elems.len() {
                out[d..d + element_size].copy_from_slice(&elems[s..s + element_size]);
                d += windows.stride;
                s += element_size;
            }
            (first * windows.stride, out)
        };
        let alloc_size = if allocate { gl_size } else { -1 };
        let object = js::buf_op(ctx, target::UNIFORM_BUFFER, self.object, alloc_size, offset as i32, bytes);
        if object == 0 {
            return Err(GpuError::wasm_invalid());
        }
        if allocate {
            self.capacity = size;
        }
        self.object = object;
        self.range = 0..0;
        self.layout = layout;
        Ok(object)
    }
}

#[derive(Clone, Copy)]
enum Object {
    Texture { handle: u32, owned: bool },
    Framebuffer(u32),
}

impl Object {
    fn owned_handle(self) -> Option<u32> {
        match self {
            Object::Texture { handle, owned: true } => Some(handle),
            _ => None,
        }
    }

    fn tex_handle(self) -> Option<u32> {
        match self {
            Object::Texture { handle, .. } => Some(handle),
            Object::Framebuffer(_) => None,
        }
    }
}

struct Texture {
    object: Object,
    size: Size,
    format: TextureFormat,
    usage: TextureUsage,
    mipmapped: bool,
}

struct Sampler {
    object: u32,
    unmipmapped: u32,
}

#[derive(Clone, Copy)]
struct IntUniform {
    loc: u32,
    value: Option<i32>,
}

impl IntUniform {
    fn new(loc: u32) -> Self {
        Self { loc, value: None }
    }

    fn emit(&mut self, cmds: &mut Vec<u32>, value: i32) {
        if self.value == Some(value) {
            return;
        }
        self.value = Some(value);
        emit(cmds, &[cmd::UNIFORM_1I, self.loc, value as u32]);
    }
}

struct BlockElements {
    size: usize,
    windows: ElementArray,
    offset: Option<IntUniform>,
}

struct Block {
    id: BlockBinding,
    size: usize,
    elements: Option<BlockElements>,
}

const INSTANCE_BIT: u32 = 1 << 31;

fn attr_key(step: VertexStep, location: u32) -> u32 {
    location | if step == VertexStep::Instance { INSTANCE_BIT } else { 0 }
}

struct Program {
    object: u32,
    blocks: Vec<Block>,
    global_index: Option<IntUniform>,
    textures: Vec<TextureSlot>,
    /// `(attr_key(step, location), gl_location)`.
    locations: Vec<(u32, u32)>,
}

impl Program {
    fn location(&self, step: VertexStep, location: u32) -> Option<u32> {
        let key = attr_key(step, location);
        self.locations.iter().find(|&&(k, _)| k == key).map(|&(_, gl_loc)| gl_loc)
    }

    fn free_uniforms(&self) {
        if let Some(u) = self.global_index {
            js::obj_op(0, ok::FREE_HANDLE, u.loc);
        }
        for block in &self.blocks {
            if let Some(u) = block.elements.as_ref().and_then(|e| e.offset) {
                js::obj_op(0, ok::FREE_HANDLE, u.loc);
            }
        }
    }
}

pub(crate) struct FramebufferTextures {
    pub(crate) color: Option<TextureId>,
    pub(crate) depth_stencil: Option<TextureId>,
}

struct Pipeline {
    program: u32,
    state: FixedState,
    tags: PipelineTags,
}

#[derive(Clone, Copy)]
enum BlockRange {
    Uniform { buffer: u32, offset: u32, size: u32 },
    Element { buffer: BufferId, first: u32 },
}

struct BoundBlock {
    id: BlockBinding,
    range: BlockRange,
    size: usize,
}

struct TextureBinding {
    unit: u32,
    texture: u32,
    sampler: u32,
}

struct Bindings {
    blocks: Vec<BoundBlock>,
    textures: Vec<TextureBinding>,
    elements: bool,
    tags: BindingsTags,
}

struct Geometry {
    shader: ShaderId,
    layouts: Vec<VertexBufferLayout>,
    vertex_buffers: Vec<(u32, u32)>,
    index_buffer: u32,
    vertex_arrays: Vec<(DrawOffsets, u32)>,
    tags: GeometryTags,
}

struct OpenPass {
    state: PassState<(GeometryId, DrawOffsets)>,
    framebuffer: u32,
    attachments: (bool, bool),
    discards: ([u32; 2], usize),
    textures: [Option<TextureId>; 2],
    destroyed: Vec<(TextureId, Object)>,
}

fn free_texture_object(ctx: u32, object: Object) {
    match object {
        Object::Texture { handle, owned: true } => js::obj_op(ctx, ok::DEL_TEXTURE, handle),
        Object::Texture { handle, owned: false } => js::obj_op(0, ok::FREE_HANDLE, handle),
        Object::Framebuffer(_) => {}
    }
}

#[inline(never)]
fn emit(cmds: &mut Vec<u32>, words: &[u32]) {
    cmds.extend_from_slice(words);
}

fn texture_format_code(format: TextureFormat) -> Option<u8> {
    const _: () = {
        assert!(TextureFormat::R8Unorm as usize == 0);
        assert!(TextureFormat::Bgra8Unorm as usize == 6);
        assert!(TextureFormat::Depth32FloatStencil8 as usize == 13);
    };
    const INVALID: u8 = 0xFF;
    const TABLE: [u8; 14] = [0, 1, 2, 3, 4, 5, INVALID, INVALID, 6, 7, 8, 9, 10, 11];
    let code = TABLE[format as usize];
    (code != INVALID).then_some(code)
}

fn buffer_target(usage: BufferUsage) -> u32 {
    match usage {
        BufferUsage::Vertex => target::ARRAY_BUFFER,
        BufferUsage::Index => target::ELEMENT_ARRAY_BUFFER,
        BufferUsage::Uniform | BufferUsage::Storage => target::UNIFORM_BUFFER,
    }
}

fn log_gpu_identifier(renderer: &str) {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if !LOGGED.swap(true, Ordering::Relaxed) {
        mln_gfx::log::emit_wasm(mln_gfx::log::LEVEL_INFO, log_target::GENERAL, renderer);
    }
}

fn discarded_attachments(framebuffer: u32, att: DepthStencilAttachment, has_stencil: bool) -> ([u32; 2], usize) {
    let (depth, stencil) = if framebuffer != 0 {
        (attachment::DEPTH_ATTACHMENT, attachment::STENCIL_ATTACHMENT)
    } else {
        (attachment::DEPTH, attachment::STENCIL)
    };
    let mut out = [0u32; 2];
    let mut len = 0;
    if att.depth_store == StoreOp::Discard {
        out[len] = depth;
        len += 1;
    }
    if has_stencil && att.stencil_store == StoreOp::Discard {
        out[len] = stencil;
        len += 1;
    }
    (out, len)
}

#[inline(never)]
fn push_state(
    cmds: &mut Vec<u32>,
    open: &OpenPass,
    pipeline: &Pipeline,
    changed: bool,
    dynamic: &DynamicState,
    line_widths: &RangeInclusive<f32>,
) {
    let (color, depth_stencil) = open.attachments;
    let changes = open.state.diff_dynamic(*dynamic, changed);
    let fixed = &pipeline.state;
    if let Some((near, far)) = changes.depth_range {
        let pk = if depth_stencil {
            let depth = fixed.depth;
            let test = depth.compare != CompareFunction::Always || depth.write;
            u32::from(test) | (u32::from(depth.write) << 1) | ((depth.compare as u32) << 2)
        } else {
            (CompareFunction::Always as u32) << 2
        };
        emit(cmds, &[cmd::DEPTH, pk, near.to_bits(), far.to_bits()]);
    }
    if let Some(reference) = changes.stencil_reference {
        let stencil = fixed.stencil;
        if !depth_stencil || (stencil.test == Test::Always && stencil.write_mask == 0) {
            emit(cmds, &[cmd::STENCIL, 0]);
        } else {
            let func = stencil.test.func() as u32;
            let read_mask = stencil.test.masked().unwrap_or(0);
            let pk = 1
                | (func << 1)
                | ((stencil.fail as u32) << 4)
                | ((stencil.depth_fail as u32) << 7)
                | ((stencil.pass as u32) << 10);
            emit(cmds, &[cmd::STENCIL, pk, reference, read_mask, stencil.write_mask]);
        }
    }
    if let Some(blend_color) = changes.blend_constant {
        let m = if color {
            let mask = fixed.color_mask;
            u32::from(mask.r) | (u32::from(mask.g) << 1) | (u32::from(mask.b) << 2) | (u32::from(mask.a) << 3)
        } else {
            0
        };
        match fixed.blend {
            BlendFunction::Replace => emit(cmds, &[cmd::COLOR, m << 1]),
            func => {
                let pk = 1
                    | (m << 1)
                    | ((func.equation() as u32) << 5)
                    | ((func.src_factor() as u32) << 7)
                    | ((func.dst_factor() as u32) << 11);
                emit(
                    cmds,
                    &[
                        cmd::COLOR,
                        pk,
                        blend_color.r.to_bits(),
                        blend_color.g.to_bits(),
                        blend_color.b.to_bits(),
                        blend_color.a.to_bits(),
                    ],
                );
            }
        }
    }
    if let Some(width) = changes.line_width {
        let clamped = width.clamp(*line_widths.start(), *line_widths.end());
        emit(cmds, &[cmd::LINE_WIDTH, clamped.to_bits()]);
    }
    if let Some(scissor) = changes.scissor {
        let height = open.state.target.size.height as i32;
        let x = scissor.x as i32;
        let y = height - scissor.y as i32 - scissor.height as i32;
        emit(cmds, &[cmd::SCISSOR, x as u32, y as u32, scissor.width, scissor.height]);
    }
    if changed {
        let cull = fixed.cull;
        let cw = u32::from(cull.winding == CullFaceWindingType::Clockwise);
        let pk = u32::from(cull.enabled) | ((cull.side as u32) << 1) | (cw << 3);
        emit(cmds, &[cmd::CULL, pk, cmd::USE_PROG, pipeline.program]);
    }
}

#[inline(never)]
fn compile_gl_program(ctx: u32, key: &ShaderKey, alignment: usize) -> Result<u32, GpuError> {
    let declared = key.program();
    let source = declared.sources.glsl_es.ok_or_else(|| gl_unsupported!("no GLSL ES"))?;
    let mut header = String::from("#version 300 es\n");
    for (define_name, value) in key.define_values() {
        header.push_str("#define ");
        header.push_str(define_name);
        header.push(' ');
        header.push_str(value);
        header.push('\n');
    }
    let vs = compose(source, declared, Stage::Vertex, &header, alignment, true)?;
    let fs = compose(source, declared, Stage::Fragment, &header, alignment, true)?;
    let object = js::compile_program(ctx, &vs, &fs);
    if object == 0 { Err(GpuError::wasm_invalid()) } else { Ok(object) }
}

#[inline(never)]
fn describe_program(
    ctx: u32,
    object: u32,
    declared: &mln_gfx::shaders::program::Program,
    alignment: usize,
    program: &mut Program,
) -> Result<(), GpuError> {
    let block_count = js::prog_op(ctx, object, pk::BLOCK_COUNT, 0, "", 0) as u32;
    for index in 0..block_count {
        let block_name = js::prog_block_name(ctx, object, index);
        let info = uniform_block(declared, &block_name, alignment, true)
            .ok_or_else(|| gl_invalid!("unknown uniform block"))?;
        let size = js::prog_op(ctx, object, pk::BLOCK_SIZE, index, "", 0) as usize;
        js::prog_op(ctx, object, pk::BIND_BLOCK, index, "", info.id.index() as i32);
        let elements = info.elements.map(|(elem_size, windows)| {
            let offset = if windows.is_window() {
                let loc = js::prog_op(ctx, object, pk::ELEM_OFFSET_LOC, 0, info.buffer, 0) as u32;
                (loc != 0).then(|| IntUniform::new(loc))
            } else {
                None
            };
            BlockElements { size: elem_size, windows, offset }
        });
        program.blocks.push(Block { id: info.id, size, elements });
    }
    let gi = js::prog_op(ctx, object, pk::UNIFORM_LOC, 0, GLOBAL_INDEX, 0) as u32;
    if gi != 0 {
        program.global_index = Some(IntUniform::new(gi));
    }
    for (slot, texture) in TextureSlot::all().zip(declared.textures) {
        if !texture.is_unused() && js::prog_op(ctx, object, pk::SET_SAMPLER, 0, texture.name, slot.index() as i32) != 0
        {
            if slot.index() >= MAX_ACTIVE_TEXTURE_UNITS as usize {
                return Err(gl_unsupported!("texture slot out of range"));
            }
            program.textures.push(slot);
        }
    }
    for (location, step, attribute) in declared.locations() {
        let gl_loc = js::prog_op(ctx, object, pk::ATTRIB_LOC, 0, attribute.name, 0);
        if gl_loc >= 0 {
            program.locations.push((attr_key(step, location as u32), gl_loc as u32));
        }
    }
    Ok(())
}

/// A [`Gpu`] directly on the browser's WebGL2 API.
pub struct GlGpu {
    context: GlContext,
    renderer: String,
    caps: Caps,
    max_anisotropy: f32,
    line_widths: RangeInclusive<f32>,
    buffers: SlotMap<BufferId, Buffer>,
    spaced: Vec<u8>,
    textures: SlotMap<TextureId, Texture>,
    samplers: SlotMap<SamplerId, Sampler>,
    shaders: SlotMap<ShaderId, Program>,
    layout_tags: LayoutTags,
    pipelines: SlotMap<PipelineId, Pipeline>,
    bindings: SlotMap<BindingsId, Bindings>,
    geometries: SlotMap<GeometryId, Geometry>,
    dependents: validation::Dependents,
    #[expect(clippy::type_complexity, reason = "compact attachment-pair cache")]
    framebuffers: Vec<((Option<TextureId>, Option<TextureId>), u32)>,
    pass: Option<OpenPass>,
    cmds: Vec<u32>,
    readbacks: SlotMap<ReadbackId, Vec<u8>>,
}

impl GlGpu {
    pub(crate) fn on(mut context: GlContext) -> Self {
        context.make_current();
        let mut info = [0.0f32; 6];
        let renderer = js::init_context(context.id(), &mut info);
        let alignment = (info[0] as u32).max(1);
        let max_texture_size = info[1] as u32;
        let half_float_render_targets = info[2] != 0.0;
        let max_anisotropy = info[3].max(1.0);
        let lw_min = info[4].min(1.0);
        let max_line_width = info[5].max(1.0);
        let caps = Caps {
            buffer_offset_alignment: alignment,
            max_texture_size,
            half_float_render_targets,
            clip_depth: ClipDepthRange::NegativeOneToOne,
            render_target_depth: None,
            stencil_clear: StencilClearMethod::Draw,
            cpu_rasterizer: false,
            max_line_width,
            binds_vertex_buffers: false,
            shader_tile_clip: false,
        };
        context.done_current();
        Self {
            context,
            renderer,
            caps,
            max_anisotropy,
            line_widths: lw_min..=max_line_width,
            buffers: SlotMap::with_key(),
            spaced: Vec::new(),
            textures: SlotMap::with_key(),
            samplers: SlotMap::with_key(),
            shaders: SlotMap::with_key(),
            layout_tags: LayoutTags::default(),
            pipelines: SlotMap::with_key(),
            bindings: SlotMap::with_key(),
            geometries: SlotMap::with_key(),
            dependents: validation::Dependents::default(),
            framebuffers: Vec::new(),
            pass: None,
            cmds: Vec::new(),
            readbacks: SlotMap::with_key(),
        }
    }

    pub(crate) fn renderer_name(&self) -> &str {
        &self.renderer
    }

    #[inline(never)]
    fn flush_cmds(&mut self) {
        if !self.cmds.is_empty() {
            js::exec(self.context.id(), &self.cmds);
            self.cmds.clear();
        }
    }

    #[inline(never)]
    fn begin_immediate(&mut self) -> u32 {
        self.context.make_current();
        self.flush_cmds();
        if let Some(pass) = &mut self.pass {
            pass.state.forget();
        }
        self.context.id()
    }

    #[inline(never)]
    fn delete_handle(&mut self, kind: u8, id: u32) {
        if id != 0 {
            self.context.make_current();
            self.flush_cmds();
            js::obj_op(self.context.id(), kind, id);
            self.context.done_current();
        }
    }

    pub(crate) fn end_frame(&mut self) {
        self.context.make_current();
        self.flush_cmds();
        let op = if cfg!(debug_assertions) { ck::END_FRAME_CHECK } else { ck::END_FRAME };
        let error = js::ctx_op(self.context.id(), op);
        if error != 0 {
            mln_gfx::log::emit_wasm(
                mln_gfx::log::LEVEL_ERROR,
                log_target::GRAPHICS_BACKEND,
                log_target::GRAPHICS_BACKEND,
            );
        }
        self.context.done_current();
    }

    pub(crate) fn unbind_framebuffer(&mut self) {
        self.context.make_current();
        self.flush_cmds();
        js::ctx_op(self.context.id(), ck::UNBIND_FB);
        self.context.done_current();
    }

    pub(crate) fn import_web_texture(&mut self, texture: &web_sys::WebGlTexture, desc: &TextureDesc<'_>) -> TextureId {
        let handle = js::import_handle(texture.as_ref());
        self.textures.insert(Texture {
            object: Object::Texture { handle, owned: false },
            size: desc.size,
            format: desc.format,
            usage: desc.usage,
            mipmapped: desc.mipmapped,
        })
    }

    pub(crate) fn import_framebuffer(
        &mut self,
        framebuffer: u32,
        size: Size,
        color: Option<TextureFormat>,
        depth_stencil: Option<TextureFormat>,
    ) -> FramebufferTextures {
        let mut attachment = |format, copy_src| {
            self.textures.insert(Texture {
                object: Object::Framebuffer(framebuffer),
                size,
                format,
                usage: TextureUsage { render_target: true, copy_src, ..TextureUsage::default() },
                mipmapped: false,
            })
        };
        FramebufferTextures {
            color: color.map(|format| attachment(format, true)),
            depth_stencil: depth_stencil.map(|format| attachment(format, false)),
        }
    }

    fn lookup(&self) -> (impl Fn(BufferId) -> Option<BufferInfo> + '_, impl Fn(TextureId) -> Option<TextureInfo> + '_) {
        let buffer = |id| self.buffers.get(id).map(|b| BufferInfo { usage: b.usage, size: b.size });
        let texture =
            |id| self.textures.get(id).map(|t| TextureInfo { format: Some(t.format), size: t.size, usage: t.usage });
        (buffer, texture)
    }

    #[inline(never)]
    fn framebuffer_of(&mut self, color: Option<TextureId>, depth_stencil: Option<TextureId>) -> Result<u32, GpuError> {
        let imported = |id: Option<TextureId>| match id.and_then(|id| self.textures.get(id))?.object {
            Object::Framebuffer(fb) => Some(fb),
            Object::Texture { .. } => None,
        };
        match (imported(color), imported(depth_stencil)) {
            (None, None) => {}
            (Some(fb), None) if depth_stencil.is_none() => return Ok(fb),
            (None, Some(fb)) if color.is_none() => return Ok(fb),
            (Some(c), Some(d)) if c == d => return Ok(c),
            _ => return Err(gl_invalid!("mixed imported framebuffer attachments")),
        }
        if let Some(&(_, fb)) = self.framebuffers.iter().find(|&&(key, _)| key == (color, depth_stencil)) {
            return Ok(fb);
        }
        let color_tex = color.and_then(|id| self.textures.get(id)).and_then(|t| t.object.tex_handle()).unwrap_or(0);
        let (depth_tex, has_stencil) = depth_stencil
            .and_then(|id| self.textures.get(id))
            .map_or((0, false), |t| (t.object.tex_handle().unwrap_or(0), t.format.has_stencil()));
        let fb = js::create_framebuffer(self.context.id(), color_tex, depth_tex, has_stencil);
        if fb == 0 {
            return Err(gl_invalid!("incomplete framebuffer"));
        }
        self.framebuffers.push(((color, depth_stencil), fb));
        Ok(fb)
    }

    #[inline(never)]
    fn delete_texture(&mut self, texture: TextureId, object: Object) {
        self.context.make_current();
        self.flush_cmds();
        let ctx = self.context.id();
        let mut i = self.framebuffers.len();
        while i > 0 {
            i -= 1;
            let ((color, depth_stencil), fb) = self.framebuffers[i];
            if color == Some(texture) || depth_stencil == Some(texture) {
                js::obj_op(ctx, ok::DEL_FRAMEBUFFER, fb);
                self.framebuffers.swap_remove(i);
            }
        }
        free_texture_object(ctx, object);
        self.context.done_current();
    }

    #[inline(never)]
    fn compile(&mut self, ctx: u32, key: &ShaderKey) -> Result<Program, GpuError> {
        let declared = key.program();
        let alignment = self.caps.buffer_offset_alignment as usize;
        let object = compile_gl_program(ctx, key, alignment)?;
        let mut program =
            Program { object, blocks: Vec::new(), global_index: None, textures: Vec::new(), locations: Vec::new() };
        let res = describe_program(ctx, object, declared, alignment, &mut program);
        if res.is_err() {
            program.free_uniforms();
            js::obj_op(ctx, ok::DEL_PROGRAM, object);
        }
        res.map(|()| program)
    }

    #[inline(never)]
    fn ensure_vao(&mut self, geometry: GeometryId, bases: DrawOffsets) -> Result<u32, GpuError> {
        let entry = self.geometries.get(geometry).ok_or(GpuError::UnknownId("geometry"))?;
        if let Some(&(_, vao)) = entry.vertex_arrays.iter().find(|(made, _)| *made == bases) {
            return Ok(vao);
        }
        let program = self.shaders.get(entry.shader).ok_or(GpuError::UnknownId("shader"))?;
        let mut attrs = Vec::new();
        for (&(buf, offset), layout) in entry.vertex_buffers.iter().zip(&entry.layouts) {
            let (first, divisor) = match layout.step {
                VertexStep::Vertex => (i64::from(bases.base_vertex), 0u32),
                VertexStep::Instance => (i64::from(bases.first_instance), 1u32),
            };
            for attr in &layout.attributes {
                let Some(loc) = program.location(layout.step, attr.location) else {
                    continue;
                };
                let fmt = enums::attribute_format(attr.format);
                let start = i64::from(offset) + i64::from(attr.offset) + i64::from(layout.stride) * first;
                let start = i32::try_from(start).map_err(|_| gl_invalid!("attribute offset out of range"))?;
                let fl = (fmt.components as u32) | (u32::from(fmt.normalized) << 3) | (divisor << 4);
                attrs.extend_from_slice(&[loc, buf, fmt.kind, fl, layout.stride, start as u32]);
            }
        }
        let index_buf = entry.index_buffer;
        self.flush_cmds();
        let vao = js::create_vao(self.context.id(), index_buf, &attrs);
        if vao == 0 {
            return Err(GpuError::wasm_invalid());
        }
        if let Some(entry) = self.geometries.get_mut(geometry) {
            entry.vertex_arrays.push((bases, vao));
        }
        Ok(vao)
    }
}

impl Gpu for GlGpu {
    fn caps(&self) -> &Caps {
        &self.caps
    }

    fn create_buffer(&mut self, desc: &BufferDesc<'_>) -> Result<BufferId, GpuError> {
        let size = desc.size.next_multiple_of(4);
        let gl_size = i32::try_from(size).map_err(|_| gl_unsupported!("buffer size"))?;
        let object = if desc.usage == BufferUsage::Storage {
            0
        } else {
            let ctx = self.begin_immediate();
            let object = js::buf_op(ctx, buffer_target(desc.usage), 0, gl_size, 0, &[]);
            self.context.done_current();
            if object == 0 {
                return Err(GpuError::wasm_invalid());
            }
            object
        };
        let data = if matches!(desc.usage, BufferUsage::Storage | BufferUsage::Uniform) {
            vec![0u8; gl_size as usize]
        } else {
            Vec::new()
        };
        Ok(self.buffers.insert(Buffer {
            object,
            usage: desc.usage,
            size,
            data,
            range: 0..0,
            layout: None,
            capacity: 0,
        }))
    }

    fn write_buffer(&mut self, buffer: BufferId, offset: u64, data: &[u8]) -> Result<(), GpuError> {
        let entry = self.buffers.get_mut(buffer).ok_or(GpuError::UnknownId("buffer"))?;
        validation::check_write(offset, data.len(), entry.size)?;
        if entry.usage == BufferUsage::Storage {
            if entry.write_storage(offset as usize, data)
                && let Some(pass) = &mut self.pass
            {
                pass.state.bindings = None;
            }
            return Ok(());
        }
        if entry.usage == BufferUsage::Uniform && !entry.write_uniform(offset as usize, data) {
            return Ok(());
        }
        let (target, object) = (buffer_target(entry.usage), entry.object);
        let ctx = self.begin_immediate();
        js::buf_op(ctx, target, object, -1, offset as i32, data);
        self.context.done_current();
        Ok(())
    }

    fn write_buffer_from_host(
        &mut self,
        buffer: BufferId,
        offset: u64,
        data: &js_sys::Uint8Array,
    ) -> Result<(), GpuError> {
        let entry = self.buffers.get(buffer).ok_or(GpuError::UnknownId("buffer"))?;
        let len = data.length() as usize;
        let padded = len.next_multiple_of(4);
        validation::check_write(offset, padded, entry.size)?;
        if matches!(entry.usage, BufferUsage::Uniform | BufferUsage::Storage) {
            let mut bytes = data.to_vec();
            bytes.resize(padded, 0);
            return self.write_buffer(buffer, offset, &bytes);
        }
        let (target, object) = (buffer_target(entry.usage), entry.object);
        let ctx = self.begin_immediate();
        js::buf_host(ctx, target, object, offset as i32, data, (padded - len) as u32);
        self.context.done_current();
        Ok(())
    }

    fn create_texture(&mut self, desc: &TextureDesc<'_>) -> Result<TextureId, GpuError> {
        let fmt = texture_format_code(desc.format).ok_or_else(|| gl_unsupported!("unsupported texture format"))?;
        let max = self.caps.max_texture_size;
        if desc.size.width == 0 || desc.size.height == 0 || desc.size.width > max || desc.size.height > max {
            return Err(gl_invalid!("invalid texture size"));
        }
        let levels = validation::check_mips(desc)?;
        let ctx = self.begin_immediate();
        let handle = js::create_texture(ctx, desc.size.width, desc.size.height, levels, fmt);
        self.context.done_current();
        if handle == 0 {
            return Err(GpuError::wasm_invalid());
        }
        Ok(self.textures.insert(Texture {
            object: Object::Texture { handle, owned: true },
            size: desc.size,
            format: desc.format,
            usage: desc.usage,
            mipmapped: desc.mipmapped,
        }))
    }

    fn write_texture(&mut self, texture: TextureId, region: TextureRegion, data: &[u8]) -> Result<(), GpuError> {
        let entry = self.textures.get(texture).ok_or(GpuError::UnknownId("texture"))?;
        if !entry.usage.sampled {
            return Err(gl_invalid!("texture not sampled"));
        }
        region.write_bytes_per_row(entry.size, entry.format, data)?;
        let handle = entry.object.owned_handle().ok_or_else(|| gl_invalid!("write to framebuffer"))?;
        let fmt = texture_format_code(entry.format).ok_or(GpuError::UnknownId("texture"))?;
        let ctx = self.begin_immediate();
        js::write_texture(
            ctx,
            handle,
            region.x as i32,
            region.y as i32,
            region.size.width as i32,
            region.size.height as i32,
            fmt,
            data,
        );
        self.context.done_current();
        Ok(())
    }

    fn write_texture_from_bitmap(
        &mut self,
        texture: TextureId,
        x: u32,
        y: u32,
        bitmap: &web_sys::ImageBitmap,
    ) -> Result<(), GpuError> {
        let entry = self.textures.get(texture).ok_or(GpuError::UnknownId("texture"))?;
        if !entry.usage.sampled || entry.format != TextureFormat::Rgba8Unorm {
            return Err(gl_invalid!("bitmap requires sampled RGBA8"));
        }
        let max_w = entry.size.width.saturating_sub(x);
        let max_h = entry.size.height.saturating_sub(y);
        let handle = entry.object.owned_handle().ok_or_else(|| gl_invalid!("write to framebuffer"))?;
        let ctx = self.begin_immediate();
        let ok = js::write_bitmap(ctx, handle, x as i32, y as i32, max_w, max_h, bitmap);
        self.context.done_current();
        if ok { Ok(()) } else { Err(gl_invalid!("bitmap upload failed")) }
    }

    fn generate_mipmaps(&mut self, texture: TextureId) -> Result<(), GpuError> {
        if self.pass.is_some() {
            return Err(open_pass("generating mips"));
        }
        let entry = self.textures.get(texture).ok_or(GpuError::UnknownId("texture"))?;
        let handle = entry
            .object
            .owned_handle()
            .filter(|_| entry.mipmapped)
            .ok_or_else(|| gl_invalid!("texture has no mipmaps"))?;
        let ctx = self.begin_immediate();
        js::obj_op(ctx, ok::GEN_MIPMAP, handle);
        self.context.done_current();
        Ok(())
    }

    fn create_sampler(&mut self, state: SamplerState) -> Result<SamplerId, GpuError> {
        let anisotropy = f32::from(state.anisotropy()).min(self.max_anisotropy);
        let base_flags = u32::from(state.filter == TextureFilterType::Linear)
            | (u32::from(state.wrap_u == TextureWrapType::Repeat) << 1)
            | (u32::from(state.wrap_v == TextureWrapType::Repeat) << 2);
        let flags = base_flags | (u32::from(state.mipmapped) << 3);
        let ctx = self.begin_immediate();
        let object = js::create_sampler(ctx, flags, anisotropy);
        let sampler = if object == 0 {
            Err(GpuError::wasm_invalid())
        } else if state.mipmapped {
            let twin = js::create_sampler(ctx, base_flags, 1.0);
            if twin == 0 {
                js::obj_op(ctx, ok::DEL_SAMPLER, object);
                Err(GpuError::wasm_invalid())
            } else {
                Ok(Sampler { object, unmipmapped: twin })
            }
        } else {
            Ok(Sampler { object, unmipmapped: 0 })
        };
        self.context.done_current();
        Ok(self.samplers.insert(sampler?))
    }

    fn create_shader(&mut self, key: &ShaderKey) -> Result<ShaderId, GpuError> {
        let ctx = self.begin_immediate();
        let res = self.compile(ctx, key);
        self.context.done_current();
        Ok(self.shaders.insert(res?))
    }

    fn create_pipeline(&mut self, desc: &PipelineDesc<'_>) -> Result<PipelineId, GpuError> {
        let program = self.shaders.get(desc.shader).ok_or(GpuError::UnknownId("shader"))?;
        for &(key, _) in &program.locations {
            let step = if key & INSTANCE_BIT != 0 { VertexStep::Instance } else { VertexStep::Vertex };
            let id = key & !INSTANCE_BIT;
            let given = desc
                .vertex_buffers
                .iter()
                .any(|layout| layout.step == step && layout.attributes.iter().any(|attr| attr.location == id));
            if !given {
                return Err(gl_invalid!("missing attribute"));
            }
        }
        let layout = self.layout_tags.tag(desc.shader, desc.vertex_buffers);
        let tags = PipelineTags { shader: desc.shader, layout, targets: desc.targets };
        Ok(self.dependents.insert_pipeline(
            &mut self.pipelines,
            desc.shader,
            Pipeline { program: program.object, state: desc.state, tags },
        ))
    }

    fn create_bindings(&mut self, desc: &BindingsDesc<'_>) -> Result<BindingsId, GpuError> {
        let program = self.shaders.require(desc.shader)?;
        let elements = {
            let mut reads = Vec::new();
            for block in &program.blocks {
                reads.push(ShaderBinding::Buffer {
                    id: block.id.into(),
                    min_size: block.elements.as_ref().map_or(block.size, |e| e.size) as u64,
                });
            }
            for &slot in &program.textures {
                reads.push(ShaderBinding::Texture { slot });
            }
            let (buffer, texture) = self.lookup();
            let sampler = |id| self.samplers.contains_key(id);
            let lookup = Lookup { buffer: &buffer, texture: &texture, sampler: &sampler };
            validation::check_bindings(
                desc,
                &reads,
                self.caps.buffer_offset_alignment,
                self.caps.binds_vertex_buffers,
                &lookup,
            )?
        };
        let mut blocks = Vec::new();
        let mut has_elements = false;
        for block in &program.blocks {
            let BufferRange { buffer: buf_id, offset, size } =
                desc.buffer(block.id.into()).ok_or_else(|| gl_invalid!("missing buffer binding"))?;
            let buffer = self.buffers.require(buf_id)?;
            let range = match (buffer.usage == BufferUsage::Storage, &block.elements) {
                (true, Some(of)) => {
                    let off = offset as u32;
                    let elem = of.size as u32;
                    if !off.is_multiple_of(elem) {
                        return Err(gl_invalid!("unaligned storage buffer"));
                    }
                    has_elements = true;
                    BlockRange::Element { buffer: buf_id, first: off / elem }
                }
                (false, None) => {
                    BlockRange::Uniform { buffer: buffer.object, offset: offset as u32, size: size as u32 }
                }
                _ => return Err(gl_invalid!("mismatched buffer kind")),
            };
            blocks.push(BoundBlock { id: block.id, range, size: block.size });
        }
        let mut textures = Vec::new();
        for &texture_slot in &program.textures {
            let (texture, sampler) =
                desc.texture(texture_slot).ok_or_else(|| gl_invalid!("missing texture binding"))?;
            let texture_entry = self.textures.require(texture)?;
            let sampler_entry = self.samplers.require(sampler)?;
            textures.push(TextureBinding {
                unit: texture_slot.index() as u32,
                texture: texture_entry.object.owned_handle().unwrap_or(0),
                sampler: if texture_entry.mipmapped || sampler_entry.unmipmapped == 0 {
                    sampler_entry.object
                } else {
                    sampler_entry.unmipmapped
                },
            });
        }
        let tags = BindingsTags { shader: desc.shader, elements };
        Ok(self.dependents.insert_bindings(
            &mut self.bindings,
            desc,
            Bindings { blocks, textures, elements: has_elements, tags },
        ))
    }

    fn create_geometry(&mut self, desc: &GeometryDesc<'_>) -> Result<GeometryId, GpuError> {
        self.shaders.check(desc.shader)?;
        let ranges = {
            let (buffer, _) = self.lookup();
            validation::check_geometry(desc, &buffer)?
        };
        let native = |id| {
            let buf = self.buffers.require(id)?;
            if buf.usage == BufferUsage::Storage {
                Err(gl_invalid!("geometry of storage buffer"))
            } else {
                Ok(buf.object)
            }
        };
        let mut vertex_buffers = Vec::with_capacity(desc.vertex_buffers.len());
        let mut layouts = Vec::with_capacity(desc.vertex_buffers.len());
        for binding in desc.vertex_buffers {
            vertex_buffers.push((native(binding.slice.buffer)?, binding.slice.offset as u32));
            layouts.push(binding.layout.clone());
        }
        let index_buffer = native(desc.index_buffer)?;
        let tags = GeometryTags { layout: self.layout_tags.tag(desc.shader, &layouts), ranges };
        Ok(self.dependents.insert_geometry(
            &mut self.geometries,
            desc,
            Geometry { shader: desc.shader, layouts, vertex_buffers, index_buffer, vertex_arrays: Vec::new(), tags },
        ))
    }

    fn destroy(&mut self, resource: ResourceId) -> Result<(), GpuError> {
        self.dependents.destroy(resource)?;
        match resource {
            ResourceId::Buffer(id) => {
                if let Some(buffer) = self.buffers.remove(id) {
                    self.delete_handle(ok::DEL_BUFFER, buffer.object);
                }
            }
            ResourceId::Texture(id) => {
                let Some(texture) = self.textures.remove(id) else { return Ok(()) };
                match &mut self.pass {
                    Some(pass) if pass.textures.contains(&Some(id)) => pass.destroyed.push((id, texture.object)),
                    _ => self.delete_texture(id, texture.object),
                }
            }
            ResourceId::Sampler(id) => {
                if let Some(sampler) = self.samplers.remove(id) {
                    self.delete_handle(ok::DEL_SAMPLER, sampler.object);
                    self.delete_handle(ok::DEL_SAMPLER, sampler.unmipmapped);
                }
            }
            ResourceId::Shader(id) => {
                if let Some(program) = self.shaders.remove(id) {
                    program.free_uniforms();
                    self.delete_handle(ok::DEL_PROGRAM, program.object);
                }
            }
            ResourceId::Pipeline(id) => drop(self.pipelines.remove(id)),
            ResourceId::Bindings(id) => drop(self.bindings.remove(id)),
            ResourceId::Geometry(id) => {
                if let Some(geometry) = self.geometries.remove(id) {
                    for &(_, vao) in &geometry.vertex_arrays {
                        self.delete_handle(ok::DEL_VAO, vao);
                    }
                }
            }
            ResourceId::Readback(id) => drop(self.readbacks.remove(id)),
        }
        Ok(())
    }

    fn attaches_with_any_color(&self, depth_stencil: TextureId) -> bool {
        self.textures.get(depth_stencil).is_some_and(|t| !matches!(t.object, Object::Framebuffer(_)))
    }

    fn begin_pass(&mut self, desc: &PassDesc<'_>) -> Result<(), GpuError> {
        log_gpu_identifier(&self.renderer);
        if self.pass.is_some() {
            return Err(open_pass("a pass"));
        }
        let target = {
            let (_, texture) = self.lookup();
            validation::check_pass(desc, &texture)?
        };
        let color = desc.color.map(|a| a.texture);
        let depth_stencil = desc.depth_stencil.map(|a| a.texture);
        let _ = self.begin_immediate();
        let fb = self.framebuffer_of(color, depth_stencil);
        self.context.done_current();
        let framebuffer = fb?;
        let (discards, clear_depth, clear_stencil) = match desc.depth_stencil {
            Some(att) => {
                let has_stencil = self.textures.get(att.texture).is_some_and(|t| t.format.has_stencil());
                let discards = discarded_attachments(framebuffer, att, has_stencil);
                let depth = match att.depth {
                    LoadOp::Clear(d) => Some(d),
                    LoadOp::Load => None,
                };
                let stencil = match att.stencil {
                    LoadOp::Clear(s) if has_stencil => Some(s as i32),
                    _ => None,
                };
                (discards, depth, stencil)
            }
            None => (([0; 2], 0), None, None),
        };
        let clear_color = desc.color.and_then(|a| match a.load {
            LoadOp::Clear(c) => Some(c),
            LoadOp::Load => None,
        });
        // Ended by `end_pass`.
        self.context.make_current();
        let size = target.size;
        emit(&mut self.cmds, &[cmd::BIND_FB, framebuffer, cmd::VIEWPORT, 0, 0, size.width, size.height]);
        let clear_flags = u32::from(clear_color.is_some())
            | (u32::from(clear_depth.is_some()) << 1)
            | (u32::from(clear_stencil.is_some()) << 2);
        if clear_flags != 0 {
            let mut clear = [cmd::CLEAR, clear_flags, 0, 0, 0, 0, 0, 0];
            let mut n = 2;
            if let Some(c) = clear_color {
                clear[2] = c.r.to_bits();
                clear[3] = c.g.to_bits();
                clear[4] = c.b.to_bits();
                clear[5] = c.a.to_bits();
                n = 6;
            }
            if let Some(d) = clear_depth {
                clear[n] = d.to_bits();
                n += 1;
            }
            if let Some(s) = clear_stencil {
                clear[n] = s as u32;
                n += 1;
            }
            emit(&mut self.cmds, &clear[..n]);
        }
        self.pass = Some(OpenPass {
            state: PassState::new(target),
            framebuffer,
            attachments: (color.is_some(), depth_stencil.is_some()),
            discards,
            textures: [color, depth_stencil],
            destroyed: Vec::new(),
        });
        Ok(())
    }

    fn draw(&mut self, draw: &Draw) -> Result<(), GpuError> {
        let bases = draw.offsets();
        let (changed, rebind, bind_elems, need_vao, shader_id, mode) = {
            let open = self.pass.as_ref().ok_or_else(|| no_pass("a draw"))?;
            let pipeline = self.pipelines.require(draw.pipeline)?;
            let bindings = self.bindings.require(draw.bindings)?;
            let geometry = self.geometries.require(draw.geometry)?;
            validation::check_draw(draw, open.state.target.targets, &pipeline.tags, &bindings.tags, &geometry.tags)?;
            let changed = open.state.pipeline != Some(draw.pipeline);
            let rebind = open.state.bindings != Some(draw.bindings);
            let bind_elems = rebind || (bindings.elements && open.state.global_index != Some(draw.global_index));
            let need_vao = open.state.geometry != Some((draw.geometry, bases));
            (changed, rebind, bind_elems, need_vao, pipeline.tags.shader, pipeline.state.primitive as u32)
        };

        let vao = if need_vao { Some(self.ensure_vao(draw.geometry, bases)?) } else { None };

        if bind_elems {
            let ctx = self.context.id();
            let bindings = self.bindings.require(draw.bindings)?;
            let program = self.shaders.require_mut(shader_id)?;
            if bindings.elements {
                for (block, of) in bindings.blocks.iter().zip(&program.blocks) {
                    if let (BlockRange::Element { buffer, .. }, Some(of)) = (block.range, &of.elements) {
                        let buf = self.buffers.require_mut(buffer)?;
                        buf.upload_storage(ctx, &mut self.cmds, &mut self.spaced, of.size, of.windows)?;
                    }
                }
            }
            emit(&mut self.cmds, &[cmd::USE_PROG, program.object]);
            for (block, of) in bindings.blocks.iter().zip(&mut program.blocks) {
                let (object, offset, size) = match block.range {
                    BlockRange::Uniform { buffer, offset, size } => (buffer, offset, size),
                    BlockRange::Element { buffer, first } => {
                        let of = of.elements.as_mut().ok_or(GpuError::UnknownId("shader"))?;
                        let buf = self.buffers.require(buffer)?;
                        let step = of.windows.step as u32;
                        let window = first.saturating_add(draw.global_index) / step * step;
                        if let Some(offset_u) = &mut of.offset {
                            offset_u.emit(&mut self.cmds, (first as i32).wrapping_sub(window as i32));
                        }
                        (buf.object, window * of.windows.stride as u32, block.size as u32)
                    }
                };
                emit(&mut self.cmds, &[cmd::BIND_UBO, block.id.index() as u32, object, offset, size]);
            }
            if let Some(uniform) = &mut program.global_index {
                let v = i32::try_from(draw.global_index).unwrap_or(i32::MAX);
                uniform.emit(&mut self.cmds, v);
            }
            if rebind {
                for binding in &bindings.textures {
                    emit(&mut self.cmds, &[cmd::BIND_TEX, binding.unit, binding.texture, binding.sampler]);
                }
            }
        }

        if let Some(open) = &mut self.pass {
            if let Some(pipeline) = self.pipelines.get(draw.pipeline) {
                push_state(&mut self.cmds, open, pipeline, changed, &draw.dynamic, &self.line_widths);
            }
            if let Some(vao) = vao {
                emit(&mut self.cmds, &[cmd::BIND_VAO, vao]);
            }
            if draw.instance_count > 0 {
                let offset = draw.first_index.wrapping_mul(2);
                emit(&mut self.cmds, &[cmd::DRAW, mode, draw.index_count, offset, draw.instance_count]);
            }
            open.state.pipeline = Some(draw.pipeline);
            open.state.bindings = Some(draw.bindings);
            open.state.global_index = Some(draw.global_index);
            open.state.geometry = Some((draw.geometry, bases));
            open.state.record_dynamic(draw.dynamic);
        }
        Ok(())
    }

    fn lend(&mut self, f: &mut dyn FnMut(&mut dyn Any)) -> Result<(), GpuError> {
        let Some(open) = &self.pass else {
            let ctx = self.begin_immediate();
            js::ctx_op(ctx, ck::PREP_LEND_OUT);
            let mut encoder = CustomLayerEncoder { webgl2: js::get_obj(ctx, true).unchecked_into() };
            f(&mut encoder);
            js::ctx_op(ctx, ck::DIRTY);
            self.context.done_current();
            return Ok(());
        };
        let (framebuffer, size) = (open.framebuffer, open.state.target.size);
        self.context.make_current();
        emit(&mut self.cmds, &[cmd::BIND_FB, framebuffer, cmd::VIEWPORT, 0, 0, size.width, size.height]);
        self.flush_cmds();
        let ctx = self.context.id();
        js::ctx_op(ctx, ck::PREP_LEND_IN);
        let web_framebuffer = (framebuffer != 0).then(|| js::get_obj(framebuffer, false).unchecked_into());
        let mut lent = CustomLayerPass { webgl2: js::get_obj(ctx, true).unchecked_into(), web_framebuffer, size };
        f(&mut lent);
        js::ctx_op(ctx, ck::DIRTY);
        emit(&mut self.cmds, &[cmd::BIND_FB, framebuffer, cmd::VIEWPORT, 0, 0, size.width, size.height]);
        if let Some(open) = &mut self.pass {
            open.state.forget();
        }
        self.context.done_current();
        Ok(())
    }

    fn end_pass(&mut self) -> Result<(), GpuError> {
        let pass = self.pass.take().ok_or_else(|| no_pass("the end of a pass"))?;
        let discards = &pass.discards.0[..pass.discards.1];
        if !discards.is_empty() {
            emit(&mut self.cmds, &[cmd::INVALIDATE_FB, pass.framebuffer, discards.len() as u32]);
            emit(&mut self.cmds, discards);
        }
        self.flush_cmds();
        for &(id, object) in &pass.destroyed {
            self.delete_texture(id, object);
        }
        // Ends `begin_pass`'s `make_current`.
        self.context.done_current();
        Ok(())
    }

    fn flush(&mut self, wait: bool) -> Result<(), GpuError> {
        log_gpu_identifier(&self.renderer);
        if self.pass.is_some() {
            return Err(open_pass("a flush"));
        }
        let ctx = self.begin_immediate();
        if wait {
            js::ctx_op(ctx, ck::FINISH);
        }
        self.context.done_current();
        Ok(())
    }

    fn read_texture(&mut self, texture: TextureId, region: TextureRegion) -> Result<ReadbackId, GpuError> {
        if self.pass.is_some() {
            return Err(open_pass("a readback"));
        }
        let readback = {
            let (_, info) = self.lookup();
            validation::check_readback(info(texture), region)?
        };
        let entry = self.textures.require(texture)?;
        let height = entry.size.height;
        let red = match readback.format {
            TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => false,
            TextureFormat::R8Unorm => true,
            _ => return Err(gl_unsupported!("unsupported readback format")),
        };
        let bpp = if red { 1 } else { 4 };
        let len = region.size.width as usize * region.size.height as usize * bpp;
        let ctx = self.begin_immediate();
        let fb = self.framebuffer_of(Some(texture), None);
        let texels = match fb {
            Ok(fb) => {
                let mut pixels = vec![0u8; len];
                let bottom = height - region.y - region.size.height;
                let err = js::read_pixels(
                    ctx,
                    fb,
                    region.x as i32,
                    bottom as i32,
                    region.size.width as i32,
                    region.size.height as i32,
                    red,
                    &mut pixels,
                );
                if err != 0 { Err(gl_invalid!("readback failed")) } else { Ok(pixels) }
            }
            Err(err) => Err(err),
        };
        self.context.done_current();
        Ok(self.readbacks.insert(texels?))
    }

    fn take_readback(&mut self, readback: ReadbackId, _wait: bool) -> Result<Option<Vec<u8>>, GpuError> {
        self.readbacks.take(readback).map(Some)
    }
}

impl Drop for GlGpu {
    fn drop(&mut self) {
        if self.pass.is_none() {
            self.context.make_current();
        }
        self.cmds.clear();
        let ctx = self.context.id();
        for buffer in self.buffers.values() {
            js::obj_op(ctx, ok::DEL_BUFFER, buffer.object);
        }
        for program in self.shaders.values() {
            program.free_uniforms();
            js::obj_op(ctx, ok::DEL_PROGRAM, program.object);
        }
        for geometry in self.geometries.values() {
            for &(_, vao) in &geometry.vertex_arrays {
                js::obj_op(ctx, ok::DEL_VAO, vao);
            }
        }
        if let Some(pass) = &self.pass {
            for &(_, object) in &pass.destroyed {
                free_texture_object(ctx, object);
            }
        }
        for texture in self.textures.values() {
            free_texture_object(ctx, texture.object);
        }
        for sampler in self.samplers.values() {
            js::obj_op(ctx, ok::DEL_SAMPLER, sampler.object);
            js::obj_op(ctx, ok::DEL_SAMPLER, sampler.unmipmapped);
        }
        for &(_, fb) in &self.framebuffers {
            js::obj_op(ctx, ok::DEL_FRAMEBUFFER, fb);
        }
        self.context.done_current();
    }
}

pub(crate) fn open_offscreen_ctx() -> u32 {
    js::open_ctx(open_kind::OFFSCREEN, &JsValue::NULL, 0, 0)
}
