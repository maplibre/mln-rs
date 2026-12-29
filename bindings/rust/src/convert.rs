//! Conversions between `mln_plugin` SDK types and `mln_rpc::plugin` POD/Wire
//! protocol types.

use mln_plugin::{
    Alignment, AttributeDesc, AttributeFormat, BlockDesc, BlockMember, BlockMemberType, BufferDesc, BufferKind,
    CollisionItem, CollisionShape, CollisionShapeKind, ColorMode, CrsBounds, CrsPoint, CullFaceMode, CullFaceSide,
    CullFaceWinding, D3d12Encoder, D3d12Pass, DistanceMetric, DrawMode, Error, ExprCapabilities, ExprParams, ExprType,
    FeatureId, FeatureType, FrameInfo, GlslEsAttributePrecision, GlslEsMemberPrecision, GlslEsSource, GlslPrecision,
    GpuEnd, GroundFrame, ImageAlpha, LatLng, LayerDesc, LayerInput, LendAt, LendEncoder, LendFrame, LendPass,
    LendStage, LightAnchor, LightInfo, MapMode, MemberPlace, MetalEncoder, MetalPass, MslSource, OpenGlEncoder,
    OpenGlPass, PlacementItemState, ProgramDesc, ProjectedPoint, ProjectionDesc, ProjectionUniforms, ProjectionVariant,
    PropertyDefault, PropertyDesc, PropertyScope, RenderBackend, ResourceUse, SamplerState, ShaderStages,
    ShadowFrameReceiver, ShadowParams, ShadowTileReceiver, SharedTargetInfo, Status, StyleImageInfo, TerrainMode,
    TextureChannelType, TextureDesc, TextureFilter, TextureFormat, TextureRead, TextureWrap, TileMatrix, TileMatrixSet,
    TileOrder, TileTransform, Variants, ViewInfo, VulkanContextDescriptor, VulkanEncoder, VulkanPass, WebGpuEncoder,
    WgslSource,
};
use mln_rpc::plugin::pod::{
    LendEncoderPod, LendFramePod, LendParametersPod, LendPassPod, LendStagePod, RenderBackendPod, VulkanContextPod,
};
use mln_rpc::plugin::wire::{
    WireAlignment, WireAttributeFormat, WireCollisionItem, WireCollisionShape, WireCollisionShapeKind, WireColorMode,
    WireCullFaceMode, WireCullFaceSide, WireCullFaceWinding, WireDrawMode, WireFeatureId, WireFeatureType,
    WireFrameInfo, WireGpuEnd, WireGroundFrame, WireImageAlpha, WireLendAt, WireLightAnchor, WireLightInfo,
    WireMapMode, WirePlacementItemState, WireProjectedPoint, WireProjectionVariant, WireSamplerState, WireShadowFrame,
    WireShadowTileReceiver, WireSharedTargetInfo, WireStyleImageInfo, WireTextureChannelType, WireTextureFilter,
    WireTextureFormat, WireTextureWrap, WireTileMatrix, WireTileTransform, WireViewInfo,
};
use mln_rpc::plugin::{descriptor as desc, raw};

// Status & Error conversions

#[must_use]
pub(crate) const fn status_from_raw(code: raw::Status) -> Status {
    match code {
        raw::STATUS_INVALID_ARGUMENT => Status::InvalidArgument,
        raw::STATUS_INVALID_STATE => Status::InvalidState,
        raw::STATUS_WRONG_THREAD => Status::WrongThread,
        raw::STATUS_UNSUPPORTED => Status::Unsupported,
        raw::STATUS_NATIVE_ERROR => Status::NativeError,
        raw::STATUS_CANCELLED => Status::Cancelled,
        raw::STATUS_BUSY => Status::Busy,
        raw::STATUS_TARGET_LOST => Status::TargetLost,
        raw::STATUS_NOT_FOUND => Status::NotFound,
        raw::STATUS_ALREADY_EXISTS => Status::AlreadyExists,
        other => Status::Other(other),
    }
}

#[must_use]
pub(crate) const fn status_to_raw(status: Status) -> raw::Status {
    match status {
        Status::InvalidArgument => raw::STATUS_INVALID_ARGUMENT,
        Status::InvalidState => raw::STATUS_INVALID_STATE,
        Status::WrongThread => raw::STATUS_WRONG_THREAD,
        Status::Unsupported => raw::STATUS_UNSUPPORTED,
        Status::NativeError => raw::STATUS_NATIVE_ERROR,
        Status::Cancelled => raw::STATUS_CANCELLED,
        Status::Busy => raw::STATUS_BUSY,
        Status::TargetLost => raw::STATUS_TARGET_LOST,
        Status::NotFound => raw::STATUS_NOT_FOUND,
        Status::AlreadyExists => raw::STATUS_ALREADY_EXISTS,
        Status::Other(code) => code,
    }
}

#[expect(clippy::needless_pass_by_value, reason = "used directly as map_err(abi_err) function item")]
pub(crate) fn abi_err(err: mln_rpc::AbiError) -> Error {
    Error::native(err.to_string())
}

// Shared scalar & geometry wire conversions

#[must_use]
pub(crate) const fn collision_shape_from_wire(s: WireCollisionShape) -> CollisionShape {
    let kind = match s.kind {
        WireCollisionShapeKind::Box { min, max } => CollisionShapeKind::Box { min, max },
        WireCollisionShapeKind::Circle { center, radius } => CollisionShapeKind::Circle { center, radius },
    };
    CollisionShape { kind, placed: s.placed }
}

#[must_use]
pub(crate) const fn map_mode_from_wire(m: WireMapMode) -> MapMode {
    match m {
        WireMapMode::Continuous => MapMode::Continuous,
        WireMapMode::Static => MapMode::Static,
        WireMapMode::Tile => MapMode::Tile,
    }
}

#[must_use]
pub(crate) const fn projection_variant_to_wire(v: ProjectionVariant) -> WireProjectionVariant {
    match v {
        ProjectionVariant::Mercator => WireProjectionVariant::Mercator,
        ProjectionVariant::Globe => WireProjectionVariant::Globe,
        ProjectionVariant::MercatorStanding => WireProjectionVariant::MercatorStanding,
        ProjectionVariant::GlobeStanding => WireProjectionVariant::GlobeStanding,
    }
}

#[must_use]
pub(crate) const fn projection_variant_from_wire(v: WireProjectionVariant) -> ProjectionVariant {
    match v {
        WireProjectionVariant::Mercator => ProjectionVariant::Mercator,
        WireProjectionVariant::Globe => ProjectionVariant::Globe,
        WireProjectionVariant::MercatorStanding => ProjectionVariant::MercatorStanding,
        WireProjectionVariant::GlobeStanding => ProjectionVariant::GlobeStanding,
    }
}

#[must_use]
pub(crate) const fn alignment_to_wire(a: Alignment) -> WireAlignment {
    match a {
        Alignment::Map => WireAlignment::Map,
        Alignment::Viewport => WireAlignment::Viewport,
    }
}

#[must_use]
pub(crate) const fn feature_type_from_wire(ft: WireFeatureType) -> FeatureType {
    match ft {
        WireFeatureType::Unknown => FeatureType::Unknown,
        WireFeatureType::Point => FeatureType::Point,
        WireFeatureType::LineString => FeatureType::LineString,
        WireFeatureType::Polygon => FeatureType::Polygon,
    }
}

#[must_use]
pub(crate) const fn feature_type_to_wire(ft: FeatureType) -> WireFeatureType {
    match ft {
        FeatureType::Unknown => WireFeatureType::Unknown,
        FeatureType::Point => WireFeatureType::Point,
        FeatureType::LineString => WireFeatureType::LineString,
        FeatureType::Polygon => WireFeatureType::Polygon,
    }
}

#[must_use]
pub(crate) fn feature_id_from_wire(id: WireFeatureId) -> FeatureId {
    match id {
        WireFeatureId::U64(v) => FeatureId::U64(v),
        WireFeatureId::I64(v) => FeatureId::I64(v),
        WireFeatureId::String(s) => FeatureId::String(s),
        WireFeatureId::F64(v) => FeatureId::from(v),
    }
}

#[must_use]
pub(crate) const fn style_image_info_from_wire(i: WireStyleImageInfo) -> StyleImageInfo {
    StyleImageInfo { width: i.width, height: i.height, pixel_ratio: i.pixel_ratio, sdf: i.sdf }
}

#[must_use]
pub(crate) const fn texture_channel_type_to_wire(ct: TextureChannelType) -> WireTextureChannelType {
    match ct {
        TextureChannelType::UnsignedByte => WireTextureChannelType::UnsignedByte,
        TextureChannelType::HalfFloat => WireTextureChannelType::HalfFloat,
        TextureChannelType::Float => WireTextureChannelType::Float,
    }
}

#[must_use]
pub(crate) const fn texture_channel_type_from_wire(ct: WireTextureChannelType) -> TextureChannelType {
    match ct {
        WireTextureChannelType::UnsignedByte => TextureChannelType::UnsignedByte,
        WireTextureChannelType::HalfFloat => TextureChannelType::HalfFloat,
        WireTextureChannelType::Float => TextureChannelType::Float,
    }
}

#[must_use]
pub(crate) const fn shared_target_info_from_wire(i: WireSharedTargetInfo) -> SharedTargetInfo {
    SharedTargetInfo { width: i.width, height: i.height, channel_type: texture_channel_type_from_wire(i.channel_type) }
}

#[must_use]
pub(crate) const fn tile_transform_to_wire(t: TileTransform) -> WireTileTransform {
    let matrix = match t.matrix {
        TileMatrix::Main => WireTileMatrix::Main,
        TileMatrix::NearClipped => WireTileMatrix::NearClipped,
        TileMatrix::PixelAligned => WireTileMatrix::PixelAligned,
    };
    WireTileTransform {
        translate: t.translate,
        translate_anchor: alignment_to_wire(t.translate_anchor),
        matrix,
        volume_depth: t.volume_depth,
        depth_setback: t.depth_setback,
    }
}

#[must_use]
pub(crate) const fn light_info_from_wire(l: WireLightInfo) -> LightInfo {
    let anchor = match l.anchor {
        WireLightAnchor::Map => LightAnchor::Map,
        WireLightAnchor::Viewport => LightAnchor::Viewport,
    };
    LightInfo {
        anchor,
        position: l.position,
        color: l.color,
        intensity: l.intensity,
        ambient: match l.ambient {
            Some(a) => Some(mln_plugin::AmbientLight { color: a.color, intensity: a.intensity }),
            None => None,
        },
    }
}

#[must_use]
pub(crate) const fn collision_item_to_wire(c: CollisionItem) -> WireCollisionItem {
    WireCollisionItem {
        anchor: c.anchor,
        elevation: c.elevation,
        base_box_px: c.base_box_px,
        sort_key: c.sort_key,
        cross_tile_key: match c.cross_tile_key {
            Some(key) => key.get(),
            None => 0,
        },
        feature_index: c.feature_index,
    }
}

#[must_use]
pub(crate) const fn placement_item_state_from_wire(s: WirePlacementItemState) -> PlacementItemState {
    PlacementItemState { opacity: s.opacity, placed: s.placed }
}

#[must_use]
pub(crate) const fn frame_info_from_wire(f: WireFrameInfo) -> FrameInfo {
    FrameInfo {
        width: f.width,
        height: f.height,
        pixel_ratio: f.pixel_ratio,
        pixel_scale: f.pixel_scale,
        pixels_to_gl_units: f.pixels_to_gl_units,
        camera_moving: f.camera_moving,
        terrain: f.terrain,
        composites_with_frame_depth: f.composites_with_frame_depth,
        drape_lit: f.drape_lit,
        has_ground: f.has_ground,
        time_point_ns: f.time_point_ns,
        placement_fade: f.placement_fade,
    }
}

#[must_use]
pub(crate) const fn view_info_from_wire(v: WireViewInfo) -> ViewInfo {
    ViewInfo {
        width: v.width,
        height: v.height,
        zoom: v.zoom,
        integer_zoom: v.integer_zoom,
        angle_rad: v.angle_rad,
        pitch_rad: v.pitch_rad,
        camera_to_center_distance: v.camera_to_center_distance,
        is_globe: v.is_globe,
        world_wraps: v.world_wraps,
        center: v.center,
        roll_rad: v.roll_rad,
        fov_rad: v.fov_rad,
    }
}

#[must_use]
pub(crate) const fn ground_frame_from_wire(f: WireGroundFrame) -> GroundFrame {
    GroundFrame { east: f.east, north: f.north }
}

#[must_use]
pub(crate) const fn projected_point_from_wire(p: WireProjectedPoint) -> ProjectedPoint {
    ProjectedPoint {
        clip_x: p.clip_x,
        clip_y: p.clip_y,
        signed_distance_from_camera: p.signed_distance_from_camera,
        occluded: p.occluded,
    }
}

#[must_use]
pub(crate) const fn color_mode_to_wire(m: ColorMode) -> WireColorMode {
    match m {
        ColorMode::AlphaBlended => WireColorMode::AlphaBlended,
        ColorMode::DestinationOver => WireColorMode::DestinationOver,
        ColorMode::Unblended => WireColorMode::Unblended,
        ColorMode::Additive => WireColorMode::Additive,
        ColorMode::Disabled => WireColorMode::Disabled,
    }
}

#[must_use]
pub(crate) const fn cull_face_mode_to_wire(m: CullFaceMode) -> WireCullFaceMode {
    let side = match m.side {
        CullFaceSide::Back => WireCullFaceSide::Back,
        CullFaceSide::Front => WireCullFaceSide::Front,
        CullFaceSide::FrontAndBack => WireCullFaceSide::FrontAndBack,
    };
    let winding = match m.winding {
        CullFaceWinding::Ccw => WireCullFaceWinding::Ccw,
        CullFaceWinding::Cw => WireCullFaceWinding::Cw,
    };
    WireCullFaceMode { enabled: m.enabled, side, winding }
}

#[must_use]
pub(crate) const fn draw_mode_to_wire(m: DrawMode) -> WireDrawMode {
    match m {
        DrawMode::Triangles => WireDrawMode::Triangles,
        DrawMode::TriangleStrip => WireDrawMode::TriangleStrip,
        DrawMode::TriangleFan => WireDrawMode::TriangleFan,
        DrawMode::Lines(w) => WireDrawMode::Lines(w),
        DrawMode::LineLoop(w) => WireDrawMode::LineLoop(w),
        DrawMode::LineStrip(w) => WireDrawMode::LineStrip(w),
        DrawMode::Points(s) => WireDrawMode::Points(s),
    }
}

#[must_use]
pub(crate) const fn texture_format_to_wire(f: TextureFormat) -> WireTextureFormat {
    match f {
        TextureFormat::Rgba8Unorm => WireTextureFormat::Rgba8Unorm,
        TextureFormat::R8Unorm => WireTextureFormat::R8Unorm,
        TextureFormat::R16Float => WireTextureFormat::R16Float,
        TextureFormat::R32Float => WireTextureFormat::R32Float,
        TextureFormat::Rgba16Float => WireTextureFormat::Rgba16Float,
        TextureFormat::Rgba32Float => WireTextureFormat::Rgba32Float,
    }
}

#[must_use]
pub(crate) const fn sampler_state_to_wire(s: SamplerState) -> WireSamplerState {
    let filter = match s.filter {
        TextureFilter::Nearest => WireTextureFilter::Nearest,
        TextureFilter::Linear => WireTextureFilter::Linear,
    };
    let wrap_u = match s.wrap_u {
        TextureWrap::Clamp => WireTextureWrap::Clamp,
        TextureWrap::Repeat => WireTextureWrap::Repeat,
    };
    let wrap_v = match s.wrap_v {
        TextureWrap::Clamp => WireTextureWrap::Clamp,
        TextureWrap::Repeat => WireTextureWrap::Repeat,
    };
    WireSamplerState { filter, wrap_u, wrap_v, max_anisotropy: s.max_anisotropy, mipmapped: s.mipmapped }
}

#[must_use]
pub(crate) const fn image_alpha_to_wire(a: ImageAlpha) -> WireImageAlpha {
    match a {
        ImageAlpha::Premultiplied => WireImageAlpha::Premultiplied,
        ImageAlpha::Straight => WireImageAlpha::Straight,
    }
}

#[must_use]
pub(crate) const fn image_alpha_from_wire(a: WireImageAlpha) -> ImageAlpha {
    match a {
        WireImageAlpha::Premultiplied => ImageAlpha::Premultiplied,
        WireImageAlpha::Straight => ImageAlpha::Straight,
    }
}

#[must_use]
pub(crate) const fn attribute_format_to_wire(f: AttributeFormat) -> WireAttributeFormat {
    match f {
        AttributeFormat::Byte => WireAttributeFormat::Byte,
        AttributeFormat::Byte2 => WireAttributeFormat::Byte2,
        AttributeFormat::Byte3 => WireAttributeFormat::Byte3,
        AttributeFormat::Byte4 => WireAttributeFormat::Byte4,
        AttributeFormat::UByte => WireAttributeFormat::UByte,
        AttributeFormat::UByte2 => WireAttributeFormat::UByte2,
        AttributeFormat::UByte3 => WireAttributeFormat::UByte3,
        AttributeFormat::UByte4 => WireAttributeFormat::UByte4,
        AttributeFormat::Short => WireAttributeFormat::Short,
        AttributeFormat::Short2 => WireAttributeFormat::Short2,
        AttributeFormat::Short3 => WireAttributeFormat::Short3,
        AttributeFormat::Short4 => WireAttributeFormat::Short4,
        AttributeFormat::UShort => WireAttributeFormat::UShort,
        AttributeFormat::UShort2 => WireAttributeFormat::UShort2,
        AttributeFormat::UShort3 => WireAttributeFormat::UShort3,
        AttributeFormat::UShort4 => WireAttributeFormat::UShort4,
        AttributeFormat::Int => WireAttributeFormat::Int,
        AttributeFormat::Int2 => WireAttributeFormat::Int2,
        AttributeFormat::Int3 => WireAttributeFormat::Int3,
        AttributeFormat::Int4 => WireAttributeFormat::Int4,
        AttributeFormat::UInt => WireAttributeFormat::UInt,
        AttributeFormat::UInt2 => WireAttributeFormat::UInt2,
        AttributeFormat::UInt3 => WireAttributeFormat::UInt3,
        AttributeFormat::UInt4 => WireAttributeFormat::UInt4,
        AttributeFormat::Float => WireAttributeFormat::Float,
        AttributeFormat::Float2 => WireAttributeFormat::Float2,
        AttributeFormat::Float3 => WireAttributeFormat::Float3,
        AttributeFormat::Float4 => WireAttributeFormat::Float4,
        AttributeFormat::UByte4Normalized => WireAttributeFormat::UByte4Normalized,
    }
}

// Evaluation and GPU callbacks

#[must_use]
pub(crate) const fn lend_at_to_wire(at: LendAt) -> WireLendAt {
    match at {
        LendAt::BeforePasses => WireLendAt::BeforePasses,
        LendAt::Pass => WireLendAt::Pass,
    }
}

#[must_use]
pub(crate) const fn lend_at_from_wire(at: WireLendAt) -> LendAt {
    match at {
        WireLendAt::BeforePasses => LendAt::BeforePasses,
        WireLendAt::Pass => LendAt::Pass,
    }
}

#[must_use]
pub(crate) const fn gpu_end_from_wire(end: WireGpuEnd) -> GpuEnd {
    match end {
        WireGpuEnd::Completed => GpuEnd::Completed,
        WireGpuEnd::ContextLost => GpuEnd::ContextLost,
    }
}

#[must_use]
pub(crate) const fn render_backend_from_pod(b: RenderBackendPod) -> RenderBackend {
    match b {
        RenderBackendPod::Metal => RenderBackend::Metal,
        RenderBackendPod::Vulkan => RenderBackend::Vulkan,
        RenderBackendPod::OpenGl => RenderBackend::OpenGl,
        RenderBackendPod::WebGpu => RenderBackend::WebGpu,
        RenderBackendPod::D3d12 => RenderBackend::D3d12,
    }
}

#[must_use]
pub(crate) const fn shadow_frame_from_wire(s: WireShadowFrame) -> (ShadowParams, ShadowFrameReceiver) {
    (
        ShadowParams {
            intensity: s.intensity,
            ground_darkening: s.ground_darkening,
            depth_bias: s.depth_bias,
            penumbra: s.penumbra,
            texel_size: s.texel_size,
        },
        ShadowFrameReceiver { flat_z: s.flat_z, globe_rows: s.globe_rows },
    )
}

#[must_use]
pub(crate) const fn shadow_tile_receiver_from_wire(rx: WireShadowTileReceiver) -> ShadowTileReceiver {
    ShadowTileReceiver { flat: rx.flat, globe: rx.globe }
}

#[must_use]
pub(crate) const fn lend_frame_from_pod(f: &LendFramePod) -> LendFrame {
    LendFrame {
        center: LatLng::new(f.center_latitude, f.center_longitude),
        zoom: f.zoom,
        bearing_deg: f.bearing_deg,
        pitch_deg: f.pitch_deg,
        projection_matrix: f.projection_matrix,
        clip_depth_zero_to_one: f.clip_depth_zero_to_one,
        near_distance: f.near_distance,
        far_distance: f.far_distance,
        far_depth: f.far_depth,
        globe: f.globe,
        width: f.width,
        height: f.height,
    }
}

#[must_use]
const fn u64_to_ptr(addr: u64) -> *mut core::ffi::c_void {
    #[expect(clippy::cast_possible_truncation, reason = "native GPU pointer addresses fit in usize on native targets")]
    {
        addr as usize as *mut core::ffi::c_void
    }
}

#[must_use]
const fn vulkan_context_from_pod(c: VulkanContextPod) -> VulkanContextDescriptor {
    VulkanContextDescriptor {
        instance: u64_to_ptr(c.instance),
        physical_device: u64_to_ptr(c.physical_device),
        device: u64_to_ptr(c.device),
        graphics_queue: u64_to_ptr(c.graphics_queue),
        graphics_queue_family_index: c.graphics_queue_family_index,
        get_instance_proc_addr: u64_to_ptr(c.get_instance_proc_addr),
        get_device_proc_addr: u64_to_ptr(c.get_device_proc_addr),
    }
}

#[must_use]
pub(crate) fn lend_stage_from_pod(pod: &LendParametersPod) -> LendStage<'_> {
    match &pod.stage {
        LendStagePod::BeforePasses(enc) => {
            let backend = render_backend_from_pod(enc.backend());
            let encoder = match *enc {
                LendEncoderPod::Metal(m) => {
                    LendEncoder::Metal(MetalEncoder { command_buffer: u64_to_ptr(m.command_buffer) })
                }
                LendEncoderPod::Vulkan(v) => LendEncoder::Vulkan(VulkanEncoder {
                    context: vulkan_context_from_pod(v.context),
                    command_buffer: u64_to_ptr(v.command_buffer),
                }),
                LendEncoderPod::OpenGl(g) => LendEncoder::OpenGl(OpenGlEncoder { web_context: g.web_context }),
                LendEncoderPod::WebGpu(w) => {
                    LendEncoder::WebGpu(WebGpuEncoder { device: w.device, encoder: w.encoder })
                }
                LendEncoderPod::D3d12(d) => LendEncoder::D3d12(D3d12Encoder {
                    device: u64_to_ptr(d.device),
                    command_list: u64_to_ptr(d.command_list),
                }),
            };
            LendStage::BeforePasses { backend, encoder }
        }
        LendStagePod::Pass { pass, layer_depth } => {
            let backend = render_backend_from_pod(pass.backend());
            let pass = match pass {
                LendPassPod::Metal(m) => LendPass::Metal(MetalPass {
                    encoder: u64_to_ptr(m.encoder),
                    command_buffer: u64_to_ptr(m.command_buffer),
                    color_format: m.color_format,
                    depth_format: m.depth_format,
                    stencil_format: m.stencil_format,
                    sample_count: m.sample_count,
                }),
                LendPassPod::Vulkan(v) => LendPass::Vulkan(VulkanPass {
                    context: vulkan_context_from_pod(v.context),
                    command_buffer: u64_to_ptr(v.command_buffer),
                    render_pass: v.render_pass,
                    subpass: v.subpass,
                    sample_count: v.sample_count,
                    color_format: v.color_format,
                    depth_stencil_format: v.depth_stencil_format,
                }),
                LendPassPod::OpenGl(g) => LendPass::OpenGl(OpenGlPass {
                    framebuffer: g.framebuffer,
                    web_context: g.web_context,
                    web_framebuffer: g.web_framebuffer,
                }),
                LendPassPod::WebGpu(w) => LendPass::WebGpu {
                    device: w.device,
                    encoder: w.encoder,
                    color_format: w.color_format.as_str(),
                    depth_stencil_format: w.depth_stencil_format.as_str(),
                    sample_count: w.sample_count,
                },
                LendPassPod::D3d12(d) => LendPass::D3d12(D3d12Pass {
                    device: u64_to_ptr(d.device),
                    command_list: u64_to_ptr(d.command_list),
                    render_target_view: d.render_target_view,
                    color_format: d.color_format,
                    depth_stencil_view: d.depth_stencil_view,
                    depth_stencil_format: d.depth_stencil_format,
                    sample_count: d.sample_count,
                }),
            };
            LendStage::Pass { backend, pass, layer_depth: *layer_depth }
        }
    }
}

// Registration and shader descriptors

pub(crate) fn layer_desc_to_wire(desc: &LayerDesc<'_>) -> mln_plugin::Result<desc::LayerDesc> {
    let input = match desc.input {
        LayerInput::Frame => desc::LayerInput::Frame,
        LayerInput::ViewportTiles => desc::LayerInput::ViewportTiles,
        LayerInput::GeometryTiles => desc::LayerInput::GeometryTiles,
        LayerInput::GeometryData => desc::LayerInput::GeometryData,
        LayerInput::RasterTiles => desc::LayerInput::RasterTiles,
        LayerInput::RasterDemTiles => desc::LayerInput::RasterDemTiles,
        LayerInput::SourceTiles => desc::LayerInput::SourceTiles,
    };
    let tile_order = match desc.tile_order {
        TileOrder::ById => desc::TileOrder::ById,
        TileOrder::ByY => desc::TileOrder::ByY,
    };
    let terrain_mode = match desc.terrain_mode {
        TerrainMode::Flat => desc::TerrainMode::Flat,
        TerrainMode::Stands => desc::TerrainMode::Stands,
        TerrainMode::StandsHidingBehindGround => desc::TerrainMode::StandsHidingBehindGround,
        TerrainMode::Drapes => desc::TerrainMode::Drapes,
    };
    Ok(desc::LayerDesc {
        name: desc.name.to_owned(),
        input,
        tile_order,
        terrain_mode,
        is_volume: desc.is_volume,
        properties: desc.properties.iter().map(property_desc_to_wire).collect::<mln_plugin::Result<_>>()?,
        reports_content_elevation: desc.reports_content_elevation,
        reads_style_images: desc.reads_style_images,
        participates_in_placement: desc.participates_in_placement,
    })
}

fn property_default_to_wire(default: PropertyDefault<'_>) -> mln_plugin::Result<desc::PropertyDefault> {
    Ok(match default {
        PropertyDefault::Float(value) => desc::PropertyDefault::Float { value },
        PropertyDefault::Bool(value) => desc::PropertyDefault::Bool { value },
        PropertyDefault::Color(c) => {
            if c.is_none() {
                desc::PropertyDefault::Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0, none: true }
            } else {
                desc::PropertyDefault::Color { r: c.r, g: c.g, b: c.b, a: c.a, none: false }
            }
        }
        PropertyDefault::Vec2(v) => desc::PropertyDefault::Vec2 { x: v.x, y: v.y },
        PropertyDefault::LatLng(ll) => desc::PropertyDefault::LatLng { latitude: ll.latitude, longitude: ll.longitude },
        PropertyDefault::RotationDegrees(value) => desc::PropertyDefault::RotationDegrees { value },
        PropertyDefault::String(value) => desc::PropertyDefault::String { value: value.to_owned() },
        PropertyDefault::Enum { variants, default_index } => {
            desc::PropertyDefault::Enum { variants: variants.iter().map(|s| (*s).to_owned()).collect(), default_index }
        }
        PropertyDefault::Resource { default_url, usage, kind } => {
            let mut flags = Vec::new();
            if usage.contains(ResourceUse::DRAW) {
                flags.push(desc::ResourceUseFlag::Draw);
            }
            if usage.contains(ResourceUse::LAYOUT) {
                flags.push(desc::ResourceUseFlag::Layout);
            }
            desc::PropertyDefault::Resource { default_url: default_url.to_owned(), usage: flags, kind }
        }
        PropertyDefault::Map(_) => return Err(Error::invalid_argument("nested map properties are not supported")),
    })
}

fn property_desc_to_wire(p: &PropertyDesc<'_>) -> mln_plugin::Result<desc::PropertyDesc> {
    let scope = match p.scope {
        PropertyScope::Paint => desc::PropertyScope::Paint,
        PropertyScope::Layout => desc::PropertyScope::Layout,
    };
    let (map, scalar) = match p.default {
        PropertyDefault::Map(value) => (true, *value),
        value => (false, value),
    };
    Ok(desc::PropertyDesc {
        map,
        name: p.name.to_owned(),
        scope,
        data_driven: p.data_driven,
        paint_lays_out: p.paint_lays_out,
        attribute_name: p.attribute_name.to_owned(),
        default: property_default_to_wire(scalar)?,
        transitions: Some(p.transitions),
    })
}

#[must_use]
pub(crate) fn program_desc_to_wire(desc: &ProgramDesc<'_>) -> desc::ProgramDesc {
    desc::ProgramDesc {
        name: desc.name.to_owned(),
        buffers: desc.buffers.iter().map(buffer_desc_to_wire).collect(),
        paint_params: desc.paint_params.map(shader_stages_to_wire),
        projection: match desc.projection {
            ProjectionUniforms::None => desc::ProjectionMode::None,
            ProjectionUniforms::PerDraw => desc::ProjectionMode::PerDraw,
            ProjectionUniforms::Own => desc::ProjectionMode::Own,
        },
        clip_layer_depth: desc.clip_layer_depth,
        attributes: desc.attributes.iter().map(attribute_desc_to_wire).collect(),
        instance_attributes: desc.instance_attributes.iter().map(attribute_desc_to_wire).collect(),
        textures: desc.textures.iter().map(texture_desc_to_wire).collect(),
        properties: desc.properties.iter().map(|s| (*s).to_owned()).collect(),
        wgsl: desc.wgsl.map(wgsl_source_to_wire),
        msl: desc.msl.map(msl_source_to_wire),
        hlsl: desc.hlsl.map(|h| desc::HlslSource {
            shared: h.shared.to_owned(),
            vertex: h.vertex.to_owned(),
            fragment: h.fragment.to_owned(),
        }),
        spirv: desc.spirv.map(<[u8]>::to_vec),
        glsl_es: desc.glsl_es.map(glsl_es_source_to_wire),
    }
}

const fn shader_stages_to_wire(s: ShaderStages) -> desc::ShaderStages {
    match s {
        ShaderStages::Vertex => desc::ShaderStages::Vertex,
        ShaderStages::Fragment => desc::ShaderStages::Fragment,
        ShaderStages::Both => desc::ShaderStages::Both,
    }
}

fn variants_to_wire(v: Variants<'_>) -> desc::Variants {
    match v {
        Variants::All => desc::Variants::All,
        Variants::Standing => desc::Variants::Standing,
        Variants::PerVertex => desc::Variants::PerVertex,
        Variants::Defined(s) => desc::Variants::Defined(s.to_owned()),
    }
}

fn block_desc_to_wire(b: BlockDesc<'_>) -> desc::BlockDesc {
    desc::BlockDesc {
        name: b.name.to_owned(),
        byte_size: b.byte_size,
        members: b.members.iter().map(block_member_to_wire).collect(),
    }
}

fn block_member_to_wire(m: &BlockMember<'_>) -> desc::BlockMember {
    let ty = match m.ty {
        BlockMemberType::Float => desc::BlockMemberType::Float,
        BlockMemberType::Int => desc::BlockMemberType::Int,
        BlockMemberType::Uint => desc::BlockMemberType::Uint,
        BlockMemberType::Vec2 => desc::BlockMemberType::Vec2,
        BlockMemberType::Vec3 => desc::BlockMemberType::Vec3,
        BlockMemberType::Vec4 => desc::BlockMemberType::Vec4,
        BlockMemberType::Mat4 => desc::BlockMemberType::Mat4,
        BlockMemberType::Vec4Array(n) => desc::BlockMemberType::Vec4Array(n),
    };
    desc::BlockMember { name: m.name.to_owned(), ty, offset: m.offset }
}

fn buffer_desc_to_wire(b: &BufferDesc<'_>) -> desc::BufferDesc {
    let kind = match b.kind {
        BufferKind::Uniform => desc::BufferKind::Uniform,
        BufferKind::DrawUniform => desc::BufferKind::DrawUniform,
        BufferKind::Storage => desc::BufferKind::Storage,
        BufferKind::VerticesUint => desc::BufferKind::VerticesUint,
        BufferKind::VerticesFloat => desc::BufferKind::VerticesFloat,
    };
    desc::BufferDesc {
        name: b.name.to_owned(),
        kind,
        slot: b.slot,
        stages: shader_stages_to_wire(b.stages),
        variants: variants_to_wire(b.variants),
        block: b.block.map(block_desc_to_wire),
        storage_stride: b.storage_stride,
    }
}

fn attribute_desc_to_wire(a: &AttributeDesc<'_>) -> desc::AttributeDesc {
    desc::AttributeDesc {
        name: a.name.to_owned(),
        format: attribute_format_to_wire(a.format),
        variants: variants_to_wire(a.variants),
    }
}

fn texture_desc_to_wire(t: &TextureDesc<'_>) -> desc::TextureDesc {
    let read = match t.read {
        TextureRead::Filtered => desc::TextureRead::Filtered,
        TextureRead::Unfiltered => desc::TextureRead::Unfiltered,
        TextureRead::Texels => desc::TextureRead::Texels,
        TextureRead::DepthCompare => desc::TextureRead::DepthCompare,
    };
    desc::TextureDesc {
        name: t.name.to_owned(),
        read,
        stages: shader_stages_to_wire(t.stages),
        variants: variants_to_wire(t.variants),
    }
}

fn wgsl_source_to_wire(w: WgslSource<'_>) -> desc::WgslSource {
    desc::WgslSource { vertex: w.vertex.to_owned(), fragment: w.fragment.to_owned(), prelude: w.prelude.to_owned() }
}

fn msl_source_to_wire(m: MslSource<'_>) -> desc::MslSource {
    desc::MslSource {
        vertex_main_function: m.vertex_main_function.to_owned(),
        fragment_main_function: m.fragment_main_function.to_owned(),
        source: m.source.to_owned(),
        fast_math: m.fast_math,
    }
}

const fn glsl_precision_to_wire(p: GlslPrecision) -> desc::GlslPrecision {
    match p {
        GlslPrecision::Low => desc::GlslPrecision::Low,
        GlslPrecision::Medium => desc::GlslPrecision::Medium,
        GlslPrecision::High => desc::GlslPrecision::High,
    }
}

fn glsl_es_source_to_wire(g: GlslEsSource<'_>) -> desc::GlslEsSource {
    desc::GlslEsSource {
        vertex: g.vertex.to_owned(),
        fragment: g.fragment.to_owned(),
        member_precisions: g
            .member_precisions
            .iter()
            .map(|mp: &GlslEsMemberPrecision<'_>| desc::GlslEsMemberPrecision {
                block_name: mp.block_name.to_owned(),
                precision: glsl_precision_to_wire(mp.precision),
                member_names: mp.member_names.iter().map(|s| (*s).to_owned()).collect(),
            })
            .collect(),
        attribute_precisions: g
            .attribute_precisions
            .iter()
            .map(|ap: &GlslEsAttributePrecision<'_>| desc::GlslEsAttributePrecision {
                precision: glsl_precision_to_wire(ap.precision),
                attribute_names: ap.attribute_names.iter().map(|s| (*s).to_owned()).collect(),
            })
            .collect(),
        highp_samplers: g.highp_samplers.iter().map(|s| (*s).to_owned()).collect(),
    }
}

pub(crate) fn expr_type_to_wire(ty: &ExprType) -> mln_plugin::Result<desc::ExpressionType> {
    let (item, array, count) = match ty {
        ExprType::Array { item, len } => {
            let count = match len {
                None => 0,
                Some(0) => {
                    return Err(Error::invalid_argument(
                        "fixed zero-length array expression types are not supported over the Plugin ABI",
                    ));
                }
                Some(n) => u32::try_from(*n)
                    .map_err(|_| Error::invalid_argument("array expression type length exceeds u32::MAX"))?,
            };
            (item.as_ref(), true, count)
        }
        scalar => (scalar, false, 0),
    };
    let kind = match item {
        ExprType::Null => desc::ExpressionKind::Null,
        ExprType::Boolean => desc::ExpressionKind::Boolean,
        ExprType::Number => desc::ExpressionKind::Number,
        ExprType::String => desc::ExpressionKind::String,
        ExprType::Color => desc::ExpressionKind::Color,
        ExprType::Object => desc::ExpressionKind::Object,
        ExprType::Value => desc::ExpressionKind::Value,
        ExprType::Array { .. } => return Err(Error::invalid_argument("nested arrays are not supported")),
    };
    Ok(desc::ExpressionType { kind, array, count })
}

pub(crate) fn expr_params_to_wire(params: &ExprParams) -> mln_plugin::Result<desc::ExprParams> {
    match params {
        ExprParams::Fixed(types) => {
            let mut out = Vec::with_capacity(types.len());
            for ty in types {
                out.push(expr_type_to_wire(ty)?);
            }
            Ok(desc::ExprParams::Fixed(out))
        }
        ExprParams::Varargs(item) => Ok(desc::ExprParams::Varargs(expr_type_to_wire(item)?)),
    }
}

pub(crate) fn expr_capabilities_to_wire(caps: ExprCapabilities) -> Vec<desc::ExprCapability> {
    let mut out = Vec::new();
    if caps.contains(ExprCapabilities::CAMERA) {
        out.push(desc::ExprCapability::Camera);
    }
    if caps.contains(ExprCapabilities::HOST) {
        out.push(desc::ExprCapability::Host);
    }
    if caps.contains(ExprCapabilities::TILE) {
        out.push(desc::ExprCapability::Tile);
    }
    if caps.contains(ExprCapabilities::FEATURE) {
        out.push(desc::ExprCapability::Feature);
    }
    out
}

#[must_use]
pub(crate) fn projection_desc_to_wire(desc: &ProjectionDesc<'_>) -> desc::ProjectionDesc {
    let distance_metric = match desc.distance_metric {
        DistanceMetric::Spherical { radius_m } => desc::DistanceMetric::Spherical { radius_m },
        DistanceMetric::Planar => desc::DistanceMetric::Planar,
    };
    desc::ProjectionDesc {
        name: desc.name.to_owned(),
        tile_matrix_set: tile_matrix_set_to_wire(desc.tile_matrix_set),
        valid_bounds: Some(crs_bounds_to_wire(desc.valid_bounds)),
        latitude_range: desc.latitude_range,
        meters_per_unit: desc.meters_per_unit,
        wraps: desc.wraps,
        distance_metric,
    }
}

const fn crs_point_to_wire(pt: CrsPoint) -> desc::CrsPoint {
    desc::CrsPoint { x: pt.x, y: pt.y }
}

const fn crs_bounds_to_wire(b: CrsBounds) -> desc::CrsBounds {
    desc::CrsBounds { min: crs_point_to_wire(b.min), max: crs_point_to_wire(b.max) }
}

const fn tile_matrix_set_to_wire(tms: TileMatrixSet) -> desc::TileMatrixSet {
    desc::TileMatrixSet { origin: crs_point_to_wire(tms.origin), extent_at_zoom0: tms.extent_at_zoom0 }
}

#[must_use]
pub(crate) const fn member_place_to_wire(place: MemberPlace) -> desc::MemberPlace {
    match place {
        MemberPlace::Root => desc::MemberPlace::Root,
        MemberPlace::Layer => desc::MemberPlace::Layer,
    }
}
