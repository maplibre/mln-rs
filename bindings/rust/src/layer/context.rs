//! Borrowed context, tile, resource allocator, and draw-submission backends
//! over the memory-isolated Plugin ABI.

use core::any::Any;
use core::cell::{Cell, OnceCell};
use std::borrow::Cow;
#[expect(clippy::disallowed_types, reason = "mln-rs-plugin-guest intentionally avoids mln-rs-style dependency")]
use std::collections::HashMap;

use mln_plugin::backend::{
    DrawGroupBackend, DrawsBackend, EvaluateCxBackend, EvaluatedLayerBackend, FrameBackend, PaintResourcesBackend,
    PrepareCxMutBackend, PrepareCxReadBackend, ResourcesBackend, TileBackend, TileBuildCxBackend, TileGeometryBackend,
    TileGeometryBuilderBackend, UpdateCxMutBackend, UpdateCxReadBackend, ViewBackend,
};
use mln_plugin::{
    Alignment, CollisionItem, CollisionShape, Color, CompiledExpr, Composite, DrawGroup, DrawOptions, DrawRange, Error,
    EvaluatedLayer, Frame, FrameInfo, GroundFrame, GroundHeights, IndexBuffer, IndexStreamId, LatLng, LayoutResource,
    LendAt, LightInfo, LoadedFeatureInfo, LoadedResource, MAX_TEXTURES, MapMode, Mesh, MeshDesc, PaintAttributes,
    PlacementItemState, PointI16, Program, ProgramDesc, ProjectedPoint, ProjectionUbo, RasterTileInfo, RenderPass,
    RenderPasses, ResourceId, Resources, Result, SamplerState, ShadowFrameReceiver, ShadowParams, ShadowTileReceiver,
    SharedTargetInfo, StyleImageInfo, Target, Texture, TextureChannelType, TextureFormat, TextureSlot, Tile,
    TileChanges, TileGeometry, TileId, TileTransform, Vec2, VertexBinding, VertexBuffer, VertexStreamId, View,
    ViewInfo,
};
use mln_rpc::plugin::render::RenderOp;
use mln_rpc::plugin::wire::{
    BinderQuery, BinderValue, CameraRelativeProjectionReq, CompiledExprValue, CreateTargetReq, CreateTextureReq,
    CreateVerticesReq, DrawsSetCompositeReq, EvalCompiledExprReq, EvaluatedSnapshot, FEATURE_COMMAND_LIMIT,
    FeatureBatch, FeatureCommand, FrameSnapshot, GeometryStream, GroundHeightF32Req, GroundHeightsApplyReq, HandleReq,
    LayerPrepare, LayerUpdate, LayoutColumn, LayoutFile, LayoutProperty, LayoutRows, LayoutValueKind,
    MeshBindVerticesReq, MeshSetPaintReq, MeshSetSamplerReq, MeshSetTextureReq, NameReq, PaintEntry, PaintSlot,
    PaintValue, ProjectTilePointReq, PropertyValueReply, RasterTileMeta, SHADOW_DRAW_GROUP, StyleImageReq,
    TargetSetSizeReq, TileBuildCxInfoReply, TileBuildEvalLayoutReq, TileDrawAt, TileGeometryBatch,
    TileGeometryInfoReply, TilePaintAttributesReq, TilePointF64Req, TileProjectionReq, TileSnapshot,
    TileUnitTranslationReq, U32Req, WireMeshDesc, WireTileId, WireVertexAttribute, WireVertexBinding, WriteTextureReq,
    encode_draws_push_req_into, encode_draws_set_block_req_into,
};
use mln_rpc::plugin::{host, pod};

use crate::convert::{
    abi_err, alignment_to_wire, attribute_format_to_wire, collision_item_to_wire, collision_shape_from_wire,
    color_mode_to_wire, cull_face_mode_to_wire, draw_mode_to_wire, feature_id_from_wire, feature_type_from_wire,
    feature_type_to_wire, frame_info_from_wire, ground_frame_from_wire, lend_at_to_wire, light_info_from_wire,
    map_mode_from_wire, placement_item_state_from_wire, projected_point_from_wire, projection_variant_to_wire,
    sampler_state_to_wire, shadow_frame_from_wire, shadow_tile_receiver_from_wire, shared_target_info_from_wire,
    style_image_info_from_wire, texture_channel_type_to_wire, texture_format_to_wire, tile_transform_to_wire,
    view_info_from_wire,
};
use crate::extension::{Members, downcast_compiled_expr};
use crate::layer::handles::{
    AbiGroundHeights, AbiIndexBuffer, AbiLoadedResource, AbiMesh, AbiPaintAttributes, AbiTarget, AbiTexture,
    AbiVertexBuffer, downcast_ground_heights_mut, downcast_index_buffer, downcast_mesh, downcast_paint_attributes,
    downcast_program, downcast_target, downcast_texture, downcast_vertex_buffer,
};
use crate::layer::render;
use crate::program::create_program;
use crate::transport::{HostClient, ScratchBuf};

// EvaluatedLayer & EvaluateCx

pub(crate) struct AbiEvaluatedLayer {
    host: HostClient,
    handle: u64,
    snapshot: OnceCell<Result<EvaluatedSnapshot>>,
    members: OnceCell<Members>,
}

impl AbiEvaluatedLayer {
    #[must_use]
    pub(crate) const fn new(host: HostClient, handle: u64) -> Self {
        Self { host, handle, snapshot: OnceCell::new(), members: OnceCell::new() }
    }

    #[must_use]
    pub(crate) const fn handle(&self) -> u64 {
        self.handle
    }

    fn snapshot(&self) -> Result<&EvaluatedSnapshot> {
        self.snapshot
            .get_or_init(|| self.host.call_wire_no_req(host::EvaluatedSnapshot, self.handle).map(|(value, _)| value))
            .as_ref()
            .map_err(Clone::clone)
    }

    fn slot(&self, slot: u32) -> Result<&PaintSlot> {
        self.snapshot()?.paint.get(slot as usize).ok_or_else(|| Error::invalid_argument("paint slot out of range"))
    }

    fn uniform(&self, slot: u32) -> Result<&PropertyValueReply> {
        match &self.slot(slot)?.value {
            PaintValue::Uniform(value) => Ok(value),
            PaintValue::Map(..) => Err(Error::invalid_argument("expected a scalar paint property")),
        }
    }

    fn map(&self, slot: u32) -> Result<(LayoutValueKind, &[PaintEntry])> {
        match &self.slot(slot)?.value {
            PaintValue::Map(kind, entries) => Ok((*kind, entries)),
            PaintValue::Uniform(_) => Err(Error::invalid_argument("expected a paint map")),
        }
    }

    fn entry(&self, slot: u32, key: &str, expected: LayoutValueKind) -> Result<Option<&PropertyValueReply>> {
        let (kind, entries) = self.map(slot)?;
        if kind != expected && !(kind == LayoutValueKind::Enum && expected == LayoutValueKind::String) {
            return Err(Error::invalid_argument("wrong paint map type"));
        }
        Ok(find_entry(entries, key).and_then(|entry| entry.value.as_ref()))
    }
}

fn find_entry<'a>(entries: &'a [PaintEntry], key: &str) -> Option<&'a PaintEntry> {
    entries.binary_search_by(|entry| entry.key.as_str().cmp(key)).ok().map(|i| &entries[i])
}

impl EvaluatedLayerBackend for AbiEvaluatedLayer {
    fn id(&self) -> &str {
        self.snapshot().map_or("", |snapshot| &snapshot.id)
    }

    fn paint_is_constant(&self, slot: u32) -> bool {
        self.slot(slot).is_ok_and(|value| value.constant)
    }

    fn paint_f32(&self, slot: u32) -> Result<f32> {
        match self.uniform(slot)? {
            PropertyValueReply::F32(v) => Ok(*v),
            _ => Err(Error::invalid_argument("expected f32 paint property")),
        }
    }

    fn paint_f32_constant_or(&self, slot: u32, fallback: f32) -> Result<f32> {
        let value = self.paint_f32(slot)?;
        Ok(if self.paint_is_constant(slot) { value } else { fallback })
    }

    fn paint_bool(&self, slot: u32) -> Result<bool> {
        match self.uniform(slot)? {
            PropertyValueReply::Bool(v) => Ok(*v),
            _ => Err(Error::invalid_argument("expected bool paint property")),
        }
    }

    fn paint_color(&self, slot: u32) -> Result<Color> {
        match self.uniform(slot)? {
            PropertyValueReply::Color(v) => Ok(*v),
            _ => Err(Error::invalid_argument("expected color paint property")),
        }
    }

    fn paint_color_constant_or(&self, slot: u32, fallback: Color) -> Result<Color> {
        let value = self.paint_color(slot)?;
        Ok(if self.paint_is_constant(slot) { value } else { fallback })
    }

    fn paint_vec2(&self, slot: u32) -> Result<Vec2> {
        match self.uniform(slot)? {
            PropertyValueReply::Vec2(v) => Ok(*v),
            _ => Err(Error::invalid_argument("expected vec2 paint property")),
        }
    }

    fn paint_lat_lng(&self, slot: u32) -> Result<LatLng> {
        match self.uniform(slot)? {
            PropertyValueReply::LatLng(v) => Ok(*v),
            _ => Err(Error::invalid_argument("expected lat_lng paint property")),
        }
    }

    fn paint_rotation_degrees(&self, slot: u32) -> Result<f32> {
        match self.uniform(slot)? {
            PropertyValueReply::RotationDegrees(v) => Ok(*v),
            _ => Err(Error::invalid_argument("expected rotation_degrees paint property")),
        }
    }

    fn paint_str(&self, slot: u32) -> Result<&str> {
        match self.uniform(slot)? {
            PropertyValueReply::String(v) | PropertyValueReply::NamedEnum(v, _) => Ok(v),
            _ => Err(Error::invalid_argument("expected str paint property")),
        }
    }

    fn paint_enum(&self, slot: u32) -> Result<u32> {
        match self.uniform(slot)? {
            PropertyValueReply::NamedEnum(_, v) => Ok(*v),
            _ => Err(Error::invalid_argument("expected enum paint property")),
        }
    }

    fn paint_map_keys(&self, slot: u32) -> Result<Vec<String>> {
        Ok(self.map(slot)?.1.iter().map(|entry| entry.key.clone()).collect())
    }

    fn paint_map_is_constant(&self, slot: u32, key: &str) -> bool {
        self.map(slot).is_ok_and(|(_, entries)| find_entry(entries, key).is_none_or(|entry| entry.constant))
    }

    fn paint_map_f32(&self, slot: u32, key: &str) -> Result<Option<f32>> {
        match self.entry(slot, key, LayoutValueKind::F32)? {
            None => Ok(None),
            Some(PropertyValueReply::F32(v)) => Ok(Some(*v)),
            _ => Err(Error::native("inconsistent paint map value")),
        }
    }

    fn paint_map_bool(&self, slot: u32, key: &str) -> Result<Option<bool>> {
        match self.entry(slot, key, LayoutValueKind::Bool)? {
            None => Ok(None),
            Some(PropertyValueReply::Bool(v)) => Ok(Some(*v)),
            _ => Err(Error::native("inconsistent paint map value")),
        }
    }

    fn paint_map_color(&self, slot: u32, key: &str) -> Result<Option<Color>> {
        match self.entry(slot, key, LayoutValueKind::Color)? {
            None => Ok(None),
            Some(PropertyValueReply::Color(v)) => Ok(Some(*v)),
            _ => Err(Error::native("inconsistent paint map value")),
        }
    }

    fn paint_map_vec2(&self, slot: u32, key: &str) -> Result<Option<Vec2>> {
        match self.entry(slot, key, LayoutValueKind::Vec2)? {
            None => Ok(None),
            Some(PropertyValueReply::Vec2(v)) => Ok(Some(*v)),
            _ => Err(Error::native("inconsistent paint map value")),
        }
    }

    fn paint_map_lat_lng(&self, slot: u32, key: &str) -> Result<Option<LatLng>> {
        match self.entry(slot, key, LayoutValueKind::LatLng)? {
            None => Ok(None),
            Some(PropertyValueReply::LatLng(v)) => Ok(Some(*v)),
            _ => Err(Error::native("inconsistent paint map value")),
        }
    }

    fn paint_map_rotation_degrees(&self, slot: u32, key: &str) -> Result<Option<f32>> {
        match self.entry(slot, key, LayoutValueKind::RotationDegrees)? {
            None => Ok(None),
            Some(PropertyValueReply::RotationDegrees(v)) => Ok(Some(*v)),
            _ => Err(Error::native("inconsistent paint map value")),
        }
    }

    fn paint_map_string(&self, slot: u32, key: &str) -> Result<Option<String>> {
        match self.entry(slot, key, LayoutValueKind::String)? {
            None => Ok(None),
            Some(PropertyValueReply::String(v) | PropertyValueReply::NamedEnum(v, _)) => Ok(Some(v.clone())),
            _ => Err(Error::native("inconsistent paint map value")),
        }
    }

    fn paint_map_enum(&self, slot: u32, key: &str) -> Result<Option<u32>> {
        match self.entry(slot, key, LayoutValueKind::Enum)? {
            None => Ok(None),
            Some(PropertyValueReply::NamedEnum(_, v)) => Ok(Some(*v)),
            _ => Err(Error::native("inconsistent paint map value")),
        }
    }

    fn member_any(&self, name: &str) -> Option<&(dyn Any + Send + Sync)> {
        let snapshot = self.snapshot().ok()?;
        self.members.get_or_init(|| Members::resolve(&snapshot.members)).get(name)
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

pub(crate) struct AbiEvaluateCx {
    host: HostClient,
    handle: u64,
    evaluated: AbiEvaluatedLayer,
    time_point_ns: Option<i64>,
}

impl AbiEvaluateCx {
    #[must_use]
    pub(crate) const fn new(host: HostClient, handle: u64, evaluated_handle: u64, time_point_ns: Option<i64>) -> Self {
        Self { host, handle, evaluated: AbiEvaluatedLayer::new(host, evaluated_handle), time_point_ns }
    }
}

impl EvaluateCxBackend for AbiEvaluateCx {
    fn evaluated(&self) -> EvaluatedLayer<'_> {
        EvaluatedLayer::from_backend(&self.evaluated)
    }

    fn time_point_ns(&self) -> Option<i64> {
        self.time_point_ns
    }

    fn eval_expr_f32(&self, expr: &CompiledExpr<f32>, fallback: f32) -> f32 {
        let expr_handle = downcast_compiled_expr(expr);
        if expr_handle == 0 {
            return fallback;
        }
        let req = EvalCompiledExprReq { expr_handle, fallback: CompiledExprValue::F32(fallback) };
        match self.host.call_wire(host::EvaluateCxEvalExpr, self.handle, &req, &[]) {
            Ok((CompiledExprValue::F32(v), _)) => v,
            _ => fallback,
        }
    }

    fn eval_expr_color(&self, expr: &CompiledExpr<Color>, fallback: Color) -> Color {
        let expr_handle = downcast_compiled_expr(expr);
        if expr_handle == 0 {
            return fallback;
        }
        let req = EvalCompiledExprReq { expr_handle, fallback: CompiledExprValue::Color(fallback) };
        match self.host.call_wire(host::EvaluateCxEvalExpr, self.handle, &req, &[]) {
            Ok((CompiledExprValue::Color(c), _)) => c,
            _ => fallback,
        }
    }

    fn eval_expr_vec2(&self, expr: &CompiledExpr<Vec2>, fallback: Vec2) -> Vec2 {
        let expr_handle = downcast_compiled_expr(expr);
        if expr_handle == 0 {
            return fallback;
        }
        let req = EvalCompiledExprReq { expr_handle, fallback: CompiledExprValue::Vec2(fallback) };
        match self.host.call_wire(host::EvaluateCxEvalExpr, self.handle, &req, &[]) {
            Ok((CompiledExprValue::Vec2(v), _)) => v,
            _ => fallback,
        }
    }
}

// View & Frame

pub(crate) struct AbiView {
    host: HostClient,
    handle: u64,
    info: OnceCell<ViewInfo>,
    height_meters_per_world_unit: OnceCell<f64>,
    globe_scale: Cell<Option<(u32, f32)>>,
}

impl AbiView {
    #[must_use]
    pub(crate) const fn new(host: HostClient, handle: u64) -> Self {
        Self {
            host,
            handle,
            info: OnceCell::new(),
            height_meters_per_world_unit: OnceCell::new(),
            globe_scale: Cell::new(None),
        }
    }
}

impl ViewBackend for AbiView {
    fn info(&self) -> ViewInfo {
        *self.info.get_or_init(|| {
            self.host.call_wire_no_req(host::ViewInfo, self.handle).map_or(
                ViewInfo {
                    width: 0,
                    height: 0,
                    zoom: 0.0,
                    integer_zoom: 0,
                    angle_rad: 0.0,
                    pitch_rad: 0.0,
                    camera_to_center_distance: 0.0,
                    is_globe: false,
                    world_wraps: false,
                    center: LatLng::default(),
                    roll_rad: 0.0,
                    fov_rad: 0.0,
                },
                |(v, _)| view_info_from_wire(v),
            )
        })
    }

    fn eye_world(&self) -> [f64; 3] {
        self.host.call_wire_no_req(host::ViewEyeWorld, self.handle).map_or([0.0; 3], |(v, _)| v)
    }

    fn world_from_lat_lng(&self, lat_lng: LatLng) -> Result<(f64, f64)> {
        let (pt, _) = self.host.call_wire(host::ViewWorldFromLatLng, self.handle, &lat_lng, &[])?;
        Ok(pt)
    }

    fn lat_lng_near_center(&self, lat_lng: LatLng) -> Result<LatLng> {
        let (ll, _) = self.host.call_wire(host::ViewLatLngNearCenter, self.handle, &lat_lng, &[])?;
        Ok(ll)
    }

    fn ground_meters_per_world_unit_at(&self, lat_lng: LatLng) -> f64 {
        self.host.call_wire(host::ViewGroundMetersPerWorldUnit, self.handle, &lat_lng, &[]).map_or(0.0, |(v, _)| v)
    }

    fn world_copies(&self) -> Result<Vec<i16>> {
        let (copies, _) = self.host.call_wire_no_req(host::ViewWorldCopies, self.handle)?;
        Ok(copies)
    }

    fn project_tile_point(&self, tile_id: TileId, x: f64, y: f64, elevation_m: f64) -> Result<ProjectedPoint> {
        let req = ProjectTilePointReq { tile_id, x, y, elevation_m };
        let (pt, _) = self.host.call_wire(host::ViewProjectTilePoint, self.handle, &req, &[])?;
        Ok(projected_point_from_wire(pt))
    }

    fn map_aligned_scale_at(&self, tile_id: TileId, x: f64, y: f64) -> f64 {
        let req = TilePointF64Req { tile_id, x, y };
        self.host.call_wire(host::ViewMapAlignedScaleAt, self.handle, &req, &[]).map_or(1.0, |(v, _)| v)
    }

    fn globe_extrude_scale(&self, tile_id: TileId) -> f32 {
        // The globe conversion depends on the view and canonical zoom, not position.
        if let Some((z, scale)) = self.globe_scale.get()
            && z == tile_id.canonical_z
        {
            return scale;
        }
        let Ok((scale, _)) = self.host.call_wire(host::ViewGlobeExtrudeScale, self.handle, &tile_id, &[]) else {
            return 1.0;
        };
        self.globe_scale.set(Some((tile_id.canonical_z, scale)));
        scale
    }

    fn tile_unit_translation(&self, tile_id: TileId, translate: Vec2, anchor: Alignment) -> Result<Vec2> {
        let req = TileUnitTranslationReq { tile_id, translate, anchor: alignment_to_wire(anchor) };
        let (out, _) = self.host.call_wire(host::ViewTileUnitTranslation, self.handle, &req, &[])?;
        Ok(out)
    }

    fn tile_ground_frame(&self, tile_id: TileId, x: f64, y: f64) -> Result<Option<GroundFrame>> {
        let req = TilePointF64Req { tile_id, x, y };
        let (out, _) = self.host.call_wire(host::ViewTileGroundFrame, self.handle, &req, &[])?;
        Ok(out.map(ground_frame_from_wire))
    }

    fn height_meters_per_world_unit(&self) -> f64 {
        *self.height_meters_per_world_unit.get_or_init(|| {
            self.host.call_wire_no_req(host::ViewHeightMetersPerWorldUnit, self.handle).map_or(0.0, |(v, _)| v)
        })
    }
}

struct Projections {
    transform: mln_rpc::plugin::wire::WireTileTransform,
    #[expect(clippy::disallowed_types, reason = "the guest does not depend on mln-rs-style")]
    indices: HashMap<WireTileId, usize>,
    values: Vec<ProjectionUbo>,
}

pub(crate) struct AbiFrame {
    host: HostClient,
    handle: u64,
    info: FrameInfo,
    view: AbiView,
    light: LightInfo,
    shadow: Option<(ShadowParams, ShadowFrameReceiver)>,
    collision_shapes: OnceCell<Vec<CollisionShape>>,
    draw_tiles: Vec<WireTileId>,
    projections: OnceCell<Projections>,
}

impl AbiFrame {
    pub(crate) fn for_prepare(host: HostClient, req: &LayerPrepare) -> Self {
        let mut frame = Self::new(host, req.frame);
        frame.draw_tiles = req.tiles.iter().map(|(tile, _)| tile.draw_id).collect();
        frame
    }

    pub(crate) fn new(host: HostClient, meta: FrameSnapshot) -> Self {
        Self {
            host,
            handle: meta.handle,
            info: frame_info_from_wire(meta.info),
            view: AbiView::new(host, meta.view_handle),
            light: light_info_from_wire(meta.light),
            shadow: meta.shadow.map(shadow_frame_from_wire),
            collision_shapes: OnceCell::new(),
            draw_tiles: Vec::new(),
            projections: OnceCell::new(),
        }
    }

    #[must_use]
    pub(crate) const fn handle(&self) -> u64 {
        self.handle
    }

    fn shapes(&self) -> &[CollisionShape] {
        self.collision_shapes.get_or_init(|| {
            self.host
                .call_wire_no_req(host::FrameCollisionShapes, self.handle)
                .map_or_default(|(list, _)| list.into_iter().map(collision_shape_from_wire).collect())
        })
    }
}

impl FrameBackend for AbiFrame {
    fn info(&self) -> FrameInfo {
        self.info
    }

    fn view(&self) -> View<'_> {
        View::from_backend(&self.view)
    }

    fn light(&self) -> LightInfo {
        self.light
    }

    fn tile_projection(&self, tile_id: TileId, transform: TileTransform) -> Result<ProjectionUbo> {
        let id = tile_id;
        let transform = tile_transform_to_wire(transform);
        // Most tiled layers use one transform across the visible cover. Fetch it
        // lazily so layers that do not project tiles never pay for the matrices.
        if self.projections.get().is_none() && self.draw_tiles.len() > 1 && self.draw_tiles.contains(&id) {
            let req = mln_rpc::plugin::wire::TileProjections { transform, tiles: self.draw_tiles.clone() };
            let (values, _) = self.host.call_wire(host::FrameTileProjections, self.handle, &req, &[])?;
            if values.len() != req.tiles.len() {
                return Err(Error::native("incomplete tile projections"));
            }
            let indices = req.tiles.into_iter().zip(0..).collect();
            let _ = self.projections.set(Projections { transform, indices, values });
        }
        if let Some(batch) = self.projections.get()
            && batch.transform == transform
            && let Some(ubo) = batch.indices.get(&id).and_then(|&i| batch.values.get(i))
        {
            return Ok(*ubo);
        }
        let req = mln_rpc::plugin::wire::TileProjections { transform, tiles: vec![id] };
        let (mut values, _) = self.host.call_wire(host::FrameTileProjections, self.handle, &req, &[])?;
        values.pop().ok_or_else(|| Error::native("missing tile projection"))
    }

    fn camera_relative_projection(&self, origin_world: [f64; 3], volume_depth: bool) -> [f32; 16] {
        let req = CameraRelativeProjectionReq { origin_world, volume_depth };
        self.host.call_wire(host::FrameCameraRelativeProjection, self.handle, &req, &[]).map_or([0.0; 16], |(m, _)| m)
    }

    fn ground_height(&self, tile_id: TileId, x: f32, y: f32) -> f32 {
        let req = GroundHeightF32Req { tile_id, x, y };
        self.host.call_wire(host::FrameGroundHeight, self.handle, &req, &[]).map_or(0.0, |(v, _)| v)
    }

    fn ground_depth_texture(&self) -> Option<Texture> {
        let (info, _) = self.host.call_wire_no_req(host::FrameGroundDepthTexture, self.handle).ok()?;
        info.map(|meta| AbiTexture::from_info(self.host, meta))
    }

    fn shadow_frame(&self) -> Option<(ShadowParams, ShadowFrameReceiver)> {
        self.shadow
    }

    fn shadow_map_texture(&self) -> Result<Texture> {
        let (meta, _) = self.host.call_wire_no_req(host::FrameShadowMapTexture, self.handle)?;
        Ok(AbiTexture::from_info(self.host, meta))
    }

    fn shadow_caster_projection(&self, tile_id: TileId, transform: TileTransform) -> Result<ProjectionUbo> {
        let req = TileProjectionReq { tile_id, transform: tile_transform_to_wire(transform) };
        let (ubo, _) = self.host.call_wire(host::FrameShadowCasterProjection, self.handle, &req, &[])?;
        Ok(ubo)
    }

    fn shadow_tile_receiver(&self, tile_id: TileId, transform: TileTransform) -> Result<ShadowTileReceiver> {
        let req = TileProjectionReq { tile_id, transform: tile_transform_to_wire(transform) };
        let (rx, _) = self.host.call_wire(host::FrameShadowTileReceiver, self.handle, &req, &[])?;
        Ok(shadow_tile_receiver_from_wire(rx))
    }

    fn collision_shape_count(&self) -> usize {
        self.shapes().len()
    }

    fn collision_shape(&self, index: usize) -> Option<CollisionShape> {
        self.shapes().get(index).copied()
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

// TileGeometry & Tile

struct CachedTileGeometryInfo {
    info: TileGeometryInfoReply,
    metadata: Vec<u8>,
}

pub(crate) struct AbiTileGeometry {
    host: HostClient,
    handle: u64,
    cached: OnceCell<CachedTileGeometryInfo>,
    binders: Cell<Option<(BinderQuery, Vec<BinderValue>)>>,
}

impl AbiTileGeometry {
    #[must_use]
    pub(crate) const fn new(host: HostClient, handle: u64) -> Self {
        Self { host, handle, cached: OnceCell::new(), binders: Cell::new(None) }
    }

    // Geometry is borrowed for one callback. Cache one layer and zoom so
    // querying an arbitrary sequence of zooms cannot grow the cache.
    fn binder(&self, layer_id: &str, slot: u32, key: Option<&str>, zoom: Option<f32>) -> (f32, Option<f32>) {
        let Ok(slot) = u16::try_from(slot) else { return (0.0, None) };
        let cached = self.binders.take().filter(|(query, _)| {
            query.layer_id == layer_id && zoom.is_none_or(|z| z.to_bits() == query.zoom.to_bits())
        });
        let (query, values) = cached.unwrap_or_else(|| {
            let query = BinderQuery { layer_id: layer_id.to_owned(), zoom: zoom.unwrap_or_default() };
            let values = self
                .host
                .call_wire(host::TileGeometryBinders, self.handle, &query, &[])
                .map_or_else(|_| Vec::new(), |(values, _)| values);
            (query, values)
        });
        let value = values
            .iter()
            .find(|v| v.slot == slot && v.key.as_deref() == key)
            .map_or((0.0, None), |v| (v.factor, v.maximum));
        self.binders.set(Some((query, values)));
        value
    }

    fn cached(&self) -> &CachedTileGeometryInfo {
        self.cached.get_or_init(|| match self.host.call_wire_no_req(host::TileGeometryInfo, self.handle) {
            Ok((info, metadata)) => CachedTileGeometryInfo { info, metadata },
            Err(_) => CachedTileGeometryInfo {
                info: TileGeometryInfoReply {
                    vertex_streams: Vec::new(),
                    index_counts: Vec::new(),
                    draw_ranges: Vec::new(),
                    max_elevation: 0.0,
                },
                metadata: Vec::new(),
            },
        })
    }
}

impl TileGeometryBackend for AbiTileGeometry {
    fn vertex_stream_count(&self) -> usize {
        self.cached().info.vertex_streams.len()
    }

    fn vertex_count(&self, stream: VertexStreamId) -> usize {
        self.cached().info.vertex_streams.get(stream.index() as usize).map_or(0, |s| s.count as usize)
    }

    fn vertex_stride(&self, stream: VertexStreamId) -> u32 {
        self.cached().info.vertex_streams.get(stream.index() as usize).map_or(0, |s| s.stride)
    }

    fn index_stream_count(&self) -> usize {
        self.cached().info.index_counts.len()
    }

    fn index_count(&self, stream: IndexStreamId) -> usize {
        self.cached().info.index_counts.get(stream.index() as usize).map_or(0, |&c| c as usize)
    }

    fn draw_ranges(&self) -> Cow<'_, [DrawRange]> {
        Cow::Borrowed(&self.cached().info.draw_ranges)
    }

    fn metadata(&self) -> &[u8] {
        &self.cached().metadata
    }

    fn max_elevation(&self) -> f32 {
        self.cached().info.max_elevation
    }

    fn binder_interpolation_factor(&self, layer_id: &str, paint_slot: u32, zoom: f32) -> f32 {
        self.binder(layer_id, paint_slot, None, Some(zoom)).0
    }

    fn binder_map_interpolation_factor(&self, layer_id: &str, paint_slot: u32, key: &str, zoom: f32) -> f32 {
        self.binder(layer_id, paint_slot, Some(key), Some(zoom)).0
    }

    fn binder_statistics_max_f32(&self, layer_id: &str, paint_slot: u32) -> Option<f32> {
        self.binder(layer_id, paint_slot, None, None).1
    }
}

pub(crate) struct AbiTile {
    host: HostClient,
    handle: u64,
    info: TileSnapshot,
    geometry: Option<AbiTileGeometry>,
    raster_info: OnceCell<Option<(RasterTileMeta, Vec<u8>)>>,
}

impl AbiTile {
    pub(crate) fn new(host: HostClient, info: TileSnapshot) -> Self {
        let geometry = (info.geometry_handle != 0).then(|| AbiTileGeometry::new(host, info.geometry_handle));
        Self { host, handle: info.handle, info, geometry, raster_info: OnceCell::new() }
    }
}

impl TileBackend for AbiTile {
    fn id(&self) -> TileId {
        self.info.id
    }

    fn draw_id(&self) -> TileId {
        self.info.draw_id
    }

    fn shadow_only(&self) -> bool {
        self.info.shadow_only
    }

    fn render_passes(&self) -> RenderPasses {
        self.info.render_passes
    }

    fn has_data_for_pass(&self, pass: RenderPass) -> bool {
        self.info.data_passes.contains(pass.into())
    }

    fn geometry(&self) -> Option<TileGeometry<'_>> {
        self.geometry.as_ref().map(|g| TileGeometry::from_backend(g))
    }

    fn geometry_vertices(&self, stream: VertexStreamId) -> Option<VertexBuffer> {
        let (handle_opt, _): (Option<u64>, _) = self
            .host
            .call_wire(host::TileGeometryVertices, self.handle, &U32Req { value: stream.index() }, &[])
            .ok()?;
        let handle = handle_opt.filter(|&h| h != 0)?;
        Some(VertexBuffer::from_handle(Box::new(AbiVertexBuffer { host: self.host, handle })))
    }

    fn geometry_indexes(&self, stream: IndexStreamId) -> Option<IndexBuffer> {
        let (handle_opt, _): (Option<u64>, _) =
            self.host.call_wire(host::TileGeometryIndexes, self.handle, &U32Req { value: stream.index() }, &[]).ok()?;
        let handle = handle_opt.filter(|&h| h != 0)?;
        Some(IndexBuffer::from_handle(Box::new(AbiIndexBuffer { host: self.host, handle })))
    }

    fn paint_attributes(&self, res: &mut Resources<'_>, evaluated: EvaluatedLayer<'_>) -> Option<PaintAttributes> {
        self.paint_attributes_with_keys(res, evaluated, &[])
    }

    fn paint_attributes_with_keys(
        &self,
        res: &mut Resources<'_>,
        evaluated: EvaluatedLayer<'_>,
        keys: &[(u32, &str)],
    ) -> Option<PaintAttributes> {
        let resources_handle = downcast_resources(res).ok()?;
        let evaluated_handle = downcast_evaluated(evaluated).ok()?;
        let req = TilePaintAttributesReq { resources_handle, evaluated_handle };
        let payload = if keys.is_empty() {
            Vec::new()
        } else {
            let map_keys: Vec<(u32, String)> = keys.iter().map(|&(s, k)| (s, k.to_owned())).collect();
            mln_rpc::encode_wire(&map_keys).ok()?
        };
        let (handle_opt, _) = self.host.call_wire(host::TilePaintAttributes, self.handle, &req, &payload).ok()?;
        let handle = handle_opt.filter(|&h| h != 0)?;
        Some(PaintAttributes::from_handle(Box::new(AbiPaintAttributes { host: self.host, handle })))
    }

    fn raster_info(&self) -> Option<RasterTileInfo<'_>> {
        let cached = self.raster_info.get_or_init(|| {
            let (meta_opt, payload) = self.host.call_wire_no_req(host::TileRasterInfo, self.handle).ok()?;
            meta_opt.map(|meta| (meta, payload))
        });
        let (meta, pixels) = cached.as_ref()?;
        Some(RasterTileInfo { image_id: meta.image_id, width: meta.width, height: meta.height, pixels })
    }

    fn resource(&self, index: usize) -> Option<LoadedResource> {
        let idx = u32::try_from(index).ok()?;
        let (meta_opt, _) = self.host.call_wire(host::TileResource, self.handle, &U32Req { value: idx }, &[]).ok()?;
        meta_opt.map(|meta| AbiLoadedResource::from_meta(self.host, meta))
    }

    fn placement_version(&self) -> u64 {
        self.info.placement_version
    }

    fn placement_states(&self) -> Cow<'_, [PlacementItemState]> {
        let states = self
            .host
            .call_wire_no_req(host::TilePlacementStates, self.handle)
            .map_or_default(|(list, _)| list.into_iter().map(placement_item_state_from_wire).collect());
        Cow::Owned(states)
    }
}

// UpdateCx, PaintResources & PrepareCx

pub(crate) struct AbiUpdateCxRead {
    evaluated: AbiEvaluatedLayer,
    source_max_zoom: Option<u8>,
    host: HostClient,
    handle: u64,
    tiles: OnceCell<Vec<AbiTile>>,
}

impl AbiUpdateCxRead {
    pub(crate) fn new(host: HostClient, req: LayerUpdate) -> Self {
        Self {
            evaluated: AbiEvaluatedLayer::new(host, req.evaluated),
            source_max_zoom: req.source_max_zoom,
            host,
            handle: req.update_cx,
            tiles: OnceCell::new(),
        }
    }

    fn tiles(&self) -> &[AbiTile] {
        self.tiles.get_or_init(|| {
            self.host
                .call_wire_no_req(host::UpdateCxTiles, self.handle)
                .map_or_default(|(tiles, _)| tiles.into_iter().map(|tile| AbiTile::new(self.host, tile)).collect())
        })
    }
}

impl UpdateCxReadBackend for AbiUpdateCxRead {
    fn evaluated(&self) -> EvaluatedLayer<'_> {
        EvaluatedLayer::from_backend(&self.evaluated)
    }

    fn source_max_zoom(&self) -> Option<u8> {
        self.source_max_zoom
    }

    fn tile_count(&self) -> usize {
        self.tiles().len()
    }

    fn tile(&self, index: usize) -> Option<Tile<'_>> {
        self.tiles().get(index).map(|t| Tile::from_backend(t))
    }
}

pub(crate) struct AbiUpdateCxMut {
    pub(crate) host: HostClient,
    pub(crate) handle: u64,
}

impl UpdateCxMutBackend for AbiUpdateCxMut {
    fn pick_tiles(&mut self, tiles: &[TileId]) -> Result<()> {
        let wire: Vec<WireTileId> = tiles.to_vec();
        let _ = self.host.call_wire(host::UpdateCxPickTiles, self.handle, &wire, &[])?;
        Ok(())
    }

    fn set_elevation_bounds(&mut self, min_elevation: f32, max_elevation: f32) -> Result<()> {
        let req = (min_elevation, max_elevation);
        let _ = self.host.call_wire(host::UpdateCxSetElevationBounds, self.handle, &req, &[])?;
        Ok(())
    }
}

pub(crate) struct AbiPaintResources {
    pub(crate) host: HostClient,
    pub(crate) handle: u64,
}

impl PaintResourcesBackend for AbiPaintResources {
    fn paint_resource(&self, paint_slot: u32) -> Option<LoadedResource> {
        let (meta_opt, _) =
            self.host.call_wire(host::PaintResource, self.handle, &U32Req { value: paint_slot }, &[]).ok()?;
        meta_opt.map(|meta| AbiLoadedResource::from_meta(self.host, meta))
    }
}

pub(crate) struct AbiPrepareCxRead {
    host: HostClient,
    handle: u64,
    tiles: Vec<AbiTile>,
    picked_tiles: Vec<TileId>,
    destination: SharedTargetInfo,
    style_image_version: u64,
}

impl AbiPrepareCxRead {
    pub(crate) fn new(host: HostClient, req: LayerPrepare) -> Self {
        Self {
            host,
            handle: req.prepare_cx,
            tiles: req
                .tiles
                .into_iter()
                .map(|(tile, values)| {
                    let tile = AbiTile::new(host, tile);
                    if let Some(geometry) = &tile.geometry {
                        geometry.binders.set(Some((req.binders.clone(), values)));
                    }
                    tile
                })
                .collect(),
            picked_tiles: req.picked_tiles,
            destination: shared_target_info_from_wire(req.destination),
            style_image_version: req.style_image_version,
        }
    }
}

impl PaintResourcesBackend for AbiPrepareCxRead {
    fn paint_resource(&self, paint_slot: u32) -> Option<LoadedResource> {
        let (meta_opt, _) =
            self.host.call_wire(host::PaintResource, self.handle, &U32Req { value: paint_slot }, &[]).ok()?;
        meta_opt.map(|meta| AbiLoadedResource::from_meta(self.host, meta))
    }
}

impl PrepareCxReadBackend for AbiPrepareCxRead {
    fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    fn tile(&self, index: usize) -> Option<Tile<'_>> {
        self.tiles.get(index).map(|t| Tile::from_backend(t))
    }

    fn picked_tiles(&self) -> Vec<TileId> {
        self.picked_tiles.clone()
    }

    fn destination_info(&self) -> SharedTargetInfo {
        self.destination
    }

    fn style_image_version(&self) -> u64 {
        self.style_image_version
    }

    fn style_image_info(&self, name: &str) -> Option<StyleImageInfo> {
        let req = StyleImageReq { name: name.to_owned(), include_pixels: false };
        let (info_opt, _) = self.host.call_wire(host::PrepareCxStyleImage, self.handle, &req, &[]).ok()?;
        info_opt.map(style_image_info_from_wire)
    }

    fn style_image_pixels(&self, name: &str) -> Option<Cow<'_, [u8]>> {
        let req = StyleImageReq { name: name.to_owned(), include_pixels: true };
        let (info_opt, payload) = self.host.call_wire(host::PrepareCxStyleImage, self.handle, &req, &[]).ok()?;
        let _ = info_opt?;
        Some(Cow::Owned(payload))
    }
}

pub(crate) struct AbiPrepareCxMut<'a, T: 'static> {
    host: HostClient,
    handle: u64,
    resources: AbiResources,
    #[expect(clippy::disallowed_types, reason = "mln-rs-plugin-guest intentionally avoids mln-rs-style dependency")]
    tile_resources: &'a mut HashMap<u64, T>,
    #[expect(clippy::disallowed_types, reason = "the guest does not depend on mln-rs-style")]
    states: HashMap<TileId, (u64, TileChanges)>,
}

impl<'a, T: 'static> AbiPrepareCxMut<'a, T> {
    #[expect(clippy::disallowed_types, reason = "mln-rs-plugin-guest intentionally avoids mln-rs-style dependency")]
    pub(crate) fn new(host: HostClient, req: &mut LayerPrepare, tile_resources: &'a mut HashMap<u64, T>) -> Self {
        let states = req
            .tile_states
            .drain(..)
            .map(|tile| (tile.id, (tile.resources, TileChanges::from_bits(tile.changes).unwrap_or_default())))
            .collect();
        Self {
            host,
            handle: req.prepare_cx,
            resources: AbiResources { host, handle: req.resources },
            tile_resources,
            states,
        }
    }

    fn resource(&self, id: TileId) -> Result<Option<u64>> {
        match self.states.get(&id) {
            Some(&(handle, _)) => Ok((handle != 0).then_some(handle)),
            None if id.is_valid() => Ok(None),
            None => Err(Error::invalid_argument("invalid tile ID")),
        }
    }
}

impl<T: 'static> PrepareCxMutBackend for AbiPrepareCxMut<'_, T> {
    fn resources(&mut self) -> Resources<'_> {
        Resources::from_backend(&mut self.resources)
    }

    fn tile_resources_mut(&mut self, tile_id: TileId) -> Result<Option<&mut dyn Any>> {
        let res_handle = self.resource(tile_id)?;
        Ok(res_handle.and_then(|handle| self.tile_resources.get_mut(&handle)).map(|v| {
            let any: &mut dyn Any = v;
            any
        }))
    }

    fn tile_resources_and_allocator(&mut self, tile_id: TileId) -> Result<(Option<&mut dyn Any>, Resources<'_>)> {
        let res_handle = self.resource(tile_id)?;
        let slot: Option<&mut dyn Any> = res_handle.and_then(|handle| self.tile_resources.get_mut(&handle)).map(|v| {
            let any: &mut dyn Any = v;
            any
        });
        Ok((slot, Resources::from_backend(&mut self.resources)))
    }

    fn take_tile_changes(&mut self, tile_id: TileId) -> TileChanges {
        let Some((_, pending)) = self.states.get_mut(&tile_id) else { return TileChanges::NONE };
        if pending.is_empty() {
            return TileChanges::NONE;
        }
        if render::send(self.host, RenderOp::TakeTileChanges, self.handle, &tile_id, &[]).is_err() {
            return TileChanges::NONE;
        }
        core::mem::take(pending)
    }

    fn style_image_texture(&mut self, name: &str) -> Option<Texture> {
        let req = NameReq { name: name.to_owned() };
        let (info_opt, _) = self.host.call_wire(host::PrepareCxStyleImageTexture, self.handle, &req, &[]).ok()?;
        info_opt.map(|meta| AbiTexture::from_info(self.host, meta))
    }

    fn read_shared_target(&mut self, name: &str) -> Option<Texture> {
        let req = NameReq { name: name.to_owned() };
        let (info_opt, _) = self.host.call_wire(host::PrepareCxReadSharedTarget, self.handle, &req, &[]).ok()?;
        info_opt.map(|meta| AbiTexture::from_info(self.host, meta))
    }

    fn shared_target_info(&self, name: &str) -> Option<SharedTargetInfo> {
        let req = NameReq { name: name.to_owned() };
        let (info_opt, _) = self.host.call_wire(host::PrepareCxSharedTargetInfo, self.handle, &req, &[]).ok()?;
        info_opt.map(shared_target_info_from_wire)
    }

    fn request_repaint(&mut self) {
        let req: Option<u64> = None;
        let _ = self.host.call_wire(host::PrepareCxRequestRepaint, self.handle, &req, &[]);
    }

    fn request_repaint_after_ns(&mut self, delay_ns: u64) {
        let req: Option<u64> = Some(delay_ns);
        let _ = self.host.call_wire(host::PrepareCxRequestRepaint, self.handle, &req, &[]);
    }
}

// TileBuildCx & TileGeometryBuilder

pub(crate) struct AbiTileBuildCx {
    host: HostClient,
    handle: u64,
    tile_id: TileId,
    zoom: f64,
    mode: MapMode,
    pixel_ratio: f32,
    first_load: bool,
    feature_count: usize,
    layers: Vec<AbiEvaluatedLayer>,
    last_layout_str: String,
    values: core::cell::RefCell<Vec<(TileBuildEvalLayoutReq, Vec<PropertyValueReply>)>>,
    files: Vec<(TileBuildEvalLayoutReq, Vec<Option<LayoutFile>>, Vec<u8>)>,
    first: usize,
    current: Option<u32>,
    batch: FeatureBatch,
    points: Vec<PointI16>,
    pending: Vec<FeatureCommand>,
}

impl AbiTileBuildCx {
    pub(crate) fn new(host: HostClient, handle: u64) -> Self {
        let info = host.call_wire_no_req(host::TileBuildCxInfo, handle).map_or(
            TileBuildCxInfoReply {
                tile_id: WireTileId::default(),
                zoom: 0.0,
                mode: mln_rpc::plugin::wire::WireMapMode::Continuous,
                pixel_ratio: 1.0,
                first_load: false,
                feature_count: 0,
                layer_handles: Vec::new(),
            },
            |(i, _)| i,
        );
        let layers = info.layer_handles.into_iter().map(|h| AbiEvaluatedLayer::new(host, h)).collect();
        Self {
            host,
            handle,
            tile_id: info.tile_id,
            zoom: info.zoom,
            mode: map_mode_from_wire(info.mode),
            pixel_ratio: info.pixel_ratio,
            first_load: info.first_load,
            feature_count: info.feature_count as usize,
            layers,
            last_layout_str: String::new(),
            values: core::cell::RefCell::default(),
            files: Vec::new(),
            first: 0,
            current: None,
            batch: FeatureBatch::default(),
            points: Vec::new(),
            pending: Vec::new(),
        }
    }

    pub(crate) fn flush(&mut self) -> Result<()> {
        if !self.pending.is_empty() {
            self.host.call_wire(host::TileBuildCxApply, self.handle, &self.pending, &[])?;
            self.pending.clear();
        }
        Ok(())
    }

    fn enqueue(&mut self, command: FeatureCommand) -> Result<()> {
        if self.pending.len() == FEATURE_COMMAND_LIMIT {
            self.flush()?;
        }
        self.pending.push(command);
        Ok(())
    }

    fn selected(&self) -> Result<u32> {
        self.current.ok_or_else(|| Error::invalid_state("no feature loaded; call load_feature first"))
    }

    fn fetch(&mut self, first: usize) -> Result<()> {
        if first >= self.feature_count {
            return Err(Error::not_found("selected_index out of range"));
        }
        self.flush()?;
        let mut req = ScratchBuf::take();
        mln_rpc::encode_wire_into(&(first as u32), req.vec_mut()).map_err(abi_err)?;
        self.current = None;
        self.values.get_mut().clear();
        self.files.clear();
        self.batch.features.clear();
        self.host.call_with(host::TileBuildCxFeatures.opcode(), self.handle, &req, &[], |reply, payload| {
            self.batch.decode(reply, self.feature_count - first, payload.len()).map_err(abi_err)?;
            self.points.clear();
            self.points.extend(
                payload
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&[x0, x1, y0, y1]| PointI16::new(i16::from_le_bytes([x0, x1]), i16::from_le_bytes([y0, y1]))),
            );
            Ok(())
        })?;
        self.first = first;
        Ok(())
    }

    fn first_ring(&self, feature: usize) -> usize {
        feature.checked_sub(1).and_then(|i| self.batch.features.get(i)).map_or(0, |f| f.rings_end as usize)
    }

    fn request(
        layer_index: usize,
        layout_slot: u32,
        rows: LayoutRows,
        property: LayoutProperty,
    ) -> Result<TileBuildEvalLayoutReq> {
        let layer_index =
            u32::try_from(layer_index).map_err(|_| Error::invalid_argument("layer_index exceeds u32::MAX"))?;
        Ok(TileBuildEvalLayoutReq { layer_index, layout_slot, rows, property })
    }
    fn column(&self, req: TileBuildEvalLayoutReq) -> Result<(LayoutColumn, Vec<u8>)> {
        let (column, payload) = self.host.call_wire(host::TileBuildCxEvalLayout, self.handle, &req, &[])?;
        let expected = if req.rows == LayoutRows::Batch { self.batch.features.len() } else { 1 };
        let valid = match (&column, req.property) {
            (LayoutColumn::Values(v), LayoutProperty::Value(_)) => v.len() == expected && payload.is_empty(),
            (LayoutColumn::DrawResources(v), LayoutProperty::DrawResource(_)) => {
                v.len() == expected && payload.is_empty()
            }
            (LayoutColumn::LayoutResources(v), LayoutProperty::LayoutResource) => {
                v.len() == expected
                    && v.iter().flatten().all(|file| file.start <= file.end && file.end as usize <= payload.len())
            }
            _ => false,
        };
        if !valid {
            return Err(Error::native("invalid layout column"));
        }
        Ok((column, payload))
    }

    fn eval_layout(
        &self,
        layer_index: usize,
        layout_slot: u32,
        for_current_feature: bool,
        kind: LayoutValueKind,
    ) -> Result<PropertyValueReply> {
        let (rows, index) =
            if for_current_feature { (LayoutRows::Batch, self.selected()? as usize) } else { (LayoutRows::Uniform, 0) };
        let req = Self::request(layer_index, layout_slot, rows, LayoutProperty::Value(kind))?;
        let mut columns = self.values.try_borrow_mut().map_err(|_| Error::invalid_state("recursive layout request"))?;
        if let Some((_, values)) = columns.iter().find(|(key, _)| *key == req) {
            return values.get(index).cloned().ok_or_else(|| Error::native("missing layout value"));
        }
        let (LayoutColumn::Values(values), _) = self.column(req)? else {
            return Err(Error::native("expected layout values"));
        };
        let value = values.get(index).cloned().ok_or_else(|| Error::native("missing layout value"))?;
        columns.push((req, values));
        Ok(value)
    }
}

impl TileBuildCxBackend for AbiTileBuildCx {
    fn tile_id(&self) -> TileId {
        self.tile_id
    }

    fn zoom(&self) -> f64 {
        self.zoom
    }

    fn mode(&self) -> MapMode {
        self.mode
    }

    fn pixel_ratio(&self) -> f32 {
        self.pixel_ratio
    }

    fn first_load(&self) -> bool {
        self.first_load
    }

    fn layer_count(&self) -> usize {
        self.layers.len()
    }

    fn layer(&self, index: usize) -> Option<EvaluatedLayer<'_>> {
        self.layers.get(index).map(|l| EvaluatedLayer::from_backend(l))
    }

    fn eval_layout_f32(&self, layer_index: usize, layout_slot: u32, for_current_feature: bool) -> Result<f32> {
        match self.eval_layout(layer_index, layout_slot, for_current_feature, LayoutValueKind::F32)? {
            PropertyValueReply::F32(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_layout_f32")),
        }
    }

    fn eval_layout_bool(&self, layer_index: usize, layout_slot: u32, for_current_feature: bool) -> Result<bool> {
        match self.eval_layout(layer_index, layout_slot, for_current_feature, LayoutValueKind::Bool)? {
            PropertyValueReply::Bool(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_layout_bool")),
        }
    }

    fn eval_layout_color(&self, layer_index: usize, layout_slot: u32, for_current_feature: bool) -> Result<Color> {
        match self.eval_layout(layer_index, layout_slot, for_current_feature, LayoutValueKind::Color)? {
            PropertyValueReply::Color(c) => Ok(c),
            _ => Err(Error::native("unexpected reply type for eval_layout_color")),
        }
    }

    fn eval_layout_vec2(&self, layer_index: usize, layout_slot: u32, for_current_feature: bool) -> Result<Vec2> {
        match self.eval_layout(layer_index, layout_slot, for_current_feature, LayoutValueKind::Vec2)? {
            PropertyValueReply::Vec2(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_layout_vec2")),
        }
    }

    fn eval_layout_lat_lng(&self, layer_index: usize, layout_slot: u32, for_current_feature: bool) -> Result<LatLng> {
        match self.eval_layout(layer_index, layout_slot, for_current_feature, LayoutValueKind::LatLng)? {
            PropertyValueReply::LatLng(ll) => Ok(ll),
            _ => Err(Error::native("unexpected reply type for eval_layout_lat_lng")),
        }
    }

    fn eval_layout_rotation_degrees(
        &self,
        layer_index: usize,
        layout_slot: u32,
        for_current_feature: bool,
    ) -> Result<f32> {
        match self.eval_layout(layer_index, layout_slot, for_current_feature, LayoutValueKind::RotationDegrees)? {
            PropertyValueReply::F32(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_layout_rotation_degrees")),
        }
    }

    fn eval_layout_str(&mut self, layer_index: usize, layout_slot: u32, for_current_feature: bool) -> Result<&str> {
        match self.eval_layout(layer_index, layout_slot, for_current_feature, LayoutValueKind::String)? {
            PropertyValueReply::String(s) => {
                self.last_layout_str = s;
                Ok(self.last_layout_str.as_str())
            }
            _ => Err(Error::native("unexpected reply type for eval_layout_str")),
        }
    }

    fn eval_layout_enum(&self, layer_index: usize, layout_slot: u32, for_current_feature: bool) -> Result<u32> {
        match self.eval_layout(layer_index, layout_slot, for_current_feature, LayoutValueKind::Enum)? {
            PropertyValueReply::Enum(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_layout_enum")),
        }
    }

    fn eval_draw_resource(
        &mut self,
        layer_index: usize,
        layout_slot: u32,
        for_current_feature: bool,
    ) -> Result<Option<u32>> {
        let rows = if for_current_feature { LayoutRows::One(self.selected()?) } else { LayoutRows::Uniform };
        let req = Self::request(layer_index, layout_slot, rows, LayoutProperty::DrawResource(None))?;
        let (LayoutColumn::DrawResources(mut values), _) = self.column(req)? else {
            return Err(Error::native("expected draw resources"));
        };
        values.pop().ok_or_else(|| Error::native("missing draw resource"))
    }

    fn draw_resource_batch(
        &mut self,
        layer_index: usize,
        layout_slot: u32,
        filter: mln_plugin::FeatureType,
        _: &LoadedFeatureInfo,
        out: &mut Vec<Option<u32>>,
    ) -> Result<()> {
        let req = Self::request(
            layer_index,
            layout_slot,
            LayoutRows::Batch,
            LayoutProperty::DrawResource(Some(feature_type_to_wire(filter))),
        )?;
        let (LayoutColumn::DrawResources(values), _) = self.column(req)? else {
            return Err(Error::native("expected draw resources"));
        };
        *out = values;
        Ok(())
    }

    fn eval_layout_resource(
        &mut self,
        layer_index: usize,
        layout_slot: u32,
        for_current_feature: bool,
    ) -> Result<Option<LayoutResource<'_>>> {
        let (rows, index) =
            if for_current_feature { (LayoutRows::Batch, self.selected()? as usize) } else { (LayoutRows::Uniform, 0) };
        let req = Self::request(layer_index, layout_slot, rows, LayoutProperty::LayoutResource)?;
        let slot = if let Some(i) = self.files.iter().position(|(key, ..)| *key == req) {
            i
        } else {
            let (LayoutColumn::LayoutResources(values), bytes) = self.column(req)? else {
                return Err(Error::native("expected layout resources"));
            };
            let i = self.files.len();
            self.files.push((req, values, bytes));
            i
        };
        let (_, files, payload) = &self.files[slot];
        let Some(file) = files.get(index).ok_or_else(|| Error::native("missing layout resource"))? else {
            return Ok(None);
        };
        let bytes = &payload[file.start as usize..file.end as usize];
        Ok(Some(LayoutResource { id: ResourceId(file.id), bytes }))
    }

    fn feature_count(&self) -> usize {
        self.feature_count
    }

    fn load_feature(&mut self, selected_index: usize) -> Result<LoadedFeatureInfo> {
        if selected_index < self.first || selected_index - self.first >= self.batch.features.len() {
            self.fetch(selected_index)?;
        }
        let index = selected_index - self.first;
        let info = self.batch.features.get(index).ok_or_else(|| Error::invalid_state("missing feature"))?;
        self.current = Some(index as u32);
        Ok(LoadedFeatureInfo {
            feature_index: info.feature_index as usize,
            feature_type: feature_type_from_wire(info.feature_type),
            ring_count: info.rings_end as usize - self.first_ring(index),
            id: info.id.clone().map(feature_id_from_wire),
        })
    }

    fn feature_ring(&self, ring_index: usize) -> Option<Cow<'_, [PointI16]>> {
        let index = self.current? as usize;
        let ring = self.first_ring(index).checked_add(ring_index)?;
        if ring >= self.batch.features.get(index)?.rings_end as usize {
            return None;
        }
        let end = *self.batch.ring_ends.get(ring)? as usize;
        let start = ring.checked_sub(1).and_then(|i| self.batch.ring_ends.get(i)).copied().unwrap_or_default();
        self.points.get(start as usize..end).map(Cow::Borrowed)
    }

    fn bind_feature(&mut self, selected_index: usize, vertex_count: usize) -> Result<()> {
        if selected_index >= self.feature_count {
            return Err(Error::not_found("selected_index out of range"));
        }
        let vertex_count =
            u32::try_from(vertex_count).map_err(|_| Error::invalid_argument("vertex_count exceeds u32::MAX"))?;
        self.enqueue(FeatureCommand::Bind { selected_index: selected_index as u32, vertex_count })
    }

    fn populate_binders(&mut self, vertex_count: usize) -> Result<()> {
        let count =
            u32::try_from(vertex_count).map_err(|_| Error::invalid_argument("vertex_count exceeds u32::MAX"))?;
        self.enqueue(FeatureCommand::PopulateBinders { row: self.selected()?, vertex_count: count })
    }

    fn index_current_feature(&mut self) -> Result<()> {
        self.enqueue(FeatureCommand::Index(self.selected()?))
    }

    fn depend_on_image(&mut self, name: &str) -> Result<()> {
        let req = NameReq { name: name.to_owned() };
        let _ = self.host.call_wire(host::TileBuildCxDependOnImage, self.handle, &req, &[])?;
        Ok(())
    }

    fn ground_frames(&self, points: &[PointI16]) -> Result<Vec<Option<GroundFrame>>> {
        let pairs: Vec<[i16; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
        let payload = pod::encode_i16_pairs(&pairs);
        self.host.call_with(host::TileBuildCxGroundFrames.opcode(), self.handle, &[], &payload, |_, payload| {
            let decoded = pod::decode_ground_frames(payload).map_err(abi_err)?;
            if decoded.len() != points.len() {
                return Err(Error::invalid_argument("invalid ground frames payload length"));
            }
            Ok(decoded
                .into_iter()
                .map(|frame| {
                    frame.map(|[ex, ey, nx, ny]| GroundFrame { east: Vec2::new(ex, ey), north: Vec2::new(nx, ny) })
                })
                .collect())
        })
    }
}

pub(crate) struct AbiTileGeometryBuilder {
    batch: TileGeometryBatch,
    payload: ScratchBuf,
    vertices: u32,
    indexes: u32,
}

impl AbiTileGeometryBuilder {
    pub(crate) fn new() -> Self {
        Self { batch: TileGeometryBatch::default(), payload: ScratchBuf::take_bulk(), vertices: 0, indexes: 0 }
    }

    pub(crate) fn finish(self) -> Result<crate::transport::GuestReply<TileGeometryBatch>> {
        let mut reply = crate::transport::GuestReply::wire(&self.batch)?;
        reply.payload = mln_rpc::ReplyBytes::Scratch(self.payload);
        Ok(reply)
    }
}

impl TileGeometryBuilderBackend for AbiTileGeometryBuilder {
    fn add_vertices(&mut self, bytes: &[u8], vertex_count: usize, stride: u32) -> Result<VertexStreamId> {
        mln_plugin::backend::validate_vertex_bytes(bytes, vertex_count, stride)?;
        let count =
            u32::try_from(vertex_count).map_err(|_| Error::invalid_argument("vertex_count exceeds u32::MAX"))?;
        let id = VertexStreamId::new(self.vertices);
        self.vertices =
            self.vertices.checked_add(1).ok_or_else(|| Error::invalid_argument("too many vertex streams"))?;
        self.batch.streams.push(GeometryStream::Vertices { count, stride });
        self.payload.vec_mut().extend_from_slice(bytes);
        Ok(id)
    }

    fn add_indexes(&mut self, indexes: &[u16]) -> Result<IndexStreamId> {
        let count = u32::try_from(indexes.len()).map_err(|_| Error::invalid_argument("too many indexes"))?;
        let id = IndexStreamId::new(self.indexes);
        self.indexes = self.indexes.checked_add(1).ok_or_else(|| Error::invalid_argument("too many index streams"))?;
        self.batch.streams.push(GeometryStream::Indexes { count });
        let bytes = self.payload.vec_mut();
        bytes.reserve(size_of_val(indexes));
        for index in indexes {
            bytes.extend_from_slice(&index.to_le_bytes());
        }
        Ok(id)
    }

    fn add_draw_range(&mut self, range: DrawRange) -> Result<()> {
        self.batch.ranges.push(range);
        Ok(())
    }

    fn set_metadata(&mut self, bytes: &[u8]) -> Result<()> {
        let length =
            u32::try_from(bytes.len()).map_err(|_| Error::invalid_argument("tile metadata exceeds u32::MAX"))?;
        self.batch.streams.push(GeometryStream::Metadata { length });
        self.payload.vec_mut().extend_from_slice(bytes);
        Ok(())
    }

    fn set_max_elevation(&mut self, max_elevation: f32) -> Result<()> {
        self.batch.max_elevation = max_elevation;
        Ok(())
    }

    fn add_collision_item(&mut self, item: CollisionItem) -> Result<()> {
        self.batch.collisions.push(collision_item_to_wire(item));
        Ok(())
    }
}

// Resources

pub(crate) struct AbiResources {
    pub(crate) host: HostClient,
    pub(crate) handle: u64,
}

fn vertex_binding_to_wire(b: &VertexBinding<'_>) -> Result<WireVertexBinding> {
    let buffer_handle = downcast_vertex_buffer(b.buffer)?;
    let attributes = b
        .attributes
        .iter()
        .map(|a| WireVertexAttribute {
            name: a.name.to_owned(),
            format: attribute_format_to_wire(a.format),
            offset: a.offset,
        })
        .collect();
    Ok(WireVertexBinding { buffer_handle, stride: b.stride, first_vertex: b.first_vertex, attributes })
}

impl ResourcesBackend for AbiResources {
    fn create_program(&mut self, desc: &ProgramDesc<'_>) -> Result<Program> {
        create_program(self.host, desc)
    }

    fn create_ground_heights(&mut self) -> Result<GroundHeights> {
        let (handle, _) = self.host.call_wire(host::GroundHeightsCreate, self.handle, &(), &[])?;
        Ok(GroundHeights::from_handle(Box::new(AbiGroundHeights { host: self.host, handle })))
    }

    fn create_vertices(&mut self, bytes: &[u8], vertex_count: usize, stride: u32) -> Result<VertexBuffer> {
        let vertex_count =
            u32::try_from(vertex_count).map_err(|_| Error::invalid_argument("vertex_count exceeds u32::MAX"))?;
        let req = CreateVerticesReq { vertex_count, stride, dynamic: false };
        let (handle, _) = self.host.call_wire(host::ResourcesCreateVertices, self.handle, &req, bytes)?;
        Ok(VertexBuffer::from_handle(Box::new(AbiVertexBuffer { host: self.host, handle })))
    }

    fn create_dynamic_vertices(&mut self, bytes: &[u8], vertex_count: usize, stride: u32) -> Result<VertexBuffer> {
        let vertex_count =
            u32::try_from(vertex_count).map_err(|_| Error::invalid_argument("vertex_count exceeds u32::MAX"))?;
        let req = CreateVerticesReq { vertex_count, stride, dynamic: true };
        let (handle, _) = self.host.call_wire(host::ResourcesCreateVertices, self.handle, &req, bytes)?;
        Ok(VertexBuffer::from_handle(Box::new(AbiVertexBuffer { host: self.host, handle })))
    }

    fn update_vertices(&mut self, buffer: &VertexBuffer, bytes: &[u8]) -> bool {
        let Ok(vb_handle) = downcast_vertex_buffer(buffer) else {
            return false;
        };
        let req = HandleReq { handle: vb_handle };
        if render::flush().is_err() {
            return false;
        }
        self.host.call_wire(host::ResourcesUpdateVertices, self.handle, &req, bytes).is_ok_and(|(r, _)| r.value)
    }

    fn create_indexes(&mut self, indexes: &[u16]) -> Result<IndexBuffer> {
        let payload = pod::encode_u16_slice(indexes);
        let (handle, _) = self.host.call_wire(host::ResourcesCreateIndexes, self.handle, &(), &payload)?;
        Ok(IndexBuffer::from_handle(Box::new(AbiIndexBuffer { host: self.host, handle })))
    }

    fn quad_indexes(&mut self) -> Result<IndexBuffer> {
        let (handle, _) = self.host.call_wire(host::ResourcesQuadIndexes, self.handle, &(), &[])?;
        Ok(IndexBuffer::from_handle(Box::new(AbiIndexBuffer { host: self.host, handle })))
    }

    fn create_texture(&mut self, format: TextureFormat, sampler: SamplerState) -> Result<Texture> {
        let req = CreateTextureReq { format: texture_format_to_wire(format), sampler: sampler_state_to_wire(sampler) };
        let (info, _) = self.host.call_wire(host::ResourcesCreateTexture, self.handle, &req, &[])?;
        Ok(AbiTexture::from_info(self.host, info))
    }

    fn write_texture(&mut self, texture: &Texture, data: &[u8], width: u32, height: u32) -> Result<()> {
        let texture_handle = downcast_texture(texture)?;
        let req = WriteTextureReq { texture_handle, x: 0, y: 0, width, height, is_region: false };
        render::flush()?;
        let _ = self.host.call_wire(host::ResourcesWriteTexture, self.handle, &req, data)?;
        Ok(())
    }

    fn write_texture_region(
        &mut self,
        texture: &Texture,
        data: &[u8],
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> Result<()> {
        let texture_handle = downcast_texture(texture)?;
        let req = WriteTextureReq { texture_handle, x, y, width, height, is_region: true };
        render::flush()?;
        let _ = self.host.call_wire(host::ResourcesWriteTexture, self.handle, &req, data)?;
        Ok(())
    }

    fn create_target(
        &mut self,
        width: u32,
        height: u32,
        channel_type: TextureChannelType,
        clear_color: Color,
    ) -> Result<Target> {
        let req =
            CreateTargetReq { width, height, channel_type: texture_channel_type_to_wire(channel_type), clear_color };
        let (handle, _) = self.host.call_wire(host::ResourcesCreateTarget, self.handle, &req, &[])?;
        Ok(Target::from_handle(Box::new(AbiTarget { host: self.host, handle })))
    }

    fn target_set_size(&mut self, target: &Target, width: u32, height: u32) -> Result<()> {
        let target_handle = downcast_target(target)?;
        let req = TargetSetSizeReq { target_handle, width, height };
        render::flush()?;
        let _ = self.host.call_wire(host::ResourcesTargetSetSize, self.handle, &req, &[])?;
        Ok(())
    }

    fn target_holds(&self, target: &Target) -> bool {
        let Ok(target_handle) = downcast_target(target) else {
            return false;
        };
        let req = HandleReq { handle: target_handle };
        self.host.call_wire(host::ResourcesTargetHolds, self.handle, &req, &[]).is_ok_and(|(r, _)| r.value)
    }

    fn create_mesh(&mut self, desc: &MeshDesc<'_>) -> Result<Mesh> {
        let program_handle = downcast_program(desc.program)?;
        let paint_attributes_handle = desc.paint_attributes.map(downcast_paint_attributes).transpose()?;
        let vertex_bindings = desc.vertex_bindings.iter().map(vertex_binding_to_wire).collect::<Result<Vec<_>>>()?;
        let instance_bindings =
            desc.instance_bindings.iter().map(vertex_binding_to_wire).collect::<Result<Vec<_>>>()?;
        let indexes_handle = downcast_index_buffer(desc.indexes)?;
        let vertex_count =
            u32::try_from(desc.vertex_count).map_err(|_| Error::invalid_argument("vertex_count exceeds u32::MAX"))?;
        let mut texture_handles = vec![None; MAX_TEXTURES];
        for &(slot, texture) in desc.textures {
            if texture_handles[slot.get() as usize].replace(downcast_texture(texture)?).is_some() {
                return Err(Error::invalid_argument(format!("mesh_desc.textures binds slot {} twice", slot.get())));
            }
        }
        let wire_desc = WireMeshDesc {
            program_handle,
            projection_variant: projection_variant_to_wire(desc.projection_variant),
            extra_defines: desc.extra_defines.iter().map(|s| (*s).to_owned()).collect(),
            paint_attributes_handle,
            color_mode: color_mode_to_wire(desc.color_mode),
            cull_face_mode: cull_face_mode_to_wire(desc.cull_face_mode),
            draw_mode: draw_mode_to_wire(desc.draw_mode),
            vertex_bindings,
            vertex_count,
            instance_bindings,
            indexes_handle,
            ranges: desc.ranges.to_vec(),
            texture_handles,
        };
        let (info, _) = self.host.call_wire(host::ResourcesCreateMesh, self.handle, &wire_desc, &[])?;
        Ok(Mesh::from_handle(Box::new(AbiMesh { host: self.host, handle: info.handle, seq: info.seq })))
    }

    fn mesh_set_texture(&mut self, mesh: &Mesh, slot: TextureSlot, texture: Option<&Texture>) -> Result<()> {
        let mesh_handle = downcast_mesh(mesh)?;
        let texture_handle = texture.map(downcast_texture).transpose()?;
        let req = MeshSetTextureReq { mesh_handle, slot: slot.get(), texture_handle };
        render::send(self.host, RenderOp::MeshSetTexture, self.handle, &req, &[])?;
        Ok(())
    }

    fn mesh_set_sampler(&mut self, mesh: &Mesh, slot: TextureSlot, sampler: SamplerState) -> Result<()> {
        let mesh_handle = downcast_mesh(mesh)?;
        let req = MeshSetSamplerReq { mesh_handle, slot: slot.get(), sampler: sampler_state_to_wire(sampler) };
        render::send(self.host, RenderOp::MeshSetSampler, self.handle, &req, &[])?;
        Ok(())
    }

    fn mesh_set_paint(&mut self, mesh: &Mesh, paint: &PaintAttributes) -> Result<()> {
        let mesh_handle = downcast_mesh(mesh)?;
        let paint_handle = downcast_paint_attributes(paint)?;
        let req = MeshSetPaintReq { mesh_handle, paint_handle };
        render::send(self.host, RenderOp::MeshSetPaint, self.handle, &req, &[])?;
        Ok(())
    }

    fn mesh_bind_vertices(&mut self, mesh: &Mesh, binding: &VertexBinding<'_>) -> Result<()> {
        let mesh_handle = downcast_mesh(mesh)?;
        let req = MeshBindVerticesReq { mesh_handle, binding: vertex_binding_to_wire(binding)? };
        render::send(self.host, RenderOp::MeshBindVertices, self.handle, &req, &[])?;
        Ok(())
    }

    fn apply_ground_heights(
        &mut self,
        heights: &mut GroundHeights,
        mesh: &Mesh,
        frame: Frame<'_>,
        tile_id: TileId,
        attribute_name: &str,
        centers: &[PointI16],
    ) -> Result<()> {
        let gh_handle = downcast_ground_heights_mut(heights)?;
        let mesh_handle = downcast_mesh(mesh)?;
        let frame_handle = downcast_frame(frame)?;
        let req = GroundHeightsApplyReq {
            mesh_handle,
            resources_handle: self.handle,
            frame_handle,
            tile_id,
            attribute_name: attribute_name.to_owned(),
        };
        if !frame.info().has_ground {
            render::send(self.host, RenderOp::GroundHeightsApply, gh_handle, &req, &[])?;
            return Ok(());
        }
        let mut payload = ScratchBuf::take();
        let buf = payload.vec_mut();
        buf.reserve(centers.len() * 4);
        for pt in centers {
            buf.extend_from_slice(&pt.x.to_le_bytes());
            buf.extend_from_slice(&pt.y.to_le_bytes());
        }
        render::send(self.host, RenderOp::GroundHeightsApply, gh_handle, &req, &payload)?;
        Ok(())
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn Any> {
        Some(self)
    }
}

// Draws & DrawGroup

pub(crate) struct AbiDrawGroup {
    host: HostClient,
    draws_handle: u64,
    target_handle: Option<u64>,
}

impl AbiDrawGroup {
    pub(crate) const fn sprite(host: HostClient, draws_handle: u64) -> Self {
        Self { host, draws_handle, target_handle: None }
    }

    fn push_impl(
        &mut self,
        mesh: &Mesh,
        tile: Option<TileDrawAt>,
        options: DrawOptions,
        blocks: &[&[u8]],
    ) -> Result<()> {
        let mesh_handle = downcast_mesh(mesh)?;
        let mut req_buf = ScratchBuf::take();
        encode_draws_push_req_into(req_buf.vec_mut(), self.target_handle, mesh_handle, tile, options, blocks)
            .map_err(abi_err)?;
        render::submit(self.host, RenderOp::Push, self.draws_handle, &req_buf, blocks)
    }
}

impl DrawGroupBackend for AbiDrawGroup {
    fn push(&mut self, mesh: &Mesh, options: DrawOptions, blocks: &[&[u8]]) -> Result<()> {
        self.push_impl(mesh, None, options, blocks)
    }

    fn push_at(
        &mut self,
        mesh: &Mesh,
        tile_id: TileId,
        projection: &ProjectionUbo,
        options: DrawOptions,
        blocks: &[&[u8]],
    ) -> Result<()> {
        let tile = TileDrawAt { tile_id, projection: *projection };
        self.push_impl(mesh, Some(tile), options, blocks)
    }

    fn set_block(&mut self, program: &Program, buffer_name: &str, bytes: &[u8]) -> Result<()> {
        let program_handle = downcast_program(program)?;
        let mut req_buf = ScratchBuf::take();
        encode_draws_set_block_req_into(req_buf.vec_mut(), self.target_handle, program_handle, buffer_name)
            .map_err(abi_err)?;
        render::submit(self.host, RenderOp::SetBlock, self.draws_handle, &req_buf, &[bytes])
    }

    fn set_composite(&mut self, composite: Composite) -> Result<()> {
        let req = DrawsSetCompositeReq { target_handle: self.target_handle, composite: Some(composite) };
        render::send(self.host, RenderOp::SetComposite, self.draws_handle, &req, &[])?;
        Ok(())
    }
}

pub(crate) struct AbiDraws {
    host: HostClient,
    handle: u64,
    main_group: AbiDrawGroup,
    shadow_group: AbiDrawGroup,
    target_group: AbiDrawGroup,
}

impl AbiDraws {
    #[must_use]
    pub(crate) const fn new(host: HostClient, handle: u64) -> Self {
        Self {
            host,
            handle,
            main_group: AbiDrawGroup { host, draws_handle: handle, target_handle: None },
            shadow_group: AbiDrawGroup { host, draws_handle: handle, target_handle: Some(SHADOW_DRAW_GROUP) },
            target_group: AbiDrawGroup { host, draws_handle: handle, target_handle: None },
        }
    }
}

impl DrawsBackend for AbiDraws {
    fn main(&mut self) -> DrawGroup<'_> {
        DrawGroup::from_backend(&mut self.main_group)
    }

    fn shadow(&mut self) -> DrawGroup<'_> {
        DrawGroup::from_backend(&mut self.shadow_group)
    }

    fn target(&mut self, target: &Target) -> DrawGroup<'_> {
        self.target_group.target_handle = downcast_target(target).ok();
        DrawGroup::from_backend(&mut self.target_group)
    }

    fn lend(&mut self, at: LendAt) -> Result<()> {
        render::flush()?;
        let req = lend_at_to_wire(at);
        let _ = self.host.call_wire(host::DrawsLend, self.handle, &req, &[])?;
        Ok(())
    }
}

// Context downcasting helpers

fn downcast_resources(res: &mut Resources<'_>) -> Result<u64> {
    res.backend_mut()
        .as_any_mut()
        .and_then(<dyn Any>::downcast_mut::<AbiResources>)
        .map(|r| r.handle)
        .ok_or_else(|| Error::invalid_argument("resources handle does not belong to the Plugin ABI host"))
}

fn downcast_evaluated(layer: EvaluatedLayer<'_>) -> Result<u64> {
    layer
        .backend()
        .as_any()
        .and_then(<dyn Any>::downcast_ref::<AbiEvaluatedLayer>)
        .map(AbiEvaluatedLayer::handle)
        .ok_or_else(|| Error::invalid_argument("evaluated layer handle does not belong to the Plugin ABI host"))
}

fn downcast_frame(frame: Frame<'_>) -> Result<u64> {
    frame
        .backend()
        .as_any()
        .and_then(<dyn Any>::downcast_ref::<AbiFrame>)
        .map(AbiFrame::handle)
        .ok_or_else(|| Error::invalid_argument("frame handle does not belong to the Plugin ABI host"))
}
