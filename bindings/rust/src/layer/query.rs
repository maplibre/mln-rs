//! Rendered-feature query context backends (`HitCx`, `FrameQueryCx`) over the
//! memory-isolated Plugin ABI.

use std::borrow::Cow;

use mln_plugin::backend::{FrameQueryCxMutBackend, FrameQueryCxReadBackend, HitCxBackend};
use mln_plugin::{
    Alignment, Color, Error, EvaluatedLayer, HitInfo, LatLng, PointI16, Result, ScreenPoint, TileId, Vec2, View,
};
use mln_rpc::plugin::wire::{
    FrameQuerySnapshot, GroundHeightF32Req, GroundVisibilityReq, HitEvalPropertyReq, HitPitchScaledSizeReq,
    HitPlaneGeometryReq, HitPoint3Req, HitSnapshot, HitTranslatedGeometryReq, HitValueKind, PropertyValueReply,
    WirePropertyScope,
};
use mln_rpc::plugin::{host, pod};

use crate::convert::{abi_err, alignment_to_wire};
use crate::layer::context::{AbiEvaluatedLayer, AbiView};
use crate::transport::HostClient;

// HitCx

pub(crate) struct AbiHitCx {
    host: HostClient,
    handle: u64,
    evaluated: AbiEvaluatedLayer,
    view: AbiView,
    tile_id: TileId,
    pixels_to_tile_units: f32,
    has_ground: bool,
    query_geometry: Vec<PointI16>,
    screen_geometry: Vec<ScreenPoint>,
    feature_rings: Vec<Vec<PointI16>>,
}

impl AbiHitCx {
    pub(crate) fn new(host: HostClient, info: HitSnapshot) -> Self {
        Self {
            host,
            handle: info.handle,
            evaluated: AbiEvaluatedLayer::new(host, info.evaluated_handle),
            view: AbiView::new(host, info.view_handle),
            tile_id: info.tile_id,
            pixels_to_tile_units: info.pixels_to_tile_units,
            has_ground: info.has_ground,
            query_geometry: info.query_geometry,
            screen_geometry: info.screen_geometry,
            feature_rings: info.feature_rings,
        }
    }

    fn eval_prop(&self, scope: WirePropertyScope, slot: u32, kind: HitValueKind) -> Result<PropertyValueReply> {
        let req = HitEvalPropertyReq { scope, slot, kind };
        let (reply, _) = self.host.call_wire(host::HitCxEvalProperty, self.handle, &req, &[])?;
        Ok(reply)
    }
}

impl HitCxBackend for AbiHitCx {
    fn info(&self) -> HitInfo<'_> {
        HitInfo {
            tile_id: self.tile_id,
            pixels_to_tile_units: self.pixels_to_tile_units,
            has_ground: self.has_ground,
            query_geometry: Cow::Borrowed(&self.query_geometry),
            screen_geometry: Cow::Borrowed(&self.screen_geometry),
            feature_ring_count: self.feature_rings.len(),
        }
    }

    fn evaluated(&self) -> EvaluatedLayer<'_> {
        EvaluatedLayer::from_backend(&self.evaluated)
    }

    fn view(&self) -> View<'_> {
        View::from_backend(&self.view)
    }

    fn feature_ring(&self, index: usize) -> Option<Cow<'_, [PointI16]>> {
        self.feature_rings.get(index).map(|ring| Cow::Borrowed(ring.as_slice()))
    }

    fn eval_paint_f32(&self, slot: u32) -> Result<f32> {
        match self.eval_prop(WirePropertyScope::Paint, slot, HitValueKind::F32)? {
            PropertyValueReply::F32(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_paint_f32")),
        }
    }

    fn eval_paint_bool(&self, slot: u32) -> Result<bool> {
        match self.eval_prop(WirePropertyScope::Paint, slot, HitValueKind::Bool)? {
            PropertyValueReply::Bool(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_paint_bool")),
        }
    }

    fn eval_paint_color(&self, slot: u32) -> Result<Color> {
        match self.eval_prop(WirePropertyScope::Paint, slot, HitValueKind::Color)? {
            PropertyValueReply::Color(c) => Ok(c),
            _ => Err(Error::native("unexpected reply type for eval_paint_color")),
        }
    }

    fn eval_paint_vec2(&self, slot: u32) -> Result<Vec2> {
        match self.eval_prop(WirePropertyScope::Paint, slot, HitValueKind::Vec2)? {
            PropertyValueReply::Vec2(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_paint_vec2")),
        }
    }

    fn eval_paint_rotation_degrees(&self, slot: u32) -> Result<f32> {
        match self.eval_prop(WirePropertyScope::Paint, slot, HitValueKind::RotationDegrees)? {
            PropertyValueReply::F32(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_paint_rotation_degrees")),
        }
    }

    fn eval_paint_enum(&self, slot: u32) -> Result<u32> {
        match self.eval_prop(WirePropertyScope::Paint, slot, HitValueKind::Enum)? {
            PropertyValueReply::Enum(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_paint_enum")),
        }
    }

    fn eval_paint_string(&self, slot: u32) -> Result<String> {
        match self.eval_prop(WirePropertyScope::Paint, slot, HitValueKind::String)? {
            PropertyValueReply::String(s) => Ok(s),
            _ => Err(Error::native("unexpected reply type for eval_paint_string")),
        }
    }

    fn eval_layout_f32(&self, slot: u32) -> Result<f32> {
        match self.eval_prop(WirePropertyScope::Layout, slot, HitValueKind::F32)? {
            PropertyValueReply::F32(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_layout_f32")),
        }
    }

    fn eval_layout_bool(&self, slot: u32) -> Result<bool> {
        match self.eval_prop(WirePropertyScope::Layout, slot, HitValueKind::Bool)? {
            PropertyValueReply::Bool(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_layout_bool")),
        }
    }

    fn eval_layout_color(&self, slot: u32) -> Result<Color> {
        match self.eval_prop(WirePropertyScope::Layout, slot, HitValueKind::Color)? {
            PropertyValueReply::Color(c) => Ok(c),
            _ => Err(Error::native("unexpected reply type for eval_layout_color")),
        }
    }

    fn eval_layout_vec2(&self, slot: u32) -> Result<Vec2> {
        match self.eval_prop(WirePropertyScope::Layout, slot, HitValueKind::Vec2)? {
            PropertyValueReply::Vec2(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_layout_vec2")),
        }
    }

    fn eval_layout_rotation_degrees(&self, slot: u32) -> Result<f32> {
        match self.eval_prop(WirePropertyScope::Layout, slot, HitValueKind::RotationDegrees)? {
            PropertyValueReply::F32(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_layout_rotation_degrees")),
        }
    }

    fn eval_layout_enum(&self, slot: u32) -> Result<u32> {
        match self.eval_prop(WirePropertyScope::Layout, slot, HitValueKind::Enum)? {
            PropertyValueReply::Enum(v) => Ok(v),
            _ => Err(Error::native("unexpected reply type for eval_layout_enum")),
        }
    }

    fn eval_layout_string(&self, slot: u32) -> Result<String> {
        match self.eval_prop(WirePropertyScope::Layout, slot, HitValueKind::String)? {
            PropertyValueReply::String(s) => Ok(s),
            _ => Err(Error::native("unexpected reply type for eval_layout_string")),
        }
    }

    fn ground_height(&self, point: PointI16) -> f64 {
        self.host.call_wire(host::HitCxGroundHeight, self.handle, &point, &[]).map_or(0.0, |(v, _)| v)
    }

    fn translated_query_geometry(&self, translate: Vec2, anchor: Alignment) -> Result<Vec<PointI16>> {
        let req = HitTranslatedGeometryReq { translate, anchor: alignment_to_wire(anchor) };
        let ((), payload) = self.host.call_wire(host::HitCxTranslatedQueryGeometry, self.handle, &req, &[])?;
        let pairs = pod::decode_i16_pairs(&payload).map_err(abi_err)?;
        Ok(pairs.into_iter().map(|[x, y]| PointI16::new(x, y)).collect())
    }

    fn plane_geometry(&self, elevation_m: f64, translate: Vec2, anchor: Alignment) -> Result<Vec<PointI16>> {
        let req = HitPlaneGeometryReq { elevation_m, translate, anchor: alignment_to_wire(anchor) };
        let ((), payload) = self.host.call_wire(host::HitCxPlaneGeometry, self.handle, &req, &[])?;
        let pairs = pod::decode_i16_pairs(&payload).map_err(abi_err)?;
        Ok(pairs.into_iter().map(|[x, y]| PointI16::new(x, y)).collect())
    }

    fn viewport_point(&self, x: f64, y: f64, elevation_m: f64) -> Option<Vec2> {
        let req = HitPoint3Req { x, y, elevation_m };
        let (pt_opt, _) = self.host.call_wire(host::HitCxViewportPoint, self.handle, &req, &[]).ok()?;
        pt_opt
    }

    fn map_aligned_scale_at(&self, x: f64, y: f64) -> f64 {
        self.host.call_wire(host::HitCxMapAlignedScaleAt, self.handle, &(x, y), &[]).map_or(1.0, |(v, _)| v)
    }

    fn pitch_scaled_size(
        &self,
        size: f32,
        point: PointI16,
        elevation_m: f64,
        pitch_scale: Alignment,
        pitch_alignment: Alignment,
    ) -> f32 {
        let req = HitPitchScaledSizeReq {
            size,
            point,
            elevation_m,
            pitch_scale: alignment_to_wire(pitch_scale),
            pitch_alignment: alignment_to_wire(pitch_alignment),
        };
        self.host.call_wire(host::HitCxPitchScaledSize, self.handle, &req, &[]).map_or(size, |(v, _)| v)
    }

    fn shows(&self, x: f64, y: f64, elevation_m: f64) -> bool {
        let req = HitPoint3Req { x, y, elevation_m };
        self.host.call_wire(host::HitCxShows, self.handle, &req, &[]).is_ok_and(|(r, _)| r.value)
    }
}

// FrameQueryCx

pub(crate) struct AbiFrameQueryCxRead {
    host: HostClient,
    handle: u64,
    evaluated: AbiEvaluatedLayer,
    view: AbiView,
    has_ground: bool,
    geometry: Vec<ScreenPoint>,
}

impl AbiFrameQueryCxRead {
    pub(crate) fn new(host: HostClient, info: FrameQuerySnapshot) -> Self {
        Self {
            host,
            handle: info.handle,
            evaluated: AbiEvaluatedLayer::new(host, info.evaluated_handle),
            view: AbiView::new(host, info.view_handle),
            has_ground: info.has_ground,
            geometry: info.geometry,
        }
    }
}

impl FrameQueryCxReadBackend for AbiFrameQueryCxRead {
    fn evaluated(&self) -> EvaluatedLayer<'_> {
        EvaluatedLayer::from_backend(&self.evaluated)
    }

    fn view(&self) -> View<'_> {
        View::from_backend(&self.view)
    }

    fn geometry(&self) -> Cow<'_, [ScreenPoint]> {
        Cow::Borrowed(&self.geometry)
    }

    fn has_ground(&self) -> bool {
        self.has_ground
    }

    fn ground_height(&self, tile_id: TileId, x: f32, y: f32) -> f32 {
        let req = GroundHeightF32Req { tile_id, x, y };
        self.host.call_wire(host::FrameQueryCxGroundHeight, self.handle, &req, &[]).map_or(0.0, |(v, _)| v)
    }

    fn ground_visibility(&self, tile_id: TileId, x: f64, y: f64, elevation_m: f64) -> f64 {
        let req = GroundVisibilityReq { tile_id, x, y, elevation_m };
        self.host.call_wire(host::FrameQueryCxGroundVisibility, self.handle, &req, &[]).map_or(1.0, |(v, _)| v)
    }
}

pub(crate) struct AbiFrameQueryCxMut {
    pub(crate) host: HostClient,
    pub(crate) handle: u64,
}

impl FrameQueryCxMutBackend for AbiFrameQueryCxMut {
    fn push_feature_json(&mut self, geojson_feature: &str) -> Result<()> {
        let _ = self.host.call_wire(host::FrameQueryCxPushFeatureJson, self.handle, &(), geojson_feature.as_bytes())?;
        Ok(())
    }

    fn push_point_feature(&mut self, position: LatLng) -> Result<()> {
        let _ = self.host.call_wire(host::FrameQueryCxPushPointFeature, self.handle, &position, &[])?;
        Ok(())
    }
}
