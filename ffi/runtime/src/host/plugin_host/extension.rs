//! Style extension members, compiled camera/zoom expressions, and feature transforms.

use std::any::Any;
use std::sync::Arc;

use mln_engine::layer::{
    AuxRef, EmptyAuxBehavior, FeatureTransformer, TransformContext, TransformEdits, TransformPlanner,
};
use mln_engine::plugin::host::{
    EngineCompiledExpr, compile_property_value, eval_property_value, from_feature_type, from_identifier,
};
use mln_rpc::plugin::wire::{
    CompiledExprKind, CompiledExprValue, EvalCompiledExprReq, ExprCompileReq, MemberValueRef, MemberValues,
    StyleSnapshot, StyleViewLayerInfo, TransformBuilderReplaceGeometryReq, TransformCxInfoReply,
    TransformPlanAttachReq, U32Req, WireEmptyAux, WireFeatureType, WireTransformAux, WireTransformFeatureInfo,
    WireVec2,
};
use mln_rpc::plugin::{descriptor as desc, guest, pod};
use mln_style::Style;
use mln_style::color::Color;
use mln_style::conversion::{Convertible, Error as ConversionError, value_to_json};
use mln_style::error::{Error as StyleError, ErrorKind};
use mln_style::expression::{Dependency, Functions};
use mln_style::feature::GeometryCollection;
use mln_style::geometry::{FeatureType, Point};
use mln_style::member::{ErasedMember, Place, is_extension_member};
use mln_style::types::VisibilityType;

use crate::host::error::Error;
use crate::host::plugin_host::context::borrow_evaluate_cx;
use crate::host::plugin_host::dispatch::ExclusiveHandle;
use crate::host::plugin_host::{
    BorrowedEntry, CallScope, GLOBAL_HANDLES, GuestTarget, HandleOwner, HostReply, from_color, from_overscaled_tile_id,
    lookup_borrowed, next_handle, parse_registration_target, plugin_error, release_global_handle, to_color,
    wire_feature_id_from_plugin, wire_feature_type_from_plugin, with_registration,
};
use crate::host::process_exit;

// Compiled expressions

pub(crate) struct HostExprCompileCx<'a> {
    functions: &'a Arc<Functions>,
    dependencies: Dependency,
}

fn borrow_compile_cx<'a>(handle: &'a mut ExclusiveHandle) -> Result<&'a mut HostExprCompileCx<'a>, Error> {
    match lookup_borrowed(handle.id()) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous `MemberParse` call.
        Some(BorrowedEntry::ExprCompileCx(ptr)) => Ok(unsafe { &mut *ptr.cast::<HostExprCompileCx<'a>>() }),
        _ => Err(Error::invalid_argument(format!("invalid expr_compile_cx handle {}", handle.id()))),
    }
}

pub(crate) fn expr_compile(
    owner: HandleOwner,
    handle: &mut ExclusiveHandle,
    ExprCompileReq { kind }: ExprCompileReq,
    payload: &[u8],
) -> Result<HostReply<u64>, Error> {
    let cx = borrow_compile_cx(handle)?;
    let json_str =
        core::str::from_utf8(payload).map_err(|_| Error::invalid_argument("expression JSON must be valid UTF-8"))?;
    let (compiled, deps) = match kind {
        CompiledExprKind::F32 => {
            let (prop, deps) = compile_property_value::<f32>(json_str, cx.functions).map_err(plugin_error)?;
            (EngineCompiledExpr::F32(prop), deps)
        }
        CompiledExprKind::Color => {
            let (prop, deps) = compile_property_value::<Color>(json_str, cx.functions).map_err(plugin_error)?;
            (EngineCompiledExpr::Color(prop), deps)
        }
        CompiledExprKind::Vec2 => {
            let (prop, deps) = compile_property_value::<[f32; 2]>(json_str, cx.functions).map_err(plugin_error)?;
            (EngineCompiledExpr::Vec2(prop), deps)
        }
    };
    cx.dependencies |= deps;
    let id = next_handle();
    GLOBAL_HANDLES.lock().compiled_exprs.insert(owner, id, Arc::new(compiled));
    HostReply::wire(&id)
}

pub(crate) fn compiled_expr_release(owner: HandleOwner, handle: u64) -> HostReply {
    release_global_handle(owner, handle, |t| &mut t.compiled_exprs)
}

pub(crate) fn evaluate_cx_eval_expr(
    owner: HandleOwner,
    handle: u64,
    EvalCompiledExprReq { expr_handle, fallback }: EvalCompiledExprReq,
) -> Result<HostReply<CompiledExprValue>, Error> {
    let cx = borrow_evaluate_cx(handle)?;
    let expr = GLOBAL_HANDLES.lock().compiled_exprs.get(owner, expr_handle).cloned();
    let result = match (expr.as_deref(), fallback) {
        (Some(EngineCompiledExpr::F32(prop)), CompiledExprValue::F32(fb)) => {
            CompiledExprValue::F32(eval_property_value(prop, cx.parameters, fb))
        }
        (Some(EngineCompiledExpr::Color(prop)), CompiledExprValue::Color(fb)) => {
            let fallback_color = to_color(fb)?;
            CompiledExprValue::Color(from_color(eval_property_value(prop, cx.parameters, fallback_color)))
        }
        (Some(EngineCompiledExpr::Vec2(prop)), CompiledExprValue::Vec2(fb)) => {
            let [x, y] = eval_property_value(prop, cx.parameters, [fb.x, fb.y]);
            CompiledExprValue::Vec2(WireVec2 { x, y })
        }
        _ => fallback,
    };
    HostReply::wire(&result)
}

// Style extension members

pub(crate) struct HostMemberValue {
    owner: HandleOwner,
    pub(crate) registration_id: u64,
    pub(crate) value_handle: u64,
    target: Arc<GuestTarget>,
}

impl Drop for HostMemberValue {
    fn drop(&mut self) {
        if process_exit::exiting() || self.value_handle == 0 {
            return;
        }
        crate::host::export::catch_and_log(|| {
            let _ = self.target.notify(guest::MemberDestroyValue, self.value_handle, &());
        });
    }
}

struct PluginStyleMember {
    owner: HandleOwner,
    registration_id: u64,
    name: Box<str>,
    place: Place,
    target: Arc<GuestTarget>,
}

impl ErasedMember for PluginStyleMember {
    fn name(&self) -> &str {
        &self.name
    }

    fn place(&self) -> Place {
        self.place
    }

    fn parse(
        &self,
        value: &Convertible<'_>,
        functions: &Arc<Functions>,
    ) -> Result<Arc<dyn Any + Send + Sync>, ConversionError> {
        self.parse_with_dependencies(value, functions).map(|(parsed, _)| parsed)
    }

    fn parse_with_dependencies(
        &self,
        value: &Convertible<'_>,
        functions: &Arc<Functions>,
    ) -> Result<(Arc<dyn Any + Send + Sync>, Dependency), ConversionError> {
        let json = value_to_json(&value.to_owned_value()).to_string();
        let mut cx = HostExprCompileCx { functions, dependencies: Dependency::NONE };
        let scope = CallScope::enter();
        let compile_cx = scope.register(BorrowedEntry::ExprCompileCx(core::ptr::from_mut(&mut cx).cast()));
        let value_handle = self
            .target
            .invoke_wire(&scope, guest::MemberParse, self.registration_id, &compile_cx, json.as_bytes())
            .map_err(|err| ConversionError::new(err.message().to_owned()))?;
        drop(scope);
        let parsed: Arc<dyn Any + Send + Sync> = Arc::new(HostMemberValue {
            owner: self.owner,
            registration_id: self.registration_id,
            value_handle,
            target: Arc::clone(&self.target),
        });
        Ok((parsed, cx.dependencies))
    }
}

pub(crate) fn register_member(
    owner: HandleOwner,
    desc: desc::MemberDesc,
    payload: &[u8],
) -> Result<HostReply<u64>, Error> {
    if !is_extension_member(&desc.name) {
        return Err(Error::invalid_argument(format!(
            "extension member name '{}' must have the form `<namespace>:<name>`",
            desc.name
        )));
    }
    let place = match desc.place {
        desc::MemberPlace::Root => Place::Root,
        desc::MemberPlace::Layer => Place::Layer,
    };
    let registration_id = next_handle();
    let target = parse_registration_target(owner, payload, registration_id, true)?;
    let name_box: Box<str> = Box::from(desc.name);

    let place_str = match place {
        Place::Root => "root",
        Place::Layer => "layer",
    };
    with_registration(|builder, staged| {
        if builder.has_member(place, &name_box) || staged.has_member(place, &name_box) {
            return Err(Error::new(
                ErrorKind::AlreadyExists,
                format!("{place_str} member {name_box} is already registered"),
            ));
        }
        Ok(())
    })?;

    Ok(HostReply::wire(&registration_id)?.with_on_commit(move || {
        with_registration(|builder, staged| {
            if builder.has_member(place, &name_box) || staged.has_member(place, &name_box) {
                return Err(Error::new(
                    ErrorKind::AlreadyExists,
                    format!("{place_str} member {name_box} is already registered"),
                ));
            }
            let member = Arc::new(PluginStyleMember {
                owner,
                registration_id,
                name: name_box,
                place,
                target: Arc::clone(&target),
            });
            target.accept();
            staged.stage_member(member, target);
            Ok(())
        })
    }))
}

pub(super) fn members(owner: HandleOwner, entries: &mln_style::member::Members) -> MemberValues {
    entries
        .values::<HostMemberValue>()
        .filter(|(_, v)| v.owner == owner)
        .map(|(name, v)| {
            (name.to_owned(), MemberValueRef { registration_id: v.registration_id, value_handle: v.value_handle })
        })
        .collect()
}

fn style_snapshot(owner: HandleOwner, style: &Style) -> StyleSnapshot {
    let infos: Vec<StyleViewLayerInfo> = style
        .layers()
        .map(|layer| {
            let style = layer.style();
            let base = style.base();
            StyleViewLayerInfo {
                members: members(owner, base.members()),
                id: layer.id().to_owned(),
                layer_type: style.type_name().to_owned(),
                source: (!base.source.is_empty()).then(|| base.source.clone()),
                source_layer: (!base.source_layer.is_empty()).then(|| base.source_layer.clone()),
                visible: base.visibility != VisibilityType::None,
                min_zoom: base.min_zoom as f32,
                max_zoom: base.max_zoom as f32,
            }
        })
        .collect();
    StyleSnapshot { members: members(owner, style.members()), layers: infos }
}

// Feature transforms

struct PluginFeatureTransform {
    owner: HandleOwner,
    registration_id: u64,
    name: Box<str>,
    target: Arc<GuestTarget>,
}

impl FeatureTransformer for PluginFeatureTransform {
    fn name(&self) -> &str {
        &self.name
    }

    fn plan(&self, style: &Style, plan: &mut TransformPlanner) {
        let scope = CallScope::enter();
        let style_view = style_snapshot(self.owner, style);
        let plan_handle = scope.register(BorrowedEntry::TransformPlanner(core::ptr::from_mut(plan)));
        let req = (style_view, plan_handle);
        let _ = self.target.invoke_wire(&scope, guest::FeatureTransformPlan, self.registration_id, &req, &[]);
        drop(scope);
    }

    fn transform(&self, cx: &mut TransformContext<'_>, out: &mut TransformEdits) -> Result<(), StyleError> {
        let scope = CallScope::enter();
        let cx_handle = scope.register(BorrowedEntry::TransformContext(core::ptr::from_mut(cx).cast()));
        let builder_handle = scope.register(BorrowedEntry::TransformEdits(core::ptr::from_mut(out)));
        let req = (cx_handle, builder_handle);
        let res = self.target.invoke_wire(&scope, guest::FeatureTransformRun, self.registration_id, &req, &[]);
        drop(scope);
        res.map_err(|err| StyleError::failed(err.message().to_owned()))
    }
}

pub(crate) fn register_feature_transform(
    owner: HandleOwner,
    desc: desc::FeatureTransformDesc,
    payload: &[u8],
) -> Result<HostReply<u64>, Error> {
    if desc.name.is_empty() {
        return Err(Error::invalid_argument("feature transform name must not be empty"));
    }
    let registration_id = next_handle();
    let target = parse_registration_target(owner, payload, registration_id, true)?;
    let name_box: Box<str> = Box::from(desc.name);

    with_registration(|builder, staged| {
        if builder.has_feature_transform(&name_box) || staged.has_feature_transform(&name_box) {
            return Err(Error::new(
                ErrorKind::AlreadyExists,
                format!("feature transform '{name_box}' is already registered"),
            ));
        }
        Ok(())
    })?;

    Ok(HostReply::wire(&registration_id)?.with_on_commit(move || {
        with_registration(|builder, staged| {
            if builder.has_feature_transform(&name_box) || staged.has_feature_transform(&name_box) {
                return Err(Error::new(
                    ErrorKind::AlreadyExists,
                    format!("feature transform '{name_box}' is already registered"),
                ));
            }
            let transform = Arc::new(PluginFeatureTransform {
                owner,
                registration_id,
                name: name_box,
                target: Arc::clone(&target),
            });
            target.accept();
            staged.stage_feature_transform(transform, target);
            Ok(())
        })
    }))
}

fn borrow_transform_planner(handle: &mut ExclusiveHandle) -> Result<&mut TransformPlanner, Error> {
    match lookup_borrowed(handle.id()) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous `FeatureTransformPlan` call.
        Some(BorrowedEntry::TransformPlanner(ptr)) => Ok(unsafe { &mut *ptr }),
        _ => Err(Error::invalid_argument(format!("invalid transform_plan handle {}", handle.id()))),
    }
}

fn borrow_transform_cx<'a>(handle: &'a mut ExclusiveHandle) -> Result<&'a mut TransformContext<'a>, Error> {
    match lookup_borrowed(handle.id()) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous `FeatureTransformRun` call.
        Some(BorrowedEntry::TransformContext(ptr)) => Ok(unsafe { &mut *ptr.cast::<TransformContext<'a>>() }),
        _ => Err(Error::invalid_argument(format!("invalid transform_cx handle {}", handle.id()))),
    }
}

fn borrow_transform_edits(handle: &mut ExclusiveHandle) -> Result<&mut TransformEdits, Error> {
    match lookup_borrowed(handle.id()) {
        // SAFETY: borrowed handle is valid for the enclosing synchronous `FeatureTransformRun` call.
        Some(BorrowedEntry::TransformEdits(ptr)) => Ok(unsafe { &mut *ptr }),
        _ => Err(Error::invalid_argument(format!("invalid transform_builder handle {}", handle.id()))),
    }
}

pub(crate) fn transform_plan_attach(
    handle: &mut ExclusiveHandle,
    TransformPlanAttachReq { target_layer, aux, empty_aux }: TransformPlanAttachReq,
    payload: &[u8],
) -> Result<HostReply, Error> {
    let plan = borrow_transform_planner(handle)?;
    let aux_ref = match &aux {
        WireTransformAux::None => AuxRef::None,
        WireTransformAux::Layer(id) => AuxRef::Layer(id.as_str()),
        WireTransformAux::Source { source, source_layer } => {
            AuxRef::Source { source: source.as_str(), source_layer: source_layer.as_str() }
        }
    };
    let empty_aux = match empty_aux {
        WireEmptyAux::PassThrough => EmptyAuxBehavior::PassThrough,
        WireEmptyAux::Run => EmptyAuxBehavior::Run,
    };
    plan.attach(&target_layer, aux_ref, payload, empty_aux);
    Ok(HostReply::empty())
}

fn from_wire_feature_type(ft: WireFeatureType) -> FeatureType {
    match ft {
        WireFeatureType::Unknown => FeatureType::Unknown,
        WireFeatureType::Point => FeatureType::Point,
        WireFeatureType::LineString => FeatureType::LineString,
        WireFeatureType::Polygon => FeatureType::Polygon,
    }
}

pub(crate) fn transform_cx_info(handle: &mut ExclusiveHandle) -> Result<HostReply<TransformCxInfoReply>, Error> {
    let cx = borrow_transform_cx(handle)?;
    let reply = TransformCxInfoReply {
        tile_id: from_overscaled_tile_id(cx.tile_id()),
        zoom: cx.zoom(),
        feature_count: u32::try_from(cx.feature_count()).unwrap_or(u32::MAX),
        aux_feature_count: u32::try_from(cx.aux_feature_count()).unwrap_or(u32::MAX),
    };
    HostReply::wire_with_payload(&reply, cx.config().to_vec())
}

pub(crate) fn transform_cx_load_feature(
    handle: &mut ExclusiveHandle,
    U32Req { value }: U32Req,
) -> Result<HostReply<WireTransformFeatureInfo>, Error> {
    let cx = borrow_transform_cx(handle)?;
    let meta = cx.load_feature(value as usize).map_err(|err| Error::invalid_argument(err.to_string()))?;
    let reply = WireTransformFeatureInfo {
        feature_index: u32::try_from(meta.feature_index).unwrap_or(u32::MAX),
        feature_type: wire_feature_type_from_plugin(from_feature_type(meta.feature_type)),
        ring_count: u32::try_from(meta.ring_count).unwrap_or(u32::MAX),
        id: from_identifier(meta.id).map(wire_feature_id_from_plugin),
        bounds: meta.bounds,
    };
    HostReply::wire(&reply)
}

pub(crate) fn transform_cx_feature_ring(
    handle: &mut ExclusiveHandle,
    U32Req { value }: U32Req,
) -> Result<HostReply, Error> {
    let cx = borrow_transform_cx(handle)?;
    let Some(ring) = cx.feature_ring(value as usize) else {
        return Err(Error::new(ErrorKind::NotFound, format!("feature ring {value} out of range")));
    };
    let pairs: Vec<[i16; 2]> = ring.iter().map(|p| [p.x, p.y]).collect();
    Ok(HostReply::payload(pod::encode_i16_pairs(&pairs)))
}

pub(crate) fn transform_cx_load_aux_feature(
    handle: &mut ExclusiveHandle,
    U32Req { value }: U32Req,
) -> Result<HostReply<WireTransformFeatureInfo>, Error> {
    let cx = borrow_transform_cx(handle)?;
    let meta = cx.load_aux_feature(value as usize).map_err(|err| Error::invalid_argument(err.to_string()))?;
    let reply = WireTransformFeatureInfo {
        feature_index: u32::try_from(meta.feature_index).unwrap_or(u32::MAX),
        feature_type: wire_feature_type_from_plugin(from_feature_type(meta.feature_type)),
        ring_count: u32::try_from(meta.ring_count).unwrap_or(u32::MAX),
        id: from_identifier(meta.id).map(wire_feature_id_from_plugin),
        bounds: meta.bounds,
    };
    HostReply::wire(&reply)
}

pub(crate) fn transform_cx_aux_feature_ring(
    handle: &mut ExclusiveHandle,
    U32Req { value }: U32Req,
) -> Result<HostReply, Error> {
    let cx = borrow_transform_cx(handle)?;
    let Some(ring) = cx.aux_feature_ring(value as usize) else {
        return Err(Error::new(ErrorKind::NotFound, format!("aux feature ring {value} out of range")));
    };
    let pairs: Vec<[i16; 2]> = ring.iter().map(|p| [p.x, p.y]).collect();
    Ok(HostReply::payload(pod::encode_i16_pairs(&pairs)))
}

pub(crate) fn transform_builder_drop_feature(
    handle: &mut ExclusiveHandle,
    U32Req { value }: U32Req,
) -> Result<HostReply, Error> {
    let out = borrow_transform_edits(handle)?;
    out.drop_feature(value as usize).map_err(|err| Error::invalid_argument(err.to_string()))?;
    Ok(HostReply::empty())
}

pub(crate) fn transform_builder_replace_geometry(
    handle: &mut ExclusiveHandle,
    TransformBuilderReplaceGeometryReq { feature_index, feature_type, ring_lengths }: TransformBuilderReplaceGeometryReq,
    payload: &[u8],
) -> Result<HostReply, Error> {
    let out = borrow_transform_edits(handle)?;
    let pairs = pod::decode_i16_pairs(payload)?;
    let mut rings = Vec::with_capacity(ring_lengths.len());
    let mut offset = 0usize;
    for len in ring_lengths {
        let len = len as usize;
        let end = offset.checked_add(len).ok_or_else(|| Error::invalid_argument("ring point count overflow"))?;
        let slice = pairs
            .get(offset..end)
            .ok_or_else(|| Error::invalid_argument("replace_geometry payload shorter than ring_lengths"))?;
        rings.push(slice.iter().map(|&[x, y]| Point::new(x, y)).collect());
        offset = end;
    }
    if offset != pairs.len() {
        return Err(Error::invalid_argument("replace_geometry payload has trailing points"));
    }
    out.replace_geometry(feature_index as usize, from_wire_feature_type(feature_type), GeometryCollection::from(rings))
        .map_err(|err| Error::invalid_argument(err.to_string()))?;
    Ok(HostReply::empty())
}
