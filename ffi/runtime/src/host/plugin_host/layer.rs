//! Layer type validation, registration, and `DynamicLayerHandler` /
//! `DynamicLayerInstance` RPC bridge over `mln_rpc::plugin`.

use std::any::Any;
use std::sync::{Arc, Weak};
use std::time::Duration;

use mln_engine::draw::{Draws, LendAt, Lent};
use mln_engine::layer::dynamic::{
    DynamicBucket, DynamicBuildCx, DynamicEvaluateCx, DynamicEvaluatedLayer, DynamicFrameQuery, DynamicFrameTile,
    DynamicLayerHandler, DynamicLayerInstance, DynamicLayerType, DynamicLayerValues, DynamicPrepareCx, DynamicTileCx,
    DynamicUpdateCx,
};
use mln_engine::layer::layer_resource::ResourceDecodeBuilder;
use mln_engine::layer::{Evaluation, Hit, QueryRegion};
use mln_engine::plugin::host::{EngineHitCx, EngineTileGeometryBuilder, build_plugin_bucket};
use mln_engine::plugin::{ValidatedLayerDesc, validate_layer_desc};
use mln_engine::tile::feature::Feature;
use mln_plugin::{
    Color as SdkColor, LatLng as SdkLatLng, LayerDesc as SdkLayerDesc, LayerInput as SdkLayerInput,
    PropertyDefault as SdkPropertyDefault, PropertyDesc as SdkPropertyDesc, PropertyScope as SdkPropertyScope,
    ResourceUse as SdkResourceUse, TerrainMode as SdkTerrainMode, TileOrder as SdkTileOrder, Vec2 as SdkVec2,
};
use mln_rpc::decode_wire;
use mln_rpc::plugin::pod::{LendParametersPod, LendStagePod};
use mln_rpc::plugin::wire::{
    CreateTileResources, DecodeResourceReq, LayerEvaluate, LayerHitReply, LayerPrepare, LayerUpdate,
    WireSharedTargetInfo,
};
use mln_rpc::plugin::{descriptor as desc, guest, pod};
use mln_style::error::{Error as StyleError, ErrorKind};
use mln_style::feature::{FeatureState, GeometryRef, GeometryTileFeature};

use crate::host::error::Error;
use crate::host::plugin_host::context::{
    HostEvaluateCx, HostPrepareCx, HostTileBuildCx, HostTileCx, HostUpdateCx, frame_snapshot, tile_snapshot,
};
use crate::host::plugin_host::query::HostFrameQueryCx;
use crate::host::plugin_host::resources::{HostDraws, from_channel_type};
use crate::host::plugin_host::{
    BorrowedEntry, CallScope, GuestTarget, HandleOwner, HostReply, from_overscaled_tile_id,
    from_projection_variant_wire, instant_to_ns, next_handle, parse_registration_target, validate_color,
    with_registration,
};
use crate::host::types::MLN_STATUS_UNSUPPORTED;
use crate::log_target;

// Per-tile state wrapper (leak-proof Drop & reuse)

pub(crate) struct PluginTileState {
    pub(crate) handle: u64,
    target: Arc<GuestTarget>,
}

impl Drop for PluginTileState {
    fn drop(&mut self) {
        if self.handle != 0 && !crate::host::process_exit::exiting() {
            crate::host::export::catch_and_log(|| {
                let _ = self.target.notify(guest::LayerDestroyTileResources, self.handle, &());
            });
        }
    }
}

// DynamicLayerHandler / DynamicLayerInstance bridge

struct PluginLayerHandler {
    owner: HandleOwner,
    name: Arc<str>,
    registration_id: u64,
    target: Weak<GuestTarget>,
}

impl PluginLayerHandler {
    fn snapshot_binding(&self) -> Option<(u64, Arc<GuestTarget>)> {
        Some((self.registration_id, self.target.upgrade()?))
    }
}

struct PluginLayerInstance {
    owner: HandleOwner,
    name: Arc<str>,
    instance_handle: u64,
    target: Arc<GuestTarget>,
    warned_unsupported_lend: bool,
}

impl Drop for PluginLayerInstance {
    fn drop(&mut self) {
        if !crate::host::process_exit::exiting() {
            crate::host::export::catch_and_log(|| {
                let _ = self.target.notify(guest::LayerDestroyInstance, self.instance_handle, &());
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

fn apply_geometry(builder: &mut EngineTileGeometryBuilder, reply: &[u8], mut payload: &[u8]) -> Result<(), Error> {
    use mln_plugin::backend::TileGeometryBuilderBackend as _;
    use mln_rpc::plugin::wire::{GeometryStream, TileGeometryBatch};

    use super::plugin_error;

    let batch: TileGeometryBatch = decode_wire(reply)?;
    for stream in batch.streams {
        let bytes = stream.take(&mut payload)?;
        match stream {
            GeometryStream::Vertices { count, stride } => {
                builder.add_vertices(bytes, count as usize, stride).map_err(plugin_error)?;
            }
            GeometryStream::Indexes { .. } => {
                builder.add_owned_indexes(pod::decode_u16_slice(bytes)?).map_err(plugin_error)?;
            }
            GeometryStream::Metadata { .. } => builder.set_metadata(bytes).map_err(plugin_error)?,
        }
    }
    if !payload.is_empty() {
        return Err(Error::invalid_argument("trailing tile geometry payload"));
    }
    for range in batch.ranges {
        builder
            .add_draw_range(mln_plugin::DrawRange {
                first_index: range.first_index,
                index_count: range.index_count,
                base_vertex: range.base_vertex,
                first_instance: range.first_instance,
                instance_count: range.instance_count,
            })
            .map_err(plugin_error)?;
    }
    for item in batch.collisions {
        builder
            .add_collision_item(mln_plugin::CollisionItem {
                anchor: item.anchor,
                elevation: item.elevation,
                base_box_px: item.base_box_px,
                sort_key: item.sort_key,
                cross_tile_key: std::num::NonZeroU64::new(item.cross_tile_key),
                feature_index: item.feature_index,
            })
            .map_err(plugin_error)?;
    }
    builder.set_max_elevation(batch.max_elevation).map_err(plugin_error)
}

impl DynamicLayerHandler for PluginLayerHandler {
    fn create_instance(&self, values: &DynamicLayerValues) -> Box<dyn DynamicLayerInstance> {
        let Some((registration_id, target)) = self.snapshot_binding() else {
            return Box::new(DisabledLayerInstance);
        };
        let scope = CallScope::enter();
        let evaluated = scope.register(BorrowedEntry::EvaluatedLayer(core::ptr::from_ref(values.evaluated.as_ref())));
        let instance_handle =
            match target.invoke_or_default(&scope, guest::LayerCreateInstance, registration_id, &evaluated) {
                Ok(handle) => handle,
                Err(err) => {
                    tracing::error!(
                        target: log_target::GENERAL,
                        layer_type = %self.name,
                        status = err.status(),
                        error = err.message(),
                        "plugin layer create_instance failed; disabling layer instance"
                    );
                    return Box::new(DisabledLayerInstance);
                }
            };
        drop(scope);
        Box::new(PluginLayerInstance {
            owner: self.owner,
            name: Arc::clone(&self.name),
            instance_handle,
            target,
            warned_unsupported_lend: false,
        })
    }

    fn tile_fade(&self, layer: &DynamicEvaluatedLayer) -> Duration {
        let Some((registration_id, target)) = self.snapshot_binding() else {
            return Duration::ZERO;
        };
        let scope = CallScope::enter();
        let evaluated = scope.register(BorrowedEntry::EvaluatedLayer(core::ptr::from_ref(layer)));
        let ns =
            target.invoke_wire(&scope, guest::LayerTileFadeNs, registration_id, &evaluated, &[]).unwrap_or_default();
        Duration::from_nanos(ns)
    }

    fn build_bucket(&self, cx: &mut DynamicBuildCx<'_>) -> Result<Option<DynamicBucket>, StyleError> {
        let Some((registration_id, target)) = self.snapshot_binding() else {
            return Err(StyleError::failed(format!("plugin layer '{}' owner has been released", self.name)));
        };
        build_plugin_bucket(cx, &self.name, |inner, builder| {
            let mut host_cx =
                HostTileBuildCx { inner, batch: mln_rpc::plugin::wire::FeatureBatch::default(), commands: Vec::new() };
            let scope = CallScope::enter();
            let handle = scope.register(BorrowedEntry::TileBuildCx(core::ptr::from_mut(&mut host_cx).cast()));
            target
                .invoke_batch(&scope, guest::LayerBuildTileGeometry, registration_id, &handle, |reply, payload| {
                    apply_geometry(builder, reply, payload)
                })
                .map_err(|error| {
                    let status = if error.status() == MLN_STATUS_UNSUPPORTED {
                        mln_plugin::Status::Unsupported
                    } else {
                        mln_plugin::Status::NativeError
                    };
                    mln_plugin::Error::new(status, error.into_message())
                })
        })
    }

    fn decode_resource(
        &self,
        kind: u32,
        url: &str,
        bytes: &[u8],
        out: &mut ResourceDecodeBuilder,
    ) -> Result<(), StyleError> {
        let Some((registration_id, target)) = self.snapshot_binding() else {
            return Err(StyleError::failed(format!("plugin layer '{}' owner has been released", self.name)));
        };
        let scope = CallScope::enter();
        let builder_handle = scope.register(BorrowedEntry::ResourceBuilder(core::ptr::from_mut(out)));
        let req = DecodeResourceReq { kind, url: url.to_owned(), builder_handle };
        let outcome = target.invoke_wire(&scope, guest::LayerDecodeResource, registration_id, &req, bytes);
        drop(scope);
        match outcome {
            Ok(()) => Ok(()),
            Err(err) => Err(StyleError::failed(format!(
                "plugin layer '{}' decode_resource failed: {}",
                self.name,
                err.message()
            ))),
        }
    }

    fn query_radius(&self, bucket: &DynamicBucket, layer: &DynamicEvaluatedLayer) -> f32 {
        let Some((registration_id, target)) = self.snapshot_binding() else {
            return 0.0;
        };
        let scope = CallScope::enter();
        let geometry = scope.register(BorrowedEntry::TileGeometry(core::ptr::from_ref(bucket)));
        let evaluated = scope.register(BorrowedEntry::EvaluatedLayer(core::ptr::from_ref(layer)));
        let req = (geometry, evaluated);
        let Ok(radius) = target.invoke_or_default(&scope, guest::LayerQueryRadius, registration_id, &req) else {
            return 0.0;
        };
        drop(scope);
        radius
    }
}

impl DynamicLayerInstance for PluginLayerInstance {
    fn evaluate(&mut self, cx: &mut DynamicEvaluateCx<'_>) -> Evaluation {
        let time_point = cx.time_point();
        let host_cx = HostEvaluateCx { parameters: cx.parameters };
        let scope = CallScope::enter();
        let evaluate_cx = scope.register(BorrowedEntry::EvaluateCx(core::ptr::from_ref(&host_cx).cast()));
        let evaluated = scope.register(BorrowedEntry::EvaluatedLayer(core::ptr::from_ref(cx.evaluated)));
        let req = LayerEvaluate { evaluate_cx, evaluated, time_point_ns: time_point.map(instant_to_ns) };
        let Ok(out) = self.target.invoke_wire(&scope, guest::LayerEvaluate, self.instance_handle, &req, &[]) else {
            return Evaluation::NONE;
        };
        drop(scope);
        if let Some(color) = out.solid_color
            && let Err(err) = validate_color(color.r, color.g, color.b, color.a, "evaluation.solid_color")
        {
            tracing::error!(
                target: log_target::GENERAL,
                layer_type = %self.name,
                error = err.message(),
                "plugin layer evaluate returned invalid solid_color"
            );
            return Evaluation::NONE;
        }
        mln_engine::plugin::host::to_evaluation(out, time_point)
    }

    fn update(&mut self, cx: &mut DynamicUpdateCx<'_, '_>, tiles: &[DynamicFrameTile<'_>]) {
        let scope = CallScope::enter();
        let host_cx = HostUpdateCx::new(&scope, cx, tiles);
        let evaluated = scope.register(BorrowedEntry::EvaluatedLayer(core::ptr::from_ref(host_cx.evaluated)));
        let update_cx = scope.register(BorrowedEntry::UpdateCx(core::ptr::from_ref(&host_cx).cast()));
        let req = LayerUpdate { update_cx, evaluated, source_max_zoom: host_cx.source_max_zoom };
        let _ = self.target.invoke_wire(&scope, guest::LayerUpdate, self.instance_handle, &req, &[]);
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
        let projection_variant = from_projection_variant_wire(cx.projection_variant());
        let host_cx = HostTileCx::new(cx, tile);
        let scope = CallScope::enter();
        let evaluated = scope.register(BorrowedEntry::EvaluatedLayer(core::ptr::from_ref(host_cx.evaluated)));
        let frame = frame_snapshot(&scope, &host_cx.frame);
        let tile = tile_snapshot(&scope, &host_cx.tile);
        let resources = scope.register(BorrowedEntry::Resources(core::ptr::from_ref(&host_cx.res)));
        let tile_cx = scope.register(BorrowedEntry::TileCx(core::ptr::from_ref(&host_cx).cast()));
        let req = CreateTileResources {
            tile_cx,
            evaluated,
            frame,
            tile,
            resources,
            previous_tile_resources: prev_handle,
            projection_variant,
        };
        let Ok(out_handle) =
            self.target.invoke_or_default(&scope, guest::LayerCreateTileResources, self.instance_handle, &req)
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
        let projection_variant = from_projection_variant_wire(cx.projection_variant());
        let (size, kind) = cx.destination_info();
        let tile_states = cx
            .tiles
            .states()
            .map(|(id, value, pending)| {
                let resources = value.and_then(|v| v.downcast_ref::<PluginTileState>()).map_or(0, |state| state.handle);
                mln_rpc::plugin::wire::PreparedTile {
                    id: from_overscaled_tile_id(id),
                    resources,
                    changes: mln_plugin::TileChanges::from(pending).bits(),
                }
            })
            .collect();
        let host_cx = HostPrepareCx::new(cx, tiles);
        let mut host_draws = HostDraws::new(out);
        let scope = CallScope::enter();
        let evaluated = scope.register(BorrowedEntry::EvaluatedLayer(core::ptr::from_ref(host_cx.evaluated)));
        let frame = frame_snapshot(&scope, &host_cx.frame);
        let prepare_cx = scope.register(BorrowedEntry::PrepareCx(core::ptr::from_ref(&host_cx).cast()));
        let draws = scope.register(BorrowedEntry::Draws(core::ptr::from_mut(&mut host_draws).cast()));
        let binders = mln_rpc::plugin::wire::BinderQuery {
            layer_id: host_cx.evaluated.style.id.clone(),
            zoom: host_cx.frame.inner.view.zoom() as f32,
        };
        let req = LayerPrepare {
            draws,
            prepare_cx,
            tile_states,
            evaluated,
            frame,
            projection_variant,
            resources: scope.register(BorrowedEntry::Resources(core::ptr::from_ref(&host_cx.res))),
            tiles: host_cx.tiles.iter().map(|tile| super::context::draw_tile(&scope, tile, &binders)).collect(),
            binders,
            picked_tiles: host_cx.picked.iter().copied().map(from_overscaled_tile_id).collect(),
            destination: WireSharedTargetInfo {
                width: size.width,
                height: size.height,
                channel_type: from_channel_type(kind),
            },
            style_image_version: host_cx.images.images_version(),
        };
        if let Err(error) =
            self.target.invoke_batch(&scope, guest::LayerPrepare, self.instance_handle, &req, |message, payload| {
                if message.is_empty() && payload.is_empty() {
                    return Ok(());
                }
                super::dispatch::render_batch(self.owner, message, payload)
            })
        {
            tracing::error!(target: log_target::GENERAL, layer_type = %self.name, status = error.status(), error = error.message(), "plugin layer preparation failed");
        }
        drop(scope);
    }

    fn lend(&mut self, _at: LendAt, lent: Lent<'_>) {
        if crate::host::process_exit::exiting() {
            return;
        }
        #[cfg(target_family = "wasm")]
        if matches!(self.target.as_ref(), GuestTarget::Wasm { .. }) {
            // Standalone Wasm plugins only import `mln_plugin_host.host_call`
            // and cannot resolve host `mln_web_object` WebGL2 handles.
            self.warn_unsupported_lend();
            return;
        }
        let stage = lent.raw.plugin_stage(lent.layer_depth.unwrap_or_default()).map(LendStagePod::from);
        #[cfg(has_webgl)]
        let mut objects = webgl::WebObjectGuard::default();
        #[cfg(has_webgl)]
        let stage = stage.or_else(|| objects.stage(&lent));
        let Some(stage) = stage else {
            self.warn_unsupported_lend();
            return;
        };
        let lend_frame = lent.plugin_frame().into();
        let after_gpu = lent.after_gpu;
        let scope = CallScope::enter();
        let after_gpu_handle = scope.register(BorrowedEntry::AfterGpu(core::ptr::from_ref(after_gpu)));
        let params = LendParametersPod { after_gpu: after_gpu_handle, frame: lend_frame, stage };
        if let Ok(req_bytes) = params.to_bytes() {
            let _ = self.target.invoke_wire(&scope, guest::LayerLend, self.instance_handle, &(), &req_bytes);
        }
        drop(scope);
    }

    fn hit(
        &self,
        values: &DynamicLayerValues,
        region: &QueryRegion<'_>,
        feature: &dyn GeometryTileFeature,
        geometry: GeometryRef<'_>,
        feature_state: &FeatureState,
    ) -> Hit {
        let host_cx = EngineHitCx::new(values, region, feature, geometry, feature_state);
        let scope = CallScope::enter();
        let hit_cx = super::query::hit_snapshot(&scope, &host_cx);
        match self.target.invoke_wire(&scope, guest::LayerHit, self.instance_handle, &hit_cx, &[]) {
            Ok(LayerHitReply::InPlace) => Hit::InPlace,
            Ok(LayerHitReply::AtDistance(d)) => Hit::At(d),
            Ok(LayerHitReply::Miss) | Err(_) => Hit::Miss,
        }
    }

    fn hit_frame(&self, query: &DynamicFrameQuery<'_>, hits: &mut Vec<Feature>) {
        let mut host_cx = HostFrameQueryCx::new(query, hits);
        let scope = CallScope::enter();
        let frame_query_cx = super::query::frame_snapshot(&scope, query, &mut host_cx);
        let _ = self.target.invoke_wire(&scope, guest::LayerHitFrame, self.instance_handle, &frame_query_cx, &[]);
        drop(scope);
    }
}

impl PluginLayerInstance {
    fn warn_unsupported_lend(&mut self) {
        if !self.warned_unsupported_lend {
            self.warned_unsupported_lend = true;
            tracing::warn!(
                target: log_target::GENERAL,
                layer_type = %self.name,
                "Draws::lend is not supported on the active render backend or standalone WebAssembly plugin; WebGPU raw handle lending awaits maplibre/mln-rs#263"
            );
        }
    }
}

#[cfg(has_webgl)]
mod webgl {
    use mln_rpc::plugin::pod::{LendEncoderPod, LendPassPod, LendStagePod, OpenGlEncoderPod, OpenGlPassPod};

    /// The borrowed web object IDs expire as soon as the guest returns.
    #[derive(Default)]
    pub(super) struct WebObjectGuard {
        objects: [Option<crate::host::web::OwnedWebObject>; 2],
    }

    impl WebObjectGuard {
        fn insert(&mut self, value: wasm_bindgen::JsValue) -> crate::host::types::mln_web_object {
            let Some(slot) = self.objects.iter_mut().find(|slot| slot.is_none()) else { return 0 };
            slot.insert(crate::host::web::OwnedWebObject::new(value)).handle()
        }
        pub(super) fn stage(&mut self, lent: &super::Lent<'_>) -> Option<LendStagePod> {
            let raw: &dyn std::any::Any = &*lent.raw;
            if let Some(encoder) = raw.downcast_ref::<mln_gl::CustomLayerEncoder>() {
                return Some(LendStagePod::BeforePasses(LendEncoderPod::OpenGl(OpenGlEncoderPod {
                    web_context: self.insert(encoder.webgl2().clone().into()),
                })));
            }
            let pass = raw.downcast_ref::<mln_gl::CustomLayerPass>()?;
            Some(LendStagePod::Pass {
                layer_depth: lent.layer_depth?,
                pass: LendPassPod::OpenGl(OpenGlPassPod {
                    framebuffer: 0,
                    web_context: self.insert(pass.webgl2().clone().into()),
                    web_framebuffer: pass.web_framebuffer().map_or(0, |fb| self.insert(fb.clone().into())),
                }),
            })
        }
    }
}

fn scalar_default<'a>(default: &'a desc::PropertyDefault, variants: &'a [&'a str]) -> SdkPropertyDefault<'a> {
    match default {
        desc::PropertyDefault::Float { value } => SdkPropertyDefault::Float(*value),
        desc::PropertyDefault::Bool { value } => SdkPropertyDefault::Bool(*value),
        desc::PropertyDefault::Color { r, g, b, a, none } => {
            SdkPropertyDefault::Color(if *none { SdkColor::NONE } else { SdkColor::rgba(*r, *g, *b, *a) })
        }
        desc::PropertyDefault::Vec2 { x, y } => SdkPropertyDefault::Vec2(SdkVec2::new(*x, *y)),
        desc::PropertyDefault::LatLng { latitude, longitude } => {
            SdkPropertyDefault::LatLng(SdkLatLng::new(*latitude, *longitude))
        }
        desc::PropertyDefault::RotationDegrees { value } => SdkPropertyDefault::RotationDegrees(*value),
        desc::PropertyDefault::String { value } => SdkPropertyDefault::String(value),
        desc::PropertyDefault::Enum { default_index, .. } => {
            SdkPropertyDefault::Enum { variants, default_index: *default_index }
        }
        desc::PropertyDefault::Resource { default_url, usage: raw_usage, kind } => {
            let mut usage = SdkResourceUse::NONE;
            for flag in raw_usage {
                match flag {
                    desc::ResourceUseFlag::Draw => usage |= SdkResourceUse::DRAW,
                    desc::ResourceUseFlag::Layout => usage |= SdkResourceUse::LAYOUT,
                }
            }
            SdkPropertyDefault::Resource { default_url, usage, kind: *kind }
        }
    }
}

fn validate_layer_type(desc: &desc::LayerDesc) -> Result<ValidatedLayerDesc, Error> {
    let input = match desc.input {
        desc::LayerInput::Frame => SdkLayerInput::Frame,
        desc::LayerInput::ViewportTiles => SdkLayerInput::ViewportTiles,
        desc::LayerInput::GeometryTiles => SdkLayerInput::GeometryTiles,
        desc::LayerInput::GeometryData => SdkLayerInput::GeometryData,
        desc::LayerInput::RasterTiles => SdkLayerInput::RasterTiles,
        desc::LayerInput::RasterDemTiles => SdkLayerInput::RasterDemTiles,
        desc::LayerInput::SourceTiles => SdkLayerInput::SourceTiles,
    };
    let tile_order = match desc.tile_order {
        desc::TileOrder::ById => SdkTileOrder::ById,
        desc::TileOrder::ByY => SdkTileOrder::ByY,
    };
    let terrain_mode = match desc.terrain_mode {
        desc::TerrainMode::Flat => SdkTerrainMode::Flat,
        desc::TerrainMode::Stands => SdkTerrainMode::Stands,
        desc::TerrainMode::StandsHidingBehindGround => SdkTerrainMode::StandsHidingBehindGround,
        desc::TerrainMode::Drapes => SdkTerrainMode::Drapes,
    };

    let enum_variants: Vec<Vec<&str>> = desc
        .properties
        .iter()
        .map(|p| match &p.default {
            desc::PropertyDefault::Enum { variants, .. } => variants.iter().map(String::as_str).collect(),
            _ => Vec::new(),
        })
        .collect();

    let defaults: Vec<_> = desc
        .properties
        .iter()
        .zip(&enum_variants)
        .map(|(property, variants)| scalar_default(&property.default, variants))
        .collect();

    let properties: Vec<SdkPropertyDesc<'_>> = desc
        .properties
        .iter()
        .zip(&defaults)
        .map(|(p, scalar)| {
            let scope = match p.scope {
                desc::PropertyScope::Paint => SdkPropertyScope::Paint,
                desc::PropertyScope::Layout => SdkPropertyScope::Layout,
            };
            let default = if p.map { SdkPropertyDefault::Map(scalar) } else { *scalar };
            SdkPropertyDesc {
                name: &p.name,
                scope,
                data_driven: p.data_driven,
                paint_lays_out: p.paint_lays_out,
                attribute_name: &p.attribute_name,
                default,
                transitions: p.effective_transitions(),
            }
        })
        .collect();

    let sdk_desc = SdkLayerDesc {
        name: &desc.name,
        input,
        tile_order,
        terrain_mode,
        is_volume: desc.is_volume,
        reports_content_elevation: desc.reports_content_elevation,
        reads_style_images: desc.reads_style_images,
        participates_in_placement: desc.participates_in_placement,
        properties: &properties,
    };
    validate_layer_desc(&sdk_desc).map_err(|e| Error::invalid_argument(e.into_message()))
}

pub(crate) struct StagedLayer {
    owner: HandleOwner,
    validated: ValidatedLayerDesc,
    registration_id: u64,
    target: Weak<GuestTarget>,
}

impl StagedLayer {
    pub(crate) fn name(&self) -> &str {
        self.validated.name()
    }

    pub(crate) fn build(self) -> Result<DynamicLayerType, Error> {
        let registration_id = self.registration_id;
        let target = self.target;
        self.validated
            .build(|name| Arc::new(PluginLayerHandler { owner: self.owner, name, registration_id, target }))
            .map_err(|e| Error::invalid_argument(e.into_message()))
    }
}

pub(crate) fn register_layer(
    owner: HandleOwner,
    desc: &desc::LayerDesc,
    payload: &[u8],
) -> Result<HostReply<u64>, Error> {
    let validated = validate_layer_type(desc)?;
    let registration_id = next_handle();
    let target = parse_registration_target(owner, payload, registration_id, true)?;

    with_registration(|builder, staged| {
        if builder.has_layer_type(validated.name()) || staged.has_layer_type(validated.name()) {
            return Err(Error::new(
                ErrorKind::AlreadyExists,
                format!("layer type '{}' is already registered", validated.name()),
            ));
        }
        Ok(())
    })?;

    Ok(HostReply::wire(&registration_id)?.with_on_commit(move || {
        with_registration(|builder, staged| {
            if builder.has_layer_type(validated.name()) || staged.has_layer_type(validated.name()) {
                return Err(Error::new(
                    ErrorKind::AlreadyExists,
                    format!("layer type '{}' is already registered", validated.name()),
                ));
            }
            target.accept();
            let weak = Arc::downgrade(&target);
            staged.stage_layer(StagedLayer { owner, validated, registration_id, target: weak }, target);
            Ok(())
        })
    }))
}
