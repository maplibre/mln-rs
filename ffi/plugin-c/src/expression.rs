//! Memory-isolated Plugin ABI adapter for [`mln_plugin::ExpressionPlugin`].

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use mln_plugin::{
    CanonicalTileId, Error, ExprArg, ExprCamera, ExprEvalCx, ExprValue, ExpressionPlugin, LatLng, Result,
};
use mln_plugin_abi::json::{ExprFunctionDescJson, ExprOverloadDescJson};
use mln_plugin_abi::wire::{ExprEvalReply, ExprEvalReq, WireExprArg, WireExprValue};
use mln_plugin_abi::{GuestOp, HostOp};

use crate::convert::{
    abi_err, color_from_wire, color_to_wire, expr_capabilities_to_json, expr_params_to_json, expr_type_to_json,
};
use crate::transport::{GuestRegistration, GuestReply, HostClient};

struct ExprReg<P: ExpressionPlugin> {
    plugin: P,
}

impl<P: ExpressionPlugin> GuestRegistration for ExprReg<P> {
    fn invoke(
        &self,
        _host: HostClient,
        op: GuestOp,
        _handle: u64,
        request: &[u8],
        _payload: &[u8],
    ) -> Result<GuestReply> {
        if op != GuestOp::ExprEval {
            return Err(Error::unsupported("unsupported guest opcode for ExpressionPlugin"));
        }
        let req: ExprEvalReq = mln_plugin_abi::decode_wire(request).map_err(abi_err)?;
        let args: Vec<ExprArg<'_>> = req
            .args
            .iter()
            .map(|arg| match arg {
                WireExprArg::Null => ExprArg::Null,
                WireExprArg::Bool(b) => ExprArg::Bool(*b),
                WireExprArg::Number(n) => ExprArg::Number(*n),
                WireExprArg::String(s) => ExprArg::String(s.as_str()),
                WireExprArg::Color(c) => ExprArg::Color(color_from_wire(*c)),
                WireExprArg::ArrayJson(s) => ExprArg::ArrayJson(s.as_str()),
                WireExprArg::ObjectJson(s) => ExprArg::ObjectJson(s.as_str()),
            })
            .collect();
        let camera = req.camera.map(|c| ExprCamera {
            zoom: c.zoom,
            bearing: c.bearing,
            pitch: c.pitch,
            roll: c.roll,
            field_of_view: c.field_of_view,
            center: LatLng::new(c.center.latitude, c.center.longitude),
            center_altitude: c.center_altitude,
            viewport_width: c.viewport_width,
            viewport_height: c.viewport_height,
            meters_per_pixel: c.meters_per_pixel,
            is_globe: c.is_globe,
        });
        let tile = req.tile.map(|t| CanonicalTileId::new(t.z, t.x, t.y));
        let cx = ExprEvalCx { camera: camera.as_ref(), tile };

        let outcome = catch_unwind(AssertUnwindSafe(|| self.plugin.evaluate(req.overload_index as usize, &args, &cx)));
        let reply = match outcome {
            Ok(Ok(val)) => ExprEvalReply::Ok(match val {
                ExprValue::Null => WireExprValue::Null,
                ExprValue::Bool(b) => WireExprValue::Bool(b),
                ExprValue::Number(n) => WireExprValue::Number(n),
                ExprValue::String(s) => WireExprValue::String(s),
                ExprValue::Color(c) => WireExprValue::Color(color_to_wire(c)),
                ExprValue::Json(j) => WireExprValue::Json(j),
            }),
            Ok(Err(msg)) => ExprEvalReply::Err(msg),
            Err(_) => ExprEvalReply::Err("expression plugin panicked".to_owned()),
        };
        let bytes = mln_plugin_abi::encode_wire(&reply).map_err(abi_err)?;
        Ok(GuestReply::reply(bytes))
    }
}

pub(crate) fn register_expression<P: ExpressionPlugin>(host: HostClient, plugin: P) -> Result<()> {
    let overloads_sdk = plugin.overloads();
    let mut overloads = Vec::with_capacity(overloads_sdk.len());
    for desc in &overloads_sdk {
        overloads.push(ExprOverloadDescJson {
            params: expr_params_to_json(&desc.params)?,
            result: expr_type_to_json(&desc.result)?,
            capabilities: expr_capabilities_to_json(desc.capabilities)?,
        });
    }
    let desc = ExprFunctionDescJson { name: plugin.name().to_owned(), overloads };
    let desc_json = mln_plugin_abi::encode_json(&desc).map_err(abi_err)?;
    host.register(HostOp::RegisterExpression, &desc_json, Arc::new(ExprReg { plugin }))?;
    Ok(())
}
