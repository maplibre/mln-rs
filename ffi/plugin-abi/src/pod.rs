//! Flat, pointer-free POD types and safe little-endian binary codecs matching
//! the `#[repr(C)]` structs in `maplibre_plugin_abi.h` byte-for-byte.
//!
//! All encoders and decoders in this module are 100% safe Rust (no `unsafe`)
//! and match the C struct layouts identically across 32-bit (including
//! `wasm32-unknown-unknown`) and 64-bit targets.

use crate::AbiError;

// ---------------------------------------------------------------------------
// Primitive & slice POD helpers
// ---------------------------------------------------------------------------

#[must_use]
pub const fn encode_u32(value: u32) -> [u8; 4] {
    value.to_le_bytes()
}

pub fn decode_u32(bytes: &[u8]) -> Result<u32, AbiError> {
    let arr: [u8; 4] = bytes.try_into().map_err(|_| AbiError::invalid_pod_length(4, bytes.len()))?;
    Ok(u32::from_le_bytes(arr))
}

#[must_use]
pub const fn encode_u64(value: u64) -> [u8; 8] {
    value.to_le_bytes()
}

pub fn decode_u64(bytes: &[u8]) -> Result<u64, AbiError> {
    let arr: [u8; 8] = bytes.try_into().map_err(|_| AbiError::invalid_pod_length(8, bytes.len()))?;
    Ok(u64::from_le_bytes(arr))
}

#[must_use]
pub const fn encode_i64(value: i64) -> [u8; 8] {
    value.to_le_bytes()
}

pub fn decode_i64(bytes: &[u8]) -> Result<i64, AbiError> {
    let arr: [u8; 8] = bytes.try_into().map_err(|_| AbiError::invalid_pod_length(8, bytes.len()))?;
    Ok(i64::from_le_bytes(arr))
}

#[must_use]
pub const fn encode_f32(value: f32) -> [u8; 4] {
    value.to_le_bytes()
}

pub fn decode_f32(bytes: &[u8]) -> Result<f32, AbiError> {
    let arr: [u8; 4] = bytes.try_into().map_err(|_| AbiError::invalid_pod_length(4, bytes.len()))?;
    Ok(f32::from_le_bytes(arr))
}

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
        return Err(AbiError::invalid_payload_stride(16, bytes.len()));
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
        return Err(AbiError::invalid_payload_stride(4, bytes.len()));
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
        return Err(AbiError::invalid_payload_stride(2, bytes.len()));
    }
    let mut out = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        out.push(u16::from_le_bytes(*chunk));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Internal fixed-offset little-endian read/write helpers
// ---------------------------------------------------------------------------

#[inline]
fn read_bytes<const N: usize>(buf: &[u8], offset: usize) -> [u8; N] {
    buf.get(offset..offset + N).and_then(|s| s.try_into().ok()).unwrap_or([0u8; N])
}

#[inline]
fn write_bytes<const N: usize>(buf: &mut [u8], offset: usize, bytes: [u8; N]) {
    if let Some(dst) = buf.get_mut(offset..offset + N) {
        dst.copy_from_slice(&bytes);
    }
}

#[inline]
fn read_u32(buf: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(read_bytes(buf, offset))
}

#[inline]
fn read_u64(buf: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(read_bytes(buf, offset))
}

#[inline]
fn read_i64(buf: &[u8], offset: usize) -> i64 {
    i64::from_le_bytes(read_bytes(buf, offset))
}

#[inline]
fn read_f32(buf: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes(read_bytes(buf, offset))
}

#[inline]
fn read_f64(buf: &[u8], offset: usize) -> f64 {
    f64::from_le_bytes(read_bytes(buf, offset))
}

#[inline]
fn write_u32(buf: &mut [u8], offset: usize, value: u32) {
    write_bytes(buf, offset, value.to_le_bytes());
}

#[inline]
fn write_u64(buf: &mut [u8], offset: usize, value: u64) {
    write_bytes(buf, offset, value.to_le_bytes());
}

#[inline]
fn write_i64(buf: &mut [u8], offset: usize, value: i64) {
    write_bytes(buf, offset, value.to_le_bytes());
}

#[inline]
fn write_f32(buf: &mut [u8], offset: usize, value: f32) {
    write_bytes(buf, offset, value.to_le_bytes());
}

#[inline]
fn write_f64(buf: &mut [u8], offset: usize, value: f64) {
    write_bytes(buf, offset, value.to_le_bytes());
}

#[inline(never)]
fn write_u32s(buf: &mut [u8], offset: usize, values: &[u32]) {
    for (i, &v) in values.iter().enumerate() {
        write_u32(buf, offset + i * 4, v);
    }
}

#[inline(never)]
fn write_u64s(buf: &mut [u8], offset: usize, values: &[u64]) {
    for (i, &v) in values.iter().enumerate() {
        write_u64(buf, offset + i * 8, v);
    }
}

#[inline(never)]
fn write_f64s(buf: &mut [u8], offset: usize, values: &[f64]) {
    for (i, &v) in values.iter().enumerate() {
        write_f64(buf, offset + i * 8, v);
    }
}

#[inline(never)]
fn write_fixed_cstr(buf: &mut [u8], offset: usize, cap: usize, text: &str) -> Result<(), AbiError> {
    let bytes = text.as_bytes();
    if bytes.len() >= cap || bytes.contains(&0) {
        return Err(crate::invalid_value("fixed C string exceeds capacity or contains NUL"));
    }
    if let Some(dst) = buf.get_mut(offset..offset + cap) {
        dst.fill(0);
        dst[..bytes.len()].copy_from_slice(bytes);
    }
    Ok(())
}

#[inline(never)]
fn read_fixed_cstr(buf: &[u8], offset: usize, cap: usize) -> Result<String, AbiError> {
    let slice = buf.get(offset..offset + cap).unwrap_or(&[]);
    let len = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    std::str::from_utf8(&slice[..len])
        .map(str::to_owned)
        .map_err(|_| crate::invalid_value("invalid UTF-8 in fixed C string"))
}

// ---------------------------------------------------------------------------
// Scalar enums matching `maplibre_plugin_abi.h`
// ---------------------------------------------------------------------------

pub const RENDER_PASS_NONE: u32 = 0;
pub const RENDER_PASS_OPAQUE: u32 = 1 << 0;
pub const RENDER_PASS_TRANSLUCENT: u32 = 1 << 1;

/// `mln_plugin_projection_variant`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ProjectionVariantPod {
    #[default]
    Mercator = 0,
    Globe = 1,
    MercatorStanding = 2,
    GlobeStanding = 3,
}

impl ProjectionVariantPod {
    #[must_use]
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::Mercator),
            1 => Some(Self::Globe),
            2 => Some(Self::MercatorStanding),
            3 => Some(Self::GlobeStanding),
            _ => None,
        }
    }
}

/// `mln_plugin_alignment`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AlignmentPod {
    #[default]
    Map = 0,
    Viewport = 1,
}

impl AlignmentPod {
    #[must_use]
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::Map),
            1 => Some(Self::Viewport),
            _ => None,
        }
    }
}

/// `mln_plugin_overlap_mode`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OverlapModePod {
    #[default]
    Never = 0,
    Always = 1,
    Cooperative = 2,
}

impl OverlapModePod {
    #[must_use]
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::Never),
            1 => Some(Self::Always),
            2 => Some(Self::Cooperative),
            _ => None,
        }
    }
}

/// `mln_plugin_lend_at`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LendAtPod {
    BeforePasses = 1,
    Pass = 2,
}

impl LendAtPod {
    #[must_use]
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::BeforePasses),
            2 => Some(Self::Pass),
            _ => None,
        }
    }

    #[must_use]
    pub const fn to_bytes(self) -> [u8; 4] {
        encode_u32(self as u32)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        let raw = decode_u32(bytes)?;
        Self::from_u32(raw).ok_or_else(|| crate::invalid_value("unknown mln_plugin_lend_at value"))
    }
}

/// `mln_plugin_gpu_end`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GpuEndPod {
    Completed = 1,
    ContextLost = 2,
}

impl GpuEndPod {
    #[must_use]
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Completed),
            2 => Some(Self::ContextLost),
            _ => None,
        }
    }

    #[must_use]
    pub const fn to_bytes(self) -> [u8; 4] {
        encode_u32(self as u32)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        let raw = decode_u32(bytes)?;
        Self::from_u32(raw).ok_or_else(|| crate::invalid_value("unknown mln_plugin_gpu_end value"))
    }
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

// ---------------------------------------------------------------------------
// Evaluation result POD (`mln_plugin_evaluation_result`, 80 bytes)
// ---------------------------------------------------------------------------

/// `mln_plugin_placement_params` (32 bytes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacementParamsPod {
    pub overlap: OverlapModePod,
    pub translate_x: f32,
    pub translate_y: f32,
    pub translate_anchor: AlignmentPod,
    pub box_scale: f32,
    pub ignore_placement: bool,
    pub pitch_with_map: bool,
    pub rotate_with_map: bool,
}

impl Default for PlacementParamsPod {
    fn default() -> Self {
        Self {
            overlap: OverlapModePod::Never,
            translate_x: 0.0,
            translate_y: 0.0,
            translate_anchor: AlignmentPod::Map,
            box_scale: 1.0,
            ignore_placement: false,
            pitch_with_map: false,
            rotate_with_map: false,
        }
    }
}

impl PlacementParamsPod {
    pub const BYTE_SIZE: usize = 32;

    #[must_use]
    pub fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        let mut buf = [0u8; Self::BYTE_SIZE];
        write_u32(&mut buf, 0, Self::BYTE_SIZE as u32);
        write_u32(&mut buf, 4, self.overlap as u32);
        write_f32(&mut buf, 8, self.translate_x);
        write_f32(&mut buf, 12, self.translate_y);
        write_u32(&mut buf, 16, self.translate_anchor as u32);
        write_f32(&mut buf, 20, self.box_scale);
        buf[24] = u8::from(self.ignore_placement);
        buf[25] = u8::from(self.pitch_with_map);
        buf[26] = u8::from(self.rotate_with_map);
        buf
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        if bytes.len() < Self::BYTE_SIZE {
            return Err(AbiError::invalid_pod_length(Self::BYTE_SIZE, bytes.len()));
        }
        let overlap =
            OverlapModePod::from_u32(read_u32(bytes, 4)).ok_or_else(|| crate::invalid_value("unknown overlap mode"))?;
        let translate_anchor = AlignmentPod::from_u32(read_u32(bytes, 16))
            .ok_or_else(|| crate::invalid_value("unknown translate anchor"))?;
        let raw_scale = read_f32(bytes, 20);
        let box_scale = if raw_scale == 0.0 { 1.0 } else { raw_scale };
        Ok(Self {
            overlap,
            translate_x: read_f32(bytes, 8),
            translate_y: read_f32(bytes, 12),
            translate_anchor,
            box_scale,
            ignore_placement: bytes[24] != 0,
            pitch_with_map: bytes[25] != 0,
            rotate_with_map: bytes[26] != 0,
        })
    }
}

/// `mln_plugin_evaluation_result` (80 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EvaluationResultPod {
    pub passes: u32,
    pub solid_color: Option<[f32; 4]>,
    pub drapes_by_bearing: bool,
    pub drapes_by_zoom: bool,
    pub needs_repaint: bool,
    pub repaint_after_ns: Option<u64>,
    pub reads_collision_shapes: bool,
    pub reads_backdrop: bool,
    pub blends: bool,
    pub placement: Option<PlacementParamsPod>,
}

impl EvaluationResultPod {
    pub const BYTE_SIZE: usize = 80;

    #[must_use]
    pub fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        let mut buf = [0u8; Self::BYTE_SIZE];
        write_u32(&mut buf, 0, Self::BYTE_SIZE as u32);
        write_u32(&mut buf, 4, self.passes);
        write_u64(&mut buf, 8, self.repaint_after_ns.unwrap_or(0));
        if let Some([r, g, b, a]) = self.solid_color {
            write_f32(&mut buf, 16, r);
            write_f32(&mut buf, 20, g);
            write_f32(&mut buf, 24, b);
            write_f32(&mut buf, 28, a);
            buf[32] = 1;
        }
        buf[33] = u8::from(self.drapes_by_bearing);
        buf[34] = u8::from(self.drapes_by_zoom);
        buf[35] = u8::from(self.needs_repaint);
        buf[36] = u8::from(self.repaint_after_ns.is_some());
        buf[37] = u8::from(self.reads_collision_shapes);
        buf[38] = u8::from(self.reads_backdrop);
        buf[39] = u8::from(self.blends);
        if let Some(placement) = self.placement {
            buf[40] = 1;
            buf[48..80].copy_from_slice(&placement.to_bytes());
        }
        buf
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        if bytes.len() < Self::BYTE_SIZE {
            return Err(AbiError::invalid_pod_length(Self::BYTE_SIZE, bytes.len()));
        }
        let declared_size = read_u32(bytes, 0) as usize;
        if declared_size != 0 && declared_size > bytes.len() {
            return Err(AbiError::invalid_pod_length(declared_size, bytes.len()));
        }
        let solid_color = if bytes[32] != 0 {
            Some([read_f32(bytes, 16), read_f32(bytes, 20), read_f32(bytes, 24), read_f32(bytes, 28)])
        } else {
            None
        };
        let repaint_after_ns = if bytes[36] != 0 { Some(read_u64(bytes, 8)) } else { None };
        let placement = if bytes[40] != 0 { Some(PlacementParamsPod::from_bytes(&bytes[48..80])?) } else { None };
        Ok(Self {
            passes: read_u32(bytes, 4),
            solid_color,
            drapes_by_bearing: bytes[33] != 0,
            drapes_by_zoom: bytes[34] != 0,
            needs_repaint: bytes[35] != 0,
            repaint_after_ns,
            reads_collision_shapes: bytes[37] != 0,
            reads_backdrop: bytes[38] != 0,
            blends: bytes[39] != 0,
            placement,
        })
    }
}

// ---------------------------------------------------------------------------
// Raw GPU lending POD (`mln_plugin_lend_parameters`, 328 bytes)
// ---------------------------------------------------------------------------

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

    #[inline(never)]
    fn write_into(&self, buf: &mut [u8], base: usize) {
        write_f64s(
            buf,
            base,
            &[self.center_latitude, self.center_longitude, self.zoom, self.bearing_deg, self.pitch_deg],
        );
        for (col, column) in self.projection_matrix.iter().enumerate() {
            write_f64s(buf, base + 40 + col * 32, column);
        }
        write_f64s(buf, base + 168, &[self.near_distance, self.far_distance, self.far_depth]);
        write_u32s(buf, base + 192, &[self.width, self.height]);
        if let Some(flags) = buf.get_mut(base + 200..base + 202) {
            flags[0] = u8::from(self.clip_depth_zero_to_one);
            flags[1] = u8::from(self.globe);
        }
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

    #[inline(never)]
    fn write_into(&self, buf: &mut [u8], base: usize) {
        write_u64s(
            buf,
            base,
            &[
                self.instance,
                self.physical_device,
                self.device,
                self.graphics_queue,
                self.get_instance_proc_addr,
                self.get_device_proc_addr,
            ],
        );
        write_u32(buf, base + 48, self.graphics_queue_family_index);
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

impl LendParametersPod {
    pub const BYTE_SIZE: usize = 328;

    #[must_use]
    pub const fn at(&self) -> LendAtPod {
        match self.stage {
            LendStagePod::BeforePasses(_) => LendAtPod::BeforePasses,
            LendStagePod::Pass { .. } => LendAtPod::Pass,
        }
    }

    /// Encodes OpenGL / WebGL2 lend parameters directly without pulling other
    /// backends' POD layouts into single-backend builds.
    #[must_use]
    pub fn to_opengl_bytes(
        after_gpu: u64,
        frame: &LendFramePod,
        pass: Option<(f64, OpenGlPassPod)>,
        encoder_web_context: u32,
    ) -> [u8; Self::BYTE_SIZE] {
        let mut buf = [0u8; Self::BYTE_SIZE];
        let at = if pass.is_some() { LendAtPod::Pass } else { LendAtPod::BeforePasses };
        write_u32s(&mut buf, 0, &[Self::BYTE_SIZE as u32, at as u32]);
        write_u64(&mut buf, 8, after_gpu);
        frame.write_into(&mut buf, 16);
        write_u32(&mut buf, 224, RenderBackendPod::OpenGl as u32);
        match pass {
            None => write_u32(&mut buf, 232, encoder_web_context),
            Some((layer_depth, g)) => {
                write_f64(&mut buf, 232, layer_depth);
                write_u32s(&mut buf, 240, &[g.framebuffer, g.web_context, g.web_framebuffer]);
            }
        }
        buf
    }

    #[cfg_attr(target_family = "wasm", inline)]
    pub fn to_bytes(&self) -> Result<[u8; Self::BYTE_SIZE], AbiError> {
        let mut buf = [0u8; Self::BYTE_SIZE];
        write_u32s(&mut buf, 0, &[Self::BYTE_SIZE as u32, self.at() as u32]);
        write_u64(&mut buf, 8, self.after_gpu);
        self.frame.write_into(&mut buf, 16);
        match &self.stage {
            LendStagePod::BeforePasses(enc) => {
                write_u32(&mut buf, 224, enc.backend() as u32);
                match *enc {
                    LendEncoderPod::Metal(m) => write_u64(&mut buf, 232, m.command_buffer),
                    LendEncoderPod::Vulkan(v) => {
                        v.context.write_into(&mut buf, 232);
                        write_u64(&mut buf, 288, v.command_buffer);
                    }
                    LendEncoderPod::OpenGl(g) => write_u32(&mut buf, 232, g.web_context),
                    LendEncoderPod::WebGpu(w) => write_u32s(&mut buf, 232, &[w.device, w.encoder]),
                    LendEncoderPod::D3d12(d) => write_u64s(&mut buf, 232, &[d.device, d.command_list]),
                }
            }
            LendStagePod::Pass { pass, layer_depth } => {
                write_u32(&mut buf, 224, pass.backend() as u32);
                write_f64(&mut buf, 232, *layer_depth);
                match pass {
                    LendPassPod::Metal(m) => {
                        write_u64s(
                            &mut buf,
                            240,
                            &[m.encoder, m.command_buffer, m.color_format, m.depth_format, m.stencil_format],
                        );
                        write_u32(&mut buf, 280, m.sample_count);
                    }
                    LendPassPod::Vulkan(v) => {
                        v.context.write_into(&mut buf, 240);
                        write_u64s(&mut buf, 296, &[v.command_buffer, v.render_pass]);
                        write_u32s(&mut buf, 312, &[v.subpass, v.sample_count, v.color_format, v.depth_stencil_format]);
                    }
                    LendPassPod::OpenGl(g) => {
                        write_u32s(&mut buf, 240, &[g.framebuffer, g.web_context, g.web_framebuffer]);
                    }
                    LendPassPod::WebGpu(w) => {
                        write_u32s(&mut buf, 240, &[w.device, w.encoder, w.sample_count]);
                        write_fixed_cstr(&mut buf, 256, 32, &w.color_format)?;
                        write_fixed_cstr(&mut buf, 288, 32, &w.depth_stencil_format)?;
                    }
                    LendPassPod::D3d12(d) => {
                        write_u64s(
                            &mut buf,
                            240,
                            &[d.device, d.command_list, d.render_target_view, d.depth_stencil_view],
                        );
                        write_u32s(&mut buf, 272, &[d.color_format, d.depth_stencil_format]);
                    }
                }
            }
        }
        Ok(buf)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        if bytes.len() < Self::BYTE_SIZE {
            return Err(AbiError::invalid_pod_length(Self::BYTE_SIZE, bytes.len()));
        }
        let declared_size = read_u32(bytes, 0) as usize;
        if declared_size != 0 && declared_size > bytes.len() {
            return Err(AbiError::invalid_pod_length(declared_size, bytes.len()));
        }
        let at = LendAtPod::from_u32(read_u32(bytes, 4)).ok_or_else(|| crate::invalid_value("unknown lend_at"))?;
        let after_gpu = read_u64(bytes, 8);
        let frame = LendFramePod::read_from(&bytes[16..224]);
        let backend = RenderBackendPod::from_u32(read_u32(bytes, 224))
            .ok_or_else(|| crate::invalid_value("unknown render_backend"))?;
        let stage = match at {
            LendAtPod::BeforePasses => {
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
            LendAtPod::Pass => {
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
                    }),
                };
                LendStagePod::Pass { pass, layer_depth }
            }
        };
        Ok(Self { after_gpu, frame, stage })
    }
}

// ---------------------------------------------------------------------------
// Flat POD request structs for C-authorable guest callbacks
// ---------------------------------------------------------------------------

/// `mln_plugin_layer_create_instance_req` (8 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerCreateInstanceReqPod {
    pub evaluated: u64,
}

impl LayerCreateInstanceReqPod {
    pub const BYTE_SIZE: usize = 8;

    #[must_use]
    pub const fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        encode_u64(self.evaluated)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        Ok(Self { evaluated: decode_u64(bytes)? })
    }
}

/// `mln_plugin_layer_evaluate_req` (32 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerEvaluateReqPod {
    pub evaluate_cx: u64,
    pub evaluated: u64,
    pub time_point_ns: Option<i64>,
}

impl LayerEvaluateReqPod {
    pub const BYTE_SIZE: usize = 32;

    #[must_use]
    pub fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        let mut buf = [0u8; Self::BYTE_SIZE];
        write_u64(&mut buf, 0, self.evaluate_cx);
        write_u64(&mut buf, 8, self.evaluated);
        write_i64(&mut buf, 16, self.time_point_ns.unwrap_or(0));
        buf[24] = u8::from(self.time_point_ns.is_some());
        buf
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        if bytes.len() < Self::BYTE_SIZE {
            return Err(AbiError::invalid_pod_length(Self::BYTE_SIZE, bytes.len()));
        }
        Ok(Self {
            evaluate_cx: read_u64(bytes, 0),
            evaluated: read_u64(bytes, 8),
            time_point_ns: if bytes[24] != 0 { Some(read_i64(bytes, 16)) } else { None },
        })
    }
}

/// `mln_plugin_layer_update_req` (16 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerUpdateReqPod {
    pub update_cx: u64,
    pub evaluated: u64,
}

impl LayerUpdateReqPod {
    pub const BYTE_SIZE: usize = 16;

    #[must_use]
    pub fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        let mut buf = [0u8; Self::BYTE_SIZE];
        write_u64(&mut buf, 0, self.update_cx);
        write_u64(&mut buf, 8, self.evaluated);
        buf
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        if bytes.len() < Self::BYTE_SIZE {
            return Err(AbiError::invalid_pod_length(Self::BYTE_SIZE, bytes.len()));
        }
        Ok(Self { update_cx: read_u64(bytes, 0), evaluated: read_u64(bytes, 8) })
    }
}

/// `mln_plugin_layer_create_tile_resources_req` (56 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerCreateTileResourcesReqPod {
    pub tile_cx: u64,
    pub evaluated: u64,
    pub frame: u64,
    pub tile: u64,
    pub resources: u64,
    pub previous_tile_resources: u64,
    pub projection_variant: ProjectionVariantPod,
}

impl LayerCreateTileResourcesReqPod {
    pub const BYTE_SIZE: usize = 56;

    #[must_use]
    pub fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        let mut buf = [0u8; Self::BYTE_SIZE];
        write_u64s(
            &mut buf,
            0,
            &[self.tile_cx, self.evaluated, self.frame, self.tile, self.resources, self.previous_tile_resources],
        );
        write_u32(&mut buf, 48, self.projection_variant as u32);
        buf
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        if bytes.len() < Self::BYTE_SIZE {
            return Err(AbiError::invalid_pod_length(Self::BYTE_SIZE, bytes.len()));
        }
        let projection_variant = ProjectionVariantPod::from_u32(read_u32(bytes, 48))
            .ok_or_else(|| crate::invalid_value("unknown projection_variant"))?;
        Ok(Self {
            tile_cx: read_u64(bytes, 0),
            evaluated: read_u64(bytes, 8),
            frame: read_u64(bytes, 16),
            tile: read_u64(bytes, 24),
            resources: read_u64(bytes, 32),
            previous_tile_resources: read_u64(bytes, 40),
            projection_variant,
        })
    }
}

/// `mln_plugin_layer_prepare_req` (40 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerPrepareReqPod {
    pub prepare_cx: u64,
    pub evaluated: u64,
    pub frame: u64,
    pub draws: u64,
    pub projection_variant: ProjectionVariantPod,
}

impl LayerPrepareReqPod {
    pub const BYTE_SIZE: usize = 40;

    #[must_use]
    pub fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        let mut buf = [0u8; Self::BYTE_SIZE];
        write_u64s(&mut buf, 0, &[self.prepare_cx, self.evaluated, self.frame, self.draws]);
        write_u32(&mut buf, 32, self.projection_variant as u32);
        buf
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        if bytes.len() < Self::BYTE_SIZE {
            return Err(AbiError::invalid_pod_length(Self::BYTE_SIZE, bytes.len()));
        }
        let projection_variant = ProjectionVariantPod::from_u32(read_u32(bytes, 32))
            .ok_or_else(|| crate::invalid_value("unknown projection_variant"))?;
        Ok(Self {
            prepare_cx: read_u64(bytes, 0),
            evaluated: read_u64(bytes, 8),
            frame: read_u64(bytes, 16),
            draws: read_u64(bytes, 24),
            projection_variant,
        })
    }
}

/// `mln_plugin_layer_build_tile_geometry_req` (16 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerBuildTileGeometryReqPod {
    pub build_cx: u64,
    pub geometry_builder: u64,
}

impl LayerBuildTileGeometryReqPod {
    pub const BYTE_SIZE: usize = 16;

    #[must_use]
    pub fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        let mut buf = [0u8; Self::BYTE_SIZE];
        write_u64(&mut buf, 0, self.build_cx);
        write_u64(&mut buf, 8, self.geometry_builder);
        buf
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        if bytes.len() < Self::BYTE_SIZE {
            return Err(AbiError::invalid_pod_length(Self::BYTE_SIZE, bytes.len()));
        }
        Ok(Self { build_cx: read_u64(bytes, 0), geometry_builder: read_u64(bytes, 8) })
    }
}

/// `mln_plugin_layer_query_radius_req` (16 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerQueryRadiusReqPod {
    pub geometry: u64,
    pub evaluated: u64,
}

impl LayerQueryRadiusReqPod {
    pub const BYTE_SIZE: usize = 16;

    #[must_use]
    pub fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        let mut buf = [0u8; Self::BYTE_SIZE];
        write_u64(&mut buf, 0, self.geometry);
        write_u64(&mut buf, 8, self.evaluated);
        buf
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        if bytes.len() < Self::BYTE_SIZE {
            return Err(AbiError::invalid_pod_length(Self::BYTE_SIZE, bytes.len()));
        }
        Ok(Self { geometry: read_u64(bytes, 0), evaluated: read_u64(bytes, 8) })
    }
}

/// `mln_plugin_layer_hit_req` (8 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerHitReqPod {
    pub hit_cx: u64,
}

impl LayerHitReqPod {
    pub const BYTE_SIZE: usize = 8;

    #[must_use]
    pub const fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        encode_u64(self.hit_cx)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        Ok(Self { hit_cx: decode_u64(bytes)? })
    }
}

/// `mln_plugin_layer_hit_frame_req` (8 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerHitFrameReqPod {
    pub frame_query_cx: u64,
}

impl LayerHitFrameReqPod {
    pub const BYTE_SIZE: usize = 8;

    #[must_use]
    pub const fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        encode_u64(self.frame_query_cx)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        Ok(Self { frame_query_cx: decode_u64(bytes)? })
    }
}

/// `mln_plugin_member_parse_req` (8 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemberParseReqPod {
    pub compile_cx: u64,
}

impl MemberParseReqPod {
    pub const BYTE_SIZE: usize = 8;

    #[must_use]
    pub const fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        encode_u64(self.compile_cx)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        Ok(Self { compile_cx: decode_u64(bytes)? })
    }
}

/// `mln_plugin_router_route_req` (16 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouterRouteReqPod {
    pub style_view: u64,
    pub routes: u64,
}

impl RouterRouteReqPod {
    pub const BYTE_SIZE: usize = 16;

    #[must_use]
    pub fn to_bytes(self) -> [u8; Self::BYTE_SIZE] {
        let mut buf = [0u8; Self::BYTE_SIZE];
        write_u64(&mut buf, 0, self.style_view);
        write_u64(&mut buf, 8, self.routes);
        buf
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AbiError> {
        if bytes.len() < Self::BYTE_SIZE {
            return Err(AbiError::invalid_pod_length(Self::BYTE_SIZE, bytes.len()));
        }
        Ok(Self { style_view: read_u64(bytes, 0), routes: read_u64(bytes, 8) })
    }
}
