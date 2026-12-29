//! Rendered-feature query host calls (`HitCx` and `FrameQueryCx`, `0x0A00`).

use mln_engine::layer::dynamic::DynamicFrameQuery;
use mln_engine::plugin::host::{EngineFrameQueryCxRo, EngineFrameQueryCxRw, EngineHitCx};
use mln_engine::tile::feature::Feature;
use mln_plugin::backend::{FrameQueryCxMutBackend as _, FrameQueryCxReadBackend as _, HitCxBackend as _};
use mln_plugin::{PointI16, Vec2 as PluginVec2};
use mln_rpc::plugin::pod;
use mln_rpc::plugin::wire::{
    BoolReply, FrameQuerySnapshot, GroundHeightF32Req, GroundVisibilityReq, HitEvalPropertyReq, HitPitchScaledSizeReq,
    HitPlaneGeometryReq, HitPoint3Req, HitSnapshot, HitTranslatedGeometryReq, HitValueKind, PropertyValueReply,
    WireLatLng, WirePointI16, WirePropertyScope,
};

use crate::host::error::Error;
use crate::host::plugin_host::dispatch::ExclusiveHandle;
use crate::host::plugin_host::{
    BorrowedEntry, CallScope, HostReply, lookup_borrowed, plugin_alignment_from_wire, plugin_error,
};

// Wrapper types

pub(crate) struct HostFrameQueryCx<'a> {
    read: EngineFrameQueryCxRo<'a>,
    write: EngineFrameQueryCxRw<'a>,
}

impl<'a> HostFrameQueryCx<'a> {
    pub(crate) fn new(query: &'a DynamicFrameQuery<'a>, hits: &'a mut Vec<Feature>) -> Self {
        Self { read: EngineFrameQueryCxRo::new(query), write: EngineFrameQueryCxRw::new(hits) }
    }
}

fn borrow_hit_cx<'a>(handle: u64) -> Result<&'a EngineHitCx<'a>, Error> {
    match lookup_borrowed(handle) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous `LayerHit` call.
        Some(BorrowedEntry::HitCx(ptr)) => Ok(unsafe { &*ptr.cast::<EngineHitCx<'a>>() }),
        _ => Err(Error::invalid_argument(format!("invalid hit_cx handle {handle}"))),
    }
}

fn borrow_frame_query_cx<'a>(handle: &'a mut ExclusiveHandle) -> Result<&'a mut HostFrameQueryCx<'a>, Error> {
    match lookup_borrowed(handle.id()) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous `LayerHitFrame` call.
        Some(BorrowedEntry::FrameQueryCx(ptr)) => Ok(unsafe { &mut *ptr.cast::<HostFrameQueryCx<'a>>() }),
        _ => Err(Error::invalid_argument(format!("invalid frame_query_cx handle {}", handle.id()))),
    }
}

fn encode_point_i16_slice(points: &[PointI16]) -> Vec<u8> {
    let pairs: Vec<[i16; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
    pod::encode_i16_pairs(&pairs)
}

// HitCx host calls

pub(super) fn hit_snapshot(scope: &CallScope, cx: &EngineHitCx<'_>) -> HitSnapshot {
    let info = cx.info();
    HitSnapshot {
        handle: scope.register(BorrowedEntry::HitCx(core::ptr::from_ref(cx).cast())),
        evaluated_handle: scope.register(BorrowedEntry::EvaluatedLayer(core::ptr::from_ref(cx.evaluated_layer()))),
        view_handle: scope.register(BorrowedEntry::View(core::ptr::from_ref(cx.raw_view()))),
        tile_id: info.tile_id,
        pixels_to_tile_units: info.pixels_to_tile_units,
        has_ground: info.has_ground,
        query_geometry: info.query_geometry.into_owned(),
        screen_geometry: info.screen_geometry.into_owned(),
        feature_rings: (0..info.feature_ring_count)
            .filter_map(|i| cx.feature_ring(i).map(std::borrow::Cow::into_owned))
            .collect(),
    }
}

pub(crate) fn hit_cx_eval_property(
    handle: u64,
    HitEvalPropertyReq { scope, slot, kind }: HitEvalPropertyReq,
) -> Result<HostReply<PropertyValueReply>, Error> {
    let cx = borrow_hit_cx(handle)?;
    let reply = match (scope, kind) {
        (WirePropertyScope::Paint, HitValueKind::F32) => {
            PropertyValueReply::F32(cx.eval_paint_f32(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Paint, HitValueKind::Bool) => {
            PropertyValueReply::Bool(cx.eval_paint_bool(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Paint, HitValueKind::Color) => {
            PropertyValueReply::Color(cx.eval_paint_color(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Paint, HitValueKind::Vec2) => {
            PropertyValueReply::Vec2(cx.eval_paint_vec2(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Paint, HitValueKind::RotationDegrees) => {
            PropertyValueReply::F32(cx.eval_paint_rotation_degrees(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Paint, HitValueKind::Enum) => {
            PropertyValueReply::Enum(cx.eval_paint_enum(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Paint, HitValueKind::String) => {
            PropertyValueReply::String(cx.eval_paint_string(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Layout, HitValueKind::F32) => {
            PropertyValueReply::F32(cx.eval_layout_f32(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Layout, HitValueKind::Bool) => {
            PropertyValueReply::Bool(cx.eval_layout_bool(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Layout, HitValueKind::Color) => {
            PropertyValueReply::Color(cx.eval_layout_color(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Layout, HitValueKind::Vec2) => {
            PropertyValueReply::Vec2(cx.eval_layout_vec2(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Layout, HitValueKind::RotationDegrees) => {
            PropertyValueReply::F32(cx.eval_layout_rotation_degrees(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Layout, HitValueKind::Enum) => {
            PropertyValueReply::Enum(cx.eval_layout_enum(slot).map_err(plugin_error)?)
        }
        (WirePropertyScope::Layout, HitValueKind::String) => {
            PropertyValueReply::String(cx.eval_layout_string(slot).map_err(plugin_error)?)
        }
    };
    HostReply::wire(&reply)
}

pub(crate) fn hit_cx_ground_height(handle: u64, p: WirePointI16) -> Result<HostReply<f64>, Error> {
    let cx = borrow_hit_cx(handle)?;
    HostReply::wire(&cx.ground_height(p))
}

pub(crate) fn hit_cx_translated_query_geometry(
    handle: u64,
    HitTranslatedGeometryReq { translate, anchor }: HitTranslatedGeometryReq,
) -> Result<HostReply, Error> {
    let cx = borrow_hit_cx(handle)?;
    let points = cx
        .translated_query_geometry(PluginVec2::new(translate.x, translate.y), plugin_alignment_from_wire(anchor))
        .map_err(plugin_error)?;
    Ok(HostReply::payload(encode_point_i16_slice(&points)))
}

pub(crate) fn hit_cx_plane_geometry(
    handle: u64,
    HitPlaneGeometryReq { elevation_m, translate, anchor }: HitPlaneGeometryReq,
) -> Result<HostReply, Error> {
    let cx = borrow_hit_cx(handle)?;
    let points = cx
        .plane_geometry(elevation_m, PluginVec2::new(translate.x, translate.y), plugin_alignment_from_wire(anchor))
        .map_err(plugin_error)?;
    Ok(HostReply::payload(encode_point_i16_slice(&points)))
}

pub(crate) fn hit_cx_viewport_point(
    handle: u64,
    HitPoint3Req { x, y, elevation_m }: HitPoint3Req,
) -> Result<HostReply<Option<mln_rpc::plugin::wire::WireVec2>>, Error> {
    let cx = borrow_hit_cx(handle)?;
    HostReply::wire(&cx.viewport_point(x, y, elevation_m))
}

pub(crate) fn hit_cx_map_aligned_scale_at(handle: u64, (x, y): (f64, f64)) -> Result<HostReply<f64>, Error> {
    let cx = borrow_hit_cx(handle)?;
    HostReply::wire(&cx.map_aligned_scale_at(x, y))
}

pub(crate) fn hit_cx_pitch_scaled_size(
    handle: u64,
    HitPitchScaledSizeReq { size, point, elevation_m, pitch_scale, pitch_alignment }: HitPitchScaledSizeReq,
) -> Result<HostReply<f32>, Error> {
    let cx = borrow_hit_cx(handle)?;
    HostReply::wire(&cx.pitch_scaled_size(
        size,
        point,
        elevation_m,
        plugin_alignment_from_wire(pitch_scale),
        plugin_alignment_from_wire(pitch_alignment),
    ))
}

pub(crate) fn hit_cx_shows(
    handle: u64,
    HitPoint3Req { x, y, elevation_m }: HitPoint3Req,
) -> Result<HostReply<BoolReply>, Error> {
    let cx = borrow_hit_cx(handle)?;
    HostReply::wire(&BoolReply { value: cx.shows(x, y, elevation_m) })
}

// FrameQueryCx host calls

pub(super) fn frame_snapshot(
    scope: &CallScope,
    query: &DynamicFrameQuery<'_>,
    cx: &mut HostFrameQueryCx<'_>,
) -> FrameQuerySnapshot {
    FrameQuerySnapshot {
        evaluated_handle: scope
            .register(BorrowedEntry::EvaluatedLayer(core::ptr::from_ref(query.values().evaluated.as_ref()))),
        view_handle: scope.register(BorrowedEntry::View(core::ptr::from_ref(query.view()))),
        has_ground: cx.read.has_ground(),
        geometry: cx.read.geometry().into_owned(),
        handle: scope.register(BorrowedEntry::FrameQueryCx(core::ptr::from_mut(cx).cast())),
    }
}

pub(crate) fn frame_query_cx_ground_height(
    handle: &mut ExclusiveHandle,
    GroundHeightF32Req { tile_id, x, y }: GroundHeightF32Req,
) -> Result<HostReply<f32>, Error> {
    let cx = borrow_frame_query_cx(handle)?;
    HostReply::wire(&cx.read.ground_height(tile_id, x, y))
}

pub(crate) fn frame_query_cx_ground_visibility(
    handle: &mut ExclusiveHandle,
    GroundVisibilityReq { tile_id, x, y, elevation_m }: GroundVisibilityReq,
) -> Result<HostReply<f64>, Error> {
    let cx = borrow_frame_query_cx(handle)?;
    HostReply::wire(&cx.read.ground_visibility(tile_id, x, y, elevation_m))
}

pub(crate) fn frame_query_cx_push_feature_json(
    handle: &mut ExclusiveHandle,
    payload: &[u8],
) -> Result<HostReply, Error> {
    let cx = borrow_frame_query_cx(handle)?;
    let json =
        core::str::from_utf8(payload).map_err(|_| Error::invalid_argument("geojson_feature must be valid UTF-8"))?;
    cx.write.push_feature_json(json).map_err(plugin_error)?;
    Ok(HostReply::empty())
}

pub(crate) fn frame_query_cx_push_point_feature(
    handle: &mut ExclusiveHandle,
    pos: WireLatLng,
) -> Result<HostReply, Error> {
    let cx = borrow_frame_query_cx(handle)?;
    cx.write
        .push_point_feature(mln_plugin::LatLng { latitude: pos.latitude, longitude: pos.longitude })
        .map_err(plugin_error)?;
    Ok(HostReply::empty())
}
