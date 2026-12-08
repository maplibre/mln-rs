//! Layer type validation, registration, and `DynamicLayerHandler` /
//! `DynamicLayerInstance` RPC bridge over `mln_plugin_abi`.

use std::any::Any;
use std::sync::{Arc, Weak};
use std::time::Duration;

use mln_engine::draw::{Draws, LendAt, Lent, Pass};
use mln_engine::layer::dynamic::{
    DynamicBucket, DynamicBuildCx, DynamicEvaluateCx, DynamicEvaluatedLayer, DynamicFrameQuery, DynamicFrameTile,
    DynamicLayerConfig, DynamicLayerHandler, DynamicLayerInstance, DynamicLayerType, DynamicLayerValues,
    DynamicPrepareCx, DynamicTileCx, DynamicUpdateCx,
};
use mln_engine::layer::layer_resource::ResourceDecodeBuilder;
use mln_engine::layer::{DynamicPlacementParams, Evaluation, Hit, OnTerrain, QueryRegion, TileOrder};
use mln_engine::placement::Overlap;
use mln_engine::tile::feature::Feature;
#[cfg(not(all(target_family = "wasm", not(feature = "gl"))))]
use mln_gfx::gpu::ClipDepthRange;
use mln_plugin_abi::json::{
    LayerDescJson, PropertyDefaultJson, PropertyDescJson, PropertyScopeJson, ResourceUseFlagJson, TerrainModeJson,
    TileOrderJson,
};
use mln_plugin_abi::pod::{
    EvaluationResultPod, LayerBuildTileGeometryReqPod, LayerCreateInstanceReqPod, LayerCreateTileResourcesReqPod,
    LayerEvaluateReqPod, LayerHitFrameReqPod, LayerHitReqPod, LayerPrepareReqPod, LayerQueryRadiusReqPod,
    LayerUpdateReqPod, OverlapModePod,
};
#[cfg(not(target_family = "wasm"))]
use mln_plugin_abi::pod::{LendEncoderPod, LendFramePod, LendParametersPod, LendPassPod, LendStagePod};
#[cfg(all(target_family = "wasm", feature = "gl"))]
use mln_plugin_abi::pod::{LendFramePod, LendParametersPod, OpenGlPassPod};
use mln_plugin_abi::wire::{DecodeResourceReq, LayerHitReply};
use mln_plugin_abi::{GuestOp, decode_descriptor, decode_wire, encode_wire, pod};
use mln_style::color::Color;
use mln_style::error::Error as StyleError;
use mln_style::feature::{FeatureState, GeometryCollection, GeometryTileFeature};
use mln_style::geo::LatLng;
use mln_style::layer::dynamic::{
    DynamicDefault, DynamicLayerDesc, DynamicPropertyDesc, DynamicStyleLayerType, MAX_DYNAMIC_DATA_DRIVEN_PAINT,
    MAX_DYNAMIC_PROPERTIES, ResourceSpec, ResourceUse,
};
use mln_style::layer::{LayerTypeInfo, PropertyScope, SourceKind};
use mln_style::types::Rotation;

use crate::error::Error;
use crate::log_target;
use crate::plugin_host::context::{HostBuildCx, HostEvaluateCx, HostPrepareCx, HostTileCx, HostUpdateCx};
use crate::plugin_host::query::{HostFrameQueryCx, HostHitCx};
use crate::plugin_host::resources::HostDraws;
use crate::plugin_host::{
    BorrowedEntry, BorrowedKind, CallScope, GuestTarget, HandleOwner, HostReply, abi_error,
    from_projection_variant_pod, instant_to_ns, join_invalid_arg, next_handle, parse_registration_target,
    passes_from_flags, to_layer_input, to_translate_anchor_pod, validate_color, with_registration,
};

// ---------------------------------------------------------------------------
// Per-tile state wrapper (leak-proof Drop & reuse)
// ---------------------------------------------------------------------------

pub(crate) struct PluginTileState {
    pub(crate) handle: u64,
    target: Arc<GuestTarget>,
}

impl Drop for PluginTileState {
    fn drop(&mut self) {
        if self.handle != 0 && !crate::process_exit::exiting() {
            crate::export::catch_and_log(|| {
                let _ = self.target.invoke_isolated_void(GuestOp::LayerDestroyTileResources, self.handle, &[], &[]);
            });
        }
    }
}

// ---------------------------------------------------------------------------
// DynamicLayerHandler / DynamicLayerInstance bridge
// ---------------------------------------------------------------------------

struct PluginLayerHandler {
    name: &'static str,
    registration_id: u64,
    target: Weak<GuestTarget>,
}

impl PluginLayerHandler {
    fn snapshot_binding(&self) -> Option<(u64, Arc<GuestTarget>)> {
        Some((self.registration_id, self.target.upgrade()?))
    }
}

struct PluginLayerInstance {
    name: &'static str,
    instance_handle: u64,
    target: Arc<GuestTarget>,
    warned_unsupported_lend: bool,
}

impl Drop for PluginLayerInstance {
    fn drop(&mut self) {
        if !crate::process_exit::exiting() {
            crate::export::catch_and_log(|| {
                let _ = self.target.invoke_isolated_void(GuestOp::LayerDestroyInstance, self.instance_handle, &[], &[]);
            });
        }
    }
}

/// Fallback instance returned if a plugin's `LayerCreateInstance` fails.
struct DisabledLayerInstance;

impl DynamicLayerInstance for DisabledLayerInstance {
    fn evaluate(&mut self, _cx: &mut DynamicEvaluateCx<'_>) -> Evaluation {
        Evaluation::NONE
    }
}

impl DynamicLayerHandler for PluginLayerHandler {
    fn create_instance(&self, values: &DynamicLayerValues) -> Box<dyn DynamicLayerInstance> {
        let Some((registration_id, target)) = self.snapshot_binding() else {
            return Box::new(DisabledLayerInstance);
        };
        let scope = CallScope::enter();
        let evaluated = scope.register(BorrowedEntry::const_ptr(
            BorrowedKind::EvaluatedLayer,
            core::ptr::from_ref(values.evaluated.as_ref()),
        ));
        let req = LayerCreateInstanceReqPod { evaluated }.to_bytes();
        let instance_handle =
            match target.invoke_scoped_u64(&scope, GuestOp::LayerCreateInstance, registration_id, &req, &[]) {
                Ok(h) => h,
                Err(err) => {
                    #[cfg(target_family = "wasm")]
                    mln_engine::log_error!(
                        target: log_target::GENERAL,
                        layer_type = self.name,
                        status = err.status(),
                        "create_instance failed"
                    );
                    #[cfg(not(target_family = "wasm"))]
                    mln_engine::log_error!(
                        target: log_target::GENERAL,
                        layer_type = self.name,
                        status = err.status(),
                        error = err.message(),
                        "plugin layer create_instance failed; disabling layer instance"
                    );
                    return Box::new(DisabledLayerInstance);
                }
            };
        drop(scope);
        Box::new(PluginLayerInstance { name: self.name, instance_handle, target, warned_unsupported_lend: false })
    }

    fn tile_fade(&self, layer: &DynamicEvaluatedLayer) -> Duration {
        let Some((registration_id, target)) = self.snapshot_binding() else {
            return Duration::ZERO;
        };
        let scope = CallScope::enter();
        let evaluated =
            scope.register(BorrowedEntry::const_ptr(BorrowedKind::EvaluatedLayer, core::ptr::from_ref(layer)));
        let req = pod::encode_u64(evaluated);
        let ns = target.invoke_scoped_u64(&scope, GuestOp::LayerTileFadeNs, registration_id, &req, &[]).unwrap_or(0);
        drop(scope);
        Duration::from_nanos(ns)
    }

    fn build_bucket(&self, cx: &mut DynamicBuildCx<'_>) -> Result<Option<DynamicBucket>, StyleError> {
        let Some((registration_id, target)) = self.snapshot_binding() else {
            #[cfg(target_family = "wasm")]
            return Err(StyleError::failed("plugin released"));
            #[cfg(not(target_family = "wasm"))]
            return Err(StyleError::failed(format!("plugin layer '{}' owner has been released", self.name)));
        };
        let mut host_cx = HostBuildCx::new(cx)?;
        let mut bucket = DynamicBucket::default();
        let scope = CallScope::enter();
        let build_cx = scope.register(BorrowedEntry::mut_ptr(BorrowedKind::TileBuildCx, &raw mut host_cx));
        let geometry_builder =
            scope.register(BorrowedEntry::mut_ptr(BorrowedKind::TileGeometryBuilder, &raw mut bucket));
        let req = LayerBuildTileGeometryReqPod { build_cx, geometry_builder }.to_bytes();
        let outcome = target.invoke_scoped_void(&scope, GuestOp::LayerBuildTileGeometry, registration_id, &req, &[]);
        drop(scope);
        bucket.draw_resources = host_cx.take_draw_resources();
        drop(host_cx);
        if let Err(err) = outcome {
            #[cfg(target_family = "wasm")]
            return Err(StyleError::failed(err.message()));
            #[cfg(not(target_family = "wasm"))]
            return Err(StyleError::failed(format!(
                "plugin layer '{}' build_tile_geometry failed: {}",
                self.name,
                err.message()
            )));
        }
        if bucket.is_empty() {
            return Ok(None);
        }
        bucket.binders = cx.take_binders();
        Ok(Some(bucket))
    }

    fn decode_resource(
        &self,
        kind: u32,
        url: &str,
        bytes: &[u8],
        out: &mut ResourceDecodeBuilder,
    ) -> Result<(), StyleError> {
        let Some((registration_id, target)) = self.snapshot_binding() else {
            #[cfg(target_family = "wasm")]
            return Err(StyleError::failed("plugin released"));
            #[cfg(not(target_family = "wasm"))]
            return Err(StyleError::failed(format!("plugin layer '{}' owner has been released", self.name)));
        };
        let scope = CallScope::enter();
        let builder_handle =
            scope.register(BorrowedEntry::mut_ptr(BorrowedKind::ResourceBuilder, core::ptr::from_mut(out)));
        let req = DecodeResourceReq { kind, url: url.to_owned(), builder_handle };
        let req_bytes = encode_wire(&req).map_err(|err| {
            #[cfg(target_family = "wasm")]
            {
                let _ = err;
                StyleError::failed("abi error")
            }
            #[cfg(not(target_family = "wasm"))]
            {
                StyleError::failed(err.to_string())
            }
        })?;
        let outcome =
            target.invoke_scoped_void(&scope, GuestOp::LayerDecodeResource, registration_id, &req_bytes, bytes);
        drop(scope);
        match outcome {
            Ok(()) => Ok(()),
            Err(err) => {
                #[cfg(target_family = "wasm")]
                return Err(StyleError::failed(err.message()));
                #[cfg(not(target_family = "wasm"))]
                return Err(StyleError::failed(format!(
                    "plugin layer '{}' decode_resource failed: {}",
                    self.name,
                    err.message()
                )));
            }
        }
    }

    fn query_radius(&self, bucket: &DynamicBucket, layer: &DynamicEvaluatedLayer) -> f32 {
        let Some((registration_id, target)) = self.snapshot_binding() else {
            return 0.0;
        };
        let scope = CallScope::enter();
        let geometry =
            scope.register(BorrowedEntry::const_ptr(BorrowedKind::TileGeometry, core::ptr::from_ref(bucket)));
        let evaluated =
            scope.register(BorrowedEntry::const_ptr(BorrowedKind::EvaluatedLayer, core::ptr::from_ref(layer)));
        let req = LayerQueryRadiusReqPod { geometry, evaluated }.to_bytes();
        let Ok(radius) =
            target.invoke_scoped_with(&scope, GuestOp::LayerQueryRadius, registration_id, &req, &[], |reply, _| {
                Ok(if reply.is_empty() { 0.0 } else { pod::decode_f32(reply).unwrap_or(0.0) })
            })
        else {
            return 0.0;
        };
        drop(scope);
        radius
    }
}

impl DynamicLayerInstance for PluginLayerInstance {
    fn evaluate(&mut self, cx: &mut DynamicEvaluateCx<'_>) -> Evaluation {
        let time_point = cx.time_point();
        let host_cx = HostEvaluateCx { evaluated: cx.evaluated, parameters: cx.parameters, time_point };
        let scope = CallScope::enter();
        let evaluate_cx = scope.register(BorrowedEntry::const_ptr(BorrowedKind::EvaluateCx, &raw const host_cx));
        let evaluated =
            scope.register(BorrowedEntry::const_ptr(BorrowedKind::EvaluatedLayer, core::ptr::from_ref(cx.evaluated)));
        let req =
            LayerEvaluateReqPod { evaluate_cx, evaluated, time_point_ns: time_point.map(instant_to_ns) }.to_bytes();
        let Ok(out) = self.target.invoke_scoped_with(
            &scope,
            GuestOp::LayerEvaluate,
            self.instance_handle,
            &req,
            &[],
            |reply, _| EvaluationResultPod::from_bytes(reply).map_err(abi_error),
        ) else {
            return Evaluation::NONE;
        };
        drop(scope);
        let Some(passes) = passes_from_flags(out.passes) else {
            mln_engine::log_error!(
                target: log_target::GENERAL,
                layer_type = self.name,
                passes = out.passes,
                "plugin layer evaluate returned unknown render pass bits"
            );
            return Evaluation::NONE;
        };
        let opaque = passes.contains(Pass::Opaque);
        let draws = !passes.is_empty();
        let solid = match out.solid_color {
            Some([r, g, b, a]) => match validate_color(r, g, b, a, "evaluation.solid_color") {
                Ok(color) => Some(color),
                Err(err) => {
                    #[cfg(target_family = "wasm")]
                    {
                        let _ = err;
                        mln_engine::log_error!(target: log_target::GENERAL, layer_type = self.name, "invalid solid_color");
                    }
                    #[cfg(not(target_family = "wasm"))]
                    mln_engine::log_error!(
                        target: log_target::GENERAL,
                        layer_type = self.name,
                        error = err.message(),
                        "plugin layer evaluate returned invalid solid_color"
                    );
                    return Evaluation::NONE;
                }
            },
            None => None,
        };
        let repaint_at = out.repaint_after_ns.and_then(|ns| time_point?.checked_add(Duration::from_nanos(ns)));
        let placement = out.placement.map(|p| {
            let overlap = match p.overlap {
                OverlapModePod::Always => Overlap::Always,
                OverlapModePod::Cooperative => Overlap::Cooperative,
                OverlapModePod::Never => Overlap::Never,
            };
            let translate_anchor = to_translate_anchor_pod(p.translate_anchor);
            let box_scale = if p.box_scale > 0.0 && p.box_scale.is_finite() { p.box_scale } else { 1.0 };
            DynamicPlacementParams {
                overlap,
                ignore_placement: p.ignore_placement,
                pitch_with_map: p.pitch_with_map,
                rotate_with_map: p.rotate_with_map,
                translate_px: [p.translate_x, p.translate_y],
                translate_anchor,
                box_scale,
            }
        });
        Evaluation {
            draws,
            opaque,
            solid,
            drapes_by_bearing: out.drapes_by_bearing,
            drapes_by_zoom: out.drapes_by_zoom,
            needs_repaint: out.needs_repaint,
            repaint_at,
            reads_collision_shapes: out.reads_collision_shapes,
            reads_backdrop: out.reads_backdrop,
            blends: out.blends,
            placement,
        }
    }

    fn update(&mut self, cx: &mut DynamicUpdateCx<'_, '_>, tiles: &[DynamicFrameTile<'_>]) {
        let mut host_cx = HostUpdateCx::new(cx, tiles);
        let scope = CallScope::enter();
        let evaluated = scope
            .register(BorrowedEntry::const_ptr(BorrowedKind::EvaluatedLayer, core::ptr::from_ref(host_cx.evaluated)));
        let update_cx = scope.register(BorrowedEntry::mut_ptr(BorrowedKind::UpdateCx, &raw mut host_cx));
        let req = LayerUpdateReqPod { update_cx, evaluated }.to_bytes();
        let _ = self.target.invoke_scoped_void(&scope, GuestOp::LayerUpdate, self.instance_handle, &req, &[]);
        drop(scope);
    }

    fn tile(
        &mut self,
        cx: &mut DynamicTileCx<'_, '_>,
        tile: &DynamicFrameTile<'_>,
        previous: Option<Box<dyn Any>>,
    ) -> Option<Box<dyn Any>> {
        let prev_state: Option<PluginTileState> =
            previous.and_then(|b| b.downcast::<PluginTileState>().ok()).map(|b| *b);
        let prev_handle = prev_state.as_ref().map_or(0, |s| s.handle);
        let projection_variant = from_projection_variant_pod(cx.projection_variant());
        let mut host_cx = HostTileCx::new(cx, tile);
        let scope = CallScope::enter();
        let evaluated = scope
            .register(BorrowedEntry::const_ptr(BorrowedKind::EvaluatedLayer, core::ptr::from_ref(host_cx.evaluated)));
        let frame = scope.register(BorrowedEntry::const_ptr(BorrowedKind::Frame, &raw const host_cx.frame));
        let tile_handle = scope.register(BorrowedEntry::const_ptr(BorrowedKind::Tile, &raw const host_cx.tile));
        let resources = scope.register(BorrowedEntry::const_ptr(BorrowedKind::Resources, &raw const host_cx.res));
        let tile_cx = scope.register(BorrowedEntry::mut_ptr(BorrowedKind::TileCx, &raw mut host_cx));
        let req = LayerCreateTileResourcesReqPod {
            tile_cx,
            evaluated,
            frame,
            tile: tile_handle,
            resources,
            previous_tile_resources: prev_handle,
            projection_variant,
        }
        .to_bytes();
        let Ok(out_handle) =
            self.target.invoke_scoped_u64(&scope, GuestOp::LayerCreateTileResources, self.instance_handle, &req, &[])
        else {
            return None;
        };
        drop(scope);
        if out_handle == 0 {
            return None;
        }
        if prev_handle != 0 && out_handle == prev_handle {
            return prev_state.map(|s| -> Box<dyn Any> { Box::new(s) });
        }
        drop(prev_state);
        Some(Box::new(PluginTileState { handle: out_handle, target: Arc::clone(&self.target) }))
    }

    fn prepare(&mut self, cx: &mut DynamicPrepareCx<'_, '_>, tiles: &[DynamicFrameTile<'_>], out: &mut Draws) {
        let projection_variant = from_projection_variant_pod(cx.projection_variant());
        let mut host_cx = HostPrepareCx::new(cx, tiles);
        let mut host_draws = HostDraws::new(out);
        let scope = CallScope::enter();
        let evaluated = scope
            .register(BorrowedEntry::const_ptr(BorrowedKind::EvaluatedLayer, core::ptr::from_ref(host_cx.evaluated)));
        let frame = scope.register(BorrowedEntry::const_ptr(BorrowedKind::Frame, &raw const host_cx.frame));
        let prepare_cx = scope.register(BorrowedEntry::mut_ptr(BorrowedKind::PrepareCx, &raw mut host_cx));
        let draws = scope.register(BorrowedEntry::mut_ptr(BorrowedKind::Draws, &raw mut host_draws));
        let req = LayerPrepareReqPod { prepare_cx, evaluated, frame, draws, projection_variant }.to_bytes();
        let _ = self.target.invoke_scoped_void(&scope, GuestOp::LayerPrepare, self.instance_handle, &req, &[]);
        drop(scope);
    }

    fn lend(&mut self, at: LendAt, lent: Lent<'_>) {
        if crate::process_exit::exiting() {
            return;
        }
        #[cfg(all(target_family = "wasm", not(feature = "gl")))]
        {
            let _ = (at, lent);
            self.warn_unsupported_lend();
        }
        #[cfg(not(all(target_family = "wasm", not(feature = "gl"))))]
        {
            #[cfg(target_family = "wasm")]
            if matches!(self.target.as_ref(), GuestTarget::Wasm { .. }) {
                // Standalone Wasm plugins only import `mln_plugin_host.host_call`
                // and cannot resolve host `mln_web_object` WebGL2 handles.
                self.warn_unsupported_lend();
                return;
            }
            let Lent { raw, frame, projection: frame_projection, layer_depth, after_gpu } = lent;
            let mut web_objects = native::WebObjectGuard::default();
            #[cfg(not(target_family = "wasm"))]
            let stage = match at {
                LendAt::BeforePasses => {
                    let Some(encoder) = native::encoder(raw, &mut web_objects) else {
                        self.warn_unsupported_lend();
                        return;
                    };
                    LendStagePod::BeforePasses(encoder)
                }
                LendAt::Pass => {
                    let Some(pass) = native::pass(raw, &mut web_objects) else {
                        self.warn_unsupported_lend();
                        return;
                    };
                    LendStagePod::Pass { pass, layer_depth: layer_depth.unwrap_or(0.0) }
                }
            };
            #[cfg(all(target_family = "wasm", feature = "gl"))]
            let (gl_pass, gl_encoder_ctx) = match at {
                LendAt::BeforePasses => {
                    let Some(encoder) = raw.downcast_ref::<mln_gl::CustomLayerEncoder>() else {
                        self.warn_unsupported_lend();
                        return;
                    };
                    (None, web_objects.insert(encoder.webgl2().clone().into()))
                }
                LendAt::Pass => {
                    let Some(pass) = raw.downcast_ref::<mln_gl::CustomLayerPass>() else {
                        self.warn_unsupported_lend();
                        return;
                    };
                    let gl_pass = OpenGlPassPod {
                        framebuffer: 0,
                        web_context: web_objects.insert(pass.webgl2().clone().into()),
                        web_framebuffer: pass.web_framebuffer().map_or(0, |fb| web_objects.insert(fb.clone().into())),
                    };
                    (Some((layer_depth.unwrap_or(0.0), gl_pass)), 0)
                }
            };
            let view = frame.view().map_view(f64::from(frame.pixel_ratio()));
            let projection_matrix = [
                frame_projection.matrix.col(0).to_array(),
                frame_projection.matrix.col(1).to_array(),
                frame_projection.matrix.col(2).to_array(),
                frame_projection.matrix.col(3).to_array(),
            ];
            let lend_frame = LendFramePod {
                center_latitude: view.camera.center.latitude(),
                center_longitude: view.camera.center.longitude(),
                zoom: view.camera.zoom,
                bearing_deg: view.camera.bearing,
                pitch_deg: view.camera.pitch,
                projection_matrix,
                near_distance: frame_projection.near_distance,
                far_distance: frame_projection.far_distance,
                far_depth: frame_projection.far_depth,
                width: frame.size().width,
                height: frame.size().height,
                clip_depth_zero_to_one: matches!(frame_projection.clip_depth_range, ClipDepthRange::ZeroToOne),
                globe: frame_projection.globe,
            };
            let scope = CallScope::enter();
            let after_gpu_handle =
                scope.register(BorrowedEntry::const_ptr(BorrowedKind::AfterGpu, core::ptr::from_ref(after_gpu)));
            #[cfg(all(target_family = "wasm", feature = "gl"))]
            {
                let req_bytes =
                    LendParametersPod::to_opengl_bytes(after_gpu_handle, &lend_frame, gl_pass, gl_encoder_ctx);
                let _ =
                    self.target.invoke_scoped_void(&scope, GuestOp::LayerLend, self.instance_handle, &req_bytes, &[]);
            }
            #[cfg(not(target_family = "wasm"))]
            {
                let params = LendParametersPod { after_gpu: after_gpu_handle, frame: lend_frame, stage };
                if let Ok(req_bytes) = params.to_bytes() {
                    let _ = self.target.invoke_scoped_void(
                        &scope,
                        GuestOp::LayerLend,
                        self.instance_handle,
                        &req_bytes,
                        &[],
                    );
                }
            }
            drop(scope);
            let _ = web_objects;
        }
    }

    fn hit(
        &self,
        values: &DynamicLayerValues,
        region: &QueryRegion<'_>,
        feature: &dyn GeometryTileFeature,
        geometry: &GeometryCollection,
        feature_state: &FeatureState,
    ) -> Hit {
        let host_cx = HostHitCx::new(values, region, feature, geometry, feature_state);
        let scope = CallScope::enter();
        let hit_cx = scope.register(BorrowedEntry::const_ptr(BorrowedKind::HitCx, &raw const host_cx));
        let req = LayerHitReqPod { hit_cx }.to_bytes();
        let hit = self
            .target
            .invoke_scoped_with(&scope, GuestOp::LayerHit, self.instance_handle, &req, &[], |reply, _| {
                Ok(if reply.is_empty() {
                    Hit::Miss
                } else {
                    match decode_wire::<LayerHitReply>(reply) {
                        Ok(LayerHitReply::InPlace) => Hit::InPlace,
                        Ok(LayerHitReply::AtDistance(d)) => Hit::At(d),
                        Ok(LayerHitReply::Miss) | Err(_) => Hit::Miss,
                    }
                })
            })
            .unwrap_or(Hit::Miss);
        drop(scope);
        hit
    }

    fn hit_frame(&self, query: &DynamicFrameQuery<'_>, hits: &mut Vec<Feature>) {
        let mut host_cx = HostFrameQueryCx::new(query, hits);
        let scope = CallScope::enter();
        let frame_query_cx = scope.register(BorrowedEntry::mut_ptr(BorrowedKind::FrameQueryCx, &raw mut host_cx));
        let req = LayerHitFrameReqPod { frame_query_cx }.to_bytes();
        let _ = self.target.invoke_scoped_void(&scope, GuestOp::LayerHitFrame, self.instance_handle, &req, &[]);
        drop(scope);
    }
}

impl PluginLayerInstance {
    fn warn_unsupported_lend(&mut self) {
        if !self.warned_unsupported_lend {
            self.warned_unsupported_lend = true;
            #[cfg(target_family = "wasm")]
            mln_engine::log_warn!(target: log_target::GENERAL, "lend unsupported");
            #[cfg(not(target_family = "wasm"))]
            mln_engine::log_warn!(
                target: log_target::GENERAL,
                layer_type = self.name,
                "Draws::lend is not supported on the active render backend or standalone WebAssembly plugin; WebGPU raw handle lending awaits maplibre/mln-rs#263"
            );
        }
    }
}

/// Converts the active render backend's lent raw GPU commands into
/// pointer-free `LendEncoderPod` / `LendPassPod`.
#[cfg(not(all(target_family = "wasm", not(feature = "gl"))))]
mod native {
    #[cfg(not(target_family = "wasm"))]
    use super::{Any, LendEncoderPod, LendPassPod};

    /// Releases temporary `mln_web_object` handles lent to a `lend` callback
    /// once the callback returns.
    #[derive(Default)]
    pub(super) struct WebObjectGuard {
        #[cfg(all(target_family = "wasm", feature = "gl"))]
        handles: [crate::generated::types::mln_web_object; 2],
        #[cfg(all(target_family = "wasm", feature = "gl"))]
        len: usize,
    }

    impl WebObjectGuard {
        #[cfg(all(target_family = "wasm", feature = "gl"))]
        pub(super) fn insert(&mut self, value: wasm_bindgen::JsValue) -> crate::generated::types::mln_web_object {
            let handle = crate::web::insert(value);
            self.handles[self.len] = handle;
            self.len += 1;
            handle
        }
    }

    #[cfg(all(target_family = "wasm", feature = "gl"))]
    impl Drop for WebObjectGuard {
        fn drop(&mut self) {
            for &handle in &self.handles[..self.len] {
                crate::web::release(handle);
            }
        }
    }

    #[cfg(not(target_family = "wasm"))]
    #[cfg_attr(
        not(any(backend_vulkan, backend_d3d12, backend_metal, backend_gl)),
        expect(unused_variables, reason = "the build has no backend with lent commands")
    )]
    #[cfg_attr(
        any(backend_vulkan, backend_d3d12, backend_metal, backend_gl),
        expect(unused_variables, reason = "`web_objects` is only populated on WebGL2")
    )]
    pub(super) fn encoder(encoder: &mut dyn Any, web_objects: &mut WebObjectGuard) -> Option<LendEncoderPod> {
        #[cfg(backend_vulkan)]
        if let Some(encoder) = encoder.downcast_ref::<mln_vulkan::CustomLayerEncoder>() {
            use mln_vulkan::ash::vk::Handle as _;
            return Some(LendEncoderPod::Vulkan(mln_plugin_abi::pod::VulkanEncoderPod {
                context: vulkan_context(&encoder.device),
                command_buffer: encoder.command_buffer.as_raw(),
            }));
        }
        #[cfg(backend_d3d12)]
        if let Some(encoder) = encoder.downcast_ref::<mln_d3d12::CustomLayerEncoder>() {
            use mln_d3d12::windows::core::Interface as _;
            return Some(LendEncoderPod::D3d12(mln_plugin_abi::pod::D3d12EncoderPod {
                device: encoder.device.as_raw().addr() as u64,
                command_list: encoder.command_list.as_raw().addr() as u64,
            }));
        }
        #[cfg(backend_metal)]
        if let Some(encoder) = encoder.downcast_ref::<mln_mtl::CustomLayerEncoder>() {
            return Some(LendEncoderPod::Metal(mln_plugin_abi::pod::MetalEncoderPod {
                command_buffer: objc2::rc::Retained::as_ptr(&encoder.command_buffer).addr() as u64,
            }));
        }
        #[cfg(backend_gl)]
        if let Some(encoder) = encoder.downcast_ref::<mln_gl::CustomLayerEncoder>() {
            let _ = encoder;
            return Some(LendEncoderPod::OpenGl(mln_plugin_abi::pod::OpenGlEncoderPod { web_context: 0 }));
        }
        None
    }

    #[cfg(not(target_family = "wasm"))]
    #[cfg_attr(
        not(any(backend_vulkan, backend_d3d12, backend_metal, backend_gl)),
        expect(unused_variables, reason = "the build has no backend with lent commands")
    )]
    #[cfg_attr(
        any(backend_vulkan, backend_d3d12, backend_metal, backend_gl),
        expect(unused_variables, reason = "`web_objects` is only populated on WebGL2")
    )]
    pub(super) fn pass(pass: &mut dyn Any, web_objects: &mut WebObjectGuard) -> Option<LendPassPod> {
        #[cfg(backend_vulkan)]
        if let Some(pass) = pass.downcast_ref::<mln_vulkan::CustomLayerPass>() {
            use mln_vulkan::ash::vk::Handle as _;
            return Some(LendPassPod::Vulkan(mln_plugin_abi::pod::VulkanPassPod {
                context: vulkan_context(&pass.device),
                command_buffer: pass.command_buffer.as_raw(),
                render_pass: pass.render_pass.as_raw(),
                subpass: pass.subpass,
                sample_count: pass.samples.as_raw(),
                color_format: pass.color_format.as_raw() as u32,
                depth_stencil_format: pass.depth_stencil_format.as_raw() as u32,
            }));
        }
        #[cfg(backend_d3d12)]
        if let Some(pass) = pass.downcast_ref::<mln_d3d12::CustomLayerPass>() {
            use mln_d3d12::windows::core::Interface as _;
            return Some(LendPassPod::D3d12(mln_plugin_abi::pod::D3d12PassPod {
                device: pass.device.as_raw().addr() as u64,
                command_list: pass.command_list.as_raw().addr() as u64,
                render_target_view: pass.render_target.ptr as u64,
                depth_stencil_view: pass.depth_stencil.map_or(0, |view| view.ptr as u64),
                color_format: pass.color_format.0 as u32,
                depth_stencil_format: pass.depth_stencil_format.0 as u32,
            }));
        }
        #[cfg(backend_metal)]
        if let Some(pass) = pass.downcast_ref::<mln_mtl::CustomLayerPass>() {
            use mln_mtl::objc2::rc::Retained;
            let format =
                |format: Option<mln_mtl::objc2_metal::MTLPixelFormat>| format.map_or(0, |format| format.0 as u64);
            return Some(LendPassPod::Metal(mln_plugin_abi::pod::MetalPassPod {
                encoder: Retained::as_ptr(&pass.encoder).addr() as u64,
                command_buffer: Retained::as_ptr(&pass.command_buffer).addr() as u64,
                color_format: pass.formats.color.0 as u64,
                depth_format: format(pass.formats.depth),
                stencil_format: format(pass.formats.stencil),
                sample_count: pass.sample_count as u32,
            }));
        }
        #[cfg(backend_gl)]
        if let Some(pass) = pass.downcast_ref::<mln_gl::CustomLayerPass>() {
            let framebuffer = pass.framebuffer.map_or(0, |framebuffer| framebuffer.0.get());
            return Some(LendPassPod::OpenGl(mln_plugin_abi::pod::OpenGlPassPod {
                framebuffer,
                web_context: 0,
                web_framebuffer: 0,
            }));
        }
        None
    }

    #[cfg(backend_vulkan)]
    fn vulkan_context(device: &mln_vulkan::RawDevice) -> mln_plugin_abi::pod::VulkanContextPod {
        use mln_vulkan::ash::vk::Handle as _;
        mln_plugin_abi::pod::VulkanContextPod {
            instance: device.instance.as_raw(),
            physical_device: device.physical_device.as_raw(),
            device: device.device.as_raw(),
            graphics_queue: device.queue.as_raw(),
            get_instance_proc_addr: device.get_instance_proc_addr as usize as u64,
            get_device_proc_addr: device.get_device_proc_addr as usize as u64,
            graphics_queue_family_index: device.queue_family_index,
        }
    }
}

// ---------------------------------------------------------------------------
// Layer descriptor validation & registration (validate everything before leaking)
// ---------------------------------------------------------------------------

macro_rules! prop_err {
    ($name:expr, $msg:expr) => {
        join_invalid_arg!(&["property '", $name, "': ", $msg])
    };
}

fn resource_use_from_json(raw_usage: &[ResourceUseFlagJson]) -> ResourceUse {
    let mut usage = ResourceUse::NONE;
    for flag in raw_usage {
        match flag {
            ResourceUseFlagJson::Draw => usage |= ResourceUse::DRAW,
            ResourceUseFlagJson::Layout => usage |= ResourceUse::LAYOUT,
        }
    }
    usage
}

fn supports_paint_binder(default: &PropertyDefaultJson) -> bool {
    matches!(
        default,
        PropertyDefaultJson::Float { .. }
            | PropertyDefaultJson::Color { .. }
            | PropertyDefaultJson::Vec2 { .. }
            | PropertyDefaultJson::RotationDegrees { .. }
            | PropertyDefaultJson::Enum { .. }
            | PropertyDefaultJson::Bool { .. }
    )
}

#[inline(never)]
fn validate_property(
    layer_name: &str,
    source_kind: SourceKind,
    p: &PropertyDescJson,
    prior: &[PropertyDescJson],
) -> Result<(), Error> {
    if p.name.is_empty() {
        return Err(join_invalid_arg!(&["layer '", layer_name, "' has a property with an empty name"]));
    }
    if prior.iter().any(|other| other.name == p.name) {
        return Err(join_invalid_arg!(&["layer '", layer_name, "' has duplicate property '", &p.name, "'"]));
    }
    let paint = p.scope == PropertyScopeJson::Paint;
    let transitions = paint && p.effective_transitions();

    let mut resource = None;
    match &p.default {
        PropertyDefaultJson::Resource { usage: raw_usage, kind, .. } => {
            let usage = resource_use_from_json(raw_usage);
            if usage.is_empty() {
                return Err(prop_err!(&p.name, "resource usage must not be empty"));
            }
            resource = Some(ResourceSpec { usage, kind: *kind });
        }
        PropertyDefaultJson::Float { value } => {
            if !value.is_finite() {
                return Err(prop_err!(&p.name, "default float must be finite"));
            }
        }
        PropertyDefaultJson::Bool { .. } | PropertyDefaultJson::String { .. } => {}
        PropertyDefaultJson::Color { r, g, b, a } => {
            validate_color(*r, *g, *b, *a, "property default color")?;
        }
        PropertyDefaultJson::Vec2 { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return Err(prop_err!(&p.name, "default vec2 must be finite"));
            }
        }
        PropertyDefaultJson::LatLng { latitude, longitude } => {
            LatLng::new(*latitude, *longitude).map_err(|_| prop_err!(&p.name, "invalid default lat_lng"))?;
        }
        PropertyDefaultJson::RotationDegrees { value } => {
            if !value.is_finite() {
                return Err(prop_err!(&p.name, "default rotation_degrees must be finite"));
            }
        }
        PropertyDefaultJson::Enum { variants, default_index } => {
            if variants.is_empty() {
                return Err(prop_err!(&p.name, "enum property must declare at least one variant"));
            }
            if (*default_index as usize) >= variants.len() {
                return Err(prop_err!(&p.name, "enum default index is out of range"));
            }
            for (i, v) in variants.iter().enumerate() {
                if variants[..i].iter().any(|prev| prev == v) {
                    return Err(join_invalid_arg!(&["enum property '", &p.name, "' has duplicate variant '", v, "'"]));
                }
            }
        }
    }

    if !p.attribute_name.is_empty() {
        if !paint {
            return Err(prop_err!(&p.name, "attribute_name is only supported on paint properties"));
        }
        if !p.data_driven {
            return Err(prop_err!(&p.name, "attribute_name requires data_driven"));
        }
        if !supports_paint_binder(&p.default) {
            return Err(prop_err!(
                &p.name,
                "attribute_name is only supported on float, color, vec2, rotation, enum, and bool paint properties"
            ));
        }
        if prior.iter().any(|other| other.attribute_name == p.attribute_name) {
            return Err(join_invalid_arg!(&[
                "layer '",
                layer_name,
                "' has duplicate attribute '",
                &p.attribute_name,
                "'",
            ]));
        }
    }

    if let Some(spec) = resource {
        if paint && spec.usage != ResourceUse::DRAW {
            return Err(prop_err!(&p.name, "only drawing reads a paint resource property"));
        }
        if paint && p.data_driven {
            return Err(prop_err!(&p.name, "paint resource properties name one file for the layer"));
        }
        if !paint && source_kind != SourceKind::Geometry {
            return Err(prop_err!(&p.name, "layout resource properties need a geometry layer"));
        }
        if !p.attribute_name.is_empty() || p.paint_lays_out {
            return Err(prop_err!(&p.name, "resource properties take no attribute and don't lay out paint"));
        }
        if transitions {
            return Err(prop_err!(&p.name, "resource properties do not support transitions"));
        }
    }

    Ok(())
}

#[inline(never)]
fn validate_layer_type(desc: &LayerDescJson) -> Result<(), Error> {
    if desc.name.is_empty() {
        return Err(crate::error::c_err!(InvalidArgument, "layer.name must not be empty"));
    }
    let (source_kind, _) = to_layer_input(desc.input);
    if desc.properties.len() > MAX_DYNAMIC_PROPERTIES {
        return Err(join_invalid_arg!(&["layer '", &desc.name, "' declares too many properties"]));
    }

    let mut data_driven_paint = 0usize;
    for (i, p) in desc.properties.iter().enumerate() {
        validate_property(&desc.name, source_kind, p, &desc.properties[..i])?;
        if p.scope == PropertyScopeJson::Paint && p.data_driven {
            data_driven_paint += 1;
        }
    }

    if data_driven_paint > MAX_DYNAMIC_DATA_DRIVEN_PAINT {
        return Err(join_invalid_arg!(&["layer '", &desc.name, "' has too many data-driven paint properties"]));
    }

    for prop in &desc.properties {
        if let Some(base) = prop.name.strip_suffix("-transition")
            && desc.properties.iter().any(|other| other.scope == PropertyScopeJson::Paint && other.name == base)
        {
            return Err(join_invalid_arg!(&[
                "property '",
                &prop.name,
                "' collides with paint transition property for '",
                base,
                "'",
            ]));
        }
    }

    Ok(())
}

pub(crate) struct StagedLayer {
    desc: LayerDescJson,
    registration_id: u64,
    target: Weak<GuestTarget>,
}

impl StagedLayer {
    pub(crate) fn name(&self) -> &str {
        &self.desc.name
    }

    pub(crate) fn leak(self) -> Result<&'static DynamicLayerType, Error> {
        leak_layer_type(self.desc, self.registration_id, self.target)
    }
}

#[inline(never)]
fn leak_layer_type(
    mut desc: LayerDescJson,
    registration_id: u64,
    target: Weak<GuestTarget>,
) -> Result<&'static DynamicLayerType, Error> {
    use crate::plugin_host::program::{leak_str, leak_strings};

    let name = leak_str(&mut desc.name);
    let (source_kind, picks_tiles) = to_layer_input(desc.input);
    let tile_order = match desc.tile_order {
        TileOrderJson::ById => TileOrder::ById,
        TileOrderJson::ByY => TileOrder::ByY,
    };
    let terrain = match desc.terrain_mode {
        TerrainModeJson::Flat => OnTerrain::Flat,
        TerrainModeJson::Stands => OnTerrain::Stands { hides_behind_ground: false },
        TerrainModeJson::StandsHidingBehindGround => OnTerrain::Stands { hides_behind_ground: true },
        TerrainModeJson::Drapes => OnTerrain::Drapes,
    };

    let mut properties = Vec::with_capacity(desc.properties.len());
    for p in &mut desc.properties {
        let scope = match p.scope {
            PropertyScopeJson::Paint => PropertyScope::Paint,
            PropertyScopeJson::Layout => PropertyScope::Layout,
        };
        let transitions = scope == PropertyScope::Paint && p.effective_transitions();
        let mut resource = None;
        let default = match &mut p.default {
            PropertyDefaultJson::Float { value } => DynamicDefault::Float(*value),
            PropertyDefaultJson::Bool { value } => DynamicDefault::Bool(*value),
            PropertyDefaultJson::Color { r, g, b, a } => DynamicDefault::Color(Color::rgba(*r, *g, *b, *a)),
            PropertyDefaultJson::Vec2 { x, y } => DynamicDefault::Vec2([*x, *y]),
            PropertyDefaultJson::LatLng { latitude, longitude } => {
                DynamicDefault::LatLng(LatLng::new(*latitude, *longitude).unwrap_or_default())
            }
            PropertyDefaultJson::RotationDegrees { value } => {
                DynamicDefault::Rotation(Rotation::new(f64::from(*value)))
            }
            PropertyDefaultJson::String { value } => DynamicDefault::String(leak_str(value)),
            PropertyDefaultJson::Enum { variants, default_index } => {
                DynamicDefault::Enum { variants: leak_strings(variants), default: *default_index }
            }
            PropertyDefaultJson::Resource { default_url, usage, kind } => {
                resource = Some(ResourceSpec { usage: resource_use_from_json(usage), kind: *kind });
                DynamicDefault::String(leak_str(default_url))
            }
        };
        let attribute = (!p.attribute_name.is_empty()).then(|| leak_str(&mut p.attribute_name));
        properties.push(DynamicPropertyDesc {
            name: leak_str(&mut p.name),
            scope,
            data_driven: p.data_driven,
            default,
            attribute,
            paint_lays_out: p.paint_lays_out,
            resource,
            transitions,
        });
    }

    let style_type = DynamicStyleLayerType::leak(DynamicLayerDesc {
        info: LayerTypeInfo { name, source: source_kind, from_json: true },
        properties,
        reports_content_elevation: desc.reports_content_elevation,
    })
    .map_err(|e| crate::error::c_fmt!(InvalidArgument, "{e}"))?;

    let config = DynamicLayerConfig {
        style: style_type,
        tile_order,
        terrain,
        volume: desc.is_volume,
        picks_tiles,
        reads_style_images: desc.reads_style_images,
        participates_in_placement: desc.participates_in_placement,
    };
    let handler: Arc<dyn DynamicLayerHandler> = Arc::new(PluginLayerHandler { name, registration_id, target });
    Ok(DynamicLayerType::leak(config, handler))
}

fn ensure_layer_available(
    builder: &mln_engine::RegistryBuilder,
    staged: &crate::plugin_host::StagedLoad,
    name: &str,
) -> Result<(), Error> {
    if builder.has_layer_type(name) || staged.has_layer_type(name) {
        return Err(crate::error::c_fmt!(AlreadyExists, "layer type '{name}' is already registered"));
    }
    Ok(())
}

#[inline(never)]
pub(crate) fn register_layer(owner: HandleOwner, req: &[u8], payload: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let desc: LayerDescJson = decode_descriptor(req).map_err(abi_error)?;
    validate_layer_type(&desc)?;
    let registration_id = next_handle();
    let target = parse_registration_target(owner, payload, registration_id, true)?;

    with_registration(|builder, staged| ensure_layer_available(builder, staged, &desc.name))?;

    out.set_u64_pod(registration_id);
    out.set_on_commit(move || {
        with_registration(|builder, staged| {
            ensure_layer_available(builder, staged, &desc.name)?;
            target.accept();
            let weak = Arc::downgrade(&target);
            staged.stage_layer(StagedLayer { desc, registration_id, target: weak }, target);
            Ok(())
        })
    });
    Ok(())
}
