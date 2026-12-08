//! Style extension members, compiled camera/zoom expressions, and shared-target
//! routers (`HOST_OP_REGISTER_MEMBER`, `HOST_OP_REGISTER_ROUTER`,
//! `HOST_OP_EXPR_COMPILE`, `HOST_OP_STYLE_VIEW_*`, `HOST_OP_ROUTES_*`).

use std::any::Any;
use std::sync::Arc;

use mln_engine::layer::dynamic::DynamicEvaluatedLayer;
use mln_engine::layer::{Router, Routes};
use mln_plugin_abi::json::{MemberDescJson, MemberPlaceJson, RouterDescJson};
use mln_plugin_abi::pod::{MemberParseReqPod, RouterRouteReqPod};
use mln_plugin_abi::wire::{
    CompiledExprKind, CompiledExprValue, EvalCompiledExprReq, ExprCompileReq, MemberValueRef, OptionalMemberValueReply,
    RoutesRouteReq, RoutesTargetReq, StyleViewLayerMemberReq, WireVec2,
};
use mln_plugin_abi::{GuestOp, decode_descriptor, decode_descriptor_or_default, pod};
use mln_style::Style;
use mln_style::color::Color;
use mln_style::conversion::{Convertible, Error as ConversionError};
use mln_style::expression::{Dependency, EvaluationContext, Functions, ValueConverter};
use mln_style::layer::ErasedLayerStyle;
use mln_style::member::{ErasedMember, Members, Place, is_extension_member};
use mln_style::property::convert::convert_property_value;
use mln_style::property::value::PropertyValue;

use crate::error::Error;
use crate::plugin_host::context::borrow_evaluate_cx;
use crate::plugin_host::resources::to_channel_type;
use crate::plugin_host::{
    BorrowedEntry, BorrowedKind, CallScope, GLOBAL_HANDLES, GlobalHandleKind, GuestTarget, HandleOwner, HostReply,
    abi_error, borrow_ptr, decode_name_req, decode_req, eval_pv, from_color, insert_global_reply, next_handle,
    parse_registration_target, to_color, with_registration,
};
use crate::process_exit;

// ---------------------------------------------------------------------------
// Compiled expressions
// ---------------------------------------------------------------------------

pub(crate) enum HostCompiledExpr {
    F32(PropertyValue<f32>),
    Color(PropertyValue<Color>),
    Vec2(PropertyValue<[f32; 2]>),
}

pub(crate) struct HostExprCompileCx<'a> {
    functions: &'a Arc<Functions>,
    dependencies: Dependency,
}

fn compile_prop<T>(
    convertible: &Convertible<'_>,
    functions: &Arc<Functions>,
) -> Result<(PropertyValue<T>, Dependency), Error>
where
    T: mln_style::conversion::Converter + ValueConverter + Clone,
{
    let mut error = ConversionError::default();
    let Some(prop) = convert_property_value::<T>(convertible, &mut error, false, false, T::INTERPOLATED, functions)
    else {
        return Err(Error::invalid_argument(error.message));
    };
    let deps = match &prop {
        PropertyValue::Expression(expr) => expr.dependencies(),
        PropertyValue::Undefined | PropertyValue::Constant(_) => Dependency::NONE,
    };
    Ok((prop, deps))
}

fn borrow_compile_cx<'a>(handle: u64) -> Result<&'a mut HostExprCompileCx<'a>, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous `MemberParse` call.
    Ok(unsafe { &mut *borrow_ptr(handle, BorrowedKind::ExprCompileCx)?.cast::<HostExprCompileCx<'a>>() })
}

pub(crate) fn expr_compile(
    owner: HandleOwner,
    handle: u64,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let cx = borrow_compile_cx(handle)?;
    let ExprCompileReq { kind } = decode_req(req)?;
    let json_str = core::str::from_utf8(payload)
        .map_err(|_| crate::error::c_err!(InvalidArgument, "expression JSON must be valid UTF-8"))?;
    let value = mln_style::conversion::json_write::parse_borrowed(json_str)
        .map_err(|err| crate::error::c_fmt!(InvalidArgument, "invalid JSON: {err}"))?;
    let convertible = Convertible::from(&value);
    let (compiled, deps) = match kind {
        CompiledExprKind::F32 => {
            let (prop, deps) = compile_prop::<f32>(&convertible, cx.functions)?;
            (HostCompiledExpr::F32(prop), deps)
        }
        CompiledExprKind::Color => {
            let (prop, deps) = compile_prop::<Color>(&convertible, cx.functions)?;
            (HostCompiledExpr::Color(prop), deps)
        }
        CompiledExprKind::Vec2 => {
            let (prop, deps) = compile_prop::<[f32; 2]>(&convertible, cx.functions)?;
            (HostCompiledExpr::Vec2(prop), deps)
        }
    };
    cx.dependencies |= deps;
    insert_global_reply(owner, GlobalHandleKind::CompiledExpr, Arc::new(compiled), out);
    Ok(())
}

pub(crate) fn evaluate_cx_eval_expr(
    owner: HandleOwner,
    handle: u64,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let cx = borrow_evaluate_cx(handle)?;
    let EvalCompiledExprReq { expr_handle, fallback } = decode_req(req)?;
    let expr =
        GLOBAL_HANDLES.lock().get::<Arc<HostCompiledExpr>>(owner, expr_handle, GlobalHandleKind::CompiledExpr).cloned();
    let context = EvaluationContext::new(cx.parameters.zoom())
        .with_global_state(cx.parameters.global_state.as_deref())
        .with_camera(cx.parameters.camera)
        .with_canonical_tile_id(cx.parameters.canonical.as_ref());
    let result = match (expr.as_deref(), fallback) {
        (Some(HostCompiledExpr::F32(prop)), CompiledExprValue::F32(fb)) => {
            CompiledExprValue::F32(eval_pv(prop, &context, fb))
        }
        (Some(HostCompiledExpr::Color(prop)), CompiledExprValue::Color(fb)) => {
            let fallback_color = to_color(fb)?;
            CompiledExprValue::Color(from_color(eval_pv(prop, &context, fallback_color)))
        }
        (Some(HostCompiledExpr::Vec2(prop)), CompiledExprValue::Vec2(fb)) => {
            let [x, y] = eval_pv(prop, &context, [fb.x, fb.y]);
            CompiledExprValue::Vec2(WireVec2 { x, y })
        }
        _ => fallback,
    };
    out.set_wire(&result)
}

// ---------------------------------------------------------------------------
// Style extension members
// ---------------------------------------------------------------------------

pub(crate) struct HostMemberValue {
    pub(crate) registration_id: u64,
    pub(crate) value_handle: u64,
    target: Arc<GuestTarget>,
}

impl Drop for HostMemberValue {
    fn drop(&mut self) {
        if process_exit::exiting() || self.value_handle == 0 {
            return;
        }
        crate::export::catch_and_log(|| {
            let _ = self.target.invoke_isolated_void(GuestOp::MemberDestroyValue, self.value_handle, &[], &[]);
        });
    }
}

struct PluginStyleMember {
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
        let style_val = mln_style::member::to_value(value);
        let json = mln_style::conversion::json_write::value_to_string(&style_val);
        let mut cx = HostExprCompileCx { functions, dependencies: Dependency::NONE };
        let scope = CallScope::enter();
        let compile_cx = scope.register(BorrowedEntry::mut_ptr(BorrowedKind::ExprCompileCx, &raw mut cx));
        let req = MemberParseReqPod { compile_cx }.to_bytes();
        let value_handle = self
            .target
            .invoke_scoped_with(
                &scope,
                GuestOp::MemberParse,
                self.registration_id,
                &req,
                json.as_bytes(),
                |reply, _| pod::decode_u64(reply).map_err(abi_error),
            )
            .map_err(|err| ConversionError::new(err.message().to_owned()))?;
        drop(scope);
        let parsed: Arc<dyn Any + Send + Sync> = Arc::new(HostMemberValue {
            registration_id: self.registration_id,
            value_handle,
            target: Arc::clone(&self.target),
        });
        Ok((parsed, cx.dependencies))
    }
}

fn ensure_member_available(
    builder: &mln_engine::RegistryBuilder,
    staged: &crate::plugin_host::StagedLoad,
    place: Place,
    name: &str,
) -> Result<(), Error> {
    if builder.has_member(place, name) || staged.has_member(place, name) {
        #[cfg(target_family = "wasm")]
        return Err(crate::error::c_err!(AlreadyExists, "member is already registered"));
        #[cfg(not(target_family = "wasm"))]
        {
            let place_str = match place {
                Place::Root => "root",
                Place::Layer => "layer",
            };
            return Err(crate::error::c_fmt!(AlreadyExists, "{place_str} member {name} is already registered"));
        }
    }
    Ok(())
}

#[inline(never)]
pub(crate) fn register_member(
    owner: HandleOwner,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let desc: MemberDescJson = decode_descriptor(req).map_err(abi_error)?;
    if !is_extension_member(&desc.name) {
        return Err(crate::error::c_fmt!(
            InvalidArgument,
            "extension member name '{}' must have the form `<namespace>:<name>`",
            desc.name
        ));
    }
    let place = match desc.place {
        MemberPlaceJson::Root => Place::Root,
        MemberPlaceJson::Layer => Place::Layer,
    };
    let registration_id = next_handle();
    let target = parse_registration_target(owner, payload, registration_id, true)?;
    let name_box: Box<str> = Box::from(desc.name);

    with_registration(|builder, staged| ensure_member_available(builder, staged, place, &name_box))?;

    out.set_u64_pod(registration_id);
    out.set_on_commit(move || {
        with_registration(|builder, staged| {
            ensure_member_available(builder, staged, place, &name_box)?;
            let member =
                Arc::new(PluginStyleMember { registration_id, name: name_box, place, target: Arc::clone(&target) });
            target.accept();
            staged.stage_member(member, target);
            Ok(())
        })
    });
    Ok(())
}

#[inline(never)]
fn reply_member(members: &Members, name: &str, out: &mut HostReply) -> Result<(), Error> {
    let value = members
        .get_by_name::<HostMemberValue>(name)
        .map(|v| MemberValueRef { registration_id: v.registration_id, value_handle: v.value_handle });
    out.set_wire(&OptionalMemberValueReply { value })
}

pub(crate) fn evaluated_layer_member(
    layer: &DynamicEvaluatedLayer,
    req: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let name = decode_name_req(req)?;
    reply_member(layer.style.base().members(), &name, out)
}

// ---------------------------------------------------------------------------
// Shared-target routers
// ---------------------------------------------------------------------------

struct PluginTargetRouter {
    registration_id: u64,
    target: Arc<GuestTarget>,
}

impl Router for PluginTargetRouter {
    fn route(&self, style: &Style, routes: &mut Routes) {
        let scope = CallScope::enter();
        let style_view = scope.register(BorrowedEntry::const_ptr(BorrowedKind::StyleView, core::ptr::from_ref(style)));
        let routes_handle = scope.register(BorrowedEntry::mut_ptr(BorrowedKind::Routes, core::ptr::from_mut(routes)));
        let req = RouterRouteReqPod { style_view, routes: routes_handle }.to_bytes();
        let _ = self.target.invoke_scoped_void(&scope, GuestOp::RouterRoute, self.registration_id, &req, &[]);
        drop(scope);
    }
}

#[inline(never)]
pub(crate) fn register_router(
    owner: HandleOwner,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let _desc: RouterDescJson = decode_descriptor_or_default(req).map_err(abi_error)?;
    let registration_id = next_handle();
    let target = parse_registration_target(owner, payload, registration_id, true)?;
    with_registration(|_, _| Ok(()))?;
    out.set_u64_pod(registration_id);
    out.set_on_commit(move || {
        with_registration(|_, staged| {
            let router = Arc::new(PluginTargetRouter { registration_id, target: Arc::clone(&target) });
            target.accept();
            staged.stage_router(router, target);
            Ok(())
        })
    });
    Ok(())
}

pub(crate) fn borrow_style_view<'a>(handle: u64) -> Result<&'a Style, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous `RouterRoute` call.
    Ok(unsafe { &*borrow_ptr(handle, BorrowedKind::StyleView)?.cast::<Style>() })
}

pub(crate) fn borrow_routes<'a>(handle: u64) -> Result<&'a mut Routes, Error> {
    // SAFETY: borrowed handle is valid for the enclosing synchronous `RouterRoute` call.
    Ok(unsafe { &mut *borrow_ptr(handle, BorrowedKind::Routes)?.cast::<Routes>() })
}

pub(crate) fn style_view_layers(style: &Style, out: &mut HostReply) -> Result<(), Error> {
    let mut ids = Vec::new();
    for layer in style.layers() {
        ids.push(layer.id().to_owned());
    }
    out.set_wire(&ids)
}

pub(crate) fn style_view_root_member(style: &Style, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let name = decode_name_req(req)?;
    reply_member(style.members(), &name, out)
}

pub(crate) fn style_view_layer_member(style: &Style, req: &[u8], out: &mut HostReply) -> Result<(), Error> {
    let StyleViewLayerMemberReq { layer_index, name } = decode_req(req)?;
    if let Some(layer) = style.layers().nth(layer_index as usize) {
        reply_member(layer.members(), &name, out)
    } else {
        out.set_none_wire();
        Ok(())
    }
}

pub(crate) fn routes_target(routes: &mut Routes, req: &[u8]) -> Result<(), Error> {
    let RoutesTargetReq { name, channel_type, max_scale } = decode_req(req)?;
    let kind = to_channel_type(channel_type);
    if let Some(scale) = max_scale {
        if !scale.is_finite() {
            return Err(crate::error::c_err!(InvalidArgument, "max_scale must be finite"));
        }
        let scale = if scale <= 0.0 { None } else { Some(scale) };
        routes.target_with_max_scale(&name, kind, scale);
    } else {
        routes.target(&name, kind);
    }
    Ok(())
}

pub(crate) fn routes_route(routes: &mut Routes, req: &[u8]) -> Result<(), Error> {
    let RoutesRouteReq { layer_id, target_name } = decode_req(req)?;
    routes.route(&layer_id, &target_name);
    Ok(())
}
