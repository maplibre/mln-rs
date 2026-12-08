//! Rendered-feature query host calls (`HitCx` and `FrameQueryCx`, `0x0A00`).

#[cfg(not(target_family = "wasm"))]
use geojson::GeoJson;
use glam::Vec2;
use mln_engine::layer::QueryRegion;
use mln_engine::layer::dynamic::{DynamicEvaluatedLayer, DynamicFrameQuery, DynamicLayerValues};
use mln_engine::query::translate_query_geometry;
use mln_engine::tile::feature::Feature;
use mln_plugin_abi::pod;
use mln_plugin_abi::wire::{
    FrameQueryCxInfoReply, GroundHeightF32Req, GroundVisibilityReq, HitCxInfoReply, HitEvalPropertyReq,
    HitPitchScaledSizeReq, HitPlaneGeometryReq, HitPoint3Req, HitTranslatedGeometryReq, HitValueKind, LayoutValueKind,
    PropertyValueReply, WireAlignment, WirePointI16, WirePropertyScope, WireScreenPoint, WireVec2,
};
use mln_style::expression::EvaluationContext;
use mln_style::feature::{FeatureState, GeometryCollection, GeometryCoordinate, GeometryTileFeature};
use mln_style::geometry::Point;
use mln_style::layer::dynamic::{DynamicDefault, DynamicPropertyValue};
use mln_style::types::{AlignmentType, CirclePitchScaleType};

use crate::error::Error;
use crate::plugin_host::{
    BorrowedEntry, BorrowedKind, HostReply, ReplyBytes, append_coords_i16, borrow_ptr, decode_req, decode_u32_req,
    eval_layout_property, from_color, from_unwrapped_tile_id, invalid_slot_type, push_borrowed, slot_out_of_range,
    to_translate_anchor_wire, unwrapped_tile_id,
};

// ---------------------------------------------------------------------------
// Wrapper types
// ---------------------------------------------------------------------------

pub(crate) struct HostHitCx<'a> {
    evaluated: &'a DynamicEvaluatedLayer,
    region: &'a QueryRegion<'a>,
    feature: &'a dyn GeometryTileFeature,
    feature_state: &'a FeatureState,
    query_geometry: Vec<WirePointI16>,
    screen_geometry: Vec<WireScreenPoint>,
    feature_rings: Vec<Vec<[i16; 2]>>,
}

fn encode_coords_i16(coords: &[GeometryCoordinate]) -> Vec<u8> {
    let mut out = Vec::new();
    append_coords_i16(coords, &mut out);
    out
}

fn convert_screen_points(points: &[mln_engine::geo::ScreenCoordinate]) -> Vec<WireScreenPoint> {
    let mut out = Vec::with_capacity(points.len());
    for p in points {
        out.push(WireScreenPoint { x: p.x, y: p.y });
    }
    out
}

impl<'a> HostHitCx<'a> {
    pub(crate) fn new(
        values: &'a DynamicLayerValues,
        region: &'a QueryRegion<'a>,
        feature: &'a dyn GeometryTileFeature,
        geometry: &'a GeometryCollection,
        feature_state: &'a FeatureState,
    ) -> Self {
        let mut query_geometry = Vec::with_capacity(region.geometry.len());
        for p in region.geometry {
            query_geometry.push(WirePointI16 { x: p.x, y: p.y });
        }
        let screen_geometry = convert_screen_points(region.screen);
        let mut feature_rings = Vec::with_capacity(geometry.len());
        for ring in geometry.iter() {
            let mut pts = Vec::with_capacity(ring.len());
            for p in ring {
                pts.push([p.x, p.y]);
            }
            feature_rings.push(pts);
        }
        Self {
            evaluated: values.evaluated.as_ref(),
            region,
            feature,
            feature_state,
            query_geometry,
            screen_geometry,
            feature_rings,
        }
    }

    fn eval_context(&self) -> EvaluationContext<'_> {
        self.eval_context_at(self.region.view.zoom())
    }

    #[inline(never)]
    fn eval_context_at(&self, zoom: f64) -> EvaluationContext<'_> {
        EvaluationContext::with_zoom_feature_state(zoom, Some(self.feature), Some(self.feature_state))
            .with_global_state(self.region.global_state)
            .with_canonical_tile_id(Some(&self.region.projector.tile_id().canonical))
            .with_world(Some(self.region.view.world()))
    }

    #[inline(never)]
    fn layout_slot(&self, slot: u32) -> Result<(&DynamicPropertyValue, &DynamicDefault), Error> {
        let idx = slot as usize;
        let style = &self.evaluated.style;
        let prop = style.layout.get(idx).ok_or_else(|| slot_out_of_range!("layout", slot))?;
        let desc = style.dynamic_type().layout_property(idx).ok_or_else(|| slot_out_of_range!("layout", slot))?;
        Ok((prop, &desc.default))
    }
}

pub(crate) struct HostFrameQueryCx<'a> {
    evaluated: &'a DynamicEvaluatedLayer,
    query: &'a DynamicFrameQuery<'a>,
    screen_geometry: Vec<WireScreenPoint>,
    hits: &'a mut Vec<Feature>,
}

impl<'a> HostFrameQueryCx<'a> {
    pub(crate) fn new(query: &'a DynamicFrameQuery<'a>, hits: &'a mut Vec<Feature>) -> Self {
        let screen_geometry = convert_screen_points(query.geometry());
        Self { evaluated: query.values().evaluated.as_ref(), query, screen_geometry, hits }
    }
}

pub(crate) fn borrow_hit_cx<'a>(handle: u64) -> Result<&'a HostHitCx<'a>, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous `LayerHit` call.
    Ok(unsafe { &*borrow_ptr(handle, BorrowedKind::HitCx)?.cast::<HostHitCx<'a>>() })
}

pub(crate) fn borrow_frame_query_cx<'a>(handle: u64) -> Result<&'a mut HostFrameQueryCx<'a>, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous `LayerHitFrame` call.
    Ok(unsafe { &mut *borrow_ptr(handle, BorrowedKind::FrameQueryCx)?.cast::<HostFrameQueryCx<'a>>() })
}

fn to_alignment_type(a: WireAlignment) -> AlignmentType {
    match a {
        WireAlignment::Map => AlignmentType::Map,
        WireAlignment::Viewport => AlignmentType::Viewport,
    }
}

fn to_pitch_scale_type(a: WireAlignment) -> CirclePitchScaleType {
    match a {
        WireAlignment::Map => CirclePitchScaleType::Map,
        WireAlignment::Viewport => CirclePitchScaleType::Viewport,
    }
}

// ---------------------------------------------------------------------------
// HitCx host calls
// ---------------------------------------------------------------------------

pub(crate) fn hit_cx_info(cx: &HostHitCx<'_>, out: &mut HostReply) -> Result<(), Error> {
    let evaluated_handle =
        push_borrowed(BorrowedEntry::const_ptr(BorrowedKind::EvaluatedLayer, core::ptr::from_ref(cx.evaluated)))?;
    let view_handle = push_borrowed(BorrowedEntry::const_ptr(BorrowedKind::View, core::ptr::from_ref(cx.region.view)))?;
    out.set_wire(&HitCxInfoReply {
        evaluated_handle,
        view_handle,
        tile_id: from_unwrapped_tile_id(*cx.region.projector.tile_id()),
        pixels_to_tile_units: cx.region.pixels_to_tile_units,
        has_ground: cx.region.ground.is_some(),
        query_geometry: cx.query_geometry.clone(),
        screen_geometry: cx.screen_geometry.clone(),
        feature_ring_count: cx.feature_rings.len() as u32,
    })
}

pub(crate) fn hit_cx_feature_ring(cx: &HostHitCx<'_>, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let ring_index = decode_u32_req(req)?;
    let Some(ring) = cx.feature_rings.get(ring_index as usize) else {
        out.set_bool_wire(false);
        return Ok(());
    };
    out.set_true_with_payload(ReplyBytes::Owned(pod::encode_i16_pairs(ring)));
    Ok(())
}

#[inline(never)]
pub(crate) fn hit_cx_eval_property(cx: &HostHitCx<'_>, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let HitEvalPropertyReq { scope, slot, kind } = decode_req(req)?;
    let idx = slot as usize;

    let reply = match scope {
        WirePropertyScope::Paint => {
            let eval_cx = cx.eval_context();
            let prop = cx.evaluated.paint.get(idx).ok_or_else(|| slot_out_of_range!("paint", slot))?;
            match kind {
                HitValueKind::F32 => PropertyValueReply::F32(
                    prop.evaluate_float(&eval_cx).ok_or_else(|| invalid_slot_type!("paint", slot, "float"))?,
                ),
                HitValueKind::Bool => PropertyValueReply::Bool(
                    prop.evaluate_bool(&eval_cx).ok_or_else(|| invalid_slot_type!("paint", slot, "bool"))?,
                ),
                HitValueKind::Color => PropertyValueReply::Color(from_color(
                    prop.evaluate_color(&eval_cx).ok_or_else(|| invalid_slot_type!("paint", slot, "color"))?,
                )),
                HitValueKind::Vec2 => {
                    let [x, y] =
                        prop.evaluate_vec2(&eval_cx).ok_or_else(|| invalid_slot_type!("paint", slot, "vec2"))?;
                    PropertyValueReply::Vec2(WireVec2 { x, y })
                }
                HitValueKind::RotationDegrees => {
                    let rot = prop
                        .evaluate_rotation(&eval_cx)
                        .ok_or_else(|| invalid_slot_type!("paint", slot, "rotation"))?;
                    PropertyValueReply::F32(rot.angle() as f32)
                }
                HitValueKind::Enum => {
                    let desc = cx
                        .evaluated
                        .style
                        .dynamic_type()
                        .paint_property(idx)
                        .ok_or_else(|| slot_out_of_range!("paint", slot))?;
                    let DynamicDefault::Enum { variants, default } = &desc.default else {
                        return Err(invalid_slot_type!("paint", slot, "enum"));
                    };
                    let val = prop
                        .evaluate_enum_index(&eval_cx, variants, *default)
                        .ok_or_else(|| invalid_slot_type!("paint", slot, "enum"))?;
                    PropertyValueReply::Enum(val)
                }
                HitValueKind::String => PropertyValueReply::String(
                    prop.evaluate_string(&eval_cx).ok_or_else(|| invalid_slot_type!("paint", slot, "string/enum"))?,
                ),
            }
        }
        WirePropertyScope::Layout => {
            let (prop, default) = cx.layout_slot(slot)?;
            let eval_cx = cx.eval_context_at(f64::from(cx.region.tile_id.overscaled_z));
            let layout_kind = match kind {
                HitValueKind::F32 => LayoutValueKind::F32,
                HitValueKind::Bool => LayoutValueKind::Bool,
                HitValueKind::Color => LayoutValueKind::Color,
                HitValueKind::Vec2 => LayoutValueKind::Vec2,
                HitValueKind::RotationDegrees => LayoutValueKind::RotationDegrees,
                HitValueKind::Enum => LayoutValueKind::Enum,
                HitValueKind::String => LayoutValueKind::String,
            };
            eval_layout_property(prop, default, slot, layout_kind, &eval_cx)?
        }
    };
    out.set_wire(&reply)
}

pub(crate) fn hit_cx_ground_height(cx: &HostHitCx<'_>, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let p: WirePointI16 = decode_req(req)?;
    out.set_f64_wire(cx.region.ground_height(GeometryCoordinate::new(p.x, p.y)))
}

pub(crate) fn hit_cx_translated_query_geometry(
    cx: &HostHitCx<'_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let HitTranslatedGeometryReq { translate, anchor } = decode_req(req)?;
    let anchor = to_translate_anchor_wire(anchor);
    let bearing = cx.region.view.angle() as f32;
    let translated = translate_query_geometry(
        cx.region.geometry,
        [translate.x, translate.y],
        anchor,
        bearing,
        cx.region.pixels_to_tile_units,
    );
    let src = translated.as_deref().unwrap_or(cx.region.geometry);
    out.set_payload(encode_coords_i16(src));
    Ok(())
}

pub(crate) fn hit_cx_plane_geometry(cx: &HostHitCx<'_>, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let HitPlaneGeometryReq { elevation_m, translate, anchor } = decode_req(req)?;
    let anchor = to_translate_anchor_wire(anchor);
    let plane = cx.region.plane_geometry(elevation_m, [translate.x, translate.y], anchor);
    out.set_payload(encode_coords_i16(&plane));
    Ok(())
}

pub(crate) fn hit_cx_viewport_point(cx: &HostHitCx<'_>, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let HitPoint3Req { x, y, elevation_m } = decode_req(req)?;
    let p = cx.region.viewport_point(Point::new(x, y), elevation_m);
    out.set_wire(&Some(WireVec2 { x: p.x, y: p.y }))
}

pub(crate) fn hit_cx_map_aligned_scale_at(cx: &HostHitCx<'_>, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let (x, y): (f64, f64) = decode_req(req)?;
    out.set_f64_wire(cx.region.projector.map_aligned_scale_at(&Point::new(x, y)))
}

pub(crate) fn hit_cx_pitch_scaled_size(cx: &HostHitCx<'_>, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let HitPitchScaledSizeReq { size, point, elevation_m, pitch_scale, pitch_alignment } = decode_req(req)?;
    let val = cx.region.pitch_scaled_size(
        size,
        GeometryCoordinate::new(point.x, point.y),
        elevation_m,
        to_pitch_scale_type(pitch_scale),
        to_alignment_type(pitch_alignment),
    );
    out.set_f32_wire(val)
}

pub(crate) fn hit_cx_shows(cx: &HostHitCx<'_>, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let HitPoint3Req { x, y, elevation_m } = decode_req(req)?;
    out.set_bool_wire(cx.region.shows(Point::new(x, y), elevation_m));
    Ok(())
}

// ---------------------------------------------------------------------------
// FrameQueryCx host calls
// ---------------------------------------------------------------------------

pub(crate) fn frame_query_cx_info(cx: &HostFrameQueryCx<'_>, out: &mut HostReply) -> Result<(), Error> {
    let evaluated_handle =
        push_borrowed(BorrowedEntry::const_ptr(BorrowedKind::EvaluatedLayer, core::ptr::from_ref(cx.evaluated)))?;
    let view_handle =
        push_borrowed(BorrowedEntry::const_ptr(BorrowedKind::View, core::ptr::from_ref(cx.query.view())))?;
    let has_ground = cx.query.ground(mln_engine::tile::UnwrappedTileID::new(0, 0, 0)).is_some();
    out.set_wire(&FrameQueryCxInfoReply {
        evaluated_handle,
        view_handle,
        has_ground,
        geometry: cx.screen_geometry.clone(),
    })
}

pub(crate) fn frame_query_cx_ground_height(
    cx: &HostFrameQueryCx<'_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let GroundHeightF32Req { tile_id, x, y } = decode_req(req)?;
    let tile = unwrapped_tile_id(tile_id)?;
    let height = cx.query.ground(tile).map_or(0.0, |g| g.height(Vec2::new(x, y)));
    out.set_f32_wire(height)
}

pub(crate) fn frame_query_cx_ground_visibility(
    cx: &HostFrameQueryCx<'_>,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let GroundVisibilityReq { tile_id, x, y, elevation_m } = decode_req(req)?;
    let tile = unwrapped_tile_id(tile_id)?;
    let vis = cx.query.ground(tile).map_or(1.0, |g| g.visibility(cx.query.view(), Point::new(x, y), elevation_m));
    out.set_f64_wire(vis)
}

pub(crate) fn frame_query_cx_push_feature_json(cx: &mut HostFrameQueryCx<'_>, payload: &[u8]) -> Result<(), Error> {
    let json = core::str::from_utf8(payload)
        .map_err(|_| crate::error::c_err!(InvalidArgument, "geojson_feature must be valid UTF-8"))?;
    #[cfg(target_family = "wasm")]
    {
        let converted = mln_style::feature::geojson::parse_feature_direct(json)
            .map_err(|_| crate::error::c_err!(InvalidArgument, "invalid GeoJSON feature"))?;
        cx.hits.push(Feature::from(converted));
        Ok(())
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let parsed = mln_style::feature::geojson::parse_str(json)
            .map_err(|e| crate::error::c_fmt!(InvalidArgument, "invalid GeoJSON: {e}"))?;
        let GeoJson::Feature(feat) = parsed else {
            return Err(crate::error::c_err!(InvalidArgument, "geojson_feature must be a GeoJSON Feature object"));
        };
        let mut features = mln_style::feature::geojson::features(GeoJson::Feature(feat)).map_err(|e| {
            crate::error::c_fmt!(
                InvalidArgument,
                "invalid GeoJSON feature: {}",
                mln_style::feature::geojson::format_error(&e)
            )
        })?;
        if let Some(converted) = features.pop() {
            cx.hits.push(Feature::from(converted));
        }
        Ok(())
    }
}

pub(crate) fn frame_query_cx_push_point_feature(cx: &mut HostFrameQueryCx<'_>, req: &[u8]) -> Result<(), Error> {
    let ll = crate::plugin_host::context::decode_lat_lng(req)?;
    let point = geo_types::Point::new(ll.longitude(), ll.latitude());
    cx.hits.push(Feature { geometry: Some(point.into()), ..Feature::default() });
    Ok(())
}
