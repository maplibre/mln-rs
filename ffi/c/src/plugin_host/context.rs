//! Host context wrappers and RPC handlers for evaluated layers, views, frames,
//! tiles, buckets, tile-worker geometry building, and decoded resources.

use core::cell::UnsafeCell;
use std::sync::{Arc, Weak};
use std::time::Duration;

use glam::Vec2;
use mln_engine::MapMode;
use mln_engine::camera::{TileProjector, View};
use mln_engine::draw::projection::{
    TileTransform, apply_volume_depth, camera_relative_projection, globe_extrude_scale, tile_projection,
};
use mln_engine::draw::{DrawRange, LayerFrame, Pass, RenderTile};
use mln_engine::image::ImageStore;
use mln_engine::layer::binders::PaintBinders as _;
use mln_engine::layer::dynamic::{
    DynamicBucket, DynamicBuildCx, DynamicCollisionItem, DynamicEvaluatedLayer, DynamicFrameTile, DynamicPrepareCx,
    DynamicTileCx, DynamicTileData, DynamicUpdateCx,
};
use mln_engine::layer::layer_resource::{
    DecodedResource, DrawResourceRef, LayerResource, PaintResources, ResourceDecodeBuilder,
};
use mln_engine::layer::{GeometryVec, bucket_indexes, bucket_vertices, paint_vertices};
use mln_engine::placement::Shape;
use mln_engine::tile::{OverscaledTileID, TileLayer};
use mln_engine::tile_store::TileLodMode;
use mln_engine::tile_store::tile_cover::{TileCoverParameters, tile_cover};
use mln_gfx::shaders::layer_ubo::ProjectionUBO;
use mln_plugin_abi::pod;
use mln_plugin_abi::wire::{
    AddVerticesReq, BinderStatsReq, CameraRelativeProjectionReq, DecodedImageMeta, EvaluatedPaintQuery,
    EvaluatedPaintReq, FrameMetaReply, GroundHeightF32Req, LoadedResourceMeta, PrepareCxInfoReply, ProjectTilePointReq,
    PropertyValueReply, RasterTileMeta, StringReply, StyleImageReq, TileBuildCxInfoReply, TileBuildEvalLayoutReq,
    TileBuildResourceReq, TileGeometryInfoReply, TileInfoReply, TilePaintAttributesReq, TilePointF64Req,
    TileProjectionReq, TileUnitTranslationReq, UpdateCxInfoReply, VertexStreamInfo, WireCollisionItem,
    WireCollisionShape, WireCollisionShapeKind, WireDrawRange, WireFeatureId, WireFeatureType, WireFrameInfo,
    WireImageAlpha, WireLatLng, WireLightAnchor, WireLightInfo, WireLoadedFeatureInfo, WirePlacementItemState,
    WireProjectedPoint, WireProjectionUbo, WireStyleImageInfo, WireTileId, WireVec2, WireViewInfo,
    decode_binder_interp_req_borrowed,
};
use mln_style::PropertyEvaluationParameters;
use mln_style::collections::VecSet;
use mln_style::crs::WorldMapping;
use mln_style::error::Error as StyleError;
use mln_style::expression::{Dependency, EvaluationContext, UnavailableImages};
use mln_style::feature::{GeometryCollection, GeometryTileFeature, Identifier};
use mln_style::geo::{LatLng, WrapMode};
use mln_style::geometry::{FeatureType, Point};
use mln_style::layer::dynamic::{DynamicDefault, DynamicEvaluated, DynamicPropertyDesc, DynamicPropertyValue};
use mln_style::property::value::PropertyValue;
use mln_style::range::Range;
use mln_style::tile_id::CanonicalTileID;
use mln_style::time::Instant;
use mln_style::types::LightAnchorType;

use crate::error::Error;
use crate::plugin_host::layer::PluginTileState;
use crate::plugin_host::resources::{HostResources, from_channel_type};
use crate::plugin_host::{
    BorrowedEntry, BorrowedKind, GLOBAL_HANDLES, GlobalHandleKind, HandleOwner, HostReply, RenderHandleKind,
    ReplyBytes, ScratchBuf, abi_error, append_coords_i16, borrow_ptr, decode_name_req, decode_req, decode_tile_id_req,
    decode_u32_req, eval_layout_property, eval_pv, from_color, from_map_mode, from_overscaled_tile_id,
    insert_global_reply, insert_render_some_reply, insert_texture_reply, instant_to_ns, invalid_handle,
    invalid_slot_type, lookup_borrowed, mismatched_layout_slot, next_handle, overscaled_tile_id, passes_to_flags,
    push_borrowed, slot_out_of_range, to_color, to_translate_anchor_wire, unknown_handle, unwrapped_tile_id,
};

// ---------------------------------------------------------------------------
// Host wrapper types stored as borrowed entries during synchronous callbacks
// ---------------------------------------------------------------------------

pub(crate) struct HostEvaluateCx<'a> {
    #[expect(dead_code, reason = "carried alongside parameters for evaluate scope clarity")]
    pub(crate) evaluated: &'a DynamicEvaluatedLayer,
    pub(crate) parameters: &'a PropertyEvaluationParameters,
    #[expect(dead_code, reason = "time_point is passed directly in LayerEvaluateReqPod")]
    pub(crate) time_point: Option<Instant>,
}

pub(crate) struct HostTile<'a> {
    pub(crate) inner: DynamicFrameTile<'a>,
}

impl<'a> HostTile<'a> {
    pub(crate) fn new(inner: DynamicFrameTile<'a>) -> Self {
        Self { inner }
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
    pub(crate) tiles: Vec<HostTile<'t>>,
    raw_cx: *mut DynamicUpdateCx<'a, 'p>,
}

#[inline(never)]
fn host_tiles<'t>(tiles: &[DynamicFrameTile<'t>]) -> Vec<HostTile<'t>> {
    let mut out = Vec::with_capacity(tiles.len());
    for &tile in tiles {
        out.push(HostTile::new(tile));
    }
    out
}

impl<'a, 'p, 't> HostUpdateCx<'a, 'p, 't> {
    pub(crate) fn new(cx: &mut DynamicUpdateCx<'a, 'p>, tiles: &[DynamicFrameTile<'t>]) -> Self {
        let evaluated: &'a DynamicEvaluatedLayer = cx.values.evaluated.as_ref();
        let source_max_zoom = cx.source_max_zoom();
        let tiles = host_tiles(tiles);
        let raw_cx = core::ptr::from_mut(cx);
        Self { evaluated, source_max_zoom, tiles, raw_cx }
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
        let tiles = host_tiles(tiles);
        let raw_cx = core::ptr::from_mut(cx);
        let res = HostResources::from_prepare_cx(raw_cx);
        Self { evaluated, frame, tiles, picked, images, res, paint_resources, raw_cx }
    }
}

struct LoadedFeature<'a> {
    feature_index: usize,
    feature: mln_engine::tile::Feature<'a>,
    geometry: GeometryCollection,
}

fn wire_feature_id(id: Identifier) -> Option<WireFeatureId> {
    match id {
        Identifier::Null => None,
        Identifier::Uint(u) => Some(WireFeatureId::U64(u)),
        Identifier::Int(i) => Some(WireFeatureId::I64(i)),
        Identifier::Double(d) => {
            const MAX_SAFE_INT: f64 = 9_007_199_254_740_991.0;
            if d.is_finite() && d.fract() == 0.0 && (-MAX_SAFE_INT..=MAX_SAFE_INT).contains(&d) {
                if d >= 0.0 { Some(WireFeatureId::U64(d as u64)) } else { Some(WireFeatureId::I64(d as i64)) }
            } else {
                #[cfg(target_family = "wasm")]
                let text = mln_style::string::to_string_double(d);
                #[cfg(not(target_family = "wasm"))]
                let text = d.to_string();
                Some(WireFeatureId::String(text))
            }
        }
        Identifier::String(s) => Some(WireFeatureId::String(s)),
    }
}

pub(crate) struct HostBuildCx<'a> {
    tile: OverscaledTileID,
    canonical: CanonicalTileID,
    world: &'a WorldMapping,
    zoom: f64,
    params: PropertyEvaluationParameters,
    mode: MapMode,
    pixel_ratio: f32,
    first_load: bool,
    selected_features: &'a [usize],
    available_images: Option<&'a VecSet<String>>,
    unavailable_images: Option<&'a UnavailableImages>,
    source_layer: TileLayer<'a>,
    layers: Vec<&'a DynamicEvaluatedLayer>,
    raw_cx: *mut DynamicBuildCx<'a>,
    current: UnsafeCell<Option<LoadedFeature<'a>>>,
    draw_resources: UnsafeCell<DynamicBucket>,
}

impl<'a> HostBuildCx<'a> {
    pub(crate) fn new(cx: &mut DynamicBuildCx<'a>) -> Result<Self, StyleError> {
        let tile = cx.tile();
        let canonical = *cx.canonical();
        let world = cx.world();
        let zoom = cx.zoom();
        let params = cx.parameters();
        let mode = cx.mode();
        let pixel_ratio = cx.pixel_ratio();
        let first_load = cx.first_load();
        let selected_features = cx.selected_features();
        let available_images = cx.available_images();
        let unavailable_images = cx.unavailable_images();
        let source_layer = cx.source_layer()?;
        let cx_layers = cx.layers();
        let mut layers = Vec::with_capacity(cx_layers.len());
        for layer in cx_layers {
            layers.push(layer.as_ref());
        }
        let raw_cx = core::ptr::from_mut(cx);
        Ok(Self {
            tile,
            canonical,
            world,
            zoom,
            params,
            mode,
            pixel_ratio,
            first_load,
            selected_features,
            available_images,
            unavailable_images,
            source_layer,
            layers,
            raw_cx,
            current: UnsafeCell::new(None),
            draw_resources: UnsafeCell::new(DynamicBucket::default()),
        })
    }

    pub(crate) fn take_draw_resources(&mut self) -> Vec<DrawResourceRef> {
        core::mem::take(&mut self.draw_resources.get_mut().draw_resources)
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
    out: &mut HostReply,
) -> Result<(), Error> {
    let buffer_count = inner.buffers.len() as u32;
    let image_count = inner.images.len() as u32;
    let handle = next_handle();
    GLOBAL_HANDLES.lock().insert(
        owner,
        handle,
        GlobalHandleKind::LoadedResource,
        Arc::new(HostLoadedResource { inner, resource: Arc::downgrade(resource) }),
    );
    out.set_wire(&Some(LoadedResourceMeta { handle, id, buffer_count, image_count }))
}

// ---------------------------------------------------------------------------
// Borrowed handle lookup helpers
// ---------------------------------------------------------------------------

pub(crate) fn borrow_evaluated_layer<'a>(handle: u64) -> Result<&'a DynamicEvaluatedLayer, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
    Ok(unsafe { &*borrow_ptr(handle, BorrowedKind::EvaluatedLayer)?.cast::<DynamicEvaluatedLayer>() })
}

pub(crate) fn borrow_evaluate_cx<'a>(handle: u64) -> Result<&'a HostEvaluateCx<'a>, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
    Ok(unsafe { &*borrow_ptr(handle, BorrowedKind::EvaluateCx)?.cast::<HostEvaluateCx<'a>>() })
}

pub(crate) fn borrow_frame<'a>(handle: u64) -> Result<&'a HostFrame<'a, 'a>, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
    Ok(unsafe { &*borrow_ptr(handle, BorrowedKind::Frame)?.cast::<HostFrame<'a, 'a>>() })
}

pub(crate) fn borrow_view<'a>(handle: u64) -> Result<&'a View, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
    Ok(unsafe { &*borrow_ptr(handle, BorrowedKind::View)?.cast::<View>() })
}

pub(crate) fn borrow_tile<'a>(handle: u64) -> Result<&'a HostTile<'a>, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
    Ok(unsafe { &*borrow_ptr(handle, BorrowedKind::Tile)?.cast::<HostTile<'a>>() })
}

pub(crate) fn borrow_bucket<'a>(handle: u64) -> Result<&'a DynamicBucket, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
    Ok(unsafe { &*borrow_ptr(handle, BorrowedKind::TileGeometry)?.cast::<DynamicBucket>() })
}

pub(crate) fn borrow_update_cx<'a>(handle: u64) -> Result<&'a HostUpdateCx<'a, 'a, 'a>, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
    Ok(unsafe { &*borrow_ptr(handle, BorrowedKind::UpdateCx)?.cast::<HostUpdateCx<'a, 'a, 'a>>() })
}

pub(crate) fn borrow_prepare_cx<'a>(handle: u64) -> Result<&'a HostPrepareCx<'a, 'a, 'a>, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
    Ok(unsafe { &*borrow_ptr(handle, BorrowedKind::PrepareCx)?.cast::<HostPrepareCx<'a, 'a, 'a>>() })
}

pub(crate) fn borrow_build_cx<'a>(handle: u64) -> Result<&'a HostBuildCx<'a>, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
    Ok(unsafe { &*borrow_ptr(handle, BorrowedKind::TileBuildCx)?.cast::<HostBuildCx<'a>>() })
}

pub(crate) fn borrow_bucket_builder<'a>(handle: u64) -> Result<&'a mut DynamicBucket, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
    Ok(unsafe { &mut *borrow_ptr(handle, BorrowedKind::TileGeometryBuilder)?.cast::<DynamicBucket>() })
}

pub(crate) fn borrow_resource_builder<'a>(handle: u64) -> Result<&'a mut ResourceDecodeBuilder, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
    Ok(unsafe { &mut *borrow_ptr(handle, BorrowedKind::ResourceBuilder)?.cast::<ResourceDecodeBuilder>() })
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

#[inline(never)]
pub(crate) fn decode_lat_lng(req: &[u8]) -> Result<LatLng, Error> {
    let ll: WireLatLng = decode_req(req)?;
    LatLng::new(ll.latitude, ll.longitude).map_err(|err| crate::error::c_fmt!(InvalidArgument, "{err}"))
}

fn from_lat_lng(ll: LatLng) -> WireLatLng {
    WireLatLng { latitude: ll.latitude(), longitude: ll.longitude() }
}

// ---------------------------------------------------------------------------
// 0x0200: EvaluatedLayer
// ---------------------------------------------------------------------------

pub(crate) fn evaluated_layer_id(layer: &DynamicEvaluatedLayer, out: &mut HostReply) -> Result<(), Error> {
    out.set_wire(&StringReply { value: layer.style.id.clone() })
}

#[inline(never)]
pub(crate) fn evaluated_layer_paint(
    layer: &DynamicEvaluatedLayer,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let EvaluatedPaintReq { slot, query } = decode_req(req)?;
    let idx = slot as usize;
    let prop = layer.paint.get(idx);

    let reply = match query {
        EvaluatedPaintQuery::IsConstant => PropertyValueReply::Bool(prop.is_some_and(DynamicEvaluated::is_constant)),
        EvaluatedPaintQuery::F32 => PropertyValueReply::F32(
            prop.and_then(DynamicEvaluated::uniform_float).ok_or_else(|| invalid_slot_type!("paint", slot, "float"))?,
        ),
        EvaluatedPaintQuery::F32ConstantOr(fallback) => {
            let prop = prop.ok_or_else(|| slot_out_of_range!("paint", slot))?;
            if prop.as_float().is_none() {
                return Err(invalid_slot_type!("paint", slot, "float"));
            }
            PropertyValueReply::F32(prop.constant_or_float(fallback))
        }
        EvaluatedPaintQuery::Bool => PropertyValueReply::Bool(
            prop.and_then(DynamicEvaluated::uniform_bool).ok_or_else(|| invalid_slot_type!("paint", slot, "bool"))?,
        ),
        EvaluatedPaintQuery::Color => PropertyValueReply::Color(from_color(
            prop.and_then(DynamicEvaluated::uniform_color).ok_or_else(|| invalid_slot_type!("paint", slot, "color"))?,
        )),
        EvaluatedPaintQuery::ColorConstantOr(fallback) => {
            let prop = prop.ok_or_else(|| slot_out_of_range!("paint", slot))?;
            if prop.as_color().is_none() {
                return Err(invalid_slot_type!("paint", slot, "color"));
            }
            PropertyValueReply::Color(from_color(prop.constant_or_color(to_color(fallback)?)))
        }
        EvaluatedPaintQuery::Vec2 => {
            let [x, y] = prop
                .and_then(DynamicEvaluated::uniform_vec2)
                .ok_or_else(|| invalid_slot_type!("paint", slot, "vec2"))?;
            PropertyValueReply::Vec2(WireVec2 { x, y })
        }
        EvaluatedPaintQuery::LatLng => PropertyValueReply::LatLng(from_lat_lng(
            prop.and_then(DynamicEvaluated::uniform_lat_lng)
                .ok_or_else(|| invalid_slot_type!("paint", slot, "lat_lng"))?,
        )),
        EvaluatedPaintQuery::RotationDegrees => {
            let v = prop
                .and_then(DynamicEvaluated::uniform_rotation)
                .ok_or_else(|| invalid_slot_type!("paint", slot, "rotation"))?;
            PropertyValueReply::F32(v.angle() as f32)
        }
        EvaluatedPaintQuery::String => PropertyValueReply::String(
            prop.and_then(DynamicEvaluated::uniform_str)
                .ok_or_else(|| invalid_slot_type!("paint", slot, "string/enum"))?
                .to_owned(),
        ),
        EvaluatedPaintQuery::Enum => {
            let desc =
                layer.style.dynamic_type().paint_property(idx).ok_or_else(|| slot_out_of_range!("paint", slot))?;
            let DynamicDefault::Enum { variants, default } = &desc.default else {
                return Err(invalid_slot_type!("paint", slot, "enum"));
            };
            let index = prop
                .and_then(|v| v.enum_index(variants, *default))
                .ok_or_else(|| invalid_slot_type!("paint", slot, "enum"))?;
            PropertyValueReply::Enum(index)
        }
    };
    out.set_wire(&reply)
}

// ---------------------------------------------------------------------------
// 0x0300: View & Frame
// ---------------------------------------------------------------------------

pub(crate) fn view_info(v: &View, out: &mut HostReply) -> Result<(), Error> {
    let size = v.size();
    let info = WireViewInfo {
        width: size.width,
        height: size.height,
        zoom: v.zoom(),
        integer_zoom: v.integer_zoom(),
        angle_rad: v.angle(),
        pitch_rad: v.pitch(),
        camera_to_center_distance: v.camera_to_center_distance(),
        is_globe: v.is_globe(),
        world_wraps: v.world().wraps(),
        center: from_lat_lng(v.center(WrapMode::Unwrapped)),
        roll_rad: v.roll(),
        fov_rad: v.fov(),
    };
    out.set_wire(&info)
}

pub(crate) fn view_eye_world(v: &View, out: &mut HostReply) -> Result<(), Error> {
    out.set_wire(&v.eye_position().to_array())
}

pub(crate) fn view_world_from_lat_lng(v: &View, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let p = v.world().world_from_lat_lng(&decode_lat_lng(req)?);
    out.set_wire(&(p.x, p.y))
}

pub(crate) fn view_lat_lng_near_center(v: &View, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let near = v.lat_lng_near_center(&decode_lat_lng(req)?);
    out.set_wire(&from_lat_lng(near))
}

pub(crate) fn view_ground_meters_per_world_unit(v: &View, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    out.set_f64_wire(v.ground_meters_per_world_unit_at(&decode_lat_lng(req)?))
}

pub(crate) fn view_world_copies(v: &View, out: &mut HostReply) -> Result<(), Error> {
    let parameters = TileCoverParameters {
        view: v.clone(),
        tile_lod_min_radius: 3.0,
        tile_lod_scale: 1.0,
        tile_lod_pitch_threshold: core::f64::consts::FRAC_PI_3,
        tile_lod_mode: TileLodMode::Default,
        requested_zoom: None,
        round_zoom: false,
        max_content_elevation: 0.0,
        content_overflows: false,
    };
    let cover = tile_cover(&parameters, 0, Range::new(0, 0), None);
    let mut wraps = Vec::with_capacity(cover.len());
    for t in &cover {
        wraps.push(t.wrap);
    }
    out.set_wire(&wraps)
}

pub(crate) fn view_project_tile_point(v: &View, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let ProjectTilePointReq { tile_id, x, y, elevation_m } = decode_req(req)?;
    let tile = unwrapped_tile_id(tile_id)?;
    let projected = TileProjector::new(v, &tile).project_as_drawn(&Point::new(x, y), elevation_m);
    out.set_wire(&WireProjectedPoint {
        clip_x: projected.point.x,
        clip_y: projected.point.y,
        signed_distance_from_camera: projected.signed_distance_from_camera,
        occluded: projected.occluded,
    })
}

pub(crate) fn view_map_aligned_scale_at(v: &View, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let TilePointF64Req { tile_id, x, y } = decode_req(req)?;
    let tile = unwrapped_tile_id(tile_id)?;
    out.set_f64_wire(TileProjector::new(v, &tile).map_aligned_scale_at(&Point::new(x, y)))
}

pub(crate) fn view_globe_extrude_scale(v: &View, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let tile = unwrapped_tile_id(decode_tile_id_req(req)?)?;
    out.set_f32_wire(globe_extrude_scale(v, &tile))
}

pub(crate) fn view_tile_unit_translation(v: &View, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let TileUnitTranslationReq { tile_id, translate, anchor } = decode_req(req)?;
    let tile = unwrapped_tile_id(tile_id)?;
    let anchor = to_translate_anchor_wire(anchor);
    let [tx, ty] = RenderTile::tile_unit_translation(&tile, [translate.x, translate.y], anchor, v);
    out.set_wire(&WireVec2 { x: tx, y: ty })
}

pub(crate) fn frame_info(frame: &HostFrame<'_, '_>, out: &mut HostReply) -> Result<(), Error> {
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
    let anchor = match *light.anchor.uniform() {
        LightAnchorType::Map => WireLightAnchor::Map,
        LightAnchorType::Viewport => WireLightAnchor::Viewport,
    };
    let light_info = WireLightInfo {
        anchor,
        position: light.position.uniform().cartesian(),
        color: from_color(*light.color.uniform()),
        intensity: *light.intensity.uniform(),
    };
    let view_handle = push_borrowed(BorrowedEntry::const_ptr(BorrowedKind::View, core::ptr::from_ref(f.view)))?;
    out.set_wire(&FrameMetaReply { info, view_handle, light: light_info })
}

pub(crate) fn frame_tile_projection(frame: &HostFrame<'_, '_>, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let TileProjectionReq { tile_id, transform: t } = decode_req(req)?;
    let tile = unwrapped_tile_id(tile_id)?;
    let tile_transform = TileTransform {
        translate: t.translate,
        anchor: to_translate_anchor_wire(t.translate_anchor),
        near_clipped: t.near_clipped,
        pixel_aligned: t.pixel_aligned,
    };
    let mut proj = tile_projection(&tile, frame.inner, tile_transform);
    apply_volume_depth(&mut proj, frame.inner, t.volume_depth, t.depth_setback);
    out.set_wire(&projection_ubo_to_wire(proj.ubo()))
}

pub(crate) fn frame_camera_relative_projection(
    frame: &HostFrame<'_, '_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let CameraRelativeProjectionReq { origin_world, volume_depth } = decode_req(req)?;
    let matrix = camera_relative_projection(frame.inner, origin_world, volume_depth);
    out.set_wire(&matrix)
}

pub(crate) fn frame_ground_height(frame: &HostFrame<'_, '_>, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let GroundHeightF32Req { tile_id, x, y } = decode_req(req)?;
    let height = match frame.inner.ground.as_deref() {
        Some(ground) => {
            let tile = unwrapped_tile_id(tile_id)?;
            ground.tile(tile).height(Vec2::new(x, y))
        }
        None => 0.0,
    };
    out.set_f32_wire(height)
}

pub(crate) fn frame_ground_depth_texture(
    owner: HandleOwner,
    frame: &HostFrame<'_, '_>,
    out: &mut HostReply,
) -> Result<(), Error> {
    let Some(tex) = frame.inner.ground.as_deref().and_then(|g| g.depth()).cloned() else {
        out.set_none_wire();
        return Ok(());
    };
    insert_texture_reply(owner, tex, true, out)
}

pub(crate) fn frame_collision_shapes(frame: &HostFrame<'_, '_>, out: &mut HostReply) -> Result<(), Error> {
    let mut shapes = Vec::with_capacity(frame.inner.collision_shapes.len());
    for tested in frame.inner.collision_shapes {
        let kind = match tested.shape {
            Shape::Box(aabb) => WireCollisionShapeKind::Box {
                min: WireVec2 { x: aabb.min.x, y: aabb.min.y },
                max: WireVec2 { x: aabb.max.x, y: aabb.max.y },
            },
            Shape::Circle { center, radius } => {
                WireCollisionShapeKind::Circle { center: WireVec2 { x: center.x, y: center.y }, radius }
            }
        };
        shapes.push(WireCollisionShape { kind, placed: tested.placed });
    }
    out.set_wire(&shapes)
}

// ---------------------------------------------------------------------------
// 0x0400: Tile & TileGeometry
// ---------------------------------------------------------------------------

pub(crate) fn tile_info(tile: &HostTile<'_>, out: &mut HostReply) -> Result<(), Error> {
    let mut data_passes = 0u32;
    if tile.inner.has_data_for_pass(Pass::Opaque) {
        data_passes |= pod::RENDER_PASS_OPAQUE;
    }
    if tile.inner.has_data_for_pass(Pass::Translucent) {
        data_passes |= pod::RENDER_PASS_TRANSLUCENT;
    }
    let (geometry_handle, placement_version) = match tile.inner.data() {
        DynamicTileData::Geometry { bucket, .. } => {
            let h = push_borrowed(BorrowedEntry::const_ptr(BorrowedKind::TileGeometry, core::ptr::from_ref(bucket)))?;
            (h, bucket.placement_version)
        }
        _ => (0, 0),
    };
    out.set_wire(&TileInfoReply {
        id: from_overscaled_tile_id(tile.inner.id()),
        draw_id: from_overscaled_tile_id(tile.inner.draw_id()),
        render_passes: passes_to_flags(tile.inner.render_passes()),
        data_passes,
        geometry_handle,
        placement_version,
    })
}

pub(crate) fn tile_geometry_vertices(
    owner: HandleOwner,
    tile: &HostTile<'_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let stream_index = decode_u32_req(req)?;
    let DynamicTileData::Geometry { bucket, geometry, .. } = tile.inner.data() else {
        out.set_none_wire();
        return Ok(());
    };
    let Some(stream) = bucket.vertices.get(stream_index as usize) else {
        out.set_none_wire();
        return Ok(());
    };
    let Some(buf) = bucket_vertices(geometry, &stream.bytes) else {
        out.set_none_wire();
        return Ok(());
    };
    insert_render_some_reply(owner, RenderHandleKind::VertexBuffer, buf, out)
}

pub(crate) fn tile_geometry_indexes(
    owner: HandleOwner,
    tile: &HostTile<'_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let stream_index = decode_u32_req(req)?;
    let DynamicTileData::Geometry { bucket, geometry, .. } = tile.inner.data() else {
        out.set_none_wire();
        return Ok(());
    };
    let Some(indexes) = bucket.indexes.get(stream_index as usize) else {
        out.set_none_wire();
        return Ok(());
    };
    let Some(buf) = bucket_indexes(geometry, indexes) else {
        out.set_none_wire();
        return Ok(());
    };
    insert_render_some_reply(owner, RenderHandleKind::IndexBuffer, buf, out)
}

pub(crate) fn tile_paint_attributes(
    owner: HandleOwner,
    tile: &HostTile<'_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let TilePaintAttributesReq { resources_handle, evaluated_handle } = decode_req(req)?;
    let res = crate::plugin_host::resources::borrow_resources(resources_handle)?;
    let evaluated = borrow_evaluated_layer(evaluated_handle)?;
    let DynamicTileData::Geometry { bucket, geometry, .. } = tile.inner.data() else {
        out.set_none_wire();
        return Ok(());
    };
    let Some(binders) = bucket.binders.get(&evaluated.style.id) else {
        out.set_none_wire();
        return Ok(());
    };
    let vertices =
        paint_vertices(res, geometry, &binders.interleaved_vertex_buffer, binders.depends_on_feature_state());
    let paint = binders.paint(evaluated.style.dynamic_type(), &evaluated.paint, vertices.as_ref());
    insert_render_some_reply(owner, RenderHandleKind::PaintAttributes, paint, out)
}

pub(crate) fn tile_raster_info(tile: &HostTile<'_>, out: &mut HostReply) -> Result<(), Error> {
    let DynamicTileData::Raster(raster) = tile.inner.data() else {
        out.set_none_wire();
        return Ok(());
    };
    // A plugin layer's source decodes its tiles to texels.
    let img = raster.pixels().ok_or_else(|| crate::error::c_err!(NotFound, "tile's texels are not in memory"))?;
    let image_id = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        raster.id().hash(&mut h);
        h.finish()
    };
    let meta = RasterTileMeta { image_id, width: img.size.width, height: img.size.height };
    out.set_wire_with_payload(&Some(meta), img.data.clone())
}

pub(crate) fn tile_resource(
    owner: HandleOwner,
    tile: &HostTile<'_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let index = decode_u32_req(req)?;
    let DynamicTileData::Geometry { bucket, .. } = tile.inner.data() else {
        out.set_none_wire();
        return Ok(());
    };
    let Some(resource) = bucket.held.get(index as usize) else {
        out.set_none_wire();
        return Ok(());
    };
    let Some((id, inner)) = resource.loaded() else {
        out.set_none_wire();
        return Ok(());
    };
    reply_loaded_resource(owner, id, inner, resource, out)
}

pub(crate) fn tile_placement_states(tile: &HostTile<'_>, out: &mut HostReply) -> Result<(), Error> {
    let mut states = Vec::new();
    if let DynamicTileData::Geometry { bucket, .. } = tile.inner.data() {
        states.reserve(bucket.placement_states.len());
        for s in &bucket.placement_states {
            states.push(WirePlacementItemState { opacity: s.opacity, placed: s.placed });
        }
    }
    out.set_wire(&states)
}

pub(crate) fn tile_geometry_info(bucket: &DynamicBucket, out: &mut HostReply) -> Result<(), Error> {
    let mut vertex_streams = Vec::with_capacity(bucket.vertices.len());
    for s in &bucket.vertices {
        vertex_streams.push(VertexStreamInfo { count: s.vertex_count as u32, stride: s.stride });
    }
    let mut index_counts = Vec::with_capacity(bucket.indexes.len());
    for i in &bucket.indexes {
        index_counts.push(GeometryVec::len(i) as u32);
    }
    let mut draw_ranges = Vec::with_capacity(bucket.ranges.len());
    for r in &bucket.ranges {
        draw_ranges.push(WireDrawRange {
            first_index: r.first_index,
            index_count: r.index_count,
            base_vertex: r.base_vertex,
            first_instance: r.first_instance,
            instance_count: r.instance_count,
        });
    }
    let reply =
        TileGeometryInfoReply { vertex_streams, index_counts, draw_ranges, max_elevation: bucket.max_elevation };
    out.set_wire_with_payload(&reply, bucket.metadata.clone())
}

pub(crate) fn tile_geometry_binder_interpolation_factor(
    bucket: &DynamicBucket,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let (layer_id, paint_slot, zoom) = decode_binder_interp_req_borrowed(req).map_err(abi_error)?;
    let factor = u16::try_from(paint_slot)
        .ok()
        .and_then(|slot| bucket.binders.get(layer_id).map(|b| b.interpolation_factor(slot, zoom)))
        .unwrap_or(0.0);
    out.set_f32_wire(factor)
}

pub(crate) fn tile_geometry_binder_statistics_max_f32(
    bucket: &DynamicBucket,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let BinderStatsReq { layer_id, paint_slot } = decode_req(req)?;
    let slot =
        u16::try_from(paint_slot).map_err(|_| crate::error::c_err!(InvalidArgument, "paint_slot out of range"))?;
    let max = bucket.binders.get(&layer_id).and_then(|b| b.statistics_max_f32(slot));
    out.set_wire(&max)
}

// ---------------------------------------------------------------------------
// 0x0500: UpdateCx, PrepareCx & PaintResources
// ---------------------------------------------------------------------------

pub(crate) fn update_cx_info(cx: &HostUpdateCx<'_, '_, '_>, out: &mut HostReply) -> Result<(), Error> {
    let mut tile_handles = Vec::with_capacity(cx.tiles.len());
    for tile in &cx.tiles {
        tile_handles.push(push_borrowed(BorrowedEntry::const_ptr(BorrowedKind::Tile, core::ptr::from_ref(tile)))?);
    }
    out.set_wire(&UpdateCxInfoReply { source_max_zoom: cx.source_max_zoom, tile_handles })
}

pub(crate) fn update_cx_pick_tiles(cx: &HostUpdateCx<'_, '_, '_>, req: &[u8]) -> Result<(), Error> {
    let raw_tiles: Vec<WireTileId> = decode_req(req)?;
    let mut parsed = Vec::with_capacity(raw_tiles.len());
    for raw in &raw_tiles {
        parsed.push(overscaled_tile_id(*raw)?);
    }
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `update` call.
    unsafe { (*cx.raw_cx).pick_tiles(parsed) };
    Ok(())
}

pub(crate) fn prepare_cx_info(cx: &HostPrepareCx<'_, '_, '_>, out: &mut HostReply) -> Result<(), Error> {
    let resources_handle =
        push_borrowed(BorrowedEntry::const_ptr(BorrowedKind::Resources, core::ptr::from_ref(&cx.res)))?;
    let mut tile_handles = Vec::with_capacity(cx.tiles.len());
    for tile in &cx.tiles {
        tile_handles.push(push_borrowed(BorrowedEntry::const_ptr(BorrowedKind::Tile, core::ptr::from_ref(tile)))?);
    }
    let mut picked_tiles = Vec::with_capacity(cx.picked.len());
    for &tile_id in cx.picked {
        picked_tiles.push(from_overscaled_tile_id(tile_id));
    }
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `prepare` call.
    let size = unsafe { (*cx.raw_cx).destination_size() };
    let style_image_version = cx.images.images_version();
    out.set_wire(&PrepareCxInfoReply {
        resources_handle,
        tile_handles,
        picked_tiles,
        destination_size: (size.width, size.height),
        style_image_version,
    })
}

pub(crate) fn prepare_cx_tile_resources(
    cx: &HostPrepareCx<'_, '_, '_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let id = overscaled_tile_id(decode_tile_id_req(req)?)?;
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `prepare` call.
    let tile_res = unsafe { (*cx.raw_cx).tile_state(&id) }
        .and_then(|any| any.downcast_ref::<PluginTileState>())
        .map_or(0, |state| state.handle);
    out.set_u64_pod(tile_res);
    Ok(())
}

pub(crate) fn prepare_cx_take_tile_changes(
    cx: &HostPrepareCx<'_, '_, '_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let id = overscaled_tile_id(decode_tile_id_req(req)?)?;
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `prepare` call.
    let changes = unsafe { (*cx.raw_cx).take_tile_changes(&id) };
    let flags = u32::from(changes.paint)
        | (u32::from(changes.opacity) << 1)
        | (u32::from(changes.dynamic) << 2)
        | (u32::from(changes.sort) << 3);
    out.set_u32_wire(flags)
}

pub(crate) fn prepare_cx_style_image(
    cx: &HostPrepareCx<'_, '_, '_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let StyleImageReq { name, include_pixels } = decode_req(req)?;
    let Some(img) = cx.images.image(&name) else {
        out.set_none_wire();
        return Ok(());
    };
    let info = WireStyleImageInfo {
        width: img.image.size.width,
        height: img.image.size.height,
        pixel_ratio: img.pixel_ratio,
        sdf: img.sdf,
    };
    let pixels = if include_pixels { img.image.data.clone() } else { Vec::new() };
    out.set_wire_with_payload(&Some(info), pixels)
}

pub(crate) fn prepare_cx_read_shared_target(
    owner: HandleOwner,
    cx: &HostPrepareCx<'_, '_, '_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let name = decode_name_req(req)?;
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `prepare` call.
    let Some(tex) = (unsafe { (*cx.raw_cx).read_target(&name) }) else {
        out.set_none_wire();
        return Ok(());
    };
    insert_texture_reply(owner, tex, true, out)
}

pub(crate) fn prepare_cx_shared_target_info(
    cx: &HostPrepareCx<'_, '_, '_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let name = decode_name_req(req)?;
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `prepare` call.
    let info =
        unsafe { (*cx.raw_cx).target_info(&name) }.map(|(size, kind)| mln_plugin_abi::wire::WireSharedTargetInfo {
            width: size.width,
            height: size.height,
            channel_type: from_channel_type(kind),
        });
    out.set_wire(&info)
}

pub(crate) fn prepare_cx_request_repaint(cx: &HostPrepareCx<'_, '_, '_>, req: &[u8]) -> Result<(), Error> {
    let delay_ns: Option<u64> = decode_req(req)?;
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
    Ok(())
}

pub(crate) fn paint_resource(owner: HandleOwner, handle: u64, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let paint_slot = decode_u32_req(req)?;
    let paint_resources: &PaintResources = match lookup_borrowed(handle) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(entry) if entry.kind == BorrowedKind::TileCx => unsafe {
            (*entry.ptr.cast::<HostTileCx<'_, '_, '_>>()).paint_resources
        },
        // SAFETY: borrowed handle is valid for the enclosing synchronous callback.
        Some(entry) if entry.kind == BorrowedKind::PrepareCx => unsafe {
            (*entry.ptr.cast::<HostPrepareCx<'_, '_, '_>>()).paint_resources
        },
        _ => return Err(invalid_handle!("tile_cx/prepare_cx", handle)),
    };
    let Some(resource) = paint_resources.get(paint_slot) else {
        out.set_none_wire();
        return Ok(());
    };
    let Some((id, inner)) = resource.loaded() else {
        out.set_none_wire();
        return Ok(());
    };
    reply_loaded_resource(owner, id, inner, resource, out)
}

// ---------------------------------------------------------------------------
// 0x0600: TileBuildCx & TileGeometryBuilder
// ---------------------------------------------------------------------------

#[inline(never)]
fn resolve_build_feature<'a>(cx: &'a HostBuildCx<'a>) -> Result<&'a LoadedFeature<'a>, Error> {
    // SAFETY: no mutable borrow of `cx.current` is active during this call.
    unsafe { &*cx.current.get() }
        .as_ref()
        .ok_or_else(|| crate::error::c_err!(InvalidState, "no feature loaded; call TileBuildCxLoadFeature first"))
}

#[inline(never)]
fn resolve_layout_slot<'a>(
    cx: &'a HostBuildCx<'a>,
    layer_index: usize,
    layout_slot: u32,
) -> Result<(&'a DynamicPropertyValue, &'a DynamicPropertyDesc), Error> {
    let layer = cx
        .layers
        .get(layer_index)
        .ok_or_else(|| crate::error::c_fmt!(NotFound, "layer_index {layer_index} out of range"))?;
    let slot = layout_slot as usize;
    let style = &layer.style;
    let prop = style.layout.get(slot).ok_or_else(|| slot_out_of_range!("layout", layout_slot))?;
    let desc = style.dynamic_type().layout_property(slot).ok_or_else(|| slot_out_of_range!("layout", layout_slot))?;
    Ok((prop, desc))
}

#[inline(never)]
fn build_eval_context<'a>(cx: &'a HostBuildCx<'a>, for_current_feature: bool) -> Result<EvaluationContext<'a>, Error> {
    let feature: Option<&dyn GeometryTileFeature> =
        if for_current_feature { Some(&resolve_build_feature(cx)?.feature) } else { None };
    Ok(EvaluationContext::with_zoom_feature(cx.zoom, feature)
        .with_global_state(cx.params.global_state.as_deref())
        .with_canonical_tile_id(Some(&cx.canonical))
        .with_world(Some(cx.world))
        .with_available_images(cx.available_images)
        .with_unavailable_images(cx.unavailable_images))
}

#[inline(never)]
fn build_layout_eval_ctx<'a>(
    cx: &'a HostBuildCx<'a>,
    prop: &DynamicPropertyValue,
    for_current_feature: bool,
) -> Result<EvaluationContext<'a>, Error> {
    let deps = prop.dependencies();
    let per_feature = deps.intersects(Dependency::FEATURE | Dependency::IMAGE | Dependency::ELEVATION)
        || (deps.intersects(Dependency::TILE) && cx.params.canonical.is_none());
    if per_feature {
        build_eval_context(cx, for_current_feature)
    } else {
        Ok(EvaluationContext::new(cx.params.zoom())
            .with_global_state(cx.params.global_state.as_deref())
            .with_camera(cx.params.camera)
            .with_canonical_tile_id(cx.params.canonical.as_ref()))
    }
}

#[inline(never)]
fn eval_layout_string<'a>(
    cx: &'a HostBuildCx<'a>,
    prop: &DynamicPropertyValue,
    def: &DynamicDefault,
    layout_slot: u32,
    for_current_feature: bool,
) -> Result<String, Error> {
    match (prop, def) {
        (DynamicPropertyValue::String(pv), DynamicDefault::String(d)) => {
            let eval_cx = build_layout_eval_ctx(cx, prop, for_current_feature)?;
            Ok(eval_pv(pv, &eval_cx, (*d).to_owned()))
        }
        _ => Err(mismatched_layout_slot(layout_slot)),
    }
}

pub(crate) fn tile_build_cx_info(cx: &HostBuildCx<'_>, out: &mut HostReply) -> Result<(), Error> {
    let mut layer_handles = Vec::with_capacity(cx.layers.len());
    for &layer in &cx.layers {
        layer_handles
            .push(push_borrowed(BorrowedEntry::const_ptr(BorrowedKind::EvaluatedLayer, core::ptr::from_ref(layer)))?);
    }
    out.set_wire(&TileBuildCxInfoReply {
        tile_id: from_overscaled_tile_id(cx.tile),
        zoom: cx.zoom,
        mode: from_map_mode(cx.mode),
        pixel_ratio: cx.pixel_ratio,
        first_load: cx.first_load,
        feature_count: cx.selected_features.len() as u32,
        layer_handles,
    })
}

#[inline(never)]
pub(crate) fn tile_build_cx_eval_layout<'a>(
    cx: &'a HostBuildCx<'a>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let TileBuildEvalLayoutReq { layer_index, layout_slot, for_current_feature, kind } = decode_req(req)?;
    let (prop, desc) = resolve_layout_slot(cx, layer_index as usize, layout_slot)?;
    let eval_cx = build_layout_eval_ctx(cx, prop, for_current_feature)?;
    let reply = eval_layout_property(prop, &desc.default, layout_slot, kind, &eval_cx)?;
    out.set_wire(&reply)
}

#[inline(never)]
pub(crate) fn tile_build_cx_eval_draw_resource<'a>(
    cx: &'a HostBuildCx<'a>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let TileBuildResourceReq { layer_index, layout_slot, for_current_feature } = decode_req(req)?;
    let (prop, desc) = resolve_layout_slot(cx, layer_index as usize, layout_slot)?;
    let Some(spec) = desc.resource.filter(|s| s.usage.draws()) else {
        return Err(invalid_slot_type!("layout", layout_slot, "draw resource"));
    };
    let from_tile_data = prop.url_from_tile_data();
    let url = eval_layout_string(cx, prop, &desc.default, layout_slot, for_current_feature)?;
    if url.is_empty() {
        out.set_none_wire();
        return Ok(());
    }
    // SAFETY: `build_tile_geometry` is synchronous on one tile worker thread.
    let resources = unsafe { &mut *cx.draw_resources.get() };
    let index = u32::try_from(resources.add_draw_resource(spec.kind, &url, from_tile_data))
        .map_err(|_| crate::error::c_err!(InvalidArgument, "too many draw resources"))?;
    out.set_wire(&Some(index))
}

#[inline(never)]
pub(crate) fn tile_build_cx_eval_layout_resource<'a>(
    cx: &'a HostBuildCx<'a>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let TileBuildResourceReq { layer_index, layout_slot, for_current_feature } = decode_req(req)?;
    let (prop, desc) = resolve_layout_slot(cx, layer_index as usize, layout_slot)?;
    let Some(spec) = desc.resource.filter(|s| s.usage.lays_out()) else {
        return Err(invalid_slot_type!("layout", layout_slot, "layout resource"));
    };
    if !for_current_feature
        && matches!(prop, DynamicPropertyValue::String(PropertyValue::Expression(expr)) if !expr.is_feature_constant())
    {
        return Err(crate::error::c_err!(
            InvalidState,
            "feature-dependent layout resource requires for_current_feature = true"
        ));
    }
    let from_tile_data = prop.url_from_tile_data();
    let url = eval_layout_string(cx, prop, &desc.default, layout_slot, for_current_feature)?;
    if url.is_empty() {
        out.set_none_wire();
        return Ok(());
    }
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous callback.
    let Some(resource) = (unsafe { (*cx.raw_cx).layer_resource(spec.kind, &url, from_tile_data) }) else {
        out.set_none_wire();
        return Ok(());
    };
    out.set_wire_with_payload(&Some(resource.id), resource.bytes.clone())
}

#[inline(never)]
pub(crate) fn tile_build_cx_load_feature<'a>(
    cx: &'a HostBuildCx<'a>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let selected_index = decode_u32_req(req)?;
    let &feature_index = cx
        .selected_features
        .get(selected_index as usize)
        .ok_or_else(|| crate::error::c_err!(NotFound, "selected_index out of range"))?;
    let feature = cx
        .source_layer
        .feature(feature_index)
        .map_err(|e| crate::error::c_fmt!(Failed, "failed to decode feature {feature_index}: {e}"))?;
    let feature_type = match feature.feature_type() {
        FeatureType::Unknown => WireFeatureType::Unknown,
        FeatureType::Point => WireFeatureType::Point,
        FeatureType::LineString => WireFeatureType::LineString,
        FeatureType::Polygon => WireFeatureType::Polygon,
    };
    let id = wire_feature_id(feature.id());
    let geometry = feature
        .geometry()
        .map_err(|e| crate::error::c_fmt!(Failed, "failed to decode feature {feature_index} geometry: {e}"))?
        .into_owned();
    let ring_count = geometry.len() as u32;
    // SAFETY: `build_tile_geometry` is synchronous on one tile worker thread.
    unsafe { *cx.current.get() = Some(LoadedFeature { feature_index, feature, geometry }) };
    out.set_wire(&WireLoadedFeatureInfo { feature_index: feature_index as u32, feature_type, ring_count, id })
}

pub(crate) fn tile_build_cx_feature_ring<'a>(
    cx: &'a HostBuildCx<'a>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let ring_index = decode_u32_req(req)?;
    let loaded = resolve_build_feature(cx)?;
    let Some(ring) = loaded.geometry.get(ring_index as usize) else {
        out.set_bool_wire(false);
        return Ok(());
    };
    let mut payload = ScratchBuf::take();
    append_coords_i16(ring, payload.vec_mut());
    out.set_true_with_payload(ReplyBytes::Scratch(payload));
    Ok(())
}

pub(crate) fn tile_build_cx_populate_binders<'a>(cx: &'a HostBuildCx<'a>, req: &[u8]) -> Result<(), Error> {
    let vertex_count = decode_u32_req(req)?;
    let loaded = resolve_build_feature(cx)?;
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `build_tile_geometry` call.
    unsafe { (*cx.raw_cx).populate_binders(loaded.feature_index, &loaded.feature, vertex_count as usize) };
    Ok(())
}

pub(crate) fn tile_build_cx_index_current_feature<'a>(cx: &'a HostBuildCx<'a>) -> Result<(), Error> {
    let loaded = resolve_build_feature(cx)?;
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `build_tile_geometry` call.
    unsafe { (*cx.raw_cx).index_feature(loaded.feature_index, &loaded.geometry) };
    Ok(())
}

pub(crate) fn tile_build_cx_depend_on_image(cx: &HostBuildCx<'_>, req: &[u8]) -> Result<(), Error> {
    let name = decode_name_req(req)?;
    // SAFETY: `cx.raw_cx` lives for the enclosing synchronous `build_tile_geometry` call.
    unsafe { (*cx.raw_cx).depend_on_image(&name) };
    Ok(())
}

pub(crate) fn tile_geom_builder_add_vertices(
    bucket: &mut DynamicBucket,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let AddVerticesReq { vertex_count, stride } = decode_req(req)?;
    crate::plugin_host::resources::validate_vertex_payload(vertex_count, stride, payload.len())?;
    let idx = bucket.add_vertices(payload.to_vec(), vertex_count as usize, stride);
    out.set_u32_wire(idx as u32)
}

pub(crate) fn tile_geom_builder_add_indexes(
    bucket: &mut DynamicBucket,
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let indexes = pod::decode_u16_slice(payload).map_err(abi_error)?;
    let idx = bucket.add_indexes(indexes);
    out.set_u32_wire(idx as u32)
}

pub(crate) fn tile_geom_builder_add_draw_range(bucket: &mut DynamicBucket, req: &[u8]) -> Result<(), Error> {
    let range: WireDrawRange = decode_req(req)?;
    bucket.ranges.push(DrawRange {
        first_index: range.first_index,
        index_count: range.index_count,
        base_vertex: range.base_vertex,
        first_instance: range.first_instance,
        instance_count: range.instance_count,
    });
    Ok(())
}

pub(crate) fn tile_geom_builder_set_metadata(bucket: &mut DynamicBucket, payload: &[u8]) {
    bucket.metadata = payload.to_vec();
}

pub(crate) fn tile_geom_builder_set_max_elevation(bucket: &mut DynamicBucket, req: &[u8]) -> Result<(), Error> {
    let max_elevation = pod::decode_f32(req).map_err(abi_error)?;
    bucket.max_elevation = max_elevation;
    Ok(())
}

pub(crate) fn tile_geom_builder_add_collision_item(
    bucket: &mut DynamicBucket,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let raw: WireCollisionItem = decode_req(req)?;
    let idx = bucket.collision_items.len();
    bucket.collision_items.push(DynamicCollisionItem {
        anchor: raw.anchor,
        elevation: raw.elevation,
        base_box_px: raw.base_box_px,
        sort_key: raw.sort_key,
        cross_tile_key: raw.cross_tile_key,
        feature_index: raw.feature_index,
    });
    out.set_u32_wire(idx as u32)
}

// ---------------------------------------------------------------------------
// 0x0900: Decoded resources (ResourceBuilder, LoadedResource, WeakResource)
// ---------------------------------------------------------------------------

pub(crate) fn resource_builder_set_layout(builder: &mut ResourceDecodeBuilder, payload: &[u8]) {
    builder.set_layout(payload);
}

pub(crate) fn resource_builder_add_buffer(
    builder: &mut ResourceDecodeBuilder,
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let idx = builder.add_buffer(payload);
    out.set_u32_wire(idx as u32)
}

pub(crate) fn resource_builder_add_encoded_image(
    builder: &mut ResourceDecodeBuilder,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let alpha: WireImageAlpha = decode_req(req)?;
    let premultiplied = matches!(alpha, WireImageAlpha::Premultiplied);
    let idx = builder.add_encoded_image(payload, premultiplied);
    out.set_u32_wire(idx as u32)
}

#[inline(never)]
fn resolve_loaded_resource(owner: HandleOwner, handle: u64) -> Result<Arc<HostLoadedResource>, Error> {
    GLOBAL_HANDLES
        .lock()
        .get::<Arc<HostLoadedResource>>(owner, handle, GlobalHandleKind::LoadedResource)
        .cloned()
        .ok_or_else(|| unknown_handle!("loaded_resource", handle))
}

pub(crate) fn loaded_resource_buffer(
    owner: HandleOwner,
    handle: u64,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let index = decode_u32_req(req)?;
    let res = resolve_loaded_resource(owner, handle)?;
    let Some(buf) = res.inner.buffers.get(index as usize) else {
        out.set_bool_wire(false);
        return Ok(());
    };
    out.set_true_with_payload(ReplyBytes::Owned(buf.bytes.clone()));
    Ok(())
}

pub(crate) fn loaded_resource_image(
    owner: HandleOwner,
    handle: u64,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let index = decode_u32_req(req)?;
    let res = resolve_loaded_resource(owner, handle)?;
    let Some(img) = res.inner.images.get(index as usize) else {
        out.set_none_wire();
        return Ok(());
    };
    let meta = DecodedImageMeta {
        width: img.width,
        height: img.height,
        alpha: if img.premultiplied { WireImageAlpha::Premultiplied } else { WireImageAlpha::Straight },
    };
    out.set_wire_with_payload(&Some(meta), img.pixels.clone())
}

pub(crate) fn loaded_resource_downgrade(owner: HandleOwner, handle: u64, out: &mut HostReply) -> Result<(), Error> {
    let res = resolve_loaded_resource(owner, handle)?;
    insert_global_reply(owner, GlobalHandleKind::WeakResource, Weak::clone(&res.resource), out);
    Ok(())
}

pub(crate) fn weak_resource_is_alive(owner: HandleOwner, handle: u64, out: &mut HostReply) {
    let alive = GLOBAL_HANDLES
        .lock()
        .get::<Weak<LayerResource>>(owner, handle, GlobalHandleKind::WeakResource)
        .is_some_and(|weak| weak.strong_count() > 0);
    out.set_bool_wire(alive);
}
