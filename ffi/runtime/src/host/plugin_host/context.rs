//! Host context wrappers and RPC handlers for evaluated layers, views, frames,
//! tiles, buckets, tile-worker geometry building, and decoded resources.

use std::cell::OnceCell;
use std::sync::{Arc, Weak};
use std::time::Duration;

use glam::Vec2;
use mln_engine::camera::{TileProjector, View};
use mln_engine::draw::projection::{
    TileMatrix, TileTransform, camera_relative_projection, globe_extrude_scale, tile_projection_ubo_with_depth,
};
use mln_engine::draw::{LayerFrame, Pass, RenderTile};
use mln_engine::image::ImageStore;
use mln_engine::layer::dynamic::{
    DynamicBucket, DynamicEvaluatedLayer, DynamicFrameTile, DynamicPrepareCx, DynamicTileCx, DynamicTileData,
    DynamicUpdateCx, PaintVertexCache,
};
use mln_engine::layer::layer_resource::{DecodedResource, LayerResource, PaintResources, ResourceDecodeBuilder};
use mln_engine::layer::{GeometryVec, bucket_indexes, bucket_vertices};
use mln_engine::placement::Shape;
use mln_engine::plugin::host::{
    EngineTileBuildCx, eval_paint_bool, eval_paint_color, eval_paint_enum, eval_paint_f32, eval_paint_is_constant,
    eval_paint_lat_lng, eval_paint_map_bool, eval_paint_map_color, eval_paint_map_enum, eval_paint_map_f32,
    eval_paint_map_is_constant, eval_paint_map_keys, eval_paint_map_lat_lng, eval_paint_map_rotation_degrees,
    eval_paint_map_string, eval_paint_map_vec2, eval_paint_rotation_degrees, eval_paint_str, eval_paint_vec2,
};
use mln_engine::tile::OverscaledTileID;
use mln_gfx::shaders::layer_ubo::ProjectionUBO;
use mln_plugin::backend::TileBuildCxBackend as _;
use mln_rpc::decode_wire;
use mln_rpc::plugin::pod;
use mln_rpc::plugin::wire::{
    BatchFeature, BinderQuery, BinderValue, BoolReply, CameraRelativeProjectionReq, DecodedImageMeta,
    EvaluatedSnapshot, FEATURE_BATCH_LIMIT, FeatureBatch, FeatureCommand, FrameSnapshot, GroundHeightF32Req,
    LayoutColumn, LayoutFile, LayoutProperty, LayoutRows, LayoutValueKind, LoadedResourceMeta, NameReq, PaintEntry,
    PaintSlot, PaintValue, ProjectTilePointReq, PropertyValueReply, RasterTileMeta, StyleImageReq,
    TileBuildCxInfoReply, TileBuildEvalLayoutReq, TileGeometryInfoReply, TilePaintAttributesReq, TilePointF64Req,
    TileProjectionReq, TileSnapshot, TileUnitTranslationReq, U32Reply, U32Req, VertexStreamInfo, WireAmbientLight,
    WireCollisionShape, WireCollisionShapeKind, WireDrawRange, WireFrameInfo, WireGroundFrame, WireImageAlpha,
    WireLatLng, WireLightAnchor, WireLightInfo, WirePlacementItemState, WireProjectedPoint, WireProjectionUbo,
    WireShadowFrame, WireShadowTileReceiver, WireStyleImageInfo, WireTileId, WireVec2, WireViewInfo,
    decode_feature_commands,
};
use mln_style::PropertyEvaluationParameters;
use mln_style::error::ErrorKind;
use mln_style::geo::{LatLng, WrapMode};
use mln_style::geometry::Point;
use mln_style::layer::ErasedLayerStyle;
use mln_style::layer::dynamic::DynamicDefault;
use mln_style::types::LightAnchorType;

use crate::host::error::Error;
use crate::host::plugin_host::dispatch::ExclusiveHandle;
use crate::host::plugin_host::resources::{HostResources, from_channel_type};
use crate::host::plugin_host::{
    BorrowedEntry, CallScope, GLOBAL_HANDLES, HandleOwner, HostReply, ScratchBuf, from_color, from_overscaled_tile_id,
    insert_texture_handle, instant_to_ns, lookup_borrowed, next_handle, optional_texture_reply, overscaled_tile_id,
    plugin_error, push_borrowed, release_global_handle, to_translate_anchor_wire, unwrapped_tile_id,
    wire_feature_id_from_plugin, wire_feature_type_from_plugin, wire_map_mode_from_plugin, with_render_handles,
};

// Host wrapper types stored as borrowed entries during synchronous callbacks

pub(crate) struct HostEvaluateCx<'a> {
    pub(crate) parameters: &'a PropertyEvaluationParameters,
}

pub(crate) struct HostTile<'a> {
    pub(crate) inner: DynamicFrameTile<'a>,
    paint_vertices: PaintVertexCache,
}

impl<'a> HostTile<'a> {
    pub(crate) fn new(inner: DynamicFrameTile<'a>) -> Self {
        Self { inner, paint_vertices: PaintVertexCache::default() }
    }
}

pub(crate) struct HostFrame<'a, 'f> {
    pub(crate) inner: &'a LayerFrame<'f>,
}

impl<'a, 'f> HostFrame<'a, 'f> {
    pub(crate) fn new(inner: &'a LayerFrame<'f>) -> Self {
        Self { inner }
    }
}

pub(crate) struct HostUpdateCx<'a, 'p, 't> {
    pub(crate) evaluated: &'a DynamicEvaluatedLayer,
    pub(crate) source_max_zoom: Option<u8>,
    scope: &'t CallScope,
    tiles: &'t [DynamicFrameTile<'t>],
    borrowed: OnceCell<Vec<HostTile<'t>>>,
    raw_cx: *mut DynamicUpdateCx<'a, 'p>,
}

impl<'a, 'p, 't> HostUpdateCx<'a, 'p, 't> {
    pub(crate) fn new(
        scope: &'t CallScope,
        cx: &mut DynamicUpdateCx<'a, 'p>,
        tiles: &'t [DynamicFrameTile<'t>],
    ) -> Self {
        let evaluated: &'a DynamicEvaluatedLayer = cx.values.evaluated.as_ref();
        let source_max_zoom = cx.source_max_zoom();
        let raw_cx = core::ptr::from_mut(cx);
        Self { evaluated, source_max_zoom, scope, tiles, borrowed: OnceCell::new(), raw_cx }
    }
}

pub(crate) struct HostTileCx<'a, 'f, 't> {
    pub(crate) evaluated: &'a DynamicEvaluatedLayer,
    pub(crate) frame: HostFrame<'a, 'f>,
    pub(crate) tile: HostTile<'t>,
    pub(crate) res: HostResources,
    pub(crate) paint_resources: &'a PaintResources,
}

impl<'a, 'f, 't> HostTileCx<'a, 'f, 't> {
    pub(crate) fn new(cx: &mut DynamicTileCx<'a, 'f>, tile: &DynamicFrameTile<'t>) -> Self {
        let evaluated: &'a DynamicEvaluatedLayer = cx.values.evaluated.as_ref();
        let frame = HostFrame::new(cx.frame);
        let paint_resources = cx.paint_resources;
        let res = HostResources::from_tile_cx(core::ptr::from_mut(cx));
        Self { evaluated, frame, tile: HostTile::new(*tile), res, paint_resources }
    }
}

pub(crate) struct HostPrepareCx<'a, 'f, 't> {
    pub(crate) evaluated: &'a DynamicEvaluatedLayer,
    pub(crate) frame: HostFrame<'a, 'f>,
    pub(crate) tiles: Vec<HostTile<'t>>,
    pub(crate) picked: &'a [OverscaledTileID],
    pub(crate) images: &'a ImageStore,
    pub(crate) res: HostResources,
    pub(crate) paint_resources: &'a PaintResources,
    raw_cx: *mut DynamicPrepareCx<'a, 'f>,
}

impl<'a, 'f, 't> HostPrepareCx<'a, 'f, 't> {
    pub(crate) fn new(cx: &mut DynamicPrepareCx<'a, 'f>, tiles: &[DynamicFrameTile<'t>]) -> Self {
        let evaluated: &'a DynamicEvaluatedLayer = cx.values.evaluated.as_ref();
        let frame = HostFrame::new(cx.frame);
        let picked = cx.picked;
        let paint_resources = cx.paint_resources;
        let images = cx.images;
        let tiles = tiles.iter().copied().map(HostTile::new).collect();
        let raw_cx = core::ptr::from_mut(cx);
        let res = HostResources::from_prepare_cx(raw_cx);
        Self { evaluated, frame, tiles, picked, images, res, paint_resources, raw_cx }
    }
}

pub(crate) struct HostLoadedResource {
    pub(crate) inner: Arc<DecodedResource>,
    pub(crate) resource: Weak<LayerResource>,
}

fn reply_loaded_resource(
    owner: HandleOwner,
    id: u64,
    inner: Arc<DecodedResource>,
    resource: &Arc<LayerResource>,
) -> Result<HostReply<Option<LoadedResourceMeta>>, Error> {
    let buffer_count = inner.buffers.len() as u32;
    let image_count = inner.images.len() as u32;
    let handle = next_handle();
    GLOBAL_HANDLES.lock().loaded_resources.insert(
        owner,
        handle,
        Arc::new(HostLoadedResource { inner, resource: Arc::downgrade(resource) }),
    );
    HostReply::wire(&Some(LoadedResourceMeta { handle, id, buffer_count, image_count }))
}

// Borrowed handle lookup helpers

pub(crate) fn borrow_evaluated_layer<'a>(handle: u64) -> Result<&'a DynamicEvaluatedLayer, Error> {
    match lookup_borrowed(handle) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(BorrowedEntry::EvaluatedLayer(ptr)) => Ok(unsafe { &*ptr }),
        _ => Err(Error::invalid_argument(format!("invalid evaluated_layer handle {handle}"))),
    }
}

pub(crate) fn borrow_evaluate_cx<'a>(handle: u64) -> Result<&'a HostEvaluateCx<'a>, Error> {
    match lookup_borrowed(handle) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(BorrowedEntry::EvaluateCx(ptr)) => Ok(unsafe { &*ptr.cast::<HostEvaluateCx<'a>>() }),
        _ => Err(Error::invalid_argument(format!("invalid evaluate_cx handle {handle}"))),
    }
}

pub(crate) fn borrow_frame<'a>(handle: u64) -> Result<&'a HostFrame<'a, 'a>, Error> {
    match lookup_borrowed(handle) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(BorrowedEntry::Frame(ptr)) => Ok(unsafe { &*ptr.cast::<HostFrame<'a, 'a>>() }),
        _ => Err(Error::invalid_argument(format!("invalid frame handle {handle}"))),
    }
}

fn borrow_view<'a>(handle: u64) -> Result<&'a View, Error> {
    match lookup_borrowed(handle) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(BorrowedEntry::View(ptr)) => Ok(unsafe { &*ptr }),
        _ => Err(Error::invalid_argument(format!("invalid view handle {handle}"))),
    }
}

fn borrow_tile<'a>(handle: u64) -> Result<&'a HostTile<'a>, Error> {
    match lookup_borrowed(handle) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(BorrowedEntry::Tile(ptr)) => Ok(unsafe { &*ptr.cast::<HostTile<'a>>() }),
        _ => Err(Error::invalid_argument(format!("invalid tile handle {handle}"))),
    }
}

fn borrow_bucket<'a>(handle: u64) -> Result<&'a DynamicBucket, Error> {
    match lookup_borrowed(handle) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(BorrowedEntry::TileGeometry(ptr)) => Ok(unsafe { &*ptr }),
        _ => Err(Error::invalid_argument(format!("invalid tile_geometry handle {handle}"))),
    }
}

fn borrow_update_cx<'a>(handle: u64) -> Result<&'a HostUpdateCx<'a, 'a, 'a>, Error> {
    match lookup_borrowed(handle) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(BorrowedEntry::UpdateCx(ptr)) => Ok(unsafe { &*ptr.cast::<HostUpdateCx<'a, 'a, 'a>>() }),
        _ => Err(Error::invalid_argument(format!("invalid update_cx handle {handle}"))),
    }
}

fn borrow_prepare_cx<'a>(handle: u64) -> Result<&'a HostPrepareCx<'a, 'a, 'a>, Error> {
    match lookup_borrowed(handle) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(BorrowedEntry::PrepareCx(ptr)) => Ok(unsafe { &*ptr.cast::<HostPrepareCx<'a, 'a, 'a>>() }),
        _ => Err(Error::invalid_argument(format!("invalid prepare_cx handle {handle}"))),
    }
}

pub(crate) struct HostTileBuildCx<'cx, 'r, 'a> {
    pub(crate) inner: &'cx mut EngineTileBuildCx<'r, 'a>,
    pub(crate) batch: FeatureBatch,
    pub(crate) commands: Vec<FeatureCommand>,
}

fn with_build_cx<R>(
    handle: &mut ExclusiveHandle,
    f: impl FnOnce(&mut HostTileBuildCx<'_, '_, '_>) -> Result<R, Error>,
) -> Result<R, Error> {
    match lookup_borrowed(handle.id()) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(BorrowedEntry::TileBuildCx(ptr)) => f(unsafe { &mut *ptr }),
        _ => Err(Error::invalid_argument(format!("invalid tile_build_cx handle {}", handle.id()))),
    }
}

fn borrow_resource_builder(handle: &mut ExclusiveHandle) -> Result<&mut ResourceDecodeBuilder, Error> {
    match lookup_borrowed(handle.id()) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(BorrowedEntry::ResourceBuilder(ptr)) => Ok(unsafe { &mut *ptr }),
        _ => Err(Error::invalid_argument(format!("invalid resource_builder handle {}", handle.id()))),
    }
}

pub(crate) fn projection_ubo_to_wire(ubo: ProjectionUBO) -> WireProjectionUbo {
    WireProjectionUbo {
        matrix: ubo.matrix,
        fallback_matrix: ubo.fallback_matrix,
        tile_mercator_coords: ubo.tile_mercator_coords,
        clipping_plane: ubo.clipping_plane,
        projection_transition: ubo.projection_transition,
        depth_offset: ubo.depth_offset,
        translate: ubo.translate,
        anchor: ubo.anchor,
        anchor_angles: ubo.anchor_angles,
    }
}

pub(crate) fn projection_ubo_from_wire(ubo: WireProjectionUbo) -> ProjectionUBO {
    ProjectionUBO {
        matrix: ubo.matrix,
        fallback_matrix: ubo.fallback_matrix,
        tile_mercator_coords: ubo.tile_mercator_coords,
        clipping_plane: ubo.clipping_plane,
        projection_transition: ubo.projection_transition,
        depth_offset: ubo.depth_offset,
        translate: ubo.translate,
        anchor: ubo.anchor,
        anchor_angles: ubo.anchor_angles,
    }
}

fn wire_lat_lng(ll: WireLatLng) -> Result<LatLng, Error> {
    LatLng::new(ll.latitude, ll.longitude).map_err(|err| Error::invalid_argument(err.to_string()))
}

fn from_lat_lng(ll: LatLng) -> WireLatLng {
    WireLatLng { latitude: ll.latitude(), longitude: ll.longitude() }
}

// 0x0200: EvaluatedLayer

pub(crate) fn evaluated_snapshot(owner: HandleOwner, handle: u64) -> Result<HostReply<EvaluatedSnapshot>, Error> {
    let layer = borrow_evaluated_layer(handle)?;
    let properties = layer.style.dynamic_type().paint_properties();
    let mut paint = Vec::with_capacity(properties.len());
    for (index, property) in properties.iter().enumerate() {
        let slot = index as u32;
        let constant = eval_paint_is_constant(layer, slot);
        let value = match &property.default {
            DynamicDefault::Map(inner) => {
                let kind = scalar_kind(inner)?;
                let keys = eval_paint_map_keys(layer, slot).map_err(plugin_error)?;
                let mut entries = Vec::with_capacity(keys.len());
                for key in keys {
                    let constant = eval_paint_map_is_constant(layer, slot, &key);
                    let value = if constant { map_value(layer, slot, &key, kind)? } else { None };
                    entries.push(PaintEntry { key, constant, value });
                }
                PaintValue::Map(kind, entries)
            }
            scalar => PaintValue::Uniform(uniform(layer, slot, scalar_kind(scalar)?)?),
        };
        paint.push(PaintSlot { constant, value });
    }
    HostReply::wire(&EvaluatedSnapshot {
        id: layer.style.id.clone(),
        paint,
        members: super::extension::members(owner, layer.style.base().members()),
    })
}

fn scalar_kind(default: &DynamicDefault) -> Result<LayoutValueKind, Error> {
    Ok(match default {
        DynamicDefault::Float(_) => LayoutValueKind::F32,
        DynamicDefault::Bool(_) => LayoutValueKind::Bool,
        DynamicDefault::Color(_) => LayoutValueKind::Color,
        DynamicDefault::Vec2(_) => LayoutValueKind::Vec2,
        DynamicDefault::LatLng(_) => LayoutValueKind::LatLng,
        DynamicDefault::Rotation(_) => LayoutValueKind::RotationDegrees,
        DynamicDefault::String(_) => LayoutValueKind::String,
        DynamicDefault::Enum { .. } => LayoutValueKind::Enum,
        DynamicDefault::Map(_) => return Err(Error::invalid_argument("nested paint map")),
    })
}

fn uniform(layer: &DynamicEvaluatedLayer, slot: u32, kind: LayoutValueKind) -> Result<PropertyValueReply, Error> {
    let string = || eval_paint_str(layer, slot).map(str::to_owned).map_err(plugin_error);
    Ok(match kind {
        LayoutValueKind::F32 => PropertyValueReply::F32(eval_paint_f32(layer, slot).map_err(plugin_error)?),
        LayoutValueKind::Bool => PropertyValueReply::Bool(eval_paint_bool(layer, slot).map_err(plugin_error)?),
        LayoutValueKind::Color => PropertyValueReply::Color(eval_paint_color(layer, slot).map_err(plugin_error)?),
        LayoutValueKind::Vec2 => PropertyValueReply::Vec2(eval_paint_vec2(layer, slot).map_err(plugin_error)?),
        LayoutValueKind::LatLng => PropertyValueReply::LatLng(eval_paint_lat_lng(layer, slot).map_err(plugin_error)?),
        LayoutValueKind::RotationDegrees => {
            PropertyValueReply::RotationDegrees(eval_paint_rotation_degrees(layer, slot).map_err(plugin_error)?)
        }
        LayoutValueKind::String => PropertyValueReply::String(string()?),
        LayoutValueKind::Enum => {
            PropertyValueReply::NamedEnum(string()?, eval_paint_enum(layer, slot).map_err(plugin_error)?)
        }
    })
}

fn map_value(
    layer: &DynamicEvaluatedLayer,
    slot: u32,
    key: &str,
    kind: LayoutValueKind,
) -> Result<Option<PropertyValueReply>, Error> {
    Ok(match kind {
        LayoutValueKind::F32 => {
            eval_paint_map_f32(layer, slot, key).map_err(plugin_error)?.map(PropertyValueReply::F32)
        }
        LayoutValueKind::Bool => {
            eval_paint_map_bool(layer, slot, key).map_err(plugin_error)?.map(PropertyValueReply::Bool)
        }
        LayoutValueKind::Color => {
            eval_paint_map_color(layer, slot, key).map_err(plugin_error)?.map(PropertyValueReply::Color)
        }
        LayoutValueKind::Vec2 => {
            eval_paint_map_vec2(layer, slot, key).map_err(plugin_error)?.map(PropertyValueReply::Vec2)
        }
        LayoutValueKind::LatLng => {
            eval_paint_map_lat_lng(layer, slot, key).map_err(plugin_error)?.map(PropertyValueReply::LatLng)
        }
        LayoutValueKind::RotationDegrees => eval_paint_map_rotation_degrees(layer, slot, key)
            .map_err(plugin_error)?
            .map(PropertyValueReply::RotationDegrees),
        LayoutValueKind::String => {
            eval_paint_map_string(layer, slot, key).map_err(plugin_error)?.map(PropertyValueReply::String)
        }
        LayoutValueKind::Enum => eval_paint_map_string(layer, slot, key)
            .map_err(plugin_error)?
            .zip(eval_paint_map_enum(layer, slot, key).map_err(plugin_error)?)
            .map(|(name, index)| PropertyValueReply::NamedEnum(name, index)),
    })
}

// 0x0300: View & Frame

pub(crate) fn view_info(handle: u64) -> Result<HostReply<WireViewInfo>, Error> {
    let v = borrow_view(handle)?;
    let size = v.size();
    let info = WireViewInfo {
        width: size.width,
        height: size.height,
        zoom: v.zoom(),
        integer_zoom: v.integer_zoom(),
        angle_rad: -v.bearing_rad(),
        pitch_rad: v.pitch(),
        camera_to_center_distance: v.camera_to_center_distance(),
        is_globe: v.is_globe(),
        world_wraps: v.world().wraps(),
        center: from_lat_lng(v.center(WrapMode::Unwrapped)),
        roll_rad: v.roll(),
        fov_rad: v.fov(),
    };
    HostReply::wire(&info)
}

pub(crate) fn view_eye_world(handle: u64) -> Result<HostReply<[f64; 3]>, Error> {
    let v = borrow_view(handle)?;
    HostReply::wire(&v.eye_position().to_array())
}

pub(crate) fn view_world_from_lat_lng(handle: u64, ll: WireLatLng) -> Result<HostReply<(f64, f64)>, Error> {
    let v = borrow_view(handle)?;
    let p = v.world().world_from_lat_lng(&wire_lat_lng(ll)?);
    HostReply::wire(&(p.x, p.y))
}

pub(crate) fn view_lat_lng_near_center(handle: u64, ll: WireLatLng) -> Result<HostReply<WireLatLng>, Error> {
    let v = borrow_view(handle)?;
    let near = v.lat_lng_near_center(&wire_lat_lng(ll)?);
    HostReply::wire(&from_lat_lng(near))
}

pub(crate) fn view_ground_meters_per_world_unit(handle: u64, ll: WireLatLng) -> Result<HostReply<f64>, Error> {
    let v = borrow_view(handle)?;
    let m = v.ground_meters_per_world_unit_at(&wire_lat_lng(ll)?);
    HostReply::wire(&m)
}

pub(crate) fn view_world_copies(handle: u64) -> Result<HostReply<Vec<i16>>, Error> {
    let v = borrow_view(handle)?;
    let wraps: Vec<i16> = mln_engine::tile_store::tile_cover::visible_world_copies(v).into_vec();
    HostReply::wire(&wraps)
}

pub(crate) fn view_project_tile_point(
    handle: u64,
    ProjectTilePointReq { tile_id, x, y, elevation_m }: ProjectTilePointReq,
) -> Result<HostReply<WireProjectedPoint>, Error> {
    let v = borrow_view(handle)?;
    let tile = unwrapped_tile_id(tile_id)?;
    let projected = TileProjector::new(v, &tile).project_as_drawn(&Point::new(x, y), elevation_m);
    HostReply::wire(&WireProjectedPoint {
        clip_x: projected.point.x,
        clip_y: projected.point.y,
        signed_distance_from_camera: projected.signed_distance_from_camera,
        occluded: projected.occluded,
    })
}

pub(crate) fn view_map_aligned_scale_at(
    handle: u64,
    TilePointF64Req { tile_id, x, y }: TilePointF64Req,
) -> Result<HostReply<f64>, Error> {
    let v = borrow_view(handle)?;
    let tile = unwrapped_tile_id(tile_id)?;
    let scale = TileProjector::new(v, &tile).map_aligned_scale_at(&Point::new(x, y));
    HostReply::wire(&scale)
}

pub(crate) fn view_globe_extrude_scale(handle: u64, tile_id: WireTileId) -> Result<HostReply<f32>, Error> {
    let v = borrow_view(handle)?;
    let tile = unwrapped_tile_id(tile_id)?;
    HostReply::wire(&globe_extrude_scale(v, &tile))
}

pub(crate) fn view_tile_unit_translation(
    handle: u64,
    TileUnitTranslationReq { tile_id, translate, anchor }: TileUnitTranslationReq,
) -> Result<HostReply<WireVec2>, Error> {
    let v = borrow_view(handle)?;
    let tile = unwrapped_tile_id(tile_id)?;
    let anchor = to_translate_anchor_wire(anchor);
    let [tx, ty] = RenderTile::tile_unit_translation(&tile, [translate.x, translate.y], anchor, v);
    HostReply::wire(&WireVec2 { x: tx, y: ty })
}

pub(crate) fn view_tile_ground_frame(
    handle: u64,
    TilePointF64Req { tile_id, x, y }: TilePointF64Req,
) -> Result<HostReply<Option<WireGroundFrame>>, Error> {
    let v = borrow_view(handle)?;
    let tile = unwrapped_tile_id(tile_id)?;
    let frame = v.world().tile_ground_frame(&tile.canonical, [x, y]).and_then(|f| {
        let [ex, ey, nx, ny] = [f.east[0] as f32, f.east[1] as f32, f.north[0] as f32, f.north[1] as f32];
        (ex.is_finite() && ey.is_finite() && nx.is_finite() && ny.is_finite())
            .then_some(WireGroundFrame { east: WireVec2 { x: ex, y: ey }, north: WireVec2 { x: nx, y: ny } })
    });
    HostReply::wire(&frame)
}

pub(crate) fn view_height_meters_per_world_unit(handle: u64) -> Result<HostReply<f64>, Error> {
    let v = borrow_view(handle)?;
    let center = v.center(WrapMode::Unwrapped);
    HostReply::wire(&v.world().height_meters_per_world_unit(&center))
}

pub(crate) fn frame_snapshot(scope: &CallScope, frame: &HostFrame<'_, '_>) -> FrameSnapshot {
    let handle = scope.register(BorrowedEntry::Frame(core::ptr::from_ref(frame).cast()));
    let f = frame.inner;
    let size = f.size();
    let info = WireFrameInfo {
        width: size.width,
        height: size.height,
        pixel_ratio: f.pixel_ratio(),
        pixel_scale: f.pixel_scale(),
        pixels_to_gl_units: f.pixels_to_gl_units,
        camera_moving: f.camera_moving,
        terrain: f.terrain,
        composites_with_frame_depth: f.composites_with_frame_depth,
        drape_lit: f.drape_lit(),
        has_ground: f.ground.is_some(),
        time_point_ns: f.time_point().map(instant_to_ns),
        placement_fade: f.placement_fade,
    };
    let light = f.light;
    let (anchor, position) = match *light.anchor.uniform() {
        LightAnchorType::Map => (WireLightAnchor::Map, light.position.uniform().cartesian()),
        LightAnchorType::Viewport => (WireLightAnchor::Viewport, light.position.uniform().cartesian()),
        LightAnchorType::Planet => (WireLightAnchor::Map, mln_engine::draw::shadow::light_position(light, f.view)),
    };
    let light_info = WireLightInfo {
        anchor,
        position,
        color: from_color(*light.color.uniform()),
        intensity: *light.intensity.uniform(),
        ambient: light.ambient().map(|(color, intensity)| WireAmbientLight { color: from_color(color), intensity }),
    };
    let shadow = f.shadow.as_deref().map(|s| {
        let p = s.params();
        let rx = s.frame_receiver();
        WireShadowFrame {
            intensity: p.intensity,
            ground_darkening: p.ground_darkening,
            depth_bias: p.depth_bias,
            penumbra: p.penumbra,
            texel_size: p.texel_size,
            flat_z: rx.flat_z,
            globe_rows: rx.globe_rows,
        }
    });
    let view_handle = scope.register(BorrowedEntry::View(core::ptr::from_ref(f.view)));
    FrameSnapshot { handle, info, view_handle, light: light_info, shadow }
}

fn to_tile_transform(t: mln_rpc::plugin::wire::WireTileTransform) -> TileTransform {
    let matrix = match t.matrix {
        mln_rpc::plugin::wire::WireTileMatrix::Main => TileMatrix::Main,
        mln_rpc::plugin::wire::WireTileMatrix::NearClipped => TileMatrix::NearClipped,
        mln_rpc::plugin::wire::WireTileMatrix::PixelAligned => TileMatrix::PixelAligned,
    };
    TileTransform { translate: t.translate, anchor: to_translate_anchor_wire(t.translate_anchor), matrix }
}

pub(crate) fn frame_tile_projections(
    handle: u64,
    input: mln_rpc::plugin::wire::TileProjections,
) -> Result<HostReply<Vec<WireProjectionUbo>>, Error> {
    let frame = borrow_frame(handle)?;
    let t = input.transform;
    let transform = to_tile_transform(t);
    let mut projections = Vec::with_capacity(input.tiles.len());
    for id in input.tiles {
        let tile = unwrapped_tile_id(id)?;
        let ubo =
            tile_projection_ubo_with_depth(&tile, frame.inner, transform, t.volume_depth, f64::from(t.depth_setback));
        projections.push(projection_ubo_to_wire(ubo));
    }
    HostReply::wire(&projections)
}

pub(crate) fn frame_camera_relative_projection(
    handle: u64,
    CameraRelativeProjectionReq { origin_world, volume_depth }: CameraRelativeProjectionReq,
) -> Result<HostReply<[f32; 16]>, Error> {
    let frame = borrow_frame(handle)?;
    let matrix = camera_relative_projection(frame.inner, origin_world, volume_depth);
    HostReply::wire(&matrix)
}

pub(crate) fn frame_ground_height(
    handle: u64,
    GroundHeightF32Req { tile_id, x, y }: GroundHeightF32Req,
) -> Result<HostReply<f32>, Error> {
    let frame = borrow_frame(handle)?;
    let height = match frame.inner.ground.as_deref() {
        Some(ground) => {
            let tile = unwrapped_tile_id(tile_id)?;
            ground.tile(tile).height(Vec2::new(x, y))
        }
        None => 0.0,
    };
    HostReply::wire(&height)
}

pub(crate) fn frame_ground_depth_texture(
    owner: HandleOwner,
    handle: u64,
) -> Result<HostReply<Option<mln_rpc::plugin::wire::TextureInfoReply>>, Error> {
    let frame = borrow_frame(handle)?;
    optional_texture_reply(owner, frame.inner.ground.as_deref().and_then(|g| g.depth()).cloned())
}

pub(crate) fn frame_collision_shapes(handle: u64) -> Result<HostReply<Vec<WireCollisionShape>>, Error> {
    let frame = borrow_frame(handle)?;
    let shapes: Vec<WireCollisionShape> = frame
        .inner
        .collision_shapes
        .iter()
        .map(|tested| {
            let kind = match tested.shape {
                Shape::Box(aabb) => WireCollisionShapeKind::Box {
                    min: WireVec2 { x: aabb.min.x, y: aabb.min.y },
                    max: WireVec2 { x: aabb.max.x, y: aabb.max.y },
                },
                Shape::Circle { center, radius } => {
                    WireCollisionShapeKind::Circle { center: WireVec2 { x: center.x, y: center.y }, radius }
                }
            };
            WireCollisionShape { kind, placed: tested.placed }
        })
        .collect();
    HostReply::wire(&shapes)
}

pub(crate) fn frame_shadow_map_texture(
    owner: HandleOwner,
    handle: u64,
) -> Result<HostReply<mln_rpc::plugin::wire::TextureInfoReply>, Error> {
    let frame = borrow_frame(handle)?;
    let shadow = frame
        .inner
        .shadow
        .as_deref()
        .ok_or_else(|| Error::new(ErrorKind::InvalidState, "shadows are not active for this frame"))?;
    HostReply::wire(&insert_texture_handle(owner, shadow.map().clone()))
}

pub(crate) fn frame_shadow_caster_projection(
    handle: u64,
    TileProjectionReq { tile_id, transform: t }: TileProjectionReq,
) -> Result<HostReply<WireProjectionUbo>, Error> {
    let frame = borrow_frame(handle)?;
    let shadow = frame
        .inner
        .shadow
        .as_deref()
        .ok_or_else(|| Error::new(ErrorKind::InvalidState, "shadows are not active for this frame"))?;
    let tile = unwrapped_tile_id(tile_id)?;
    let ubo = shadow.caster_projection(&tile, to_tile_transform(t));
    HostReply::wire(&projection_ubo_to_wire(ubo))
}

pub(crate) fn frame_shadow_tile_receiver(
    handle: u64,
    TileProjectionReq { tile_id, transform: t }: TileProjectionReq,
) -> Result<HostReply<WireShadowTileReceiver>, Error> {
    let frame = borrow_frame(handle)?;
    let shadow = frame
        .inner
        .shadow
        .as_deref()
        .ok_or_else(|| Error::new(ErrorKind::InvalidState, "shadows are not active for this frame"))?;
    let tile = unwrapped_tile_id(tile_id)?;
    let rx = shadow.tile_receiver(&tile, to_tile_transform(t));
    HostReply::wire(&WireShadowTileReceiver { flat: rx.flat, globe: rx.globe })
}

// 0x0400: Tile & TileGeometry

pub(crate) fn tile_snapshot(scope: &CallScope, tile: &HostTile<'_>) -> TileSnapshot {
    let handle = scope.register(BorrowedEntry::Tile(core::ptr::from_ref(tile).cast()));
    let mut data_passes = mln_plugin::RenderPasses::NONE;
    if tile.inner.has_data_for_pass(Pass::Opaque) {
        data_passes |= mln_plugin::RenderPasses::OPAQUE;
    }
    if tile.inner.has_data_for_pass(Pass::Translucent) {
        data_passes |= mln_plugin::RenderPasses::TRANSLUCENT;
    }
    let (geometry_handle, placement_version) = match tile.inner.data() {
        DynamicTileData::Geometry { bucket, .. } => {
            let h = scope.register(BorrowedEntry::TileGeometry(core::ptr::from_ref(bucket)));
            (h, tile.inner.placement_version())
        }
        _ => (0, 0),
    };
    TileSnapshot {
        handle,
        id: from_overscaled_tile_id(tile.inner.id()),
        draw_id: from_overscaled_tile_id(tile.inner.draw_id()),
        shadow_only: tile.inner.shadow_only(),
        render_passes: mln_engine::plugin::host::from_passes(tile.inner.render_passes()),
        data_passes,
        geometry_handle,
        placement_version,
    }
}

pub(crate) fn tile_geometry_vertices(
    owner: HandleOwner,
    handle: u64,
    U32Req { value: stream_index }: U32Req,
) -> Result<HostReply<Option<u64>>, Error> {
    let tile = borrow_tile(handle)?;
    let DynamicTileData::Geometry { bucket, geometry, .. } = tile.inner.data() else {
        return HostReply::wire(&Option::<u64>::None);
    };
    let Some(stream) = bucket.vertices.get(stream_index as usize) else {
        return HostReply::wire(&Option::<u64>::None);
    };
    let Some(buf) = bucket_vertices(geometry, &stream.bytes) else {
        return HostReply::wire(&Option::<u64>::None);
    };
    let buf_handle = next_handle();
    with_render_handles(|tables| {
        tables.vertex_buffers.insert(owner, buf_handle, buf);
    });
    HostReply::wire(&Some(buf_handle))
}

pub(crate) fn tile_geometry_indexes(
    owner: HandleOwner,
    handle: u64,
    U32Req { value: stream_index }: U32Req,
) -> Result<HostReply<Option<u64>>, Error> {
    let tile = borrow_tile(handle)?;
    let DynamicTileData::Geometry { bucket, geometry, .. } = tile.inner.data() else {
        return HostReply::wire(&Option::<u64>::None);
    };
    let Some(indexes) = bucket.indexes.get(stream_index as usize) else {
        return HostReply::wire(&Option::<u64>::None);
    };
    let Some(buf) = bucket_indexes(geometry, indexes) else {
        return HostReply::wire(&Option::<u64>::None);
    };
    let buf_handle = next_handle();
    with_render_handles(|tables| {
        tables.index_buffers.insert(owner, buf_handle, buf);
    });
    HostReply::wire(&Some(buf_handle))
}

pub(crate) fn tile_paint_attributes(
    owner: HandleOwner,
    handle: u64,
    TilePaintAttributesReq { resources_handle, evaluated_handle }: TilePaintAttributesReq,
    payload: &[u8],
) -> Result<HostReply<Option<u64>>, Error> {
    let tile = borrow_tile(handle)?;
    let map_keys: Vec<(u32, String)> = if payload.is_empty() { Vec::new() } else { decode_wire(payload)? };
    let res = crate::host::plugin_host::resources::borrow_resources(resources_handle)?;
    let evaluated = borrow_evaluated_layer(evaluated_handle)?;
    let DynamicTileData::Geometry { bucket, geometry, .. } = tile.inner.data() else {
        return HostReply::wire(&Option::<u64>::None);
    };
    let Some(binders) = bucket.binders.get(&evaluated.style.id) else {
        return HostReply::wire(&Option::<u64>::None);
    };
    let key_refs: Vec<(u32, &str)> = map_keys.iter().map(|(s, k)| (*s, k.as_str())).collect();
    let paint = res.with_result(|r| {
        Ok(binders.paint_with_keys(evaluated.style.dynamic_type(), &evaluated.paint, &key_refs, |buffer, depends| {
            tile.paint_vertices.resolve_with_resources(r, geometry, buffer, depends)
        }))
    })?;
    let paint_handle = next_handle();
    with_render_handles(|tables| {
        tables.paint_attributes.insert(owner, paint_handle, paint);
    });
    HostReply::wire(&Some(paint_handle))
}

pub(crate) fn tile_raster_info(handle: u64) -> Result<HostReply<Option<RasterTileMeta>>, Error> {
    let tile = borrow_tile(handle)?;
    let DynamicTileData::Raster(raster) = tile.inner.data() else {
        return HostReply::wire(&Option::<RasterTileMeta>::None);
    };
    // A plugin layer's source decodes its tiles to texels.
    let img = raster.pixels().ok_or_else(|| Error::new(ErrorKind::NotFound, "tile's texels are not in memory"))?;
    let image_id = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        raster.id().hash(&mut h);
        h.finish()
    };
    let meta = RasterTileMeta { image_id, width: img.size.width, height: img.size.height };
    HostReply::wire_with_payload(&Some(meta), img.data.clone())
}

pub(crate) fn tile_resource(
    owner: HandleOwner,
    handle: u64,
    U32Req { value: index }: U32Req,
) -> Result<HostReply<Option<LoadedResourceMeta>>, Error> {
    let tile = borrow_tile(handle)?;
    let DynamicTileData::Geometry { bucket, .. } = tile.inner.data() else {
        return HostReply::wire(&Option::<LoadedResourceMeta>::None);
    };
    let Some(resource) = bucket.held.get(index as usize) else {
        return HostReply::wire(&Option::<LoadedResourceMeta>::None);
    };
    let Some((id, inner)) = resource.loaded() else {
        return HostReply::wire(&Option::<LoadedResourceMeta>::None);
    };
    reply_loaded_resource(owner, id, inner, resource)
}

pub(crate) fn tile_placement_states(handle: u64) -> Result<HostReply<Vec<WirePlacementItemState>>, Error> {
    let tile = borrow_tile(handle)?;
    let states: Vec<WirePlacementItemState> = tile
        .inner
        .placement_states()
        .iter()
        .map(|s| WirePlacementItemState { opacity: s.opacity, placed: s.placed })
        .collect();
    HostReply::wire(&states)
}

pub(crate) fn tile_geometry_info(handle: u64) -> Result<HostReply<TileGeometryInfoReply>, Error> {
    let bucket = borrow_bucket(handle)?;
    let vertex_streams: Vec<VertexStreamInfo> =
        bucket.vertices.iter().map(|s| VertexStreamInfo { count: s.vertex_count as u32, stride: s.stride }).collect();
    let index_counts: Vec<u32> = bucket.indexes.iter().map(|i| GeometryVec::len(i) as u32).collect();
    let draw_ranges: Vec<WireDrawRange> = bucket
        .ranges
        .iter()
        .map(|r| WireDrawRange {
            first_index: r.first_index,
            index_count: r.index_count,
            base_vertex: r.base_vertex,
            first_instance: r.first_instance,
            instance_count: r.instance_count,
        })
        .collect();
    let reply =
        TileGeometryInfoReply { vertex_streams, index_counts, draw_ranges, max_elevation: bucket.max_elevation };
    HostReply::wire_with_payload(&reply, bucket.metadata.clone())
}

pub(crate) fn tile_geometry_binders(handle: u64, query: &BinderQuery) -> Result<HostReply<Vec<BinderValue>>, Error> {
    HostReply::wire(&binder_values(borrow_bucket(handle)?, query))
}

fn binder_values(bucket: &DynamicBucket, query: &BinderQuery) -> Vec<BinderValue> {
    let mut values = Vec::new();
    if let Some(layer) = bucket.binders.get(&query.layer_id) {
        for &(slot, ref binder) in &layer.binders {
            let factor = binder.interpolation_factor(query.zoom);
            let maximum = binder.statistics_max_f32();
            if factor != 0.0 || maximum.is_some() {
                values.push(BinderValue { slot, key: None, factor, maximum });
            }
        }
        for entry in &layer.map_binders {
            let factor = entry.binder.interpolation_factor(query.zoom);
            if factor != 0.0 {
                values.push(BinderValue { slot: entry.slot, key: Some(entry.key.clone()), factor, maximum: None });
            }
        }
    }
    values
}

pub(super) fn draw_tile(
    scope: &CallScope,
    tile: &HostTile<'_>,
    query: &BinderQuery,
) -> (TileSnapshot, Vec<BinderValue>) {
    let values = match tile.inner.data() {
        DynamicTileData::Geometry { bucket, .. } => binder_values(bucket, query),
        _ => Vec::new(),
    };
    (tile_snapshot(scope, tile), values)
}

// 0x0500: UpdateCx, PrepareCx & PaintResources

pub(crate) fn update_cx_tiles(handle: u64) -> Result<HostReply<Vec<TileSnapshot>>, Error> {
    let cx = borrow_update_cx(handle)?;
    // Layers with the default update callback never request their tiles.
    let tiles = cx.borrowed.get_or_init(|| cx.tiles.iter().copied().map(HostTile::new).collect());
    let snapshots: Vec<_> = tiles.iter().map(|tile| tile_snapshot(cx.scope, tile)).collect();
    HostReply::wire(&snapshots)
}

pub(crate) fn update_cx_pick_tiles(handle: u64, raw_tiles: Vec<WireTileId>) -> Result<HostReply, Error> {
    let cx = borrow_update_cx(handle)?;
    let parsed: Result<Vec<OverscaledTileID>, Error> = raw_tiles.into_iter().map(overscaled_tile_id).collect();
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `update` call.
    unsafe { (*cx.raw_cx).pick_tiles(parsed?) };
    Ok(HostReply::empty())
}

pub(crate) fn update_cx_set_elevation_bounds(
    handle: u64,
    (min_elevation, max_elevation): (f32, f32),
) -> Result<HostReply, Error> {
    let cx = borrow_update_cx(handle)?;
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `update` call.
    unsafe { (*cx.raw_cx).set_elevation_bounds(min_elevation, max_elevation) };
    Ok(HostReply::empty())
}

pub(crate) fn take_tile_changes(handle: u64, request: &[u8]) -> Result<HostReply, Error> {
    let cx = borrow_prepare_cx(handle)?;
    let id = overscaled_tile_id(decode_wire(request)?)?;
    // SAFETY: the enclosing prepare call owns the context until the last batch returns.
    unsafe { (*cx.raw_cx).take_tile_changes(&id) };
    Ok(HostReply::empty())
}

pub(crate) fn prepare_cx_style_image(
    handle: u64,
    StyleImageReq { name, include_pixels }: StyleImageReq,
) -> Result<HostReply<Option<WireStyleImageInfo>>, Error> {
    let cx = borrow_prepare_cx(handle)?;
    let Some(img) = cx.images.image(&name).filter(|img| !include_pixels || !img.is_dynamic()) else {
        return HostReply::wire(&Option::<WireStyleImageInfo>::None);
    };
    let info = WireStyleImageInfo {
        width: img.size().width,
        height: img.size().height,
        pixel_ratio: img.pixel_ratio,
        sdf: img.sdf,
    };
    let pixels =
        if include_pixels { img.pixels().map_or_else(Vec::new, |pixels| pixels.data.clone()) } else { Vec::new() };
    HostReply::wire_with_payload(&Some(info), pixels)
}

pub(crate) fn prepare_cx_read_shared_target(
    owner: HandleOwner,
    handle: u64,
    NameReq { name }: NameReq,
) -> Result<HostReply<Option<mln_rpc::plugin::wire::TextureInfoReply>>, Error> {
    let cx = borrow_prepare_cx(handle)?;
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `prepare` call.
    optional_texture_reply(owner, unsafe { (*cx.raw_cx).read_target(&name) })
}

pub(crate) fn prepare_cx_style_image_texture(
    owner: HandleOwner,
    handle: u64,
    NameReq { name }: NameReq,
) -> Result<HostReply<Option<mln_rpc::plugin::wire::TextureInfoReply>>, Error> {
    let cx = borrow_prepare_cx(handle)?;
    // SAFETY: the synchronous prepare callback owns the context until it returns.
    optional_texture_reply(owner, unsafe { (*cx.raw_cx).style_image_texture(&name) })
}

pub(crate) fn prepare_cx_shared_target_info(
    handle: u64,
    NameReq { name }: NameReq,
) -> Result<HostReply<Option<mln_rpc::plugin::wire::WireSharedTargetInfo>>, Error> {
    let cx = borrow_prepare_cx(handle)?;
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `prepare` call.
    let info =
        unsafe { (*cx.raw_cx).target_info(&name) }.map(|(size, kind)| mln_rpc::plugin::wire::WireSharedTargetInfo {
            width: size.width,
            height: size.height,
            channel_type: from_channel_type(kind),
        });
    HostReply::wire(&info)
}

pub(crate) fn prepare_cx_request_repaint(handle: u64, delay_ns: Option<u64>) -> Result<HostReply, Error> {
    let cx = borrow_prepare_cx(handle)?;
    match delay_ns {
        None => {
            // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `prepare` call.
            unsafe { (*cx.raw_cx).request_repaint() };
        }
        Some(ns) => {
            // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `prepare` call.
            unsafe { (*cx.raw_cx).request_repaint_after(Duration::from_nanos(ns)) };
        }
    }
    Ok(HostReply::empty())
}

pub(crate) fn paint_resource(
    owner: HandleOwner,
    handle: u64,
    U32Req { value: paint_slot }: U32Req,
) -> Result<HostReply<Option<LoadedResourceMeta>>, Error> {
    let paint_resources: &PaintResources = match lookup_borrowed(handle) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(BorrowedEntry::TileCx(ptr)) => unsafe { (*ptr.cast::<HostTileCx<'_, '_, '_>>()).paint_resources },
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(BorrowedEntry::PrepareCx(ptr)) => unsafe { (*ptr.cast::<HostPrepareCx<'_, '_, '_>>()).paint_resources },
        _ => return Err(Error::invalid_argument(format!("invalid tile_cx/prepare_cx handle {handle}"))),
    };
    let Some(resource) = paint_resources.get(paint_slot) else {
        return HostReply::wire(&Option::<LoadedResourceMeta>::None);
    };
    let Some((id, inner)) = resource.loaded() else {
        return HostReply::wire(&Option::<LoadedResourceMeta>::None);
    };
    reply_loaded_resource(owner, id, inner, resource)
}

// 0x0600: TileBuildCx

pub(crate) fn tile_build_cx_info(handle: &mut ExclusiveHandle) -> Result<HostReply<TileBuildCxInfoReply>, Error> {
    with_build_cx(handle, |host| {
        let cx = &mut *host.inner;
        let count = cx.layer_count();
        let mut layer_handles = Vec::with_capacity(count);
        for index in 0..count {
            if let Some(layer) = cx.layer_ref(index) {
                layer_handles.push(push_borrowed(BorrowedEntry::EvaluatedLayer(core::ptr::from_ref(layer)))?);
            }
        }
        HostReply::wire(&TileBuildCxInfoReply {
            tile_id: cx.tile_id(),
            zoom: cx.zoom(),
            mode: wire_map_mode_from_plugin(cx.mode()),
            pixel_ratio: cx.pixel_ratio(),
            first_load: cx.first_load(),
            feature_count: cx.feature_count() as u32,
            layer_handles,
        })
    })
}

fn layout_value(
    cx: &mut EngineTileBuildCx<'_, '_>,
    layer_index: usize,
    layout_slot: u32,
    for_current_feature: bool,
    kind: LayoutValueKind,
) -> Result<PropertyValueReply, Error> {
    Ok(match kind {
        LayoutValueKind::F32 => PropertyValueReply::F32(
            cx.eval_layout_f32(layer_index, layout_slot, for_current_feature).map_err(plugin_error)?,
        ),
        LayoutValueKind::Bool => PropertyValueReply::Bool(
            cx.eval_layout_bool(layer_index, layout_slot, for_current_feature).map_err(plugin_error)?,
        ),
        LayoutValueKind::Color => PropertyValueReply::Color(
            cx.eval_layout_color(layer_index, layout_slot, for_current_feature).map_err(plugin_error)?,
        ),
        LayoutValueKind::Vec2 => PropertyValueReply::Vec2(
            cx.eval_layout_vec2(layer_index, layout_slot, for_current_feature).map_err(plugin_error)?,
        ),
        LayoutValueKind::LatLng => PropertyValueReply::LatLng(
            cx.eval_layout_lat_lng(layer_index, layout_slot, for_current_feature).map_err(plugin_error)?,
        ),
        LayoutValueKind::RotationDegrees => PropertyValueReply::F32(
            cx.eval_layout_rotation_degrees(layer_index, layout_slot, for_current_feature).map_err(plugin_error)?,
        ),
        LayoutValueKind::String => PropertyValueReply::String(
            cx.eval_layout_str(layer_index, layout_slot, for_current_feature).map_err(plugin_error)?.to_owned(),
        ),
        LayoutValueKind::Enum => PropertyValueReply::Enum(
            cx.eval_layout_enum(layer_index, layout_slot, for_current_feature).map_err(plugin_error)?,
        ),
    })
}

pub(crate) fn tile_build_cx_eval_layout(
    handle: &mut ExclusiveHandle,
    TileBuildEvalLayoutReq { layer_index, layout_slot, rows, property }: TileBuildEvalLayoutReq,
) -> Result<HostReply<LayoutColumn>, Error> {
    let layer_index = layer_index as usize;
    with_build_cx(handle, |host| {
        let cx = &mut *host.inner;
        let current = rows != LayoutRows::Uniform;
        let range = match rows {
            LayoutRows::Uniform => 0..1,
            LayoutRows::One(i) if (i as usize) < cx.loaded_count() => i as usize..i as usize + 1,
            LayoutRows::Batch if cx.loaded_count() > 0 => 0..cx.loaded_count(),
            _ => return Err(Error::invalid_argument("feature outside the current batch")),
        };
        let select = |cx: &mut EngineTileBuildCx<'_, '_>, index| {
            if current {
                cx.select_feature(index).map_err(plugin_error)?;
            }
            Ok::<_, Error>(())
        };
        let mut payload = Vec::new();
        let column = match property {
            LayoutProperty::Value(kind) => {
                let mut values = Vec::with_capacity(range.len());
                for index in range {
                    select(cx, index)?;
                    values.push(layout_value(cx, layer_index, layout_slot, current, kind)?);
                }
                LayoutColumn::Values(values)
            }
            LayoutProperty::DrawResource(filter) => {
                let mut resources = Vec::with_capacity(range.len());
                for index in range {
                    if filter.is_some_and(|ty| {
                        !current || host.batch.features.get(index).is_none_or(|f| f.feature_type != ty)
                    }) {
                        resources.push(None);
                        continue;
                    }
                    select(cx, index)?;
                    resources.push(cx.eval_draw_resource(layer_index, layout_slot, current).map_err(plugin_error)?);
                }
                LayoutColumn::DrawResources(resources)
            }
            LayoutProperty::LayoutResource => {
                let mut out: Vec<Option<LayoutFile>> = Vec::with_capacity(range.len());
                for index in range {
                    select(cx, index)?;
                    let Some(resource) =
                        cx.eval_layout_resource(layer_index, layout_slot, current).map_err(plugin_error)?
                    else {
                        out.push(None);
                        continue;
                    };
                    if let Some(file) = out.iter().flatten().find(|f| f.id == resource.id.0).copied() {
                        out.push(Some(file));
                        continue;
                    }
                    let start = payload.len() as u32;
                    let end = payload
                        .len()
                        .checked_add(resource.bytes.len())
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or_else(|| Error::invalid_argument("layout data exceeds u32"))?;
                    payload.extend_from_slice(resource.bytes);
                    out.push(Some(LayoutFile { id: resource.id.0, start, end }));
                }
                LayoutColumn::LayoutResources(out)
            }
        };
        HostReply::wire_with_payload(&column, payload)
    })
}

pub(crate) fn tile_build_cx_features(handle: &mut ExclusiveHandle, req: u32) -> Result<HostReply<FeatureBatch>, Error> {
    let first = req as usize;
    with_build_cx(handle, |host| {
        let cx = &mut *host.inner;
        let count = cx.feature_count().saturating_sub(first).min(FEATURE_BATCH_LIMIT);
        if count == 0 {
            return Err(Error::invalid_argument("selected feature out of range"));
        }
        let batch = &mut host.batch;
        batch.features.clear();
        batch.ring_ends.clear();
        batch.features.reserve(count);
        batch.ring_ends.reserve(count);
        let mut payload = ScratchBuf::take();
        for index in first..first + count {
            // An unreadable later feature must not prevent using this prefix.
            let info = match cx.load_selected(index, index != first) {
                Ok(info) => info,
                Err(err) if index == first => return Err(plugin_error(err)),
                Err(_) => break,
            };
            for ring in 0..info.ring_count {
                let points =
                    cx.raw_feature_ring(ring).ok_or_else(|| Error::invalid_state("missing feature geometry"))?;
                let buf = payload.vec_mut();
                buf.reserve(points.len() * 4);
                for point in points {
                    buf.extend_from_slice(&point.x.to_le_bytes());
                    buf.extend_from_slice(&point.y.to_le_bytes());
                }
                batch.ring_ends.push(
                    u32::try_from(buf.len() / 4).map_err(|_| Error::invalid_argument("too many geometry points"))?,
                );
            }
            batch.features.push(BatchFeature {
                feature_index: u32::try_from(info.feature_index)
                    .map_err(|_| Error::invalid_argument("feature index overflow"))?,
                feature_type: wire_feature_type_from_plugin(info.feature_type),
                rings_end: u32::try_from(batch.ring_ends.len())
                    .map_err(|_| Error::invalid_argument("too many rings"))?,
                id: info.id.map(wire_feature_id_from_plugin),
            });
            // Never split a feature. Limit read-ahead for large geometries.
            if payload.len() >= 64 * 1024 || batch.ring_ends.len() >= 4096 {
                break;
            }
        }
        HostReply::wire_with_payload_scratch(batch, payload)
    })
}

pub(crate) fn tile_build_cx_apply(handle: &mut ExclusiveHandle, req: &[u8]) -> Result<HostReply, Error> {
    with_build_cx(handle, |host| {
        let cx = &mut *host.inner;
        decode_feature_commands(req, cx.loaded_count(), cx.feature_count(), &mut host.commands)?;
        for cmd in &host.commands {
            match *cmd {
                FeatureCommand::Bind { selected_index, vertex_count } => {
                    cx.bind_feature(selected_index as usize, vertex_count as usize)
                }
                FeatureCommand::PopulateBinders { row, vertex_count } => {
                    cx.select_feature(row as usize).map_err(plugin_error)?;
                    cx.populate_binders(vertex_count as usize)
                }
                FeatureCommand::Index(row) => {
                    cx.select_feature(row as usize).map_err(plugin_error)?;
                    cx.index_current_feature()
                }
            }
            .map_err(plugin_error)?;
        }
        Ok(HostReply::empty())
    })
}

pub(crate) fn tile_build_cx_depend_on_image(
    handle: &mut ExclusiveHandle,
    NameReq { name }: NameReq,
) -> Result<HostReply, Error> {
    with_build_cx(handle, |host| {
        let cx = &mut *host.inner;
        cx.depend_on_image(&name).map_err(plugin_error)?;
        Ok(HostReply::empty())
    })
}

/// The ground frames at the tile points of `payload` (`[i16; 2]` each), as
/// packed `[east_x, east_y, north_x, north_y]` (`f32`) per point: all NaN
/// where the point has none.
pub(crate) fn tile_build_cx_ground_frames(handle: &mut ExclusiveHandle, payload: &[u8]) -> Result<HostReply, Error> {
    let points = pod::decode_i16_pairs(payload)?;
    with_build_cx(handle, |host| {
        Ok(HostReply::payload(pod::encode_ground_frames(&host.inner.raw_ground_frames(&points))))
    })
}

// 0x0900: Decoded resources (ResourceBuilder, LoadedResource, WeakResource)

pub(crate) fn resource_builder_set_layout(handle: &mut ExclusiveHandle, payload: &[u8]) -> Result<HostReply, Error> {
    let builder = borrow_resource_builder(handle)?;
    builder.set_layout(payload);
    Ok(HostReply::empty())
}

pub(crate) fn resource_builder_add_buffer(
    handle: &mut ExclusiveHandle,
    payload: &[u8],
) -> Result<HostReply<U32Reply>, Error> {
    let builder = borrow_resource_builder(handle)?;
    let idx = builder.add_buffer(payload);
    HostReply::wire(&U32Reply { value: idx as u32 })
}

pub(crate) fn resource_builder_add_encoded_image(
    handle: &mut ExclusiveHandle,
    alpha: WireImageAlpha,
    payload: &[u8],
) -> Result<HostReply<U32Reply>, Error> {
    let builder = borrow_resource_builder(handle)?;
    let premultiplied = matches!(alpha, WireImageAlpha::Premultiplied);
    let idx = builder.add_encoded_image(payload, premultiplied);
    HostReply::wire(&U32Reply { value: idx as u32 })
}

pub(crate) fn loaded_resource_buffer(
    owner: HandleOwner,
    handle: u64,
    U32Req { value: index }: U32Req,
) -> Result<HostReply<BoolReply>, Error> {
    let res = GLOBAL_HANDLES
        .lock()
        .loaded_resources
        .get(owner, handle)
        .cloned()
        .ok_or_else(|| Error::invalid_argument(format!("unknown loaded_resource handle {handle}")))?;
    let Some(buf) = res.inner.buffers.get(index as usize) else {
        return HostReply::wire(&BoolReply { value: false });
    };
    HostReply::wire_with_payload(&BoolReply { value: true }, buf.bytes.clone())
}

pub(crate) fn loaded_resource_image(
    owner: HandleOwner,
    handle: u64,
    U32Req { value: index }: U32Req,
) -> Result<HostReply<Option<DecodedImageMeta>>, Error> {
    let res = GLOBAL_HANDLES
        .lock()
        .loaded_resources
        .get(owner, handle)
        .cloned()
        .ok_or_else(|| Error::invalid_argument(format!("unknown loaded_resource handle {handle}")))?;
    let Some(img) = res.inner.images.get(index as usize) else {
        return HostReply::wire(&Option::<DecodedImageMeta>::None);
    };
    let meta = DecodedImageMeta {
        width: img.width,
        height: img.height,
        alpha: if img.premultiplied { WireImageAlpha::Premultiplied } else { WireImageAlpha::Straight },
    };
    HostReply::wire_with_payload(&Some(meta), img.pixels.clone())
}

pub(crate) fn loaded_resource_downgrade(owner: HandleOwner, handle: u64) -> Result<HostReply<u64>, Error> {
    let res = GLOBAL_HANDLES
        .lock()
        .loaded_resources
        .get(owner, handle)
        .cloned()
        .ok_or_else(|| Error::invalid_argument(format!("unknown loaded_resource handle {handle}")))?;
    let weak_handle = next_handle();
    GLOBAL_HANDLES.lock().weak_resources.insert(owner, weak_handle, Weak::clone(&res.resource));
    HostReply::wire(&weak_handle)
}

pub(crate) fn loaded_resource_release(owner: HandleOwner, handle: u64) -> HostReply {
    release_global_handle(owner, handle, |t| &mut t.loaded_resources)
}

pub(crate) fn weak_resource_is_alive(owner: HandleOwner, handle: u64) -> Result<HostReply<BoolReply>, Error> {
    let alive = GLOBAL_HANDLES.lock().weak_resources.get(owner, handle).is_some_and(|weak| weak.strong_count() > 0);
    HostReply::wire(&BoolReply { value: alive })
}

pub(crate) fn weak_resource_release(owner: HandleOwner, handle: u64) -> HostReply {
    release_global_handle(owner, handle, |t| &mut t.weak_resources)
}
