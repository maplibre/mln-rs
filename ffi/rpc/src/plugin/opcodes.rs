//! The two directions of the plugin protocol have separate opcode spaces.

use super::render::RenderBatch;
use super::{descriptor, wire};
use crate::Procedure;

/// Where the Wasm guest finds a callback and whether it returns a new object.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Registration,
    CreateObject,
    Object,
    CreateChild,
    ReleaseObject,
    ReleaseRegistration,
    GpuEnd,
}

/// Decode the declared input and erase the reply type only after checking it
/// against the same procedure. A registration may implement a subset.
#[macro_export]
macro_rules! dispatch_plugin {
    ($module:ident, $space:ident, $opcode:expr, $request:expr, $payload:expr, $error:path;
        $($op:ident($input:pat) => $body:expr,)* $( _ => $fallback:expr, )?
    ) => {{
        match $opcode {
            $($space::$op => {
                let $input = $crate::plugin::$module::input::$op($request, $payload).map_err($error)?;
                ($body).map(|reply| reply.erase($crate::plugin::$module::$op))
            })*
            $( _ => $fallback, )?
        }
    }};
}

fn check_payload(payload: &[u8], allowed: bool) -> Result<(), crate::AbiError> {
    if !allowed && !payload.is_empty() {
        return Err(crate::AbiError::InvalidValue("unexpected bulk input"));
    }
    Ok(())
}

macro_rules! opcodes {
    (@input $op:ident, $input:ty $(, $bulk:ident)?) => {
        pub fn $op(request: &[u8], payload: &[u8]) -> Result<$input, crate::AbiError> {
            check_payload(payload, opcodes!(@bulk $($bulk)?))?;
            crate::decode_wire(request)
        }
    };
    (@input $op:ident, $input:ty [borrowed] $(, $bulk:ident)?) => {
        pub fn $op<'a>(request: &'a [u8], payload: &[u8]) -> Result<&'a [u8], crate::AbiError> {
            check_payload(payload, opcodes!(@bulk $($bulk)?))?;
            Ok(request)
        }
    };
    (@bulk) => { false };
    (@bulk payload) => { true };
    (@global) => { false };
    (@global Global) => { true };
    (@route HostOp, $($op:ident $($global:ident)?;)*) => {
        pub fn validate_receiver(self, handle: u64) -> Result<(), crate::AbiError> {
            let global = match self { $(Self::$op => opcodes!(@global $($global)?),)* };
            if (handle == 0) != global {
                return Err(crate::AbiError::InvalidValue("invalid plugin receiver"));
            }
            Ok(())
        }
    };
    (@route GuestOp, $($op:ident $route:ident;)*) => {
        #[must_use]
        pub const fn route(self) -> Route {
            match self { $(Self::$op => Route::$route,)* }
        }
    };
    ($(#[$attr:meta])* pub enum $name:ident, $module:ident {
        $($(#[doc = $doc:literal])* $code:literal $op:ident($input:ty $([$mode:ident])? $(, $bulk:ident)?) -> $output:ty $(=> $route:ident)?;)*
    }) => {
        $(#[$attr])*
        #[repr(u32)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $($(#[doc = $doc])* $op = $code,)* }

        impl $name {
            opcodes!(@route $name, $($op $($route)?;)*);
            pub const ALL: &[Self] = &[$(Self::$op,)*];

            #[must_use]
            pub const fn as_u32(self) -> u32 { self as u32 }

            #[must_use]
            pub const fn from_u32(raw: u32) -> Option<Self> {
                match raw {
                    $($code => Some(Self::$op),)*
                    _ => None,
                }
            }

            pub const DECLARATIONS: &[(&str, u32, &str)] = &[
                $((stringify!($op), $code, concat!($($doc,)*)),)*
            ];
        }

        #[allow(non_upper_case_globals, reason = "typed procedures share the opcode variant's spelling")]
        pub mod $module {
            use super::*;
            #[allow(non_snake_case, reason="decoder and procedure share the opcode name")]
            pub mod input {
                use super::*;
                $(opcodes!(@input $op, $input $([$mode])? $(, $bulk)?);)*
            }
            $($(#[doc = $doc])* pub const $op: Procedure<$name, $input, $output> = Procedure::new($name::$op);)*
        }
    };
}

opcodes! {
    /// Guest-to-host RPC opcodes (`MLN_PLUGIN_HOST_OP_*` in `maplibre_plugin_abi.h`).
    pub enum HostOp, host {
        // 0x0000: Registration & global
        0x0001 RegisterLayer(descriptor::LayerDesc, payload) -> u64 => Global;
        0x0002 RegisterExpression(descriptor::ExprFunctionDesc, payload) -> u64 => Global;
        0x0003 RegisterProjection(descriptor::ProjectionDesc, payload) -> u64 => Global;
        0x0004 RegisterMember(descriptor::MemberDesc, payload) -> u64 => Global;
        0x0006 RegisterFeatureTransform(descriptor::FeatureTransformDesc, payload) -> u64 => Global;
        0x0007 RegisterSprite(String, payload) -> u64 => Global;
        0x0010 ClockNowNs(()) -> i64 => Global;

        // 0x0100: Shader programs & ground-height caches
        /// The program descriptor carries the offline compiler's SPIR-V pack as binary bytes.
        0x0101 ProgramCreate(descriptor::ProgramDesc) -> u64 => Global;
        0x0102 ProgramRelease(()) -> ();
        0x0103 ProgramBufferId(wire::NameReq) -> wire::U32Reply;
        0x0104 ProgramTextureSlot(wire::NameReq) -> wire::U32Reply;
        /// `handle` is the borrowed resources handle of a tile or prepare call.
        0x0105 GroundHeightsCreate(()) -> u64;
        0x0106 GroundHeightsRelease(()) -> ();

        // 0x0200: EvaluatedLayer & EvaluateCx
        0x0201 EvaluatedSnapshot(()) -> wire::EvaluatedSnapshot;
        0x0204 EvaluateCxEvalExpr(wire::EvalCompiledExprReq) -> wire::CompiledExprValue;

        // 0x0300: View & Frame
        0x0301 ViewInfo(()) -> wire::WireViewInfo;
        0x0302 ViewEyeWorld(()) -> [f64; 3];
        0x0303 ViewWorldFromLatLng(wire::WireLatLng) -> (f64, f64);
        0x0304 ViewLatLngNearCenter(wire::WireLatLng) -> wire::WireLatLng;
        0x0305 ViewGroundMetersPerWorldUnit(wire::WireLatLng) -> f64;
        0x0306 ViewWorldCopies(()) -> Vec<i16>;
        0x0307 ViewProjectTilePoint(wire::ProjectTilePointReq) -> wire::WireProjectedPoint;
        0x0308 ViewMapAlignedScaleAt(wire::TilePointF64Req) -> f64;
        0x0309 ViewGlobeExtrudeScale(wire::WireTileId) -> f32;
        0x030A ViewTileUnitTranslation(wire::TileUnitTranslationReq) -> wire::WireVec2;
        0x030B ViewTileGroundFrame(wire::TilePointF64Req) -> Option<wire::WireGroundFrame>;
        0x030C ViewHeightMetersPerWorldUnit(()) -> f64;
        0x0311 FrameTileProjections(wire::TileProjections) -> Vec<wire::WireProjectionUbo>;
        0x0312 FrameCameraRelativeProjection(wire::CameraRelativeProjectionReq) -> [f32; 16];
        0x0313 FrameGroundHeight(wire::GroundHeightF32Req) -> f32;
        0x0314 FrameGroundDepthTexture(()) -> Option<wire::TextureInfoReply>;
        0x0315 FrameCollisionShapes(()) -> Vec<wire::WireCollisionShape>;
        0x0317 FrameShadowMapTexture(()) -> wire::TextureInfoReply;
        0x0318 FrameShadowCasterProjection(wire::TileProjectionReq) -> wire::WireProjectionUbo;
        0x0319 FrameShadowTileReceiver(wire::TileProjectionReq) -> wire::WireShadowTileReceiver;

        // 0x0400: Tile & TileGeometry
        0x0402 TileGeometryVertices(wire::U32Req) -> Option<u64>;
        0x0403 TileGeometryIndexes(wire::U32Req) -> Option<u64>;
        0x0404 TilePaintAttributes(wire::TilePaintAttributesReq, payload) -> Option<u64>;
        0x0405 TileRasterInfo(()) -> Option<wire::RasterTileMeta>;
        0x0406 TileResource(wire::U32Req) -> Option<wire::LoadedResourceMeta>;
        0x0407 TilePlacementStates(()) -> Vec<wire::WirePlacementItemState>;
        0x0410 TileGeometryInfo(()) -> wire::TileGeometryInfoReply;
        0x0411 TileGeometryBinders(wire::BinderQuery) -> Vec<wire::BinderValue>;

        // 0x0500: UpdateCx, PrepareCx & PaintResources
        0x0501 UpdateCxTiles(()) -> Vec<wire::TileSnapshot>;
        0x0502 UpdateCxPickTiles(Vec<wire::WireTileId>) -> ();
        0x0503 UpdateCxSetElevationBounds((f32, f32)) -> ();
        0x0513 PrepareCxStyleImage(wire::StyleImageReq) -> Option<wire::WireStyleImageInfo>;
        0x0514 PrepareCxReadSharedTarget(wire::NameReq) -> Option<wire::TextureInfoReply>;
        0x0515 PrepareCxSharedTargetInfo(wire::NameReq) -> Option<wire::WireSharedTargetInfo>;
        0x0516 PrepareCxRequestRepaint(Option<u64>) -> ();
        0x0517 PaintResource(wire::U32Req) -> Option<wire::LoadedResourceMeta>;
        0x0518 PrepareCxStyleImageTexture(wire::NameReq) -> Option<wire::TextureInfoReply>;

        // 0x0600: TileBuildCx
        0x0601 TileBuildCxInfo(()) -> wire::TileBuildCxInfoReply;
        /// Evaluate a uniform, a selected feature, or a column of the current feature batch.
        0x0602 TileBuildCxEvalLayout(wire::TileBuildEvalLayoutReq) -> wire::LayoutColumn;
        0x0605 TileBuildCxFeatures(u32) -> wire::FeatureBatch;
        0x0606 TileBuildCxApply(Vec<wire::FeatureCommand> [borrowed]) -> ();
        0x0609 TileBuildCxDependOnImage(wire::NameReq) -> ();
        /// Batched ground frames for tile points. `payload` holds packed little-endian `int16_t[2]` tile points (`(x, y)` in tile units); the reply `payload` holds one packed little-endian `float[4]` (`[east_x, east_y, north_x, north_y]` in tile units per meter) per point, or four NaNs where the projection has no frame.
        0x060A TileBuildCxGroundFrames((), payload) -> ();

        // 0x0700: GPU Resources & handle lifecycle
        0x0701 ResourcesCreateVertices(wire::CreateVerticesReq, payload) -> u64;
        0x0702 ResourcesUpdateVertices(wire::HandleReq, payload) -> wire::BoolReply;
        0x0703 ResourcesCreateIndexes((), payload) -> u64;
        0x0704 ResourcesQuadIndexes(()) -> u64;
        0x0705 ResourcesCreateTexture(wire::CreateTextureReq) -> wire::TextureInfoReply;
        0x0706 ResourcesWriteTexture(wire::WriteTextureReq, payload) -> ();
        0x0707 ResourcesCreateTarget(wire::CreateTargetReq) -> u64;
        0x0708 ResourcesTargetSetSize(wire::TargetSetSizeReq) -> ();
        0x0709 ResourcesTargetHolds(wire::HandleReq) -> wire::BoolReply;
        0x070A TargetTexture(()) -> Option<wire::TextureInfoReply>;
        0x070B ResourcesCreateMesh(wire::WireMeshDesc) -> wire::MeshInfoReply;
        0x0710 TextureClone(()) -> wire::TextureInfoReply;
        0x0711 VertexBufferRelease(()) -> ();
        0x0712 IndexBufferRelease(()) -> ();
        0x0713 TextureRelease(()) -> ();
        0x0714 TargetRelease(()) -> ();
        0x0715 PaintAttributesRelease(()) -> ();
        0x0716 MeshRelease(()) -> ();

        // 0x0800: Draws, DrawGroup & AfterGpu
        0x0801 RenderBatch(RenderBatch [borrowed], payload) -> () => Global;
        0x0804 DrawsLend(wire::WireLendAt) -> ();
        0x0810 AfterGpuClone(()) -> u64;
        0x0811 AfterGpuRelease(()) -> ();
        0x0812 AfterGpuPush(u64, payload) -> ();

        // 0x0900: Decoded resources
        0x0901 ResourceBuilderSetLayout((), payload) -> ();
        0x0902 ResourceBuilderAddBuffer((), payload) -> wire::U32Reply;
        0x0903 ResourceBuilderAddEncodedImage(wire::WireImageAlpha, payload) -> wire::U32Reply;
        0x0911 LoadedResourceBuffer(wire::U32Req) -> wire::BoolReply;
        0x0912 LoadedResourceImage(wire::U32Req) -> Option<wire::DecodedImageMeta>;
        0x0913 LoadedResourceDowngrade(()) -> u64;
        0x0914 LoadedResourceRelease(()) -> ();
        0x0915 WeakResourceIsAlive(()) -> wire::BoolReply;
        0x0916 WeakResourceRelease(()) -> ();

        // 0x0A00: Rendered-feature queries (HitCx & FrameQueryCx)
        0x0A03 HitCxEvalProperty(wire::HitEvalPropertyReq) -> wire::PropertyValueReply;
        0x0A04 HitCxGroundHeight(wire::WirePointI16) -> f64;
        0x0A05 HitCxTranslatedQueryGeometry(wire::HitTranslatedGeometryReq) -> ();
        0x0A06 HitCxPlaneGeometry(wire::HitPlaneGeometryReq) -> ();
        0x0A07 HitCxViewportPoint(wire::HitPoint3Req) -> Option<wire::WireVec2>;
        0x0A08 HitCxMapAlignedScaleAt((f64, f64)) -> f64;
        0x0A09 HitCxPitchScaledSize(wire::HitPitchScaledSizeReq) -> f32;
        0x0A0A HitCxShows(wire::HitPoint3Req) -> wire::BoolReply;
        0x0A11 FrameQueryCxGroundHeight(wire::GroundHeightF32Req) -> f32;
        0x0A12 FrameQueryCxGroundVisibility(wire::GroundVisibilityReq) -> f64;
        0x0A13 FrameQueryCxPushFeatureJson((), payload) -> ();
        0x0A14 FrameQueryCxPushPointFeature(wire::WireLatLng) -> ();

        // 0x0B00: Style extensions (ExprCompileCx, StyleView & FeatureTransform)
        0x0B01 ExprCompile(wire::ExprCompileReq, payload) -> u64;
        0x0B02 CompiledExprRelease(()) -> ();
        0x0B30 TransformPlanAttach(wire::TransformPlanAttachReq, payload) -> ();
        0x0B40 TransformCxInfo(()) -> wire::TransformCxInfoReply;
        0x0B41 TransformCxLoadFeature(wire::U32Req) -> wire::WireTransformFeatureInfo;
        0x0B42 TransformCxFeatureRing(wire::U32Req) -> ();
        0x0B43 TransformCxLoadAuxFeature(wire::U32Req) -> wire::WireTransformFeatureInfo;
        0x0B44 TransformCxAuxFeatureRing(wire::U32Req) -> ();
        0x0B50 TransformBuilderDropFeature(wire::U32Req) -> ();
        0x0B51 TransformBuilderReplaceGeometry(wire::TransformBuilderReplaceGeometryReq, payload) -> ();
    }
}

opcodes! {
    /// Host-to-guest RPC opcodes (`MLN_PLUGIN_GUEST_OP_*` in `maplibre_plugin_abi.h`).
    pub enum GuestOp, guest {
        // 0x0000: Registration lifecycle
        0x0001 ReleaseRegistration(()) -> () => ReleaseRegistration;

        // 0x0100: LayerPlugin & LayerInstance
        /// Evaluated layer handle. Reply with an instance handle, or empty for zero.
        0x0101 LayerCreateInstance(u64) -> u64 => CreateObject;
        0x0102 LayerDestroyInstance(()) -> () => ReleaseObject;
        /// Evaluation context and evaluated layer handles, then an optional i64 time in nanoseconds. Reply with `mln_plugin_write_evaluation()`.
        0x0103 LayerEvaluate(wire::LayerEvaluate) -> mln_plugin::Evaluation => Object;
        /// Evaluated layer handle. Reply with a duration in nanoseconds as u64.
        0x0104 LayerTileFadeNs(u64) -> u64 => Registration;
        0x0105 LayerUpdate(wire::LayerUpdate) -> () => Object;
        0x0106 LayerCreateTileResources(wire::CreateTileResources) -> u64 => CreateChild;
        0x0107 LayerDestroyTileResources(()) -> () => ReleaseObject;
        0x0108 LayerPrepare(wire::LayerPrepare) -> RenderBatch => Object;
        /// A wire build-context handle. Returns a tile geometry batch and its stream bytes.
        0x0109 LayerBuildTileGeometry(u64) -> wire::TileGeometryBatch => Registration;
        0x010A LayerDecodeResource(wire::DecodeResourceReq, payload) -> () => Registration;
        /// Geometry and evaluated layer handles. Reply with an f32 radius.
        0x010B LayerQueryRadius((u64, u64)) -> f32 => Registration;
        /// Tile hit test with all geometry.
        0x010C LayerHit(wire::HitSnapshot) -> wire::LayerHitReply => Object;
        /// Frame hit test with screen geometry.
        0x010D LayerHitFrame(wire::FrameQuerySnapshot) -> () => Object;
        /// Empty request. The payload lends an `mln_plugin_lend_parameters`.
        0x010E LayerLend((), payload) -> () => Object;
        /// One `mln_plugin_gpu_end` tag.
        0x010F GpuEnd(wire::WireGpuEnd) -> () => GpuEnd;

        // 0x0200: ExpressionPlugin
        0x0201 ExprEval(wire::ExprEvalReq [borrowed]) -> wire::ExprEvalReply => Registration;

        // 0x0300: ProjectionPlugin
        0x0301 ProjectionForward((), payload) -> () => Registration;
        0x0302 ProjectionInverse((), payload) -> () => Registration;

        // 0x0400: StyleMember & FeatureTransform
        /// Compile context handle. Reply with a member value handle.
        0x0401 MemberParse(u64, payload) -> u64 => CreateObject;
        0x0402 MemberDestroyValue(()) -> () => ReleaseObject;
        /// Style data and a borrowed transform planner.
        0x0404 FeatureTransformPlan((wire::StyleSnapshot, u64)) -> () => Registration;
        /// Transform context and builder handles.
        0x0405 FeatureTransformRun((u64, u64)) -> () => Registration;

        // 0x0500: SpritePlugin
        0x0501 SpritePrepare(wire::WireSpriteRequest, payload) -> wire::WireSpriteInfo => Registration;
        0x0502 SpriteCreateInstance(wire::WireSpriteInfo, payload) -> u64 => CreateObject;
        0x0503 SpriteRender(wire::SpriteRenderReq) -> Option<u64> => Object;
        0x0504 SpriteDestroyInstance(()) -> () => ReleaseObject;
    }
}
