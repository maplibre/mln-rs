//! Memory-isolated Plugin ABI adapter for [`mln_plugin::StyleMember`],
//! [`mln_plugin::CompiledExpr`], and [`mln_plugin::FeatureTransform`].

use core::any::Any;
use std::borrow::Cow;
#[expect(clippy::disallowed_types, reason = "mln-rs-plugin-guest intentionally avoids mln-rs-style dependency")]
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, RwLock};

use mln_plugin::backend::{
    CompiledExprHandle, ExprCompileCxBackend, FeatureTransformBuilderBackend, FeatureTransformCxBackend,
    StyleViewBackend, TransformPlanBackend,
};
use mln_plugin::{
    Color, CompiledExpr, EmptyAux, Error, ExprCompileCx, FeatureTransform, FeatureTransformBuilder, FeatureTransformCx,
    FeatureType, PointI16, Result, StyleMember, StyleView, TileId, TransformAux, TransformFeatureInfo, TransformPlan,
    Vec2,
};
use mln_rpc::plugin::wire::{
    CompiledExprKind, ExprCompileReq, MemberValueRef, MemberValues, StyleSnapshot, StyleViewLayerInfo,
    TransformBuilderReplaceGeometryReq, TransformPlanAttachReq, U32Req, WireEmptyAux, WireTransformAux,
    WireTransformFeatureInfo,
};
use mln_rpc::plugin::{GuestOp, descriptor as desc, host, pod};

use crate::convert::{
    abi_err, feature_id_from_wire, feature_type_from_wire, feature_type_to_wire, member_place_to_wire,
};
use crate::transport::{GuestRegistration, GuestReply, HostClient, next_guest_handle};

type SharedMemberValue = Arc<dyn Any + Send + Sync>;

struct StoredMemberValue {
    registration_id: u64,
    value: SharedMemberValue,
}

#[expect(
    clippy::disallowed_types,
    reason = "mln-rs-plugin-guest intentionally avoids parking_lot and mln-rs-style dependencies"
)]
static MEMBER_VALUES: LazyLock<RwLock<HashMap<u64, StoredMemberValue>>> = LazyLock::new(|| RwLock::new(HashMap::new()));

fn insert_member_value(registration_id: u64, boxed: Box<dyn Any + Send + Sync>) -> Result<u64> {
    let handle = next_guest_handle();
    let mut table = MEMBER_VALUES.write().map_err(|_| Error::invalid_state("member value table poisoned"))?;
    table.insert(handle, StoredMemberValue { registration_id, value: Arc::from(boxed) });
    Ok(handle)
}

pub(crate) fn lookup_member_value(value_ref: MemberValueRef) -> Option<SharedMemberValue> {
    if value_ref.registration_id == 0 || value_ref.value_handle == 0 {
        return None;
    }
    let table = MEMBER_VALUES.read().ok()?;
    let entry = table.get(&value_ref.value_handle)?;
    // Verify the host-assigned globally unique `registration_id` matches so a
    // colliding guest-local `value_handle` from another plugin module never
    // resolves to an unrelated value in this module.
    (entry.registration_id == value_ref.registration_id).then(|| Arc::clone(&entry.value))
}

fn remove_member_value(handle: u64) {
    if handle != 0
        && let Ok(mut table) = MEMBER_VALUES.write()
    {
        table.remove(&handle);
    }
}

pub(crate) struct Members(Vec<(String, SharedMemberValue)>);

impl Members {
    pub(crate) fn resolve(entries: &MemberValues) -> Self {
        Self(entries.iter().filter_map(|(name, value)| Some((name.clone(), lookup_member_value(*value)?))).collect())
    }

    pub(crate) fn get(&self, name: &str) -> Option<&(dyn Any + Send + Sync)> {
        self.0.iter().find(|(key, _)| key == name).map(|(_, v)| v.as_ref())
    }
}

// Compiled expressions

#[derive(Debug)]
pub(crate) struct AbiCompiledExpr {
    host: HostClient,
    handle: u64,
}

impl Drop for AbiCompiledExpr {
    fn drop(&mut self) {
        self.host.release_handle(host::CompiledExprRelease, self.handle);
    }
}

impl CompiledExprHandle for AbiCompiledExpr {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[must_use]
pub(crate) fn downcast_compiled_expr<T>(expr: &CompiledExpr<T>) -> u64 {
    expr.handle().and_then(|h| h.as_any().downcast_ref::<AbiCompiledExpr>()).map_or(0, |e| e.handle)
}

struct AbiExprCompileCx {
    host: HostClient,
    handle: u64,
}

impl AbiExprCompileCx {
    fn compile(&self, kind: CompiledExprKind, json: &str) -> Result<u64> {
        let req = ExprCompileReq { kind };
        self.host.call_wire(host::ExprCompile, self.handle, &req, json.as_bytes()).map(|(id, _)| id)
    }
}

impl ExprCompileCxBackend for AbiExprCompileCx {
    fn compile_f32(&mut self, json: &str) -> Result<CompiledExpr<f32>> {
        let handle = self.compile(CompiledExprKind::F32, json)?;
        Ok(CompiledExpr::from_handle(Box::new(AbiCompiledExpr { host: self.host, handle })))
    }

    fn compile_color(&mut self, json: &str) -> Result<CompiledExpr<Color>> {
        let handle = self.compile(CompiledExprKind::Color, json)?;
        Ok(CompiledExpr::from_handle(Box::new(AbiCompiledExpr { host: self.host, handle })))
    }

    fn compile_vec2(&mut self, json: &str) -> Result<CompiledExpr<Vec2>> {
        let handle = self.compile(CompiledExprKind::Vec2, json)?;
        Ok(CompiledExpr::from_handle(Box::new(AbiCompiledExpr { host: self.host, handle })))
    }
}

// Style extension members

struct MemberReg<M: StyleMember> {
    member: M,
}

impl<M: StyleMember> GuestRegistration for MemberReg<M> {
    fn invoke(&self, host: HostClient, op: GuestOp, handle: u64, request: &[u8], payload: &[u8]) -> Result<GuestReply> {
        mln_rpc::dispatch_plugin! {guest, GuestOp, op, request, payload, abi_err;
            MemberParse(compile_cx) => {
                let json = core::str::from_utf8(payload)
                    .map_err(|_| Error::invalid_argument("member JSON is not valid UTF-8"))?;
                let mut backend = AbiExprCompileCx { host, handle: compile_cx };
                let mut compile_cx = ExprCompileCx::from_backend(&mut backend);
                let parsed = self.member.parse(json, &mut compile_cx)?;
                let value_handle = insert_member_value(handle, parsed)?;
                GuestReply::wire(&value_handle)
            },
            MemberDestroyValue(()) => {
                remove_member_value(handle);
                Ok(GuestReply::empty())
            },
            _ => Err(Error::unsupported("unsupported guest opcode for StyleMember")),
        }
    }
}

pub(crate) fn register_member<M: StyleMember>(host: HostClient, member: M) -> Result<()> {
    let desc = desc::MemberDesc { name: member.name().to_owned(), place: member_place_to_wire(member.place()) };
    host.register(host::RegisterMember, &desc, Arc::new(MemberReg { member }))?;
    Ok(())
}

// Style view

struct AbiStyleView {
    layers: Vec<StyleViewLayerInfo>,
    root: Members,
    members: Vec<Members>,
}

impl AbiStyleView {
    fn new(style: StyleSnapshot) -> Self {
        Self {
            root: Members::resolve(&style.members),
            members: style.layers.iter().map(|layer| Members::resolve(&layer.members)).collect(),
            layers: style.layers,
        }
    }
}

impl StyleViewBackend for AbiStyleView {
    fn root_member_any(&self, name: &str) -> Option<&(dyn Any + Send + Sync)> {
        self.root.get(name)
    }

    fn layer_count(&self) -> usize {
        self.layers.len()
    }

    fn layer_id(&self, index: usize) -> Option<&str> {
        self.layers.get(index).map(|layer| layer.id.as_str())
    }

    fn layer_type(&self, index: usize) -> Option<&str> {
        self.layers.get(index).map(|layer| layer.layer_type.as_str())
    }

    fn layer_source(&self, index: usize) -> Option<&str> {
        self.layers.get(index)?.source.as_deref()
    }

    fn layer_source_layer(&self, index: usize) -> Option<&str> {
        self.layers.get(index)?.source_layer.as_deref()
    }

    fn layer_visible(&self, index: usize) -> bool {
        self.layers.get(index).is_some_and(|layer| layer.visible)
    }

    fn layer_zoom_range(&self, index: usize) -> Option<(f32, f32)> {
        let layer = self.layers.get(index)?;
        Some((layer.min_zoom, layer.max_zoom))
    }

    fn layer_member_any(&self, index: usize, name: &str) -> Option<&(dyn Any + Send + Sync)> {
        self.members.get(index)?.get(name)
    }
}

// Feature transforms

struct AbiTransformPlan {
    host: HostClient,
    handle: u64,
}

impl TransformPlanBackend for AbiTransformPlan {
    fn attach(&mut self, target_layer: &str, aux: TransformAux<'_>, config: &[u8], empty_aux: EmptyAux) -> Result<()> {
        let aux = match aux {
            TransformAux::None => WireTransformAux::None,
            TransformAux::Layer(id) => WireTransformAux::Layer(id.to_owned()),
            TransformAux::Source { source, source_layer } => {
                WireTransformAux::Source { source: source.to_owned(), source_layer: source_layer.to_owned() }
            }
        };
        let empty_aux = match empty_aux {
            EmptyAux::PassThrough => WireEmptyAux::PassThrough,
            EmptyAux::Run => WireEmptyAux::Run,
        };
        let req = TransformPlanAttachReq { target_layer: target_layer.to_owned(), aux, empty_aux };
        let _ = self.host.call_wire(host::TransformPlanAttach, self.handle, &req, config)?;
        Ok(())
    }
}

fn transform_feature_info_from_wire(info: WireTransformFeatureInfo) -> TransformFeatureInfo {
    TransformFeatureInfo {
        feature_index: info.feature_index as usize,
        feature_type: feature_type_from_wire(info.feature_type),
        ring_count: info.ring_count as usize,
        id: info.id.map(feature_id_from_wire),
        bounds: info.bounds,
    }
}

struct AbiTransformCx {
    host: HostClient,
    handle: u64,
    tile_id: TileId,
    zoom: f64,
    feature_count: usize,
    aux_feature_count: usize,
    config: Vec<u8>,
}

impl AbiTransformCx {
    fn new(host: HostClient, handle: u64) -> Result<Self> {
        let (info, config) = host.call_wire_no_req(host::TransformCxInfo, handle)?;
        Ok(Self {
            host,
            handle,
            tile_id: info.tile_id,
            zoom: info.zoom,
            feature_count: info.feature_count as usize,
            aux_feature_count: info.aux_feature_count as usize,
            config,
        })
    }

    fn read_ring(
        &self,
        op: mln_rpc::Procedure<mln_rpc::plugin::HostOp, U32Req, ()>,
        ring_index: usize,
    ) -> Option<Cow<'_, [PointI16]>> {
        let value = u32::try_from(ring_index).ok()?;
        let ((), payload) = self.host.call_wire(op, self.handle, &U32Req { value }, &[]).ok()?;
        let pairs = pod::decode_i16_pairs(&payload).ok()?;
        Some(Cow::Owned(pairs.into_iter().map(|[x, y]| PointI16::new(x, y)).collect()))
    }
}

impl FeatureTransformCxBackend for AbiTransformCx {
    fn tile_id(&self) -> TileId {
        self.tile_id
    }

    fn zoom(&self) -> f64 {
        self.zoom
    }

    fn config(&self) -> &[u8] {
        &self.config
    }

    fn feature_count(&self) -> usize {
        self.feature_count
    }

    fn load_feature(&mut self, index: usize) -> Result<TransformFeatureInfo> {
        let value = u32::try_from(index).map_err(|_| Error::invalid_argument("feature index exceeds u32::MAX"))?;
        let (info, _) = self.host.call_wire(host::TransformCxLoadFeature, self.handle, &U32Req { value }, &[])?;
        Ok(transform_feature_info_from_wire(info))
    }

    fn feature_ring(&self, ring_index: usize) -> Option<Cow<'_, [PointI16]>> {
        self.read_ring(host::TransformCxFeatureRing, ring_index)
    }

    fn aux_feature_count(&self) -> usize {
        self.aux_feature_count
    }

    fn load_aux_feature(&mut self, index: usize) -> Result<TransformFeatureInfo> {
        let value = u32::try_from(index).map_err(|_| Error::invalid_argument("aux feature index exceeds u32::MAX"))?;
        let (info, _) = self.host.call_wire(host::TransformCxLoadAuxFeature, self.handle, &U32Req { value }, &[])?;
        Ok(transform_feature_info_from_wire(info))
    }

    fn aux_feature_ring(&self, ring_index: usize) -> Option<Cow<'_, [PointI16]>> {
        self.read_ring(host::TransformCxAuxFeatureRing, ring_index)
    }
}

struct AbiTransformBuilder {
    host: HostClient,
    handle: u64,
}

impl FeatureTransformBuilderBackend for AbiTransformBuilder {
    fn drop_feature(&mut self, index: usize) -> Result<()> {
        let value = u32::try_from(index).map_err(|_| Error::invalid_argument("feature index exceeds u32::MAX"))?;
        let _ = self.host.call_wire(host::TransformBuilderDropFeature, self.handle, &U32Req { value }, &[])?;
        Ok(())
    }

    fn replace_geometry(&mut self, index: usize, feature_type: FeatureType, rings: &[&[PointI16]]) -> Result<()> {
        let feature_index =
            u32::try_from(index).map_err(|_| Error::invalid_argument("feature index exceeds u32::MAX"))?;
        let mut ring_lengths = Vec::with_capacity(rings.len());
        let mut total_points = 0usize;
        for ring in rings {
            let len = u32::try_from(ring.len()).map_err(|_| Error::invalid_argument("ring length exceeds u32::MAX"))?;
            ring_lengths.push(len);
            total_points = total_points.saturating_add(ring.len());
        }
        let mut pairs = Vec::with_capacity(total_points);
        for ring in rings {
            pairs.extend(ring.iter().map(|p| [p.x, p.y]));
        }
        let payload = pod::encode_i16_pairs(&pairs);
        let req = TransformBuilderReplaceGeometryReq {
            feature_index,
            feature_type: feature_type_to_wire(feature_type),
            ring_lengths,
        };
        let _ = self.host.call_wire(host::TransformBuilderReplaceGeometry, self.handle, &req, &payload)?;
        Ok(())
    }
}

struct FeatureTransformReg<T: FeatureTransform> {
    transform: T,
}

impl<T: FeatureTransform> GuestRegistration for FeatureTransformReg<T> {
    fn invoke(
        &self,
        host: HostClient,
        op: GuestOp,
        _handle: u64,
        request: &[u8],
        payload: &[u8],
    ) -> Result<GuestReply> {
        mln_rpc::dispatch_plugin! {guest, GuestOp, op, request, payload, abi_err;
            FeatureTransformPlan((style_view, plan)) => {
                let style_backend = AbiStyleView::new(style_view);
                let style_view = StyleView::from_backend(&style_backend);
                let mut plan_backend = AbiTransformPlan { host, handle: plan };
                let mut plan = TransformPlan::from_backend(&mut plan_backend);
                self.transform.plan(&style_view, &mut plan);
                Ok(GuestReply::empty())
            },
            FeatureTransformRun((cx, builder)) => {
                let mut cx_backend = AbiTransformCx::new(host, cx)?;
                let mut cx = FeatureTransformCx::from_backend(&mut cx_backend);
                let mut builder_backend = AbiTransformBuilder { host, handle: builder };
                let mut builder = FeatureTransformBuilder::from_backend(&mut builder_backend);
                self.transform.transform(&mut cx, &mut builder)?;
                Ok(GuestReply::empty())
            },
            _ => Err(Error::unsupported("unsupported guest opcode for FeatureTransform")),
        }
    }
}

pub(crate) fn register_feature_transform<T: FeatureTransform>(host: HostClient, transform: T) -> Result<()> {
    let name = transform.name();
    if name.is_empty() {
        return Err(Error::invalid_argument("feature transform name must not be empty"));
    }
    let desc = desc::FeatureTransformDesc { name: name.to_owned() };
    host.register(host::RegisterFeatureTransform, &desc, Arc::new(FeatureTransformReg { transform }))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_value_lookup_rejects_mismatched_registration_id() {
        let handle = insert_member_value(42, Box::new(123u32)).expect("insert member value");
        let matched = lookup_member_value(MemberValueRef { registration_id: 42, value_handle: handle });
        assert_eq!(matched.as_deref().and_then(|v| v.downcast_ref::<u32>()), Some(&123));

        let mismatched = lookup_member_value(MemberValueRef { registration_id: 99, value_handle: handle });
        assert!(mismatched.is_none(), "colliding handle from another registration must not resolve");

        remove_member_value(handle);
        assert!(lookup_member_value(MemberValueRef { registration_id: 42, value_handle: handle }).is_none());
    }
}
