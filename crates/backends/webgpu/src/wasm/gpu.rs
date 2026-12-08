//! The [`Gpu`] interface directly on the browser's WebGPU API.

use std::any::Any;

use mln_gfx::color_mode::BlendFunction;
use mln_gfx::gfx_types::{AttributeDataType, DrawModeType};
use mln_gfx::gpu::validation::{
    self, BindingsTags, BufferInfo, GeometryTags, LayoutTags, Lookup, PipelineTags, ShaderBinding, TextureInfo,
    no_pass, open_pass,
};
use mln_gfx::gpu::{
    BindingsDesc, BindingsId, BufferDesc, BufferId, BufferRange, BufferUsage, Caps, ClipDepthRange, Draw, DynamicState,
    FixedState, GeometryDesc, GeometryId, Gpu, GpuError, LoadOp, PassDesc, PassState, PipelineDesc, PipelineId,
    ReadbackId, ResourceId, SamplerId, Scissor, ShaderId, ShaderKey, SlotMap, StencilClearMethod, StoreOp, TextureDesc,
    TextureFormat, TextureId, TextureRegion, TextureUsage, VertexBufferLayout, VertexStep,
};
use mln_gfx::shaders::bindings::{BufferBinding, GLOBAL_INDEX_ID};
use mln_gfx::shaders::program::Program;
use mln_gfx::texture2d::SamplerState;
use mln_gfx::types::{
    ColorBlendEquationType, ColorBlendFactorType, CompareFunction, CullFaceSideType, CullFaceWindingType,
    StencilOpType, TextureFilterType, TextureWrapType,
};
use mln_gfx::{Rgba, Size};
use wasm_bindgen::JsValue;

use super::device::Device;
use super::js::{
    self, COPY_BUFFER_ALIGNMENT, COPY_BYTES_PER_ROW_ALIGNMENT, Handle, NO_FORMAT, bgl_kind, buffer_usage, cmd,
    shader_stage, texture_usage,
};
use crate::bundles::{self, BundleCache, BundleDraw, BundleFormats, MIN_BUNDLE_DRAWS};
use crate::mipmaps;
use crate::shaders::declaration::{self, BindingInfo, BindingType};
use crate::shaders::{self, PreprocessedShader};
use crate::writes::{GATHERED, Pending};

/// Shared page size for small buffers (uniform/storage and vertex/index).
const PAGE: u32 = 16 << 10;

/// Storage+vertex usage for vertex buffers read as storage buffers.
const VERTEX_USAGES: u32 = buffer_usage::VERTEX | buffer_usage::STORAGE;

/// Storage buffers a vertex stage may read for `Caps::binds_vertex_buffers`.
const VERTEX_STAGE_STORAGE_BUFFERS: u32 = 5;

/// Small uniform/storage buffer alignment within a shared page.
const UNIFORM_ALIGNMENT: u32 = 256;

/// Size of WGSL's `GlobalIndexUBO` (`u32` + `vec3<u32>` padding).
const INDEX_ENTRY_SIZE: u32 = 32;

/// Initial capacity of the `globalIndex` table.
const INITIAL_INDEX_CAPACITY: u32 = 256;

/// The frame's command encoder outside the map's render pass, for a custom
/// layer's prerender.
pub struct CustomLayerEncoder {
    pub device: JsValue,
    pub queue: JsValue,
    pub encoder: JsValue,
}

/// The map's render pass at a custom layer's place in the style.
pub struct CustomLayerPass {
    pub device: JsValue,
    pub queue: JsValue,
    pub pass: JsValue,
    pub color_format: TextureFormat,
    /// `None` when the pass has no depth-stencil attachment.
    pub depth_stencil_format: Option<TextureFormat>,
    pub sample_count: u32,
}

pub(crate) fn texture_format_code(format: TextureFormat) -> u8 {
    const _: () = {
        assert!(TextureFormat::R8Unorm as u8 == 0);
        assert!(TextureFormat::A8Unorm as u8 == 1);
        assert!(TextureFormat::Depth32FloatStencil8 as u8 == 13);
    };
    // WGSL reads an alpha texture's one channel as red, mapping both R8Unorm (0)
    // and A8Unorm (1) to code 0 and shifting all subsequent formats down by 1.
    (format as u8).saturating_sub(1)
}

fn vertex_format_code(kind: AttributeDataType) -> Option<u32> {
    const _: () = {
        assert!(AttributeDataType::Byte as usize == 0);
        assert!(AttributeDataType::UByte4Normalized as usize == 28);
    };
    const INVALID: u8 = 0xFF;
    const TABLE: [u8; 29] = [
        0, 1, INVALID, 2, // Byte 1..4
        3, 4, INVALID, 5, // UByte 1..4
        7, 8, INVALID, 9, // Short 1..4
        10, 11, INVALID, 12, // UShort 1..4
        13, 14, 15, 16, // Int 1..4
        17, 18, 19, 20, // UInt 1..4
        21, 22, 23, 24, // Float 1..4
        6,  // UByte4Normalized
    ];
    let code = TABLE[kind as usize];
    (code != INVALID).then_some(u32::from(code))
}

fn topology_code(mode: DrawModeType) -> Option<u32> {
    const _: () = {
        assert!(DrawModeType::Points as usize == 0);
        assert!(DrawModeType::TriangleFan as usize == 6);
    };
    const INVALID: u8 = 0xFF;
    const TABLE: [u8; 7] = [0, 1, INVALID, 2, 4, 3, INVALID];
    let code = TABLE[mode as usize];
    (code != INVALID).then_some(u32::from(code))
}

fn compare_code(func: CompareFunction) -> u32 {
    func as u32
}

fn stencil_op_code(op: StencilOpType) -> u32 {
    op as u32
}

fn blend_op_code(eq: ColorBlendEquationType) -> u32 {
    eq as u32
}

fn blend_factor_code(factor: ColorBlendFactorType) -> u32 {
    let v = factor as u32;
    if v >= 13 { v - 2 } else { v }
}

fn bgl_kind_code(kind: BindingType) -> u32 {
    match kind {
        BindingType::UniformBuffer => bgl_kind::UNIFORM,
        BindingType::ReadOnlyStorageBuffer => bgl_kind::READ_ONLY_STORAGE,
        BindingType::Sampler => bgl_kind::SAMPLER_FILTERING,
        BindingType::NonFilteringSampler => bgl_kind::SAMPLER_NON_FILTERING,
        BindingType::Texture => bgl_kind::TEXTURE_FLOAT,
        BindingType::UnfilterableTexture => bgl_kind::TEXTURE_UNFILTERABLE_FLOAT,
    }
}

#[derive(Clone, Copy)]
enum PageKind {
    Uniform,
    Geometry,
}

#[derive(Clone, Copy)]
struct Slot {
    page: u32,
    start: u32,
    end: u32,
}

struct Page {
    buffer: u32,
    holes: Vec<(u32, u32)>,
    tail: u32,
    taken: u32,
    idle: bool,
}

impl Page {
    fn new(buffer: u32) -> Self {
        Self { buffer, holes: Vec::new(), tail: 0, taken: 0, idle: false }
    }

    fn take_tail(&mut self, size: u32, alignment: u32) -> Option<u32> {
        let start = self.tail.next_multiple_of(alignment);
        if start + size > PAGE {
            return None;
        }
        self.tail = start + size;
        Some(self.took(start))
    }

    fn take_hole(&mut self, size: u32, alignment: u32) -> Option<u32> {
        let mut found = None;
        for (i, &(hstart, hend)) in self.holes.iter().enumerate() {
            let start = hstart.next_multiple_of(alignment);
            if start + size <= hend {
                found = Some((i, start));
                break;
            }
        }
        let (i, start) = found?;
        let (before, after) = self.holes[i];
        let end = start + size;
        match (before < start, end < after) {
            (false, false) => drop(self.holes.remove(i)),
            (true, false) => self.holes[i] = (before, start),
            (false, true) => self.holes[i] = (end, after),
            (true, true) => {
                self.holes[i] = (before, start);
                self.holes.insert(i + 1, (end, after));
            }
        }
        Some(self.took(start))
    }

    fn took(&mut self, start: u32) -> u32 {
        self.taken += 1;
        self.idle = false;
        start
    }

    fn give_back(&mut self, start: u32, end: u32) {
        self.taken = self.taken.saturating_sub(1);
        if self.taken == 0 {
            self.holes.clear();
            self.tail = 0;
            return;
        }
        if end == self.tail {
            self.tail = start;
            if let Some(&(hstart, hend)) = self.holes.last()
                && hend == self.tail
            {
                self.tail = hstart;
                self.holes.pop();
            }
            return;
        }
        let mut i = 0;
        while i < self.holes.len() && self.holes[i].0 < start {
            i += 1;
        }
        let joins_before = i > 0 && self.holes[i - 1].1 == start;
        let joins_after = self.holes.get(i).is_some_and(|&(hstart, _)| hstart == end);
        match (joins_before, joins_after) {
            (true, true) => {
                self.holes[i - 1].1 = self.holes[i].1;
                self.holes.remove(i);
            }
            (true, false) => self.holes[i - 1].1 = end,
            (false, true) => self.holes[i].0 = start,
            (false, false) => self.holes.insert(i, (start, end)),
        }
    }
}

struct Pages {
    usage: u32,
    pages: Vec<Option<Page>>,
    current: usize,
    retired: Vec<Slot>,
}

impl Pages {
    fn new(usage: u32) -> Self {
        Self { usage, pages: Vec::new(), current: 0, retired: Vec::new() }
    }

    #[inline(never)]
    fn allocate(&mut self, dev: u32, size: u32, alignment: u32) -> Result<(u32, Slot), GpuError> {
        let size = size.max(COPY_BUFFER_ALIGNMENT as u32);
        let slot = |page: usize, offset: u32| Slot { page: page as u32, start: offset, end: offset + size };
        let cur = self.current;
        if let Some(Some(page)) = self.pages.get_mut(cur)
            && let Some(offset) = page.take_tail(size, alignment)
        {
            return Ok((page.buffer, slot(cur, offset)));
        }
        for hole in [false, true] {
            for (n, entry) in self.pages.iter_mut().enumerate() {
                let Some(page) = entry.as_mut() else { continue };
                let taken = if hole { page.take_hole(size, alignment) } else { page.take_tail(size, alignment) };
                if let Some(offset) = taken {
                    self.current = n;
                    return Ok((page.buffer, slot(n, offset)));
                }
            }
        }
        let buffer = js::create_buffer(dev, u64::from(PAGE), self.usage);
        let mut page = Page::new(buffer);
        let offset = page.take_tail(size, alignment).ok_or_else(GpuError::wasm_invalid)?;
        let n = self.pages.iter().position(Option::is_none).unwrap_or(self.pages.len());
        match self.pages.get_mut(n) {
            Some(empty) => *empty = Some(page),
            None => self.pages.push(Some(page)),
        }
        self.current = n;
        Ok((buffer, slot(n, offset)))
    }

    #[inline(never)]
    fn release(&mut self, deferred: &mut Vec<u32>) {
        for &Slot { page, start, end } in &self.retired {
            if let Some(Some(page)) = self.pages.get_mut(page as usize) {
                page.give_back(start, end);
            }
        }
        self.retired.clear();
        for slot in &mut self.pages {
            if let Some(page) = slot
                && page.taken == 0
            {
                if page.idle {
                    deferred.push(page.buffer);
                    *slot = None;
                } else {
                    page.idle = true;
                }
            }
        }
        while matches!(self.pages.last(), Some(None)) {
            self.pages.pop();
        }
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        for page in self.pages.iter().flatten() {
            js::destroy_free(page.buffer);
        }
    }
}

struct Buffer {
    buffer: u32,
    usage: BufferUsage,
    offset: u64,
    size: u64,
    written: Option<u64>,
    slot: Option<(PageKind, Slot)>,
}

struct Texture {
    texture: u32,
    owned: bool,
    format: Option<TextureFormat>,
    size: Size,
    usage: TextureUsage,
    compute_mips: bool,
    view: u32,
    levels: Vec<u32>,
    mip_groups: Vec<u32>,
}

impl Texture {
    fn attachment(&self) -> u32 {
        self.levels.first().copied().unwrap_or(self.view)
    }

    fn info(&self) -> TextureInfo {
        TextureInfo { format: self.format, size: self.size, usage: self.usage }
    }

    #[inline(never)]
    fn free_handles(&self) {
        js::free(self.view);
        free_all(&self.levels);
        free_all(&self.mip_groups);
    }
}

#[inline(never)]
fn emit(buf: &mut Vec<u32>, words: &[u32]) {
    buf.extend_from_slice(words);
}

#[inline(never)]
fn free_all(ids: &[u32]) {
    for &id in ids {
        js::free(id);
    }
}

struct ShaderGroup {
    group: u32,
    layout: u32,
    bindings: Vec<BindingInfo>,
}

struct Shader {
    program: &'static Program,
    vs: u32,
    fs: u32,
    vertex_has_dpr: bool,
    fragment_has_dpr: bool,
    pixel_ratio: f32,
    groups: Vec<ShaderGroup>,
    index_group: Option<u32>,
    pipeline_layout: u32,
    reads: Vec<ShaderBinding>,
}

impl Shader {
    fn location(&self, step: VertexStep, location: u32) -> Option<u32> {
        match self.program.attribute_at(location as usize) {
            Some((at, _)) if at == step => Some(location),
            _ => None,
        }
    }

    #[inline(never)]
    fn free_handles(&self) {
        js::free(self.vs);
        js::free(self.fs);
        js::free(self.pipeline_layout);
        for sg in &self.groups {
            js::free(sg.layout);
        }
    }
}

struct Pipeline {
    pipeline: u32,
    tags: PipelineTags,
}

struct BindGroup {
    slot: u32,
    group: u32,
    /// Packed JS bind-group descriptors (`[binding, kind, handle, offset, size]`),
    /// compared across draws to skip redundant `setBindGroup` calls.
    data: Vec<u32>,
}

struct Bindings {
    groups: Vec<BindGroup>,
    index_slot: Option<u32>,
    tags: BindingsTags,
}

impl Bindings {
    #[inline(never)]
    fn free_handles(&self) {
        for bg in &self.groups {
            js::free(bg.group);
        }
    }
}

struct Geometry {
    /// `(buffer_handle, offset, size)` for each vertex buffer slot.
    vertex_buffers: Vec<(u32, u32, u32)>,
    /// `(buffer_handle, offset, size)` for the index buffer.
    index_buffer: (u32, u32, u32),
    tags: GeometryTags,
}

struct Readback {
    buffer: u32,
    buffer_size: u64,
    padded_bytes_per_row: usize,
    bytes_per_row: usize,
    rows: usize,
    state: u32,
}

#[derive(Default)]
struct BoundResources {
    vertex_buffers: Vec<(u32, u32, u32)>,
    index_buffer: Option<(u32, u32, u32)>,
    groups: Vec<Option<BindingsId>>,
}

impl BoundResources {
    fn clear(&mut self) {
        self.vertex_buffers.clear();
        self.index_buffer = None;
        self.groups.clear();
    }
}

struct OpenPass {
    pass: u32,
    state: PassState,
    color_format: Option<TextureFormat>,
    depth_stencil_format: Option<TextureFormat>,
    bound: BoundResources,
    pending_dynamic: Option<DynamicState>,
}

impl OpenPass {
    fn forget_state(&mut self) {
        self.state.forget();
        self.bound.clear();
    }

    fn forget_bundle_state(&mut self) {
        self.state.pipeline = None;
        self.state.bindings = None;
        self.state.global_index = None;
        self.state.geometry = None;
        self.bound.clear();
    }
}

struct IndexTable {
    layout: u32,
    stride: u32,
    /// `(buffer_handle, bind_group_handle, capacity)`.
    table: Option<(u32, u32, u32)>,
}

impl IndexTable {
    fn new(dev: u32, uniform_alignment: u32) -> Self {
        let layout = js::create_bind_group_layout(
            dev,
            &[
                GLOBAL_INDEX_ID.index() as u32,
                shader_stage::VERTEX | shader_stage::FRAGMENT,
                bgl_kind::UNIFORM_DYNAMIC_INDEX,
            ],
        );
        let stride = INDEX_ENTRY_SIZE.next_multiple_of(uniform_alignment);
        Self { layout, stride, table: None }
    }

    fn layout(&self) -> u32 {
        self.layout
    }

    #[inline(never)]
    fn reserve(&mut self, dev: u32, queue: u32, index: u32, deferred: &mut Vec<u32>) -> bool {
        if let Some((_, _, capacity)) = &self.table
            && index < *capacity
        {
            return false;
        }
        let capacity = index.saturating_add(1).next_power_of_two().max(INITIAL_INDEX_CAPACITY);
        let mut contents = vec![0u8; capacity as usize * self.stride as usize];
        for (i, entry) in contents.chunks_exact_mut(self.stride as usize).enumerate() {
            entry[..4].copy_from_slice(&(i as u32).to_ne_bytes());
        }
        let buffer = js::create_buffer(dev, contents.len() as u64, buffer_usage::UNIFORM | buffer_usage::COPY_DST);
        js::write_buffer(queue, buffer, 0, &contents);
        let bind_group =
            js::create_bind_group(dev, self.layout, &[GLOBAL_INDEX_ID.index() as u32, 0, buffer, 0, INDEX_ENTRY_SIZE]);
        if let Some((old_buf, old_bg, _)) = self.table.replace((buffer, bind_group, capacity)) {
            js::free(old_bg);
            deferred.push(old_buf);
        }
        true
    }

    fn get(&self, index: u32) -> Option<(u32, u32)> {
        let (_, bind_group, capacity) = self.table?;
        (index < capacity).then(|| (bind_group, index * self.stride))
    }
}

impl Drop for IndexTable {
    fn drop(&mut self) {
        if let Some((buf, bg, _)) = self.table {
            js::free(bg);
            js::destroy_free(buf);
        }
        js::free(self.layout);
    }
}

#[derive(Default)]
struct WasmWrites {
    pending: Pending<u32>,
    staging: Option<(u32, u64)>,
    upload: Vec<u8>,
    copy_cmds: Vec<u32>,
    queue_writes: bool,
}

impl WasmWrites {
    fn write_padded(&mut self, queue: u32, buffer: u32, offset: u64, data: &[u8], padded: u64) {
        if data.is_empty() {
            return;
        }
        let len = data.len() as u64;
        let aligned = offset.is_multiple_of(COPY_BUFFER_ALIGNMENT) && len.is_multiple_of(COPY_BUFFER_ALIGNMENT);
        let padded = if padded.is_multiple_of(COPY_BUFFER_ALIGNMENT) { padded } else { len };
        if aligned && (data.len() <= GATHERED || self.pending.overlaps(&buffer, offset, len)) {
            self.pending.gather(buffer, offset, data, padded);
            return;
        }
        js::write_buffer(queue, buffer, offset, data);
        self.queue_writes = true;
    }

    fn write_from_host(
        &mut self,
        device: &Device,
        buffer: u32,
        offset: u64,
        data: &js_sys::Uint8Array,
        len: u64,
        deferred: &mut Vec<u32>,
    ) {
        if len == 0 {
            return;
        }
        if self.pending.overlaps(&buffer, offset, len)
            && let Some(enc) = self.encode(device.id(), device.queue_id(), deferred)
        {
            js::submit(device.id(), device.queue_id(), device.state_id(), enc, 0);
        }
        if js::write_buffer_host(device.queue_id(), buffer, offset, data, len as u32) {
            self.queue_writes = true;
        } else {
            mln_gfx::log::emit_wasm(mln_gfx::log::LEVEL_ERROR, crate::log_target::RENDER, crate::log_target::RENDER);
        }
    }

    fn note_queue_write(&mut self) {
        self.queue_writes = true;
    }

    fn submitted(&mut self) {
        self.queue_writes = false;
    }

    fn is_empty(&self) -> bool {
        !self.queue_writes && self.pending.is_empty()
    }

    fn encode(&mut self, dev: u32, queue: u32, deferred: &mut Vec<u32>) -> Option<u32> {
        let size = self.pending.plan();
        if size == 0 {
            return None;
        }
        self.upload.clear();
        self.upload.resize(size as usize, 0);
        self.pending.fill(|to, bytes| self.upload[to..to + bytes.len()].copy_from_slice(bytes));
        let staging = match self.staging {
            Some((buf, cap)) if cap >= size => buf,
            old => {
                if let Some((old_buf, _)) = old {
                    deferred.push(old_buf);
                }
                let cap = size.next_power_of_two().max(GATHERED as u64);
                let buf = js::create_buffer(dev, cap, buffer_usage::COPY_SRC | buffer_usage::COPY_DST);
                self.staging = Some((buf, cap));
                buf
            }
        };
        js::write_buffer(queue, staging, 0, &self.upload);
        self.copy_cmds.clear();
        for run in &self.pending.runs {
            emit(&mut self.copy_cmds, &[run.at, *self.pending.target(run), run.offset, run.len]);
        }
        let enc = js::create_command_encoder(dev);
        js::copy_buffers(enc, staging, &self.copy_cmds);
        self.pending.clear();
        Some(enc)
    }
}

impl Drop for WasmWrites {
    fn drop(&mut self) {
        if let Some((buf, _)) = self.staging {
            js::destroy_free(buf);
        }
    }
}

struct Mipmapper {
    compute: Option<(u32, u32)>,
    module: u32,
    sampler: u32,
    group_layout: u32,
    layout: u32,
    pipelines: Vec<(u8, u32)>,
}

impl Mipmapper {
    fn new(dev: u32) -> Self {
        let module = js::create_shader_module(dev, mipmaps::SHADER);
        // Linear, clamp-to-edge, non-mipmapped, anisotropy 1.
        let sampler = js::create_sampler(dev, 1, 1);
        let group_layout = js::create_bind_group_layout(
            dev,
            &[
                0,
                shader_stage::FRAGMENT,
                bgl_kind::TEXTURE_FLOAT,
                1,
                shader_stage::FRAGMENT,
                bgl_kind::SAMPLER_FILTERING,
            ],
        );
        let layout = js::create_pipeline_layout(dev, &[group_layout]);
        Self { compute: None, module, sampler, group_layout, layout, pipelines: Vec::new() }
    }

    fn generate_compute(&mut self, dev: u32, enc: u32, size: Size, levels: &[u32], groups: &mut Vec<u32>) {
        let (group_layout, pipeline) = *self.compute.get_or_insert_with(|| {
            let module = js::create_shader_module(dev, mipmaps::COMPUTE_SHADER);
            let group_layout = js::create_bind_group_layout(
                dev,
                &[
                    0,
                    shader_stage::COMPUTE,
                    bgl_kind::TEXTURE_FLOAT,
                    1,
                    shader_stage::COMPUTE,
                    bgl_kind::SAMPLER_FILTERING,
                    2,
                    shader_stage::COMPUTE,
                    bgl_kind::STORAGE_TEXTURE_RGBA8_WRITE,
                ],
            );
            let layout = js::create_pipeline_layout(dev, &[group_layout]);
            let pipeline = js::create_compute_pipeline(dev, layout, module);
            js::free(layout);
            js::free(module);
            (group_layout, pipeline)
        });
        if groups.is_empty() {
            for pair in levels.windows(2) {
                let bg = js::create_bind_group(
                    dev,
                    group_layout,
                    &[0, 1, pair[0], 0, 0, 1, 2, self.sampler, 0, 0, 2, 1, pair[1], 0, 0],
                );
                groups.push(bg);
            }
        }
        js::compute_mipmaps(enc, pipeline, groups, size.width, size.height);
    }

    fn generate_render(&mut self, dev: u32, enc: u32, fmt: u8, levels: &[u32]) {
        let pipeline_id = if let Some(&(_, p)) = self.pipelines.iter().find(|(f, _)| *f == fmt) {
            p
        } else {
            // use_vs_fs_main (bit 2 = 4) | write_mask RGBA (15 << 9) | topology TriangleList (4 << 13)
            let flags = 4u32 | (15u32 << 9) | (4u32 << 13);
            let cfg = [flags, u32::from(fmt), u32::from(NO_FORMAT), 0, 0, 0, 0, 0];
            let p = js::create_render_pipeline(dev, self.layout, self.module, self.module, 1.0, &cfg);
            self.pipelines.push((fmt, p));
            p
        };
        js::render_mipmaps(enc, dev, pipeline_id, self.group_layout, self.sampler, levels);
    }
}

impl Drop for Mipmapper {
    fn drop(&mut self) {
        if let Some((gl, pl)) = self.compute {
            js::free(gl);
            js::free(pl);
        }
        free_all(&[self.module, self.sampler, self.group_layout, self.layout]);
        for &(_, p) in &self.pipelines {
            js::free(p);
        }
    }
}

/// A [`Gpu`] directly on the browser's WebGPU API.
pub struct WebGpu {
    device: Device,
    caps: Caps,
    index_table: IndexTable,
    buffers: SlotMap<BufferId, Buffer>,
    uniform_pages: Pages,
    geometry_pages: Pages,
    storage_alignment: u64,
    writes: WasmWrites,
    textures: SlotMap<TextureId, Texture>,
    samplers: SlotMap<SamplerId, u32>,
    shaders: SlotMap<ShaderId, Shader>,
    layout_tags: LayoutTags,
    pipelines: SlotMap<PipelineId, Pipeline>,
    bindings: SlotMap<BindingsId, Bindings>,
    geometries: SlotMap<GeometryId, Geometry>,
    dependents: validation::Dependents,
    readbacks: SlotMap<ReadbackId, Readback>,
    mipmapper: Option<Mipmapper>,
    spare_readback: Option<(u32, u64)>,
    encoder: Option<u32>,
    pass: Option<OpenPass>,
    pending_draws: Vec<BundleDraw>,
    cmd_buf: Vec<u32>,
    bundle_buf: Vec<u32>,
    bundles: BundleCache<TextureFormat, Handle>,
    /// Owned `GPUBuffer` / `GPUTexture` handles whose `.destroy()` is deferred
    /// until the next `queue.submit` completes recording.
    deferred_destroy: Vec<u32>,
}

impl WebGpu {
    #[must_use]
    pub fn new(device: &Device) -> WebGpu {
        let limits = device.limits();
        let caps = Caps {
            buffer_offset_alignment: limits
                .min_uniform_buffer_offset_alignment
                .max(limits.min_storage_buffer_offset_alignment),
            max_texture_size: limits.max_texture_dimension_2d,
            half_float_render_targets: true,
            clip_depth: ClipDepthRange::ZeroToOne,
            render_target_depth: Some(TextureFormat::Depth32Float),
            stencil_clear: StencilClearMethod::Draw,
            cpu_rasterizer: limits.is_fallback_adapter,
            max_line_width: 1.0,
            binds_vertex_buffers: limits.max_storage_buffers_per_shader_stage >= VERTEX_STAGE_STORAGE_BUFFERS,
            shader_tile_clip: true,
        };
        WebGpu {
            index_table: IndexTable::new(device.id(), limits.min_uniform_buffer_offset_alignment),
            device: device.clone(),
            caps,
            buffers: SlotMap::with_key(),
            uniform_pages: Pages::new(buffer_usage::UNIFORM | buffer_usage::STORAGE | buffer_usage::COPY_DST),
            geometry_pages: Pages::new(VERTEX_USAGES | buffer_usage::INDEX | buffer_usage::COPY_DST),
            storage_alignment: u64::from(limits.min_storage_buffer_offset_alignment).max(COPY_BUFFER_ALIGNMENT),
            writes: WasmWrites::default(),
            textures: SlotMap::with_key(),
            samplers: SlotMap::with_key(),
            shaders: SlotMap::with_key(),
            layout_tags: LayoutTags::default(),
            pipelines: SlotMap::with_key(),
            bindings: SlotMap::with_key(),
            geometries: SlotMap::with_key(),
            dependents: validation::Dependents::default(),
            readbacks: SlotMap::with_key(),
            mipmapper: None,
            spare_readback: None,
            encoder: None,
            pass: None,
            pending_draws: Vec::new(),
            cmd_buf: Vec::new(),
            bundle_buf: Vec::new(),
            bundles: BundleCache::default(),
            deferred_destroy: Vec::new(),
        }
    }

    /// Imports an externally owned browser `GPUTexture` handle (such as a
    /// canvas swapchain texture or surface depth texture).
    pub(crate) fn import_texture_handle(
        &mut self,
        texture: u32,
        size: Size,
        format: Option<TextureFormat>,
        usage: TextureUsage,
    ) -> TextureId {
        let view = js::create_texture_view(texture, 0, 0);
        self.textures.insert(Texture {
            texture,
            owned: false,
            format,
            size,
            usage,
            compute_mips: false,
            view,
            levels: Vec::new(),
            mip_groups: Vec::new(),
        })
    }

    /// Defers `.destroy()` + handle release for an owned GPU buffer or texture
    /// until after the next queue submission.
    pub(crate) fn defer_destroy(&mut self, handle: u32) {
        self.deferred_destroy.push(handle);
    }

    fn drain_deferred_destroy(&mut self) {
        for &handle in &self.deferred_destroy {
            js::destroy_free(handle);
        }
        self.deferred_destroy.clear();
    }

    fn take_error(&self) -> Result<(), GpuError> {
        if self.device.lost().is_some() || self.device.take_error().is_some() {
            return Err(GpuError::wasm_invalid());
        }
        Ok(())
    }

    #[inline(never)]
    fn flush_pass(&mut self) -> Result<(), GpuError> {
        if self.pass.is_some() {
            self.flush_pending_draws()?;
            if let Some(open) = self.pass.as_ref()
                && !self.cmd_buf.is_empty()
            {
                js::exec_cmds(open.pass, &self.cmd_buf);
                self.cmd_buf.clear();
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn submit(&mut self) {
        let dev = self.device.id();
        let queue = self.device.queue_id();
        let enc = self.encoder.take().unwrap_or_else(|| js::create_command_encoder(dev));
        let write_enc = self.writes.encode(dev, queue, &mut self.deferred_destroy).unwrap_or(0);
        js::submit(dev, queue, self.device.state_id(), write_enc, enc);
        self.writes.submitted();
        self.uniform_pages.release(&mut self.deferred_destroy);
        self.geometry_pages.release(&mut self.deferred_destroy);
        self.drain_deferred_destroy();
    }

    fn info(&self) -> (impl Fn(BufferId) -> Option<BufferInfo> + '_, impl Fn(TextureId) -> Option<TextureInfo> + '_) {
        let buffer =
            |id| self.buffers.get(id).map(|buffer: &Buffer| BufferInfo { usage: buffer.usage, size: buffer.size });
        let texture = |id| self.textures.get(id).map(Texture::info);
        (buffer, texture)
    }

    fn flush_pending_draws(&mut self) -> Result<(), GpuError> {
        if self.pending_draws.is_empty() {
            return Ok(());
        }
        let WebGpu {
            device,
            index_table,
            pipelines,
            bindings,
            geometries,
            bundles,
            pending_draws,
            cmd_buf,
            bundle_buf,
            pass,
            deferred_destroy,
            ..
        } = self;
        let Some(open) = pass.as_mut() else {
            pending_draws.clear();
            return Ok(());
        };
        if let Some(dynamic) = open.pending_dynamic.take() {
            let changes = open.state.update_dynamic(dynamic);
            if let Some((min, max)) = changes.depth_range {
                let size = open.state.target.size;
                emit(cmd_buf, &[cmd::SET_VIEWPORT, size.width, size.height, min.to_bits(), max.to_bits()]);
            }
            if let Some(Scissor { x, y, width, height }) = changes.scissor {
                emit(cmd_buf, &[cmd::SET_SCISSOR, x, y, width, height]);
            }
            if let Some(reference) = changes.stencil_reference {
                emit(cmd_buf, &[cmd::SET_STENCIL_REF, reference]);
            }
            if let Some(color) = changes.blend_constant {
                emit(
                    cmd_buf,
                    &[
                        cmd::SET_BLEND_CONSTANT,
                        color.r.to_bits(),
                        color.g.to_bits(),
                        color.b.to_bits(),
                        color.a.to_bits(),
                    ],
                );
            }
        }
        let mut max_index = None;
        for draw in pending_draws.iter() {
            if let Some(entry) = bindings.get(draw.bindings)
                && entry.index_slot.is_some()
            {
                max_index = Some(max_index.map_or(draw.global_index, |m: u32| m.max(draw.global_index)));
            }
        }
        if let Some(max_index) = max_index
            && index_table.reserve(device.id(), device.queue_id(), max_index, deferred_destroy)
        {
            // Flush queued commands before dropping cached bundle handles.
            if !cmd_buf.is_empty() {
                js::exec_cmds(open.pass, cmd_buf);
                cmd_buf.clear();
            }
            bundles.clear();
        }

        let mut handled_bundle = false;
        let mut result = Ok(());
        if pending_draws.len() >= MIN_BUNDLE_DRAWS {
            let formats = BundleFormats { color: open.color_format, depth_stencil: open.depth_stencil_format };
            match bundles.lookup(formats, pending_draws) {
                bundles::Lookup::Hit(bundle) => {
                    emit(cmd_buf, &[cmd::EXECUTE_BUNDLE, bundle.id()]);
                    open.forget_bundle_state();
                    handled_bundle = true;
                }
                bundles::Lookup::Promote { hash } => {
                    bundle_buf.clear();
                    let mut ids = DrawIds::default();
                    let mut bound = BoundResources::default();
                    result = encode_draw_run(
                        bundle_buf,
                        &mut ids,
                        &mut bound,
                        pending_draws,
                        index_table,
                        pipelines,
                        bindings,
                        geometries,
                    );
                    if result.is_ok() {
                        let color_fmt = formats.color.map_or(NO_FORMAT, texture_format_code);
                        let depth_fmt = formats.depth_stencil.map_or(NO_FORMAT, texture_format_code);
                        let has_stencil = formats.depth_stencil.is_some_and(TextureFormat::has_stencil);
                        let bundle_id = js::record_bundle(device.id(), color_fmt, depth_fmt, has_stencil, bundle_buf);
                        let bundle = bundles.insert(hash, formats, pending_draws, Handle::new(bundle_id));
                        emit(cmd_buf, &[cmd::EXECUTE_BUNDLE, bundle.id()]);
                        open.forget_bundle_state();
                    }
                    handled_bundle = true;
                }
                bundles::Lookup::FirstSight => {}
            }
        }
        if !handled_bundle {
            result = encode_direct_draws(cmd_buf, open, pending_draws, index_table, pipelines, bindings, geometries);
        }
        pending_draws.clear();
        result
    }
}

impl Drop for WebGpu {
    fn drop(&mut self) {
        if let Some(open) = &self.pass {
            js::end_pass(open.pass);
        }
        if let Some(enc) = self.encoder {
            js::free(enc);
        }
        for buf in self.buffers.values() {
            if buf.slot.is_none() {
                js::destroy_free(buf.buffer);
            }
        }
        for tex in self.textures.values() {
            tex.free_handles();
            if tex.owned {
                js::destroy_free(tex.texture);
            }
        }
        for &sampler in self.samplers.values() {
            js::free(sampler);
        }
        for shader in self.shaders.values() {
            shader.free_handles();
        }
        for pipeline in self.pipelines.values() {
            js::free(pipeline.pipeline);
        }
        for bindings in self.bindings.values() {
            bindings.free_handles();
        }
        for rb in self.readbacks.values() {
            js::free(rb.state);
            js::destroy_free(rb.buffer);
        }
        if let Some((buf, _)) = self.spare_readback {
            js::destroy_free(buf);
        }
        self.drain_deferred_destroy();
    }
}

fn same_webgpu_dynamic(a: DynamicState, b: DynamicState) -> bool {
    a.depth_range == b.depth_range
        && a.scissor == b.scissor
        && a.stencil_reference == b.stencil_reference
        && a.blend_constant == b.blend_constant
}

#[derive(Default)]
struct DrawIds {
    pipeline: Option<PipelineId>,
    bindings: Option<BindingsId>,
    global_index: Option<u32>,
    geometry: Option<GeometryId>,
}

#[inline(never)]
#[expect(clippy::too_many_arguments, reason = "disjoint field borrows of WebGpu")]
fn encode_draw_run(
    out: &mut Vec<u32>,
    ids: &mut DrawIds,
    bound: &mut BoundResources,
    draws: &[BundleDraw],
    index_table: &IndexTable,
    pipelines: &SlotMap<PipelineId, Pipeline>,
    bindings_map: &SlotMap<BindingsId, Bindings>,
    geometries: &SlotMap<GeometryId, Geometry>,
) -> Result<(), GpuError> {
    for draw in draws {
        let pipeline = pipelines.require(draw.pipeline)?;
        let bindings = bindings_map.require(draw.bindings)?;
        let geometry = geometries.require(draw.geometry)?;
        if ids.pipeline != Some(draw.pipeline) {
            ids.pipeline = Some(draw.pipeline);
            emit(out, &[cmd::SET_PIPELINE, pipeline.pipeline]);
        }
        let bindings_changed = ids.bindings != Some(draw.bindings);
        if bindings_changed {
            ids.bindings = Some(draw.bindings);
            for group in &bindings.groups {
                let slot = group.slot as usize;
                while bound.groups.len() <= slot {
                    bound.groups.push(None);
                }
                let held = bound.groups[slot].replace(draw.bindings).and_then(|id| bindings_map.get(id));
                let holds = held.is_some_and(|held| {
                    held.tags.shader == bindings.tags.shader
                        && held.groups.iter().any(|held| held.slot == group.slot && held.data == group.data)
                });
                if !holds {
                    emit(out, &[cmd::SET_BIND_GROUP, group.slot, group.group]);
                }
            }
        }
        if let Some(slot) = bindings.index_slot
            && (bindings_changed || ids.global_index != Some(draw.global_index))
        {
            let (group, offset) = index_table.get(draw.global_index).ok_or_else(GpuError::wasm_invalid)?;
            emit(out, &[cmd::SET_BIND_GROUP_DYNAMIC, slot, group, offset]);
            ids.global_index = Some(draw.global_index);
            if let Some(held) = bound.groups.get_mut(slot as usize) {
                *held = None;
            }
        }
        if ids.geometry != Some(draw.geometry) {
            ids.geometry = Some(draw.geometry);
            for (slot, &vb) in geometry.vertex_buffers.iter().enumerate() {
                if bound.vertex_buffers.get(slot) != Some(&vb) {
                    emit(out, &[cmd::SET_VERTEX_BUFFER, slot as u32, vb.0, vb.1, vb.2]);
                    match bound.vertex_buffers.get_mut(slot) {
                        Some(entry) => *entry = vb,
                        None => bound.vertex_buffers.push(vb),
                    }
                }
            }
            let ib = geometry.index_buffer;
            if bound.index_buffer != Some(ib) {
                emit(out, &[cmd::SET_INDEX_BUFFER, ib.0, ib.1, ib.2]);
                bound.index_buffer = Some(ib);
            }
        }
        emit(
            out,
            &[
                cmd::DRAW_INDEXED,
                draw.index_count,
                draw.instance_count,
                draw.first_index,
                u32::from(draw.base_vertex),
                draw.first_instance,
            ],
        );
    }
    Ok(())
}

fn encode_direct_draws(
    out: &mut Vec<u32>,
    open: &mut OpenPass,
    draws: &[BundleDraw],
    index_table: &IndexTable,
    pipelines: &SlotMap<PipelineId, Pipeline>,
    bindings_map: &SlotMap<BindingsId, Bindings>,
    geometries: &SlotMap<GeometryId, Geometry>,
) -> Result<(), GpuError> {
    let mut ids = DrawIds {
        pipeline: open.state.pipeline,
        bindings: open.state.bindings,
        global_index: open.state.global_index,
        geometry: open.state.geometry,
    };
    let result =
        encode_draw_run(out, &mut ids, &mut open.bound, draws, index_table, pipelines, bindings_map, geometries);
    open.state.pipeline = ids.pipeline;
    open.state.bindings = ids.bindings;
    open.state.global_index = ids.global_index;
    open.state.geometry = ids.geometry;
    result
}

/// What a shader reads from its bindings, by the shaders' ids. Fails for a
/// binding at no buffer id or texture slot.
fn shader_bindings(infos: &[BindingInfo]) -> Result<Vec<ShaderBinding>, GpuError> {
    let mut bindings = Vec::new();
    for info in infos {
        let binding = match info.kind {
            BindingType::UniformBuffer | BindingType::ReadOnlyStorageBuffer => {
                let id = BufferBinding::new(info.binding as usize).ok_or_else(GpuError::wasm_invalid)?;
                ShaderBinding::Buffer { id, min_size: info.min_size }
            }
            BindingType::Sampler
            | BindingType::NonFilteringSampler
            | BindingType::Texture
            | BindingType::UnfilterableTexture => {
                let slot = declaration::texture_slot(info.binding).ok_or_else(GpuError::wasm_invalid)?;
                ShaderBinding::Texture { slot }
            }
        };
        ShaderBinding::merge(&mut bindings, binding);
    }
    Ok(bindings)
}

fn pack_pipeline_cfg(
    shader: &Shader,
    layouts: &[VertexBufferLayout],
    state: &FixedState,
    color_format: Option<TextureFormat>,
    depth_stencil_format: Option<TextureFormat>,
) -> Result<Vec<u32>, GpuError> {
    let topology = topology_code(state.primitive).ok_or_else(GpuError::wasm_unsupported)?;

    let cull = if !state.cull.enabled {
        0u32
    } else if state.cull.side == CullFaceSideType::Front {
        1
    } else {
        2
    };
    let write_mask = u32::from(state.color_mask.r)
        | (u32::from(state.color_mask.g) << 1)
        | (u32::from(state.color_mask.b) << 2)
        | (u32::from(state.color_mask.a) << 3);
    let flags = u32::from(shader.vertex_has_dpr)
        | (u32::from(shader.fragment_has_dpr) << 1)
        | (u32::from(state.blend != BlendFunction::Replace) << 3)
        | (u32::from(state.depth.write) << 4)
        | (u32::from(state.cull.winding != CullFaceWindingType::CounterClockwise) << 5)
        | (cull << 6)
        | (u32::from(matches!(state.primitive, DrawModeType::LineStrip | DrawModeType::TriangleStrip)) << 8)
        | (write_mask << 9)
        | (topology << 13)
        | (u32::from(!state.stencil.is_disabled()) << 16);

    let blend_packed = if state.blend == BlendFunction::Replace {
        0
    } else {
        blend_op_code(state.blend.equation())
            | (blend_factor_code(state.blend.src_factor()) << 4)
            | (blend_factor_code(state.blend.dst_factor()) << 8)
    };
    let ds_packed = compare_code(state.depth.compare)
        | (compare_code(state.stencil.test.func()) << 4)
        | (stencil_op_code(state.stencil.fail) << 8)
        | (stencil_op_code(state.stencil.depth_fail) << 12)
        | (stencil_op_code(state.stencil.pass) << 16);
    let st_read = state.stencil.test.masked().unwrap_or(0xFF);
    let st_write = state.stencil.write_mask;

    let color_code = u32::from(color_format.map_or(NO_FORMAT, texture_format_code));
    let depth_code = u32::from(depth_stencil_format.map_or(NO_FORMAT, texture_format_code));

    let mut cfg = Vec::with_capacity(8 + layouts.len() * 12);
    emit(&mut cfg, &[flags, color_code, depth_code, blend_packed, ds_packed, st_read, st_write, layouts.len() as u32]);
    for layout in layouts {
        emit(
            &mut cfg,
            &[layout.stride, u32::from(matches!(layout.step, VertexStep::Instance)), layout.attributes.len() as u32],
        );
        for attr in &layout.attributes {
            let fmt = vertex_format_code(attr.format).ok_or_else(GpuError::wasm_unsupported)?;
            let location = shader.location(layout.step, attr.location).ok_or_else(GpuError::wasm_invalid)?;
            emit(&mut cfg, &[fmt, attr.offset, location]);
        }
    }
    Ok(cfg)
}

impl Gpu for WebGpu {
    fn caps(&self) -> &Caps {
        &self.caps
    }

    fn create_buffer(&mut self, desc: &BufferDesc<'_>) -> Result<BufferId, GpuError> {
        let size = desc.size.next_multiple_of(COPY_BUFFER_ALIGNMENT);
        let dev = self.device.id();
        let (buffer, offset, written, slot) = match desc.usage {
            BufferUsage::Vertex | BufferUsage::Index if size <= u64::from(PAGE / 4) => {
                let alignment = match desc.usage {
                    BufferUsage::Vertex => self.storage_alignment as u32,
                    _ => COPY_BUFFER_ALIGNMENT as u32,
                };
                let (buffer, slot) = self.geometry_pages.allocate(dev, size as u32, alignment)?;
                (buffer, u64::from(slot.start), Some(0), Some((PageKind::Geometry, slot)))
            }
            BufferUsage::Uniform | BufferUsage::Storage if size <= u64::from(PAGE / 4) => {
                let alloc_size = (size as u32).next_multiple_of(UNIFORM_ALIGNMENT);
                let (page, slot) = self.uniform_pages.allocate(dev, alloc_size, UNIFORM_ALIGNMENT)?;
                (page, u64::from(slot.start), Some(0), Some((PageKind::Uniform, slot)))
            }
            _ => {
                let usage = match desc.usage {
                    BufferUsage::Vertex => VERTEX_USAGES,
                    BufferUsage::Index => buffer_usage::INDEX,
                    BufferUsage::Uniform | BufferUsage::Storage => buffer_usage::UNIFORM | buffer_usage::STORAGE,
                };
                (js::create_buffer(dev, size, usage | buffer_usage::COPY_DST), 0, None, None)
            }
        };
        Ok(self.buffers.insert(Buffer { buffer, usage: desc.usage, offset, size, written, slot }))
    }

    fn write_buffer(&mut self, buffer: BufferId, offset: u64, data: &[u8]) -> Result<(), GpuError> {
        let entry = self.buffers.get_mut(buffer).ok_or(GpuError::UnknownId("buffer"))?;
        validation::check_write(offset, data.len(), entry.size)?;
        let end = offset + data.len() as u64;
        let padded = match &mut entry.written {
            Some(written) if end >= *written => {
                *written = end;
                entry.size - offset
            }
            _ => data.len() as u64,
        };
        self.writes.write_padded(self.device.queue_id(), entry.buffer, entry.offset + offset, data, padded);
        Ok(())
    }

    fn write_buffer_from_host(
        &mut self,
        buffer: BufferId,
        offset: u64,
        data: &js_sys::Uint8Array,
    ) -> Result<(), GpuError> {
        let entry = self.buffers.get_mut(buffer).ok_or(GpuError::UnknownId("buffer"))?;
        let len = data.length() as usize;
        validation::check_write(offset, len.next_multiple_of(4), entry.size)?;
        let len = len as u64;
        if let Some(written) = &mut entry.written {
            *written = (*written).max(offset + len);
        }
        let buf = entry.buffer;
        let at = entry.offset + offset;
        let aligned = len & !(COPY_BUFFER_ALIGNMENT - 1);
        self.writes.write_from_host(&self.device, buf, at, data, aligned, &mut self.deferred_destroy);
        if aligned < len {
            let mut tail = [0u8; COPY_BUFFER_ALIGNMENT as usize];
            data.subarray(aligned as u32, len as u32).copy_to(&mut tail[..(len - aligned) as usize]);
            self.writes.write_padded(self.device.queue_id(), buf, at + aligned, &tail, COPY_BUFFER_ALIGNMENT);
        }
        Ok(())
    }

    fn create_texture(&mut self, desc: &TextureDesc<'_>) -> Result<TextureId, GpuError> {
        let mip_level_count = validation::check_mips(desc)?;
        if desc.format == TextureFormat::Depth32FloatStencil8 && !self.device.limits().has_depth32float_stencil8 {
            return Err(GpuError::wasm_unsupported());
        }
        let mut usage = 0u32;
        if desc.usage.sampled {
            usage |= texture_usage::TEXTURE_BINDING | texture_usage::COPY_DST;
        }
        // `copyExternalImageToTexture` writes only to textures with `RENDER_ATTACHMENT`.
        if desc.usage.sampled && desc.format == TextureFormat::Rgba8Unorm {
            usage |= texture_usage::RENDER_ATTACHMENT;
        }
        if desc.usage.render_target {
            usage |= texture_usage::RENDER_ATTACHMENT;
        }
        if desc.usage.copy_src {
            usage |= texture_usage::COPY_SRC;
        }
        let mut compute_mips = false;
        if desc.mipmapped {
            if desc.format == TextureFormat::Rgba8Unorm && self.device.limits().supports_compute_mipmaps() {
                usage |= texture_usage::STORAGE_BINDING;
                compute_mips = true;
            } else {
                usage |= texture_usage::RENDER_ATTACHMENT;
            }
        }
        let fmt = texture_format_code(desc.format);
        let tex = js::create_texture(self.device.id(), desc.size.width, desc.size.height, mip_level_count, fmt, usage);
        let view = js::create_texture_view(tex, 0, 0);
        let mut levels = Vec::new();
        if desc.mipmapped {
            levels.reserve(mip_level_count as usize);
            for base in 0..mip_level_count {
                levels.push(js::create_texture_view(tex, base, 1));
            }
        }
        Ok(self.textures.insert(Texture {
            texture: tex,
            owned: true,
            format: Some(desc.format),
            size: desc.size,
            usage: desc.usage,
            compute_mips,
            view,
            levels,
            mip_groups: Vec::new(),
        }))
    }

    fn write_texture(&mut self, texture: TextureId, region: TextureRegion, data: &[u8]) -> Result<(), GpuError> {
        let entry = self.textures.get(texture).ok_or(GpuError::UnknownId("texture"))?;
        if !entry.usage.sampled {
            return Err(GpuError::wasm_invalid());
        }
        let format = entry.format.ok_or_else(GpuError::wasm_invalid)?;
        let bytes_per_row = region.write_bytes_per_row(entry.size, format, data)?;
        js::write_texture(
            self.device.queue_id(),
            entry.texture,
            region.x,
            region.y,
            region.size.width,
            region.size.height,
            bytes_per_row as u32,
            data,
        );
        self.writes.note_queue_write();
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
        if !entry.usage.sampled || entry.format != Some(TextureFormat::Rgba8Unorm) {
            return Err(GpuError::wasm_invalid());
        }
        let (width, height) = (bitmap.width(), bitmap.height());
        if width == 0
            || height == 0
            || width > entry.size.width.saturating_sub(x)
            || height > entry.size.height.saturating_sub(y)
        {
            return Err(GpuError::wasm_invalid());
        }
        js::copy_external_image(self.device.queue_id(), entry.texture, x, y, width, height, bitmap);
        self.writes.note_queue_write();
        Ok(())
    }

    fn generate_mipmaps(&mut self, texture: TextureId) -> Result<(), GpuError> {
        if self.pass.is_some() {
            return Err(open_pass("generating mips"));
        }
        let entry = self.textures.get_mut(texture).ok_or(GpuError::UnknownId("texture"))?;
        if entry.levels.is_empty() {
            return Err(GpuError::wasm_invalid());
        }
        let dev = self.device.id();
        let enc = *self.encoder.get_or_insert_with(|| js::create_command_encoder(dev));
        let mipmapper = self.mipmapper.get_or_insert_with(|| Mipmapper::new(dev));
        if entry.compute_mips {
            mipmapper.generate_compute(dev, enc, entry.size, &entry.levels, &mut entry.mip_groups);
        } else if let Some(format) = entry.format {
            mipmapper.generate_render(dev, enc, texture_format_code(format), &entry.levels);
        }
        Ok(())
    }

    fn create_sampler(&mut self, state: SamplerState) -> Result<SamplerId, GpuError> {
        let flags = u32::from(state.filter == TextureFilterType::Linear)
            | (u32::from(state.wrap_u == TextureWrapType::Repeat) << 1)
            | (u32::from(state.wrap_v == TextureWrapType::Repeat) << 2)
            | (u32::from(state.mipmapped) << 3);
        let sampler = js::create_sampler(self.device.id(), flags, u16::from(state.anisotropy()));
        Ok(self.samplers.insert(sampler))
    }

    fn create_shader(&mut self, key: &ShaderKey) -> Result<ShaderId, GpuError> {
        let program = key.program();
        let source = program.sources.wgsl.ok_or_else(GpuError::wasm_unsupported)?;
        let PreprocessedShader { bindings: binding_infos, index_group, vertex_source, fragment_source, pixel_ratio } =
            shaders::preprocess_shader(key, source)?;
        if shaders::is_blank(&vertex_source) || shaders::is_blank(&fragment_source) {
            return Err(GpuError::wasm_invalid());
        }
        let reads = shader_bindings(&binding_infos)?;
        let dev = self.device.id();
        let vs = js::create_shader_module(dev, &vertex_source);
        let fs = js::create_shader_module(dev, &fragment_source);
        let vertex_has_dpr = shaders::has_pixel_ratio_override(&vertex_source);
        let fragment_has_dpr = shaders::has_pixel_ratio_override(&fragment_source);
        drop(vertex_source);
        drop(fragment_source);

        let mut groups: Vec<ShaderGroup> = Vec::new();
        for &info in &binding_infos {
            match groups.last_mut() {
                Some(sg) if sg.group == info.group => sg.bindings.push(info),
                _ => {
                    groups.push(ShaderGroup { group: info.group, layout: 0, bindings: vec![info] });
                }
            }
        }
        let mut sparse_layouts = Vec::new();
        let mut bgl_entries = Vec::new();
        for sg in &mut groups {
            bgl_entries.clear();
            for info in &sg.bindings {
                emit(&mut bgl_entries, &[info.binding, info.visibility.bits(), bgl_kind_code(info.kind)]);
            }
            sg.layout = js::create_bind_group_layout(dev, &bgl_entries);
            while sparse_layouts.len() < sg.group as usize {
                sparse_layouts.push(0);
            }
            sparse_layouts.push(sg.layout);
        }
        if let Some(group) = index_group {
            while sparse_layouts.len() < group as usize {
                sparse_layouts.push(0);
            }
            sparse_layouts.push(self.index_table.layout());
        }
        let pipeline_layout = js::create_pipeline_layout(dev, &sparse_layouts);
        Ok(self.shaders.insert(Shader {
            program,
            vs,
            fs,
            vertex_has_dpr,
            fragment_has_dpr,
            pixel_ratio,
            groups,
            index_group,
            pipeline_layout,
            reads,
        }))
    }

    fn create_pipeline(&mut self, desc: &PipelineDesc<'_>) -> Result<PipelineId, GpuError> {
        let shader = self.shaders.require(desc.shader)?;
        let cfg = pack_pipeline_cfg(
            shader,
            desc.vertex_buffers,
            &desc.state,
            desc.targets.color,
            desc.targets.depth_stencil,
        )?;
        let pipeline = js::create_render_pipeline(
            self.device.id(),
            shader.pipeline_layout,
            shader.vs,
            shader.fs,
            shader.pixel_ratio,
            &cfg,
        );
        let layout = self.layout_tags.tag(desc.shader, desc.vertex_buffers);
        let tags = PipelineTags { shader: desc.shader, layout, targets: desc.targets };
        Ok(self.dependents.insert_pipeline(&mut self.pipelines, desc.shader, Pipeline { pipeline, tags }))
    }

    fn create_bindings(&mut self, desc: &BindingsDesc<'_>) -> Result<BindingsId, GpuError> {
        let shader = self.shaders.require(desc.shader)?;
        let elements = {
            let (buffer, texture) = self.info();
            let sampler = |id| self.samplers.contains_key(id);
            let lookup = Lookup { buffer: &buffer, texture: &texture, sampler: &sampler };
            validation::check_bindings(
                desc,
                &shader.reads,
                self.caps.buffer_offset_alignment,
                self.caps.binds_vertex_buffers,
                &lookup,
            )?
        };
        let mut groups = Vec::new();
        for sg in &shader.groups {
            let mut bg_data = Vec::new();
            for info in &sg.bindings {
                match info.kind {
                    BindingType::UniformBuffer | BindingType::ReadOnlyStorageBuffer => {
                        let id = BufferBinding::new(info.binding as usize).ok_or_else(GpuError::wasm_invalid)?;
                        let BufferRange { buffer, offset, size } =
                            desc.buffer(id).ok_or_else(GpuError::wasm_invalid)?;
                        let buffer = self.buffers.require(buffer)?;
                        emit(
                            &mut bg_data,
                            &[info.binding, 0, buffer.buffer, (buffer.offset + offset) as u32, size as u32],
                        );
                    }
                    BindingType::Sampler
                    | BindingType::NonFilteringSampler
                    | BindingType::Texture
                    | BindingType::UnfilterableTexture => {
                        let is_sampler = matches!(info.kind, BindingType::Sampler | BindingType::NonFilteringSampler);
                        let texture_slot =
                            declaration::texture_slot(info.binding).ok_or_else(GpuError::wasm_invalid)?;
                        let (texture, texture_sampler) =
                            desc.texture(texture_slot).ok_or_else(GpuError::wasm_invalid)?;
                        let handle = if is_sampler {
                            *self.samplers.require(texture_sampler)?
                        } else {
                            self.textures.require(texture)?.view
                        };
                        emit(&mut bg_data, &[info.binding, if is_sampler { 2 } else { 1 }, handle, 0, 0]);
                    }
                }
            }
            let bind_group = js::create_bind_group(self.device.id(), sg.layout, &bg_data);
            groups.push(BindGroup { slot: sg.group, group: bind_group, data: bg_data });
        }
        let tags = BindingsTags { shader: desc.shader, elements };
        Ok(self.dependents.insert_bindings(
            &mut self.bindings,
            desc,
            Bindings { groups, index_slot: shader.index_group, tags },
        ))
    }

    fn create_geometry(&mut self, desc: &GeometryDesc<'_>) -> Result<GeometryId, GpuError> {
        self.shaders.check(desc.shader)?;
        let ranges = {
            let (buffer, _) = self.info();
            validation::check_geometry(desc, &buffer)?
        };
        let slice = |id: BufferId, offset: u64| {
            let buffer = self.buffers.require(id)?;
            let start = (buffer.offset + offset) as u32;
            let len = (buffer.size - offset) as u32;
            Ok::<_, GpuError>((buffer.buffer, start, len))
        };
        let mut vertex_buffers = Vec::with_capacity(desc.vertex_buffers.len());
        for binding in desc.vertex_buffers {
            vertex_buffers.push(slice(binding.slice.buffer, binding.slice.offset)?);
        }
        let index_buffer = slice(desc.index_buffer, 0)?;
        let layouts = desc.vertex_buffers.iter().map(|binding| binding.layout);
        let tags = GeometryTags { layout: self.layout_tags.tag(desc.shader, layouts), ranges };
        Ok(self.dependents.insert_geometry(&mut self.geometries, desc, Geometry { vertex_buffers, index_buffer, tags }))
    }

    fn destroy(&mut self, resource: ResourceId) -> Result<(), GpuError> {
        self.flush_pass()?;
        self.dependents.destroy(resource)?;
        self.bundles.evict_resource(resource);
        match resource {
            ResourceId::Buffer(id) => {
                if let Some(buf) = self.buffers.remove(id) {
                    match buf.slot {
                        Some((PageKind::Uniform, slot)) => self.uniform_pages.retired.push(slot),
                        Some((PageKind::Geometry, slot)) => self.geometry_pages.retired.push(slot),
                        None => self.deferred_destroy.push(buf.buffer),
                    }
                }
            }
            ResourceId::Texture(id) => {
                if let Some(tex) = self.textures.remove(id) {
                    tex.free_handles();
                    if tex.owned {
                        self.deferred_destroy.push(tex.texture);
                    }
                }
            }
            ResourceId::Sampler(id) => {
                if let Some(sampler) = self.samplers.remove(id) {
                    js::free(sampler);
                }
            }
            ResourceId::Shader(id) => {
                if let Some(shader) = self.shaders.remove(id) {
                    shader.free_handles();
                }
            }
            ResourceId::Pipeline(id) => {
                if let Some(pipeline) = self.pipelines.remove(id) {
                    js::free(pipeline.pipeline);
                }
            }
            ResourceId::Bindings(id) => {
                if let Some(bindings) = self.bindings.remove(id) {
                    bindings.free_handles();
                }
            }
            ResourceId::Geometry(id) => drop(self.geometries.remove(id)),
            ResourceId::Readback(id) => {
                if let Some(rb) = self.readbacks.remove(id) {
                    js::free(rb.state);
                    js::destroy_free(rb.buffer);
                }
            }
        }
        Ok(())
    }

    fn begin_pass(&mut self, desc: &PassDesc<'_>) -> Result<(), GpuError> {
        if self.pass.is_some() {
            return Err(open_pass("a pass"));
        }
        let target = {
            let (_, texture) = self.info();
            validation::check_pass(desc, &texture)?
        };
        let mut clear = [0u32, 0, 0, 0, 1.0f32.to_bits(), 0];
        let (c_view, color_format, c_load) = if let Some(a) = desc.color {
            let tex = self.textures.require(a.texture)?;
            let load = match a.load {
                LoadOp::Load => 0u8,
                LoadOp::Clear(c) => {
                    clear[0] = c.r.to_bits();
                    clear[1] = c.g.to_bits();
                    clear[2] = c.b.to_bits();
                    clear[3] = c.a.to_bits();
                    1u8
                }
            };
            (tex.attachment(), tex.format, load)
        } else {
            (0, None, 0)
        };
        let (d_view, depth_stencil_format, d_ops) = if let Some(a) = desc.depth_stencil {
            let tex = self.textures.require(a.texture)?;
            let fmt = tex.format;
            let mut ops = u32::from(a.depth_store == StoreOp::Store) << 1;
            if let LoadOp::Clear(v) = a.depth {
                ops |= 1;
                clear[4] = v.to_bits();
            }
            if fmt.is_some_and(TextureFormat::has_stencil) {
                ops |= 4 | (u32::from(a.stencil_store == StoreOp::Store) << 4);
                if let LoadOp::Clear(v) = a.stencil {
                    ops |= 8;
                    clear[5] = v;
                }
            }
            (tex.attachment(), fmt, ops)
        } else {
            (0, None, 0)
        };
        let dev = self.device.id();
        let enc = *self.encoder.get_or_insert_with(|| js::create_command_encoder(dev));
        let pass = js::begin_render_pass(enc, c_view, c_load, d_view, d_ops, &clear);
        self.cmd_buf.clear();
        emit(&mut self.cmd_buf, &[cmd::SET_BLEND_CONSTANT, 0, 0, 0, 0]);
        self.pass = Some(OpenPass {
            pass,
            state: PassState::with_dynamic(
                target,
                DynamicState {
                    depth_range: (0.0, 1.0),
                    scissor: Scissor::whole(target.size),
                    stencil_reference: 0,
                    blend_constant: Rgba::new(0.0, 0.0, 0.0, 0.0),
                    line_width: 1.0,
                },
            ),
            color_format,
            depth_stencil_format,
            bound: BoundResources::default(),
            pending_dynamic: None,
        });
        Ok(())
    }

    fn draw(&mut self, draw: &Draw) -> Result<(), GpuError> {
        let target = {
            let open = self.pass.as_ref().ok_or_else(|| no_pass("a draw"))?;
            let pipeline = self.pipelines.require(draw.pipeline)?;
            let bindings = self.bindings.require(draw.bindings)?;
            let geometry = self.geometries.require(draw.geometry)?;
            validation::check_draw(draw, open.state.target.targets, &pipeline.tags, &bindings.tags, &geometry.tags)?;
            open.state.target
        };
        let dynamic = DynamicState { scissor: draw.dynamic.scissor.clamp(target.size), ..draw.dynamic };
        let split = !self.pending_draws.is_empty()
            && self
                .pass
                .as_ref()
                .and_then(|open| open.pending_dynamic)
                .is_some_and(|pending| !same_webgpu_dynamic(pending, dynamic));
        if split {
            self.flush_pending_draws()?;
        }
        if self.pending_draws.is_empty()
            && let Some(open) = self.pass.as_mut()
        {
            open.pending_dynamic = Some(dynamic);
        }
        self.pending_draws.push(BundleDraw::from(draw));
        Ok(())
    }

    fn lend(&mut self, f: &mut dyn FnMut(&mut dyn Any)) -> Result<(), GpuError> {
        self.flush_pass()?;
        let device = js::get_handle(self.device.id());
        let queue = js::get_handle(self.device.queue_id());
        if let Some(open) = &mut self.pass {
            let color_format = open.color_format.ok_or_else(GpuError::wasm_unsupported)?;
            let pass = js::get_handle(open.pass);
            let mut lent = CustomLayerPass {
                device,
                queue,
                pass,
                color_format,
                depth_stencil_format: open.depth_stencil_format,
                sample_count: 1,
            };
            f(&mut lent);
            open.forget_state();
            return Ok(());
        }
        let dev = self.device.id();
        let enc_id = *self.encoder.get_or_insert_with(|| js::create_command_encoder(dev));
        let encoder = js::get_handle(enc_id);
        let mut lent = CustomLayerEncoder { device, queue, encoder };
        f(&mut lent);
        Ok(())
    }

    fn end_pass(&mut self) -> Result<(), GpuError> {
        self.flush_pass()?;
        let open = self.pass.take().ok_or_else(|| no_pass("the end of a pass"))?;
        js::end_pass(open.pass);
        Ok(())
    }

    fn flush(&mut self, wait: bool) -> Result<(), GpuError> {
        if self.pass.is_some() {
            return Err(open_pass("a flush"));
        }
        if self.device.lost().is_some() {
            return Err(GpuError::wasm_invalid());
        }
        if !wait && self.encoder.is_none() && self.writes.is_empty() {
            self.uniform_pages.release(&mut self.deferred_destroy);
            self.geometry_pages.release(&mut self.deferred_destroy);
            self.drain_deferred_destroy();
            return self.take_error();
        }
        self.submit();
        self.take_error()
    }

    fn read_texture(&mut self, texture: TextureId, region: TextureRegion) -> Result<ReadbackId, GpuError> {
        if self.pass.is_some() {
            return Err(open_pass("a readback"));
        }
        let info = self.textures.get(texture).map(Texture::info);
        let readback = validation::check_readback(info, region)?;
        let tex_handle = self.textures.get(texture).ok_or(GpuError::UnknownId("texture"))?.texture;
        let padded_bytes_per_row = readback.bytes_per_row.next_multiple_of(COPY_BYTES_PER_ROW_ALIGNMENT);
        let (width, rows) = (region.size.width, region.size.height);
        let size = (padded_bytes_per_row * rows as usize) as u64;
        let dev = self.device.id();
        let buffer = match self.spare_readback.take() {
            Some((buf, cap)) if cap == size => buf,
            old => {
                if let Some((old_buf, _)) = old {
                    self.deferred_destroy.push(old_buf);
                }
                js::create_buffer(dev, size, buffer_usage::COPY_DST | buffer_usage::MAP_READ)
            }
        };
        let enc = *self.encoder.get_or_insert_with(|| js::create_command_encoder(dev));
        js::copy_texture_to_buffer(
            enc,
            tex_handle,
            region.x,
            region.y,
            width,
            rows,
            buffer,
            padded_bytes_per_row as u32,
        );
        self.submit();
        let state = js::start_readback(buffer);
        Ok(self.readbacks.insert(Readback {
            buffer,
            buffer_size: size,
            padded_bytes_per_row,
            bytes_per_row: readback.bytes_per_row,
            rows: rows as usize,
            state,
        }))
    }

    fn take_readback(&mut self, readback: ReadbackId, _wait: bool) -> Result<Option<Vec<u8>>, GpuError> {
        let entry = self.readbacks.require(readback)?;
        let status = js::poll_readback(entry.state);
        if status == 0 {
            return Ok(None);
        }
        let rb = self.readbacks.take(readback)?;
        if status == 2 {
            js::free(rb.state);
            js::destroy_free(rb.buffer);
            return Err(GpuError::wasm_invalid());
        }
        let mut texels = vec![0u8; rb.bytes_per_row * rb.rows];
        js::finish_readback(
            rb.buffer,
            rb.state,
            rb.padded_bytes_per_row as u32,
            rb.bytes_per_row as u32,
            rb.rows as u32,
            &mut texels,
        );
        if let Some((old_buf, _)) = self.spare_readback.replace((rb.buffer, rb.buffer_size)) {
            js::destroy_free(old_buf);
        }
        Ok(Some(texels))
    }
}
