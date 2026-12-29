//! Packed bulk data and the native graphics descriptor borrowed by a GPU callback.

use crate::AbiError;
use crate::plugin::wire::WireLendAt;

/// Encodes tightly packed `[f64; 2]` coordinate pairs (e.g. `LatLng` / `CrsPoint`).
#[must_use]
pub fn encode_f64_pairs(pairs: &[[f64; 2]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pairs.len() * 16);
    for &[a, b] in pairs {
        out.extend_from_slice(&a.to_le_bytes());
        out.extend_from_slice(&b.to_le_bytes());
    }
    out
}

/// Decodes tightly packed `[f64; 2]` coordinate pairs.
pub fn decode_f64_pairs(bytes: &[u8]) -> Result<Vec<[f64; 2]>, AbiError> {
    let (chunks, rem) = bytes.as_chunks::<16>();
    if !rem.is_empty() {
        return Err(AbiError::InvalidPayloadStride { stride: 16, actual: bytes.len() });
    }
    let mut out = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        let a = read_f64(chunk, 0);
        let b = read_f64(chunk, 8);
        out.push([a, b]);
    }
    Ok(out)
}

/// Encodes tightly packed `[i16; 2]` tile points (`PointI16`).
#[must_use]
pub fn encode_i16_pairs(pairs: &[[i16; 2]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pairs.len() * 4);
    for &[x, y] in pairs {
        out.extend_from_slice(&x.to_le_bytes());
        out.extend_from_slice(&y.to_le_bytes());
    }
    out
}

/// Decodes tightly packed `[i16; 2]` tile points (`PointI16`).
pub fn decode_i16_pairs(bytes: &[u8]) -> Result<Vec<[i16; 2]>, AbiError> {
    let (chunks, rem) = bytes.as_chunks::<4>();
    if !rem.is_empty() {
        return Err(AbiError::InvalidPayloadStride { stride: 4, actual: bytes.len() });
    }
    let mut out = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        let x = i16::from_le_bytes([chunk[0], chunk[1]]);
        let y = i16::from_le_bytes([chunk[2], chunk[3]]);
        out.push([x, y]);
    }
    Ok(out)
}

/// Encodes a slice of `u16` index values in little-endian order.
#[must_use]
pub fn encode_u16_slice(values: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 2);
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Decodes a little-endian `u16` index slice.
pub fn decode_u16_slice(bytes: &[u8]) -> Result<Vec<u16>, AbiError> {
    let (chunks, rem) = bytes.as_chunks::<2>();
    if !rem.is_empty() {
        return Err(AbiError::InvalidPayloadStride { stride: 2, actual: bytes.len() });
    }
    let mut out = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        out.push(u16::from_le_bytes(*chunk));
    }
    Ok(out)
}

/// Encodes packed 2D ground frames (`[east_x, east_y, north_x, north_y]` in
/// little-endian `f32`, 16 bytes each), writing four NaNs for `None` or any
/// entry with a non-finite component.
#[must_use]
pub fn encode_ground_frames(frames: &[Option<[f32; 4]>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(frames.len() * 16);
    for frame in frames {
        let values = match frame {
            Some(v) if v.iter().all(|c| c.is_finite()) => *v,
            _ => [f32::NAN; 4],
        };
        for value in values {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    out
}

/// Decodes packed 2D ground frames (`[east_x, east_y, north_x, north_y]` in
/// little-endian `f32`, 16 bytes each), treating four NaNs as `None` and
/// rejecting partially non-finite entries.
pub fn decode_ground_frames(bytes: &[u8]) -> Result<Vec<Option<[f32; 4]>>, AbiError> {
    let (chunks, rem) = bytes.as_chunks::<16>();
    if !rem.is_empty() {
        return Err(AbiError::InvalidPayloadStride { stride: 16, actual: bytes.len() });
    }
    let mut out = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        let values = [read_f32(chunk, 0), read_f32(chunk, 4), read_f32(chunk, 8), read_f32(chunk, 12)];
        if values.iter().all(|c| c.is_finite()) {
            out.push(Some(values));
        } else if values.iter().all(|c| c.is_nan()) {
            out.push(None);
        } else {
            return Err(AbiError::InvalidValue("ground frame has partially non-finite components"));
        }
    }
    Ok(out)
}

// Internal fixed-offset little-endian read/write helpers

#[inline]
fn read_u32(buf: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([buf[offset], buf[offset + 1], buf[offset + 2], buf[offset + 3]])
}

#[inline]
fn read_u64(buf: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes([
        buf[offset],
        buf[offset + 1],
        buf[offset + 2],
        buf[offset + 3],
        buf[offset + 4],
        buf[offset + 5],
        buf[offset + 6],
        buf[offset + 7],
    ])
}

#[inline]
fn read_f32(buf: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([buf[offset], buf[offset + 1], buf[offset + 2], buf[offset + 3]])
}

#[inline]
fn read_f64(buf: &[u8], offset: usize) -> f64 {
    f64::from_le_bytes([
        buf[offset],
        buf[offset + 1],
        buf[offset + 2],
        buf[offset + 3],
        buf[offset + 4],
        buf[offset + 5],
        buf[offset + 6],
        buf[offset + 7],
    ])
}

#[inline]
fn write_u32(buf: &mut [u8], offset: usize, value: u32) {
    buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

#[inline]
fn write_u64(buf: &mut [u8], offset: usize, value: u64) {
    buf[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

#[inline]
fn write_f64(buf: &mut [u8], offset: usize, value: f64) {
    buf[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn write_fixed_cstr(buf: &mut [u8], offset: usize, cap: usize, text: &str) -> Result<(), AbiError> {
    let bytes = text.as_bytes();
    if bytes.len() >= cap || bytes.contains(&0) {
        return Err(AbiError::InvalidValue("fixed C string exceeds capacity or contains NUL"));
    }
    buf[offset..offset + cap].fill(0);
    buf[offset..offset + bytes.len()].copy_from_slice(bytes);
    Ok(())
}

fn read_fixed_cstr(buf: &[u8], offset: usize, cap: usize) -> Result<String, AbiError> {
    let slice = &buf[offset..offset + cap];
    // The header's strings end in a NUL within their field.
    let len = slice.iter().position(|&b| b == 0).ok_or(AbiError::InvalidValue("fixed C string without a NUL"))?;
    std::str::from_utf8(&slice[..len])
        .map(str::to_owned)
        .map_err(|_| AbiError::InvalidValue("invalid UTF-8 in fixed C string"))
}

/// `mln_render_backend` from `maplibre_native_c/base.h`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RenderBackendPod {
    Metal = 1,
    Vulkan = 2,
    OpenGl = 3,
    WebGpu = 4,
    D3d12 = 5,
}

impl RenderBackendPod {
    #[must_use]
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Metal),
            2 => Some(Self::Vulkan),
            3 => Some(Self::OpenGl),
            4 => Some(Self::WebGpu),
            5 => Some(Self::D3d12),
            _ => None,
        }
    }
}

// Raw GPU lending POD (`mln_plugin_lend_parameters`, 328 bytes)

/// `mln_plugin_lend_frame` (208 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LendFramePod {
    pub center_latitude: f64,
    pub center_longitude: f64,
    pub zoom: f64,
    pub bearing_deg: f64,
    pub pitch_deg: f64,
    pub projection_matrix: [[f64; 4]; 4],
    pub near_distance: f64,
    pub far_distance: f64,
    pub far_depth: f64,
    pub width: u32,
    pub height: u32,
    pub clip_depth_zero_to_one: bool,
    pub globe: bool,
}

impl LendFramePod {
    pub const BYTE_SIZE: usize = 208;

    fn write_into(&self, buf: &mut [u8]) {
        write_f64(buf, 0, self.center_latitude);
        write_f64(buf, 8, self.center_longitude);
        write_f64(buf, 16, self.zoom);
        write_f64(buf, 24, self.bearing_deg);
        write_f64(buf, 32, self.pitch_deg);
        for (col, column) in self.projection_matrix.iter().enumerate() {
            for (row, &cell) in column.iter().enumerate() {
                let idx = col * 4 + row;
                write_f64(buf, 40 + idx * 8, cell);
            }
        }
        write_f64(buf, 168, self.near_distance);
        write_f64(buf, 176, self.far_distance);
        write_f64(buf, 184, self.far_depth);
        write_u32(buf, 192, self.width);
        write_u32(buf, 196, self.height);
        buf[200] = u8::from(self.clip_depth_zero_to_one);
        buf[201] = u8::from(self.globe);
    }

    fn read_from(buf: &[u8]) -> Self {
        let mut projection_matrix = [[0.0f64; 4]; 4];
        for (col, column) in projection_matrix.iter_mut().enumerate() {
            for (row, cell) in column.iter_mut().enumerate() {
                let idx = col * 4 + row;
                *cell = read_f64(buf, 40 + idx * 8);
            }
        }
        Self {
            center_latitude: read_f64(buf, 0),
            center_longitude: read_f64(buf, 8),
            zoom: read_f64(buf, 16),
            bearing_deg: read_f64(buf, 24),
            pitch_deg: read_f64(buf, 32),
            projection_matrix,
            near_distance: read_f64(buf, 168),
            far_distance: read_f64(buf, 176),
            far_depth: read_f64(buf, 184),
            width: read_u32(buf, 192),
            height: read_u32(buf, 196),
            clip_depth_zero_to_one: buf[200] != 0,
            globe: buf[201] != 0,
        }
    }
}

/// `mln_plugin_vulkan_context` (56 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VulkanContextPod {
    pub instance: u64,
    pub physical_device: u64,
    pub device: u64,
    pub graphics_queue: u64,
    pub get_instance_proc_addr: u64,
    pub get_device_proc_addr: u64,
    pub graphics_queue_family_index: u32,
}

impl VulkanContextPod {
    pub const BYTE_SIZE: usize = 56;

    fn write_into(&self, buf: &mut [u8]) {
        write_u64(buf, 0, self.instance);
        write_u64(buf, 8, self.physical_device);
        write_u64(buf, 16, self.device);
        write_u64(buf, 24, self.graphics_queue);
        write_u64(buf, 32, self.get_instance_proc_addr);
        write_u64(buf, 40, self.get_device_proc_addr);
        write_u32(buf, 48, self.graphics_queue_family_index);
    }

    fn read_from(buf: &[u8]) -> Self {
        Self {
            instance: read_u64(buf, 0),
            physical_device: read_u64(buf, 8),
            device: read_u64(buf, 16),
            graphics_queue: read_u64(buf, 24),
            get_instance_proc_addr: read_u64(buf, 32),
            get_device_proc_addr: read_u64(buf, 40),
            graphics_queue_family_index: read_u32(buf, 48),
        }
    }
}

/// `mln_plugin_metal_encoder`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MetalEncoderPod {
    pub command_buffer: u64,
}

/// `mln_plugin_vulkan_encoder`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VulkanEncoderPod {
    pub context: VulkanContextPod,
    pub command_buffer: u64,
}

/// `mln_plugin_d3d12_encoder`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3d12EncoderPod {
    pub device: u64,
    pub command_list: u64,
}

/// `mln_plugin_open_gl_encoder`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpenGlEncoderPod {
    pub web_context: u32,
}

/// `mln_plugin_web_gpu_encoder`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WebGpuEncoderPod {
    pub device: u32,
    pub encoder: u32,
}

/// Tagged encoder union for `LendStagePod::BeforePasses`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LendEncoderPod {
    Metal(MetalEncoderPod),
    Vulkan(VulkanEncoderPod),
    OpenGl(OpenGlEncoderPod),
    WebGpu(WebGpuEncoderPod),
    D3d12(D3d12EncoderPod),
}

impl LendEncoderPod {
    #[must_use]
    pub const fn backend(self) -> RenderBackendPod {
        match self {
            Self::Metal(_) => RenderBackendPod::Metal,
            Self::Vulkan(_) => RenderBackendPod::Vulkan,
            Self::OpenGl(_) => RenderBackendPod::OpenGl,
            Self::WebGpu(_) => RenderBackendPod::WebGpu,
            Self::D3d12(_) => RenderBackendPod::D3d12,
        }
    }
}

/// `mln_plugin_metal_pass`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MetalPassPod {
    pub encoder: u64,
    pub command_buffer: u64,
    pub color_format: u64,
    pub depth_format: u64,
    pub stencil_format: u64,
    pub sample_count: u32,
}

/// `mln_plugin_vulkan_pass`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VulkanPassPod {
    pub context: VulkanContextPod,
    pub command_buffer: u64,
    pub render_pass: u64,
    pub subpass: u32,
    pub sample_count: u32,
    pub color_format: u32,
    pub depth_stencil_format: u32,
}

/// `mln_plugin_d3d12_pass`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3d12PassPod {
    pub device: u64,
    pub command_list: u64,
    pub render_target_view: u64,
    pub depth_stencil_view: u64,
    pub color_format: u32,
    pub depth_stencil_format: u32,
    pub sample_count: u32,
}

/// `mln_plugin_open_gl_pass`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpenGlPassPod {
    pub framebuffer: u32,
    pub web_context: u32,
    pub web_framebuffer: u32,
}

/// `mln_plugin_web_gpu_pass`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebGpuPassPod {
    pub device: u32,
    pub encoder: u32,
    pub sample_count: u32,
    pub color_format: String,
    pub depth_stencil_format: String,
}

/// Tagged render-pass union for `LendStagePod::Pass`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LendPassPod {
    Metal(MetalPassPod),
    Vulkan(VulkanPassPod),
    OpenGl(OpenGlPassPod),
    WebGpu(WebGpuPassPod),
    D3d12(D3d12PassPod),
}

impl LendPassPod {
    #[must_use]
    pub const fn backend(&self) -> RenderBackendPod {
        match self {
            Self::Metal(_) => RenderBackendPod::Metal,
            Self::Vulkan(_) => RenderBackendPod::Vulkan,
            Self::OpenGl(_) => RenderBackendPod::OpenGl,
            Self::WebGpu(_) => RenderBackendPod::WebGpu,
            Self::D3d12(_) => RenderBackendPod::D3d12,
        }
    }
}

/// Stage-specific payload inside `LendParametersPod`.
#[derive(Clone, Debug, PartialEq)]
pub enum LendStagePod {
    BeforePasses(LendEncoderPod),
    Pass { pass: LendPassPod, layer_depth: f64 },
}

/// `mln_plugin_lend_parameters` (328 bytes).
#[derive(Clone, Debug, PartialEq)]
pub struct LendParametersPod {
    pub after_gpu: u64,
    pub frame: LendFramePod,
    pub stage: LendStagePod,
}

impl From<mln_plugin::LendFrame> for LendFramePod {
    fn from(value: mln_plugin::LendFrame) -> Self {
        Self {
            center_latitude: value.center.latitude,
            center_longitude: value.center.longitude,
            zoom: value.zoom,
            bearing_deg: value.bearing_deg,
            pitch_deg: value.pitch_deg,
            projection_matrix: value.projection_matrix,
            near_distance: value.near_distance,
            far_distance: value.far_distance,
            far_depth: value.far_depth,
            width: value.width,
            height: value.height,
            clip_depth_zero_to_one: value.clip_depth_zero_to_one,
            globe: value.globe,
        }
    }
}
impl From<mln_plugin::VulkanContextDescriptor> for VulkanContextPod {
    fn from(value: mln_plugin::VulkanContextDescriptor) -> Self {
        Self {
            instance: value.instance.addr() as u64,
            physical_device: value.physical_device.addr() as u64,
            device: value.device.addr() as u64,
            graphics_queue: value.graphics_queue.addr() as u64,
            get_instance_proc_addr: value.get_instance_proc_addr.addr() as u64,
            get_device_proc_addr: value.get_device_proc_addr.addr() as u64,
            graphics_queue_family_index: value.graphics_queue_family_index,
        }
    }
}
impl From<mln_plugin::LendEncoder> for LendEncoderPod {
    fn from(value: mln_plugin::LendEncoder) -> Self {
        match value {
            mln_plugin::LendEncoder::Metal(v) => {
                Self::Metal(MetalEncoderPod { command_buffer: v.command_buffer.addr() as u64 })
            }
            mln_plugin::LendEncoder::Vulkan(v) => Self::Vulkan(VulkanEncoderPod {
                context: v.context.into(),
                command_buffer: v.command_buffer.addr() as u64,
            }),
            mln_plugin::LendEncoder::D3d12(v) => Self::D3d12(D3d12EncoderPod {
                device: v.device.addr() as u64,
                command_list: v.command_list.addr() as u64,
            }),
            mln_plugin::LendEncoder::OpenGl(v) => Self::OpenGl(OpenGlEncoderPod { web_context: v.web_context }),
            mln_plugin::LendEncoder::WebGpu(v) => {
                Self::WebGpu(WebGpuEncoderPod { device: v.device, encoder: v.encoder })
            }
        }
    }
}
impl From<mln_plugin::LendPass<'_>> for LendPassPod {
    fn from(value: mln_plugin::LendPass<'_>) -> Self {
        match value {
            mln_plugin::LendPass::Metal(v) => Self::Metal(MetalPassPod {
                encoder: v.encoder.addr() as u64,
                command_buffer: v.command_buffer.addr() as u64,
                color_format: v.color_format,
                depth_format: v.depth_format,
                stencil_format: v.stencil_format,
                sample_count: v.sample_count,
            }),
            mln_plugin::LendPass::Vulkan(v) => Self::Vulkan(VulkanPassPod {
                context: v.context.into(),
                command_buffer: v.command_buffer.addr() as u64,
                render_pass: v.render_pass,
                subpass: v.subpass,
                sample_count: v.sample_count,
                color_format: v.color_format,
                depth_stencil_format: v.depth_stencil_format,
            }),
            mln_plugin::LendPass::D3d12(v) => Self::D3d12(D3d12PassPod {
                device: v.device.addr() as u64,
                command_list: v.command_list.addr() as u64,
                render_target_view: v.render_target_view,
                depth_stencil_view: v.depth_stencil_view,
                color_format: v.color_format,
                depth_stencil_format: v.depth_stencil_format,
                sample_count: v.sample_count,
            }),
            mln_plugin::LendPass::OpenGl(v) => Self::OpenGl(OpenGlPassPod {
                framebuffer: v.framebuffer,
                web_context: v.web_context,
                web_framebuffer: v.web_framebuffer,
            }),
            mln_plugin::LendPass::WebGpu { device, encoder, color_format, depth_stencil_format, sample_count } => {
                Self::WebGpu(WebGpuPassPod {
                    device,
                    encoder,
                    sample_count,
                    color_format: color_format.into(),
                    depth_stencil_format: depth_stencil_format.into(),
                })
            }
        }
    }
}

impl From<mln_plugin::LendStage<'_>> for LendStagePod {
    fn from(value: mln_plugin::LendStage<'_>) -> Self {
        match value {
            mln_plugin::LendStage::BeforePasses { encoder, .. } => Self::BeforePasses(encoder.into()),
            mln_plugin::LendStage::Pass { pass, layer_depth, .. } => Self::Pass { pass: pass.into(), layer_depth },
        }
    }
}

impl LendParametersPod {
    pub const BYTE_SIZE: usize = 328;

    #[must_use]
    pub const fn at(&self) -> WireLendAt {
        match self.stage {
            LendStagePod::BeforePasses(_) => WireLendAt::BeforePasses,
            LendStagePod::Pass { .. } => WireLendAt::Pass,
        }
    }

    pub fn to_bytes(&self) -> Result<[u8; Self::BYTE_SIZE], AbiError> {
        let mut buf = [0u8; Self::BYTE_SIZE];
        write_u32(&mut buf, 0, Self::BYTE_SIZE as u32);
        write_u32(&mut buf, 4, self.at() as u32);
        write_u64(&mut buf, 8, self.after_gpu);
        self.frame.write_into(&mut buf[16..224]);
        match &self.stage {
            LendStagePod::BeforePasses(enc) => {
                write_u32(&mut buf, 224, enc.backend() as u32);
                let u = &mut buf[232..296];
                match *enc {
                    LendEncoderPod::Metal(m) => write_u64(u, 0, m.command_buffer),
                    LendEncoderPod::Vulkan(v) => {
                        v.context.write_into(&mut u[0..56]);
                        write_u64(u, 56, v.command_buffer);
                    }
                    LendEncoderPod::OpenGl(g) => write_u32(u, 0, g.web_context),
                    LendEncoderPod::WebGpu(w) => {
                        write_u32(u, 0, w.device);
                        write_u32(u, 4, w.encoder);
                    }
                    LendEncoderPod::D3d12(d) => {
                        write_u64(u, 0, d.device);
                        write_u64(u, 8, d.command_list);
                    }
                }
            }
            LendStagePod::Pass { pass, layer_depth } => {
                write_u32(&mut buf, 224, pass.backend() as u32);
                write_f64(&mut buf, 232, *layer_depth);
                let u = &mut buf[240..328];
                match pass {
                    LendPassPod::Metal(m) => {
                        write_u64(u, 0, m.encoder);
                        write_u64(u, 8, m.command_buffer);
                        write_u64(u, 16, m.color_format);
                        write_u64(u, 24, m.depth_format);
                        write_u64(u, 32, m.stencil_format);
                        write_u32(u, 40, m.sample_count);
                    }
                    LendPassPod::Vulkan(v) => {
                        v.context.write_into(&mut u[0..56]);
                        write_u64(u, 56, v.command_buffer);
                        write_u64(u, 64, v.render_pass);
                        write_u32(u, 72, v.subpass);
                        write_u32(u, 76, v.sample_count);
                        write_u32(u, 80, v.color_format);
                        write_u32(u, 84, v.depth_stencil_format);
                    }
                    LendPassPod::OpenGl(g) => {
                        write_u32(u, 0, g.framebuffer);
                        write_u32(u, 4, g.web_context);
                        write_u32(u, 8, g.web_framebuffer);
                    }
                    LendPassPod::WebGpu(w) => {
                        write_u32(u, 0, w.device);
                        write_u32(u, 4, w.encoder);
                        write_u32(u, 8, w.sample_count);
                        write_fixed_cstr(u, 16, 32, &w.color_format)?;
                        write_fixed_cstr(u, 48, 32, &w.depth_stencil_format)?;
                    }
                    LendPassPod::D3d12(d) => {
                        write_u64(u, 0, d.device);
                        write_u64(u, 8, d.command_list);
                        write_u64(u, 16, d.render_target_view);
                        write_u64(u, 24, d.depth_stencil_view);
                        write_u32(u, 32, d.color_format);
                        write_u32(u, 36, d.depth_stencil_format);
                        write_u32(u, 40, d.sample_count);
                    }
                }
            }
        }
        Ok(buf)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        if bytes.len() != Self::BYTE_SIZE {
            return Err(AbiError::InvalidPodLength { expected: Self::BYTE_SIZE, actual: bytes.len() });
        }
        let declared_size = read_u32(bytes, 0) as usize;
        if declared_size != bytes.len() {
            return Err(AbiError::InvalidPodLength { expected: declared_size, actual: bytes.len() });
        }
        let at = match read_u32(bytes, 4) {
            0 => WireLendAt::BeforePasses,
            1 => WireLendAt::Pass,
            _ => return Err(AbiError::InvalidValue("unknown lend_at")),
        };
        let after_gpu = read_u64(bytes, 8);
        let frame = &bytes[16..224];
        if frame[200] > 1 || frame[201] > 1 {
            return Err(AbiError::InvalidValue("invalid lend frame flag"));
        }
        let frame = LendFramePod::read_from(frame);
        let backend =
            RenderBackendPod::from_u32(read_u32(bytes, 224)).ok_or(AbiError::InvalidValue("unknown render_backend"))?;
        let stage = match at {
            WireLendAt::BeforePasses => {
                let u = &bytes[232..296];
                let enc = match backend {
                    RenderBackendPod::Metal => {
                        LendEncoderPod::Metal(MetalEncoderPod { command_buffer: read_u64(u, 0) })
                    }
                    RenderBackendPod::Vulkan => LendEncoderPod::Vulkan(VulkanEncoderPod {
                        context: VulkanContextPod::read_from(&u[0..56]),
                        command_buffer: read_u64(u, 56),
                    }),
                    RenderBackendPod::OpenGl => {
                        LendEncoderPod::OpenGl(OpenGlEncoderPod { web_context: read_u32(u, 0) })
                    }
                    RenderBackendPod::WebGpu => {
                        LendEncoderPod::WebGpu(WebGpuEncoderPod { device: read_u32(u, 0), encoder: read_u32(u, 4) })
                    }
                    RenderBackendPod::D3d12 => {
                        LendEncoderPod::D3d12(D3d12EncoderPod { device: read_u64(u, 0), command_list: read_u64(u, 8) })
                    }
                };
                LendStagePod::BeforePasses(enc)
            }
            WireLendAt::Pass => {
                let layer_depth = read_f64(bytes, 232);
                let u = &bytes[240..328];
                let pass = match backend {
                    RenderBackendPod::Metal => LendPassPod::Metal(MetalPassPod {
                        encoder: read_u64(u, 0),
                        command_buffer: read_u64(u, 8),
                        color_format: read_u64(u, 16),
                        depth_format: read_u64(u, 24),
                        stencil_format: read_u64(u, 32),
                        sample_count: read_u32(u, 40),
                    }),
                    RenderBackendPod::Vulkan => LendPassPod::Vulkan(VulkanPassPod {
                        context: VulkanContextPod::read_from(&u[0..56]),
                        command_buffer: read_u64(u, 56),
                        render_pass: read_u64(u, 64),
                        subpass: read_u32(u, 72),
                        sample_count: read_u32(u, 76),
                        color_format: read_u32(u, 80),
                        depth_stencil_format: read_u32(u, 84),
                    }),
                    RenderBackendPod::OpenGl => LendPassPod::OpenGl(OpenGlPassPod {
                        framebuffer: read_u32(u, 0),
                        web_context: read_u32(u, 4),
                        web_framebuffer: read_u32(u, 8),
                    }),
                    RenderBackendPod::WebGpu => LendPassPod::WebGpu(WebGpuPassPod {
                        device: read_u32(u, 0),
                        encoder: read_u32(u, 4),
                        sample_count: read_u32(u, 8),
                        color_format: read_fixed_cstr(u, 16, 32)?,
                        depth_stencil_format: read_fixed_cstr(u, 48, 32)?,
                    }),
                    RenderBackendPod::D3d12 => LendPassPod::D3d12(D3d12PassPod {
                        device: read_u64(u, 0),
                        command_list: read_u64(u, 8),
                        render_target_view: read_u64(u, 16),
                        depth_stencil_view: read_u64(u, 24),
                        color_format: read_u32(u, 32),
                        depth_stencil_format: read_u32(u, 36),
                        sample_count: read_u32(u, 40),
                    }),
                };
                LendStagePod::Pass { pass, layer_depth }
            }
        };
        Ok(Self { after_gpu, frame, stage })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fixed C string reads back what was written, and one that fills its
    /// field without a NUL, which the header doesn't allow, is an error.
    #[test]
    fn a_fixed_c_string_ends_in_a_nul_within_its_field() {
        let mut buf = [0u8; 32];
        write_fixed_cstr(&mut buf, 0, 32, "rgba8unorm").unwrap();
        assert_eq!(read_fixed_cstr(&buf, 0, 32).unwrap(), "rgba8unorm");
        assert!(write_fixed_cstr(&mut buf, 0, 32, &"a".repeat(32)).is_err());
        assert!(read_fixed_cstr(&[b'a'; 32], 0, 32).is_err());
    }
}
