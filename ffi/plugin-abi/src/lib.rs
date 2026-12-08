//! Shared memory-isolated Plugin ABI protocol for `mln-rs` hosts (`ffi/c`)
//! and plugins (`ffi/plugin-c`), on both native targets and
//! `wasm32-unknown-unknown`.
//!
//! This crate intentionally depends only on `mln_wire`, `serde`, and
//! `serde_json` — never on `mln_engine`, `mln_style`, `mln_gfx`, `mln_c`, or
//! `mln_plugin`.

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

pub mod json;
#[cfg(not(target_family = "wasm"))]
mod json_parse;
pub mod opcodes;
pub mod pod;
pub mod raw;
pub mod wire;

use core::fmt;

#[cfg(not(target_family = "wasm"))]
pub use json_parse::FromJson;
use mln_wire::Wire;
pub use opcodes::{GuestOp, HostOp};
#[cfg(not(target_family = "wasm"))]
use serde::Serialize;

/// Magic prefix byte for `mln_wire`-encoded registration descriptors.
///
/// `0xFF` is never valid UTF-8, so it cannot collide with hand-written UTF-8
/// JSON descriptors passed by native C plugins.
pub const WIRE_DESCRIPTOR_MAGIC: u8 = 0xFF;

/// `MLN_PLUGIN_ABI_VERSION` from `maplibre_plugin_abi.h`.
pub const ABI_VERSION: u32 = 1;

/// `MLN_PLUGIN_DEFAULT_SYMBOL` from `maplibre_plugin_abi.h`.
pub const DEFAULT_SYMBOL: &str = "mln_plugin_entry";

/// `MLN_PLUGIN_TILE_EXTENT` from `maplibre_plugin_abi.h`.
pub const TILE_EXTENT: i32 = 8192;

/// `MLN_PLUGIN_WASM_BUFFER_ALIGN` from `maplibre_plugin_abi.h`.
pub const WASM_BUFFER_ALIGN: usize = 8;

/// Protocol encoding/decoding error across the Plugin ABI boundary.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AbiError {
    WireEncode(String),
    WireDecode(&'static str),
    Json(String),
    InvalidPodLength { expected: usize, actual: usize },
    InvalidPayloadStride { stride: usize, actual: usize },
    InvalidValue(&'static str),
}

/// Protocol encoding/decoding error across the Plugin ABI boundary on `wasm32`:
/// 1-byte `Copy` enum with no heap-allocated `String`s and zero `Drop` glue.
#[cfg(target_family = "wasm")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbiError {
    WireEncode,
    WireDecode,
    Json,
    InvalidPodLength,
    InvalidPayloadStride,
    InvalidValue,
}

impl AbiError {
    #[must_use]
    #[inline]
    #[cfg_attr(target_family = "wasm", expect(clippy::needless_pass_by_value, reason = "consumed on native"))]
    pub fn wire_encode(msg: String) -> Self {
        #[cfg(not(target_family = "wasm"))]
        {
            Self::WireEncode(msg)
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = msg;
            Self::WireEncode
        }
    }

    #[must_use]
    #[inline]
    pub const fn invalid_pod_length(expected: usize, actual: usize) -> Self {
        #[cfg(not(target_family = "wasm"))]
        {
            Self::InvalidPodLength { expected, actual }
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = (expected, actual);
            Self::InvalidPodLength
        }
    }

    #[must_use]
    #[inline]
    pub const fn invalid_payload_stride(stride: usize, actual: usize) -> Self {
        #[cfg(not(target_family = "wasm"))]
        {
            Self::InvalidPayloadStride { stride, actual }
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = (stride, actual);
            Self::InvalidPayloadStride
        }
    }
}

impl fmt::Display for AbiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        #[cfg(target_family = "wasm")]
        {
            f.write_str("abi error")
        }
        #[cfg(not(target_family = "wasm"))]
        match self {
            Self::WireEncode(msg) => write!(f, "wire encode failed: {msg}"),
            Self::WireDecode(msg) => write!(f, "wire decode failed: {msg}"),
            Self::Json(msg) => write!(f, "JSON codec failed: {msg}"),
            Self::InvalidPodLength { expected, actual } => {
                write!(f, "invalid POD buffer length: expected at least {expected}, got {actual}")
            }
            Self::InvalidPayloadStride { stride, actual } => {
                write!(f, "invalid payload length {actual}: not a multiple of stride {stride}")
            }
            Self::InvalidValue(msg) => write!(f, "invalid ABI value: {msg}"),
        }
    }
}

impl std::error::Error for AbiError {}

/// Encodes a `Wire` message to bytes.
pub fn encode_wire<T: Wire>(value: &T) -> Result<Vec<u8>, AbiError> {
    let mut out = Vec::new();
    encode_wire_into(value, &mut out)?;
    Ok(out)
}

#[inline(never)]
pub(crate) fn begin_wire_into(out: &mut Vec<u8>) -> mln_wire::Writer<'static> {
    out.clear();
    mln_wire::Writer::from_vec(core::mem::take(out))
}

#[inline(never)]
pub(crate) fn finish_wire_into(out: &mut Vec<u8>, writer: mln_wire::Writer<'_>) -> Result<(), AbiError> {
    match writer.finish() {
        Ok(bytes) => {
            *out = bytes;
            Ok(())
        }
        Err(err) => Err(AbiError::wire_encode(err)),
    }
}

/// Encodes a `Wire` message into `out`, clearing any previous contents while
/// retaining its heap capacity for reuse across calls.
pub fn encode_wire_into<T: Wire>(value: &T, out: &mut Vec<u8>) -> Result<(), AbiError> {
    let mut writer = begin_wire_into(out);
    value.write(&mut writer);
    finish_wire_into(out, writer)
}

/// Decodes a `Wire` message from bytes.
#[cfg_attr(target_family = "wasm", inline)]
pub fn decode_wire<T: Wire>(bytes: &[u8]) -> Result<T, AbiError> {
    let mut reader = mln_wire::Reader::new(bytes);
    match T::read(&mut reader) {
        Some(value) if reader.rest().is_empty() => Ok(value),
        value => Err(decode_wire_err(&reader, value.is_some())),
    }
}

/// Strips the leading [`WIRE_DESCRIPTOR_MAGIC`] byte from a binary descriptor.
#[cfg(any(target_family = "wasm", test))]
#[inline(never)]
pub(crate) fn strip_descriptor_magic(bytes: &[u8]) -> Result<&[u8], AbiError> {
    #[cfg(target_family = "wasm")]
    const ERR: AbiError = AbiError::WireDecode;
    #[cfg(not(target_family = "wasm"))]
    const ERR: AbiError = AbiError::WireDecode("missing wire descriptor magic");
    bytes.strip_prefix(&[WIRE_DESCRIPTOR_MAGIC]).ok_or(ERR)
}

#[inline]
pub(crate) const fn invalid_value(msg: &'static str) -> AbiError {
    #[cfg(target_family = "wasm")]
    {
        let _ = msg;
        AbiError::InvalidValue
    }
    #[cfg(not(target_family = "wasm"))]
    {
        AbiError::InvalidValue(msg)
    }
}

#[cfg_attr(not(target_family = "wasm"), cold, inline(never))]
#[cfg_attr(target_family = "wasm", inline)]
pub(crate) fn decode_wire_err(reader: &mln_wire::Reader<'_>, trailing: bool) -> AbiError {
    #[cfg(target_family = "wasm")]
    {
        let _ = (reader, trailing);
        AbiError::WireDecode
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let msg = if trailing { "bytes after the end" } else { reader.error().as_str() };
        AbiError::WireDecode(msg)
    }
}

/// Encodes a registration or shader-program descriptor as binary `mln_wire`
/// prefixed with [`WIRE_DESCRIPTOR_MAGIC`].
pub fn encode_descriptor<T: Wire>(value: &T) -> Result<Vec<u8>, AbiError> {
    let mut out = Vec::new();
    let mut writer = begin_wire_into(&mut out);
    WIRE_DESCRIPTOR_MAGIC.write(&mut writer);
    value.write(&mut writer);
    finish_wire_into(&mut out, writer)?;
    Ok(out)
}

/// Decodes a registration or shader-program descriptor.
///
/// Accepts binary [`encode_descriptor`] payloads everywhere, and also UTF-8
/// JSON descriptors from native C plugins on non-Wasm targets.
#[cfg(not(target_family = "wasm"))]
pub fn decode_descriptor<T: Wire + FromJson>(bytes: &[u8]) -> Result<T, AbiError> {
    if let Some(rest) = bytes.strip_prefix(&[WIRE_DESCRIPTOR_MAGIC]) { decode_wire(rest) } else { decode_json(bytes) }
}

/// Decodes a binary [`encode_descriptor`] payload on `wasm32`.
#[cfg(target_family = "wasm")]
#[inline]
pub fn decode_descriptor<T: Wire>(bytes: &[u8]) -> Result<T, AbiError> {
    decode_wire(strip_descriptor_magic(bytes)?)
}

/// Decodes an optional descriptor, returning `T::default()` for empty input.
#[cfg(not(target_family = "wasm"))]
pub fn decode_descriptor_or_default<T: Wire + FromJson + Default>(bytes: &[u8]) -> Result<T, AbiError> {
    if bytes.is_empty() { Ok(T::default()) } else { decode_descriptor(bytes) }
}

/// Decodes an optional descriptor on `wasm32`, returning `T::default()` for empty input.
#[cfg(target_family = "wasm")]
#[inline]
pub fn decode_descriptor_or_default<T: Wire + Default>(bytes: &[u8]) -> Result<T, AbiError> {
    if bytes.is_empty() { Ok(T::default()) } else { decode_descriptor(bytes) }
}

/// Encodes a cold-path JSON descriptor to UTF-8 bytes.
#[cfg(not(target_family = "wasm"))]
pub fn encode_json<T: Serialize>(value: &T) -> Result<Vec<u8>, AbiError> {
    serde_json::to_vec(value).map_err(|err| AbiError::Json(err.to_string()))
}

#[cfg(not(target_family = "wasm"))]
#[inline(never)]
fn parse_json_value(bytes: &[u8]) -> Result<mln_wire::json::Value<'_>, AbiError> {
    let text = core::str::from_utf8(bytes).map_err(|err| AbiError::Json(err.to_string()))?;
    mln_wire::json::parse(text).map_err(AbiError::Json)
}

/// Decodes a cold-path JSON descriptor from UTF-8 bytes.
#[cfg(not(target_family = "wasm"))]
pub fn decode_json<T: FromJson>(bytes: &[u8]) -> Result<T, AbiError> {
    let val = parse_json_value(bytes)?;
    T::from_json(&val)
}

/// Decodes an optional JSON descriptor, returning `T::default()` for empty input.
#[cfg(not(target_family = "wasm"))]
pub fn decode_json_or_default<T: FromJson + Default>(bytes: &[u8]) -> Result<T, AbiError> {
    if bytes.is_empty() { Ok(T::default()) } else { decode_json(bytes) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::*;
    use crate::pod::*;
    use crate::wire::*;

    #[test]
    fn host_and_guest_opcodes_round_trip() {
        let host_ops = [
            HostOp::RegisterLayer,
            HostOp::RegisterExpression,
            HostOp::RegisterProjection,
            HostOp::RegisterMember,
            HostOp::RegisterRouter,
            HostOp::ClockNowNs,
            HostOp::ProgramCreate,
            HostOp::ProgramRelease,
            HostOp::ProgramBufferId,
            HostOp::ProgramTextureSlot,
            HostOp::GroundHeightsCreate,
            HostOp::GroundHeightsRelease,
            HostOp::GroundHeightsApply,
            HostOp::EvaluatedLayerId,
            HostOp::EvaluatedLayerPaint,
            HostOp::EvaluatedLayerMember,
            HostOp::EvaluateCxEvalExpr,
            HostOp::ViewInfo,
            HostOp::ViewEyeWorld,
            HostOp::ViewWorldFromLatLng,
            HostOp::ViewLatLngNearCenter,
            HostOp::ViewGroundMetersPerWorldUnit,
            HostOp::ViewWorldCopies,
            HostOp::ViewProjectTilePoint,
            HostOp::ViewMapAlignedScaleAt,
            HostOp::ViewGlobeExtrudeScale,
            HostOp::ViewTileUnitTranslation,
            HostOp::FrameInfo,
            HostOp::FrameTileProjection,
            HostOp::FrameCameraRelativeProjection,
            HostOp::FrameGroundHeight,
            HostOp::FrameGroundDepthTexture,
            HostOp::FrameCollisionShapes,
            HostOp::TileInfo,
            HostOp::TileGeometryVertices,
            HostOp::TileGeometryIndexes,
            HostOp::TilePaintAttributes,
            HostOp::TileRasterInfo,
            HostOp::TileResource,
            HostOp::TilePlacementStates,
            HostOp::TileGeometryInfo,
            HostOp::TileGeometryBinderInterpolationFactor,
            HostOp::TileGeometryBinderStatisticsMaxF32,
            HostOp::UpdateCxInfo,
            HostOp::UpdateCxPickTiles,
            HostOp::PrepareCxInfo,
            HostOp::PrepareCxTileResources,
            HostOp::PrepareCxTakeTileChanges,
            HostOp::PrepareCxStyleImage,
            HostOp::PrepareCxReadSharedTarget,
            HostOp::PrepareCxSharedTargetInfo,
            HostOp::PrepareCxRequestRepaint,
            HostOp::PaintResource,
            HostOp::TileBuildCxInfo,
            HostOp::TileBuildCxEvalLayout,
            HostOp::TileBuildCxEvalDrawResource,
            HostOp::TileBuildCxEvalLayoutResource,
            HostOp::TileBuildCxLoadFeature,
            HostOp::TileBuildCxFeatureRing,
            HostOp::TileBuildCxPopulateBinders,
            HostOp::TileBuildCxIndexCurrentFeature,
            HostOp::TileBuildCxDependOnImage,
            HostOp::TileGeomBuilderAddVertices,
            HostOp::TileGeomBuilderAddIndexes,
            HostOp::TileGeomBuilderAddDrawRange,
            HostOp::TileGeomBuilderSetMetadata,
            HostOp::TileGeomBuilderSetMaxElevation,
            HostOp::TileGeomBuilderAddCollisionItem,
            HostOp::ResourcesCreateVertices,
            HostOp::ResourcesUpdateVertices,
            HostOp::ResourcesCreateIndexes,
            HostOp::ResourcesQuadIndexes,
            HostOp::ResourcesCreateTexture,
            HostOp::ResourcesWriteTexture,
            HostOp::ResourcesCreateTarget,
            HostOp::ResourcesTargetSetSize,
            HostOp::ResourcesTargetHolds,
            HostOp::TargetTexture,
            HostOp::ResourcesCreateMesh,
            HostOp::ResourcesMeshSetTexture,
            HostOp::ResourcesMeshSetSampler,
            HostOp::ResourcesMeshSetPaint,
            HostOp::ResourcesMeshBindVertices,
            HostOp::TextureClone,
            HostOp::VertexBufferRelease,
            HostOp::IndexBufferRelease,
            HostOp::TextureRelease,
            HostOp::TargetRelease,
            HostOp::PaintAttributesRelease,
            HostOp::MeshRelease,
            HostOp::DrawsPush,
            HostOp::DrawsSetBlock,
            HostOp::DrawsSetComposite,
            HostOp::DrawsLend,
            HostOp::AfterGpuClone,
            HostOp::AfterGpuRelease,
            HostOp::AfterGpuPush,
            HostOp::ResourceBuilderSetLayout,
            HostOp::ResourceBuilderAddBuffer,
            HostOp::ResourceBuilderAddEncodedImage,
            HostOp::LoadedResourceBuffer,
            HostOp::LoadedResourceImage,
            HostOp::LoadedResourceDowngrade,
            HostOp::LoadedResourceRelease,
            HostOp::WeakResourceIsAlive,
            HostOp::WeakResourceRelease,
            HostOp::HitCxInfo,
            HostOp::HitCxFeatureRing,
            HostOp::HitCxEvalProperty,
            HostOp::HitCxGroundHeight,
            HostOp::HitCxTranslatedQueryGeometry,
            HostOp::HitCxPlaneGeometry,
            HostOp::HitCxViewportPoint,
            HostOp::HitCxMapAlignedScaleAt,
            HostOp::HitCxPitchScaledSize,
            HostOp::HitCxShows,
            HostOp::FrameQueryCxInfo,
            HostOp::FrameQueryCxGroundHeight,
            HostOp::FrameQueryCxGroundVisibility,
            HostOp::FrameQueryCxPushFeatureJson,
            HostOp::FrameQueryCxPushPointFeature,
            HostOp::ExprCompile,
            HostOp::CompiledExprRelease,
            HostOp::StyleViewLayers,
            HostOp::StyleViewRootMember,
            HostOp::StyleViewLayerMember,
            HostOp::RoutesTarget,
            HostOp::RoutesRoute,
        ];
        for op in host_ops {
            assert_eq!(HostOp::from_u32(op.as_u32()), Some(op));
        }
        assert_eq!(HostOp::from_u32(0), None);

        let guest_ops = [
            GuestOp::ReleaseRegistration,
            GuestOp::LayerCreateInstance,
            GuestOp::LayerDestroyInstance,
            GuestOp::LayerEvaluate,
            GuestOp::LayerTileFadeNs,
            GuestOp::LayerUpdate,
            GuestOp::LayerCreateTileResources,
            GuestOp::LayerDestroyTileResources,
            GuestOp::LayerPrepare,
            GuestOp::LayerBuildTileGeometry,
            GuestOp::LayerDecodeResource,
            GuestOp::LayerQueryRadius,
            GuestOp::LayerHit,
            GuestOp::LayerHitFrame,
            GuestOp::LayerLend,
            GuestOp::GpuEnd,
            GuestOp::ExprEval,
            GuestOp::ProjectionForward,
            GuestOp::ProjectionInverse,
            GuestOp::MemberParse,
            GuestOp::MemberDestroyValue,
            GuestOp::RouterRoute,
        ];
        for op in guest_ops {
            assert_eq!(GuestOp::from_u32(op.as_u32()), Some(op));
        }
        assert_eq!(GuestOp::from_u32(0), None);
    }

    #[test]
    fn minimal_handwritten_json_descriptors_deserialize_with_defaults() {
        let layer: LayerDescJson = decode_json(br#"{"name":"test.lend-a","input":"frame"}"#).unwrap();
        assert_eq!(layer.name, "test.lend-a");
        assert_eq!(layer.input, LayerInputJson::Frame);
        assert_eq!(layer.tile_order, TileOrderJson::ById);
        assert_eq!(layer.terrain_mode, TerrainModeJson::Flat);
        assert!(!layer.is_volume);
        assert_eq!(layer.properties.len(), 0);

        let expr: ExprFunctionDescJson =
            decode_json(br#"{"name":"acme:double","overloads":[{"params":{"fixed":["number"]},"result":"number"}]}"#)
                .unwrap();
        assert_eq!(expr.name, "acme:double");
        assert_eq!(expr.overloads.len(), 1);
        assert_eq!(expr.overloads[0].capabilities.len(), 0);

        let proj: ProjectionDescJson = decode_json(
            br#"{"name":"test:planar","tile_matrix_set":{"origin":{"x":-180.0,"y":90.0},"extent_at_zoom0":360.0},"latitude_range":[-90.0,90.0]}"#,
        )
        .unwrap();
        assert_eq!(proj.meters_per_unit, 1.0);
        assert!(!proj.wraps);
        assert_eq!(proj.valid_bounds, None);
        assert_eq!(proj.distance_metric, DistanceMetricJson::Spherical { radius_m: MEAN_EARTH_RADIUS_M });

        let router: RouterDescJson = decode_json_or_default(b"").unwrap();
        assert_eq!(router, RouterDescJson::default());
        assert_eq!(decode_descriptor::<LayerDescJson>(&encode_descriptor(&layer).unwrap()).unwrap(), layer);
        assert_eq!(decode_descriptor::<ExprFunctionDescJson>(&encode_descriptor(&expr).unwrap()).unwrap(), expr);
        assert_eq!(decode_descriptor::<ProjectionDescJson>(&encode_descriptor(&proj).unwrap()).unwrap(), proj);
        assert_eq!(decode_descriptor_or_default::<RouterDescJson>(b"").unwrap(), router);
        assert_eq!(decode_descriptor::<RouterDescJson>(&encode_descriptor(&router).unwrap()).unwrap(), router);
        let member = MemberDescJson { name: "acme:flag".to_owned(), place: MemberPlaceJson::Layer };
        assert_eq!(decode_descriptor::<MemberDescJson>(&encode_descriptor(&member).unwrap()).unwrap(), member);
        let program = ProgramDescJson { name: "acme:prog".to_owned(), ..ProgramDescJson::default() };
        assert_eq!(decode_descriptor::<ProgramDescJson>(&encode_descriptor(&program).unwrap()).unwrap(), program);
    }

    #[test]
    fn evaluation_result_pod_round_trips() {
        let eval = EvaluationResultPod {
            passes: RENDER_PASS_OPAQUE | RENDER_PASS_TRANSLUCENT,
            solid_color: Some([0.25, 0.5, 0.75, 1.0]),
            drapes_by_bearing: true,
            drapes_by_zoom: false,
            needs_repaint: true,
            repaint_after_ns: Some(16_666_667),
            reads_collision_shapes: true,
            reads_backdrop: false,
            blends: true,
            placement: Some(PlacementParamsPod {
                overlap: OverlapModePod::Cooperative,
                translate_x: 3.5,
                translate_y: -2.0,
                translate_anchor: AlignmentPod::Viewport,
                box_scale: 1.25,
                ignore_placement: true,
                pitch_with_map: false,
                rotate_with_map: true,
            }),
        };
        let bytes = eval.to_bytes();
        assert_eq!(bytes.len(), EvaluationResultPod::BYTE_SIZE);
        assert_eq!(EvaluationResultPod::from_bytes(&bytes).unwrap(), eval);
    }

    #[test]
    fn lend_parameters_pod_round_trips_all_backends() {
        let frame = LendFramePod {
            center_latitude: 37.7749,
            center_longitude: -122.4194,
            zoom: 12.5,
            bearing_deg: 45.0,
            pitch_deg: 60.0,
            projection_matrix: [[1.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 3.0, 0.0], [4.0, 5.0, 6.0, 1.0]],
            near_distance: 10.0,
            far_distance: 10000.0,
            far_depth: 0.99,
            width: 1920,
            height: 1080,
            clip_depth_zero_to_one: true,
            globe: false,
        };
        let vk_ctx = VulkanContextPod {
            instance: 0x1000,
            physical_device: 0x2000,
            device: 0x3000,
            graphics_queue: 0x4000,
            get_instance_proc_addr: 0x5000,
            get_device_proc_addr: 0x6000,
            graphics_queue_family_index: 2,
        };

        let cases = [
            LendParametersPod {
                after_gpu: 99,
                frame,
                stage: LendStagePod::BeforePasses(LendEncoderPod::Metal(MetalEncoderPod { command_buffer: 0xdead })),
            },
            LendParametersPod {
                after_gpu: 100,
                frame,
                stage: LendStagePod::BeforePasses(LendEncoderPod::Vulkan(VulkanEncoderPod {
                    context: vk_ctx,
                    command_buffer: 0xbeef,
                })),
            },
            LendParametersPod {
                after_gpu: 0,
                frame,
                stage: LendStagePod::BeforePasses(LendEncoderPod::OpenGl(OpenGlEncoderPod { web_context: 7 })),
            },
            LendParametersPod {
                after_gpu: 1,
                frame,
                stage: LendStagePod::BeforePasses(LendEncoderPod::WebGpu(WebGpuEncoderPod { device: 3, encoder: 4 })),
            },
            LendParametersPod {
                after_gpu: 2,
                frame,
                stage: LendStagePod::BeforePasses(LendEncoderPod::D3d12(D3d12EncoderPod {
                    device: 0xaa,
                    command_list: 0xbb,
                })),
            },
            LendParametersPod {
                after_gpu: 3,
                frame,
                stage: LendStagePod::Pass {
                    layer_depth: 0.75,
                    pass: LendPassPod::Metal(MetalPassPod {
                        encoder: 0x11,
                        command_buffer: 0x22,
                        color_format: 80,
                        depth_format: 252,
                        stencil_format: 252,
                        sample_count: 4,
                    }),
                },
            },
            LendParametersPod {
                after_gpu: 4,
                frame,
                stage: LendStagePod::Pass {
                    layer_depth: 0.5,
                    pass: LendPassPod::Vulkan(VulkanPassPod {
                        context: vk_ctx,
                        command_buffer: 0x33,
                        render_pass: 0x44,
                        subpass: 1,
                        sample_count: 4,
                        color_format: 44,
                        depth_stencil_format: 129,
                    }),
                },
            },
            LendParametersPod {
                after_gpu: 5,
                frame,
                stage: LendStagePod::Pass {
                    layer_depth: 0.25,
                    pass: LendPassPod::OpenGl(OpenGlPassPod { framebuffer: 9, web_context: 10, web_framebuffer: 11 }),
                },
            },
            LendParametersPod {
                after_gpu: 6,
                frame,
                stage: LendStagePod::Pass {
                    layer_depth: 0.125,
                    pass: LendPassPod::WebGpu(WebGpuPassPod {
                        device: 12,
                        encoder: 13,
                        sample_count: 1,
                        color_format: "bgra8unorm".to_owned(),
                        depth_stencil_format: "depth24plus-stencil8".to_owned(),
                    }),
                },
            },
            LendParametersPod {
                after_gpu: 7,
                frame,
                stage: LendStagePod::Pass {
                    layer_depth: 0.9,
                    pass: LendPassPod::D3d12(D3d12PassPod {
                        device: 0x55,
                        command_list: 0x66,
                        render_target_view: 0x77,
                        depth_stencil_view: 0x88,
                        color_format: 87,
                        depth_stencil_format: 45,
                    }),
                },
            },
        ];

        for case in cases {
            let bytes = case.to_bytes().unwrap();
            assert_eq!(bytes.len(), LendParametersPod::BYTE_SIZE);
            assert_eq!(LendParametersPod::from_bytes(&bytes).unwrap(), case);
        }
    }

    #[test]
    fn guest_request_pods_and_bulk_slices_round_trip() {
        let eval_req = LayerEvaluateReqPod { evaluate_cx: 10, evaluated: 20, time_point_ns: Some(-42) };
        assert_eq!(LayerEvaluateReqPod::from_bytes(&eval_req.to_bytes()).unwrap(), eval_req);

        let tile_req = LayerCreateTileResourcesReqPod {
            tile_cx: 1,
            evaluated: 2,
            frame: 3,
            tile: 4,
            resources: 5,
            previous_tile_resources: 6,
            projection_variant: ProjectionVariantPod::GlobeStanding,
        };
        assert_eq!(LayerCreateTileResourcesReqPod::from_bytes(&tile_req.to_bytes()).unwrap(), tile_req);

        let prep_req = LayerPrepareReqPod {
            prepare_cx: 11,
            evaluated: 22,
            frame: 33,
            draws: 44,
            projection_variant: ProjectionVariantPod::MercatorStanding,
        };
        assert_eq!(LayerPrepareReqPod::from_bytes(&prep_req.to_bytes()).unwrap(), prep_req);

        let f64_pairs = [[37.5, -122.25], [f64::NAN, f64::NAN]];
        let decoded_f64 = decode_f64_pairs(&encode_f64_pairs(&f64_pairs)).unwrap();
        assert_eq!(decoded_f64[0], f64_pairs[0]);
        assert!(decoded_f64[1][0].is_nan() && decoded_f64[1][1].is_nan());

        let i16_pairs = [[-10, 8192], [0, 4096]];
        assert_eq!(decode_i16_pairs(&encode_i16_pairs(&i16_pairs)).unwrap(), i16_pairs);

        let u16s = [0u16, 1, 2, 65535];
        assert_eq!(decode_u16_slice(&encode_u16_slice(&u16s)).unwrap(), u16s);
    }

    #[test]
    fn wire_messages_round_trip() {
        let mesh = WireMeshDesc {
            program_handle: 42,
            projection_variant: WireProjectionVariant::Globe,
            extra_defines: vec!["FOO".to_owned()],
            paint_attributes_handle: Some(7),
            color_mode: WireColorMode::AlphaBlended,
            cull_face_mode: WireCullFaceMode {
                enabled: true,
                side: WireCullFaceSide::Back,
                winding: WireCullFaceWinding::Ccw,
            },
            draw_mode: WireDrawMode::Lines(2.5),
            vertex_bindings: vec![WireVertexBinding {
                buffer_handle: 9,
                stride: 16,
                first_vertex: 0,
                attributes: vec![WireVertexAttribute {
                    name: "a_pos".to_owned(),
                    format: WireAttributeFormat::Float2,
                    offset: 0,
                }],
            }],
            vertex_count: 100,
            instance_bindings: Vec::new(),
            indexes_handle: 10,
            ranges: vec![WireDrawRange {
                first_index: 0,
                index_count: 6,
                base_vertex: 0,
                first_instance: 0,
                instance_count: 1,
            }],
            texture_handles: vec![Some(11), None],
        };
        assert_eq!(decode_wire::<WireMeshDesc>(&encode_wire(&mesh).unwrap()).unwrap(), mesh);

        let expr_req = ExprEvalReq {
            overload_index: 1,
            args: vec![
                WireExprArg::Null,
                WireExprArg::Bool(true),
                WireExprArg::Number(3.25),
                WireExprArg::String("hi".to_owned()),
                WireExprArg::Color(WireColor { r: 1.0, g: 0.5, b: 0.0, a: 1.0 }),
                WireExprArg::ArrayJson("[1,2]".to_owned()),
                WireExprArg::ObjectJson(r#"{"a":1}"#.to_owned()),
            ],
            camera: Some(WireExprCamera {
                zoom: 5.0,
                center: WireLatLng { latitude: 1.0, longitude: 2.0 },
                is_globe: true,
                ..WireExprCamera::default()
            }),
            tile: Some(WireCanonicalTileId { z: 4, x: 5, y: 6 }),
        };
        assert_eq!(decode_wire::<ExprEvalReq>(&encode_wire(&expr_req).unwrap()).unwrap(), expr_req);

        let expr_reply = ExprEvalReply::Ok(WireExprValue::Json("[1,2,3]".to_owned()));
        assert_eq!(decode_wire::<ExprEvalReply>(&encode_wire(&expr_reply).unwrap()).unwrap(), expr_reply);
    }

    #[test]
    fn borrowed_wire_codecs_match_owned_wire_encoding() {
        let owned = ExprEvalReq {
            overload_index: 2,
            args: vec![
                WireExprArg::Null,
                WireExprArg::Bool(true),
                WireExprArg::Number(42.5),
                WireExprArg::String("Market St".to_owned()),
                WireExprArg::Color(WireColor { r: 0.2, g: 0.4, b: 0.6, a: 0.8 }),
                WireExprArg::ArrayJson("[1,2]".to_owned()),
                WireExprArg::ObjectJson(r#"{"k":1}"#.to_owned()),
            ],
            camera: Some(WireExprCamera { zoom: 14.0, is_globe: false, ..WireExprCamera::default() }),
            tile: Some(WireCanonicalTileId { z: 14, x: 2621, y: 6332 }),
        };
        let expected = encode_wire(&owned).unwrap();
        let mut streamed = Vec::new();
        encode_expr_eval_req_into(
            &mut streamed,
            owned.overload_index,
            owned.args.len(),
            |w| -> Result<(), ()> {
                WireExprArgRef::Null.write(w);
                WireExprArgRef::Bool(true).write(w);
                WireExprArgRef::Number(42.5).write(w);
                WireExprArgRef::String("Market St").write(w);
                WireExprArgRef::Color(WireColor { r: 0.2, g: 0.4, b: 0.6, a: 0.8 }).write(w);
                WireExprArgRef::ArrayJson("[1,2]").write(w);
                WireExprArgRef::ObjectJson(r#"{"k":1}"#).write(w);
                Ok(())
            },
            owned.camera,
            owned.tile,
        )
        .unwrap()
        .unwrap();
        assert_eq!(streamed, expected);

        decode_expr_eval_req_borrowed(&streamed, |meta, args| {
            assert_eq!(meta.overload_index, 2);
            assert_eq!(meta.camera, owned.camera);
            assert_eq!(meta.tile, owned.tile);
            assert_eq!(args.len(), 7);
            assert_eq!(args[3], WireExprArgRef::String("Market St"));
            assert_eq!(args[5], WireExprArgRef::ArrayJson("[1,2]"));
            assert_eq!(args[6], WireExprArgRef::ObjectJson(r#"{"k":1}"#));
        })
        .unwrap();

        let binder = BinderInterpReq { layer_id: "poi-ngon".to_owned(), paint_slot: 3, zoom: 14.5 };
        let mut binder_buf = Vec::new();
        encode_binder_interp_req_into(&mut binder_buf, "poi-ngon", 3, 14.5).unwrap();
        assert_eq!(binder_buf, encode_wire(&binder).unwrap());
        assert_eq!(decode_binder_interp_req_borrowed(&binder_buf).unwrap(), ("poi-ngon", 3, 14.5));

        let set_block = DrawsSetBlockReq { target_handle: Some(7), program_handle: 9, buffer_name: "props".to_owned() };
        let mut block_buf = Vec::new();
        encode_draws_set_block_req_into(&mut block_buf, Some(7), 9, "props").unwrap();
        assert_eq!(block_buf, encode_wire(&set_block).unwrap());
        assert_eq!(decode_draws_set_block_req_borrowed(&block_buf).unwrap(), (Some(7), 9, "props"));

        let push = DrawsPushReq {
            target_handle: None,
            mesh_handle: 11,
            tile: None,
            options: WireDrawOptions {
                order: 2,
                opaque: false,
                depth: WireDepthMode::Layer { sub_layer: 1, write: true },
                clip: true,
            },
            block_lengths: vec![4, 2],
        };
        let mut push_buf = Vec::new();
        encode_draws_push_req_into(&mut push_buf, None, 11, None, push.options, &[b"abcd", b"ef"]).unwrap();
        assert_eq!(push_buf, encode_wire(&push).unwrap());
        decode_draws_push_borrowed(&push_buf, b"abcdef", |target, mesh, tile, opts, slices| {
            assert_eq!(target, None);
            assert_eq!(mesh, 11);
            assert_eq!(tile, None);
            assert_eq!(opts, push.options);
            assert_eq!(slices, &[&b"abcd"[..], &b"ef"[..]]);
        })
        .unwrap();
    }

    #[test]
    fn decode_program_desc_and_opengl_lend_match_full_codecs() {
        let desc = ProgramDescJson {
            name: "p".to_owned(),
            wgsl: Some(WgslSourceJson { vertex: "v".to_owned(), fragment: "f".to_owned(), prelude: "pr".to_owned() }),
            msl: Some(MslSourceJson {
                vertex_main_function: "vm".to_owned(),
                fragment_main_function: "fm".to_owned(),
                source: "src".to_owned(),
                fast_math: true,
            }),
            glsl: Some(GlslSourceJson { vertex: "gv".to_owned(), fragment: "gf".to_owned() }),
            glsl_es: Some(GlslEsSourceJson {
                vertex: "ev".to_owned(),
                fragment: "ef".to_owned(),
                member_precisions: vec![GlslEsMemberPrecisionJson {
                    block_name: "b".to_owned(),
                    precision: GlslPrecisionJson::High,
                    member_names: vec!["m".to_owned()],
                }],
                attribute_precisions: vec![GlslEsAttributePrecisionJson {
                    precision: GlslPrecisionJson::Medium,
                    attribute_names: vec!["a".to_owned()],
                }],
                highp_samplers: vec!["s".to_owned()],
            }),
            ..ProgramDescJson::default()
        };
        let encoded = encode_descriptor(&desc).unwrap();
        let webgpu = decode_program_desc::<true, false>(&encoded).unwrap();
        assert_eq!(webgpu.wgsl, desc.wgsl);
        assert_eq!(webgpu.msl, None);
        assert_eq!(webgpu.glsl, None);
        assert_eq!(webgpu.glsl_es, None);

        let gl = decode_program_desc::<false, true>(&encoded).unwrap();
        assert_eq!(gl.wgsl, None);
        assert_eq!(gl.msl, None);
        assert_eq!(gl.glsl, None);
        assert_eq!(gl.glsl_es, desc.glsl_es);

        let frame = LendFramePod {
            center_latitude: 1.0,
            center_longitude: 2.0,
            zoom: 3.0,
            bearing_deg: 4.0,
            pitch_deg: 5.0,
            projection_matrix: [[1.0; 4]; 4],
            near_distance: 0.1,
            far_distance: 100.0,
            far_depth: 1.0,
            width: 800,
            height: 600,
            clip_depth_zero_to_one: true,
            globe: false,
        };
        let enc_pod = LendParametersPod {
            after_gpu: 42,
            frame,
            stage: LendStagePod::BeforePasses(LendEncoderPod::OpenGl(OpenGlEncoderPod { web_context: 7 })),
        };
        assert_eq!(LendParametersPod::to_opengl_bytes(42, &frame, None, 7), enc_pod.to_bytes().unwrap());

        let gl_pass = OpenGlPassPod { framebuffer: 1, web_context: 2, web_framebuffer: 3 };
        let pass_pod = LendParametersPod {
            after_gpu: 99,
            frame,
            stage: LendStagePod::Pass { pass: LendPassPod::OpenGl(gl_pass), layer_depth: 0.5 },
        };
        assert_eq!(
            LendParametersPod::to_opengl_bytes(99, &frame, Some((0.5, gl_pass)), 0),
            pass_pod.to_bytes().unwrap()
        );
    }
}
