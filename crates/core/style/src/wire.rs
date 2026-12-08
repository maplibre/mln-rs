// Layers' style data and their expressions in the `mln_wire`
// encoding, for a tile worker in another wasm instance (mln_engine's
// tile/worker_codec).
//
// A layer's style data crosses as its type's name and its serialized style
// value (`mln_style::feature::Value`), and the reading side resolves the name
// against the `StyleRegistry` in its context (`mln_wire::Context`) and
// converts the value back via the existing style parser. An expression crosses
// as its expected type and serialized value (plus a small special case for
// `FormatSectionOverride`, which has no style JSON form), and re-parses
// against the functions in the reader's context. This avoids compiling binary
// `Wire` encoders and decoders for every expression AST form and style
// property set.
//
// Layers and expressions cross once per pair of sides, then by key
// (mln_wire::shared): every tile's layout job has the same layers, and the
// buckets a worker sends back refer to the layers' expressions through their
// binders.

use std::sync::Arc;

use mln_wire::shared::{self, Kind};
use mln_wire::{Reader, Wire, Writer};

use crate::StyleRegistry;
use crate::color::Color;
use crate::conversion::Convertible;
use crate::expression::{
    Expr, FormatSectionOverride, Functions, GlobalStateMap, OverrideDefault, ParsingContext, Type,
};
use crate::feature::Value;
use crate::layer::{ErasedLayerStyle, deserialize_layer_style, serialize_style};
use crate::types::VisibilityType;

/// The `shared::Kind` of layers' style data.
pub struct SharedLayer;

impl Kind for SharedLayer {
    type Value = dyn ErasedLayerStyle;

    fn write(style: &dyn ErasedLayerStyle, w: &mut Writer<'_>) {
        mln_wire::write_str(w, style.info().name);
        serialize_style(style, false).write(w);
        (style.base().visibility == VisibilityType::None).write(w);
    }

    fn read(r: &mut Reader<'_>) -> Option<Arc<dyn ErasedLayerStyle>> {
        let name = mln_wire::read_str(r)?;
        let (layer_type, functions) = match r.context::<StyleRegistry>() {
            None => {
                return r.fail(crate::error::diag_str!(
                    "invalid wire",
                    "a layer without a registry to resolve its type against"
                ));
            }
            Some(registry) => match registry.layer_type(name) {
                Some(layer_type) => (layer_type, Arc::clone(registry.functions())),
                None => return r.fail(crate::error::diag_str!("invalid wire", "unknown layer type")),
            },
        };
        let value = Value::read(r)?;
        let visibility_none = bool::read(r)?;
        match deserialize_layer_style(&functions, layer_type, &Convertible::from(&value), visibility_none) {
            Ok(style) => Some(style),
            Err(_) => r.fail(crate::error::diag_str!("invalid wire", "invalid layer style")),
        }
    }
}

/// Writes an [`Expr`] as its expected type and serialized style value (or the
/// internal `FormatSectionOverride` payload).
pub(crate) fn write_expr(expression: &Expr, w: &mut Writer<'_>) {
    if let Some(fso) = expression.as_format_section_override() {
        mln_wire::write_tag(w, 1);
        mln_wire::write_str(w, fso.property_name());
        match fso.default_value() {
            OverrideDefault::Constant(color) => {
                mln_wire::write_tag(w, 0);
                color.write(w);
            }
            OverrideDefault::Expression { expression, captured_global_state } => {
                mln_wire::write_tag(w, 1);
                shared::write::<SharedExpression>(expression, w);
                captured_global_state.write(w);
            }
        }
        return;
    }
    mln_wire::write_tag(w, 0);
    expression.ty().write(w);
    expression.serialize().write(w);
}

/// Reads an [`Expr`] written by [`write_expr`].
pub(crate) fn read_expr(r: &mut Reader<'_>) -> Option<Expr> {
    match r.tag()? {
        0 => {
            let expected = Type::read(r)?;
            let value = Value::read(r)?;
            let functions: Arc<Functions> = if let Some(registry) = r.context::<StyleRegistry>() {
                Arc::clone(registry.functions())
            } else if let Some(functions) = r.context::<Functions>() {
                Arc::new(functions.clone())
            } else {
                return r.fail(crate::error::diag_str!(
                    "invalid wire",
                    "an expression without functions to resolve it against"
                ));
            };
            let mut ctx = ParsingContext::with_expected(&functions, expected);
            match ctx.parse_expression(&Convertible::from(&value), None) {
                Some(expr) => Some(expr),
                None => r.fail(crate::error::diag_str!("invalid wire", "invalid expression")),
            }
        }
        1 => {
            let property_name = String::read(r)?;
            let default_value = match r.tag()? {
                0 => OverrideDefault::Constant(Color::read(r)?),
                1 => {
                    let expression = shared::read::<SharedExpression>(r)?;
                    let captured_global_state = Option::<Arc<GlobalStateMap>>::read(r)?;
                    OverrideDefault::Expression { expression, captured_global_state }
                }
                _ => return r.fail_tag(),
            };
            Some(FormatSectionOverride::new_expr(default_value, property_name))
        }
        _ => r.fail_tag(),
    }
}

/// The `shared::Kind` of the expressions behind `Arc`s.
pub struct SharedExpression;

impl Kind for SharedExpression {
    type Value = Expr;

    fn write(expression: &Expr, w: &mut Writer<'_>) {
        write_expr(expression, w);
    }

    fn read(r: &mut Reader<'_>) -> Option<Arc<Expr>> {
        read_expr(r).map(Arc::new)
    }
}

/// `#[wire(with)]` for an `Option<Arc<Expr>>`, by key.
pub(crate) mod optional_expression {
    use super::{Arc, Expr, Reader, SharedExpression, Writer, shared};

    #[expect(clippy::ref_option, reason = "`#[wire(with)]` passes the field by reference")]
    pub(crate) fn write(expression: &Option<Arc<Expr>>, w: &mut Writer<'_>) {
        shared::write_option::<SharedExpression>(expression.as_ref(), w);
    }

    #[expect(clippy::option_option, reason = "a read that can fail, of an `Option`")]
    pub(crate) fn read(r: &mut Reader<'_>) -> Option<Option<Arc<Expr>>> {
        shared::read_option::<SharedExpression>(r)
    }
}

#[cfg(test)]
#[path = "wire_test.rs"]
mod tests;
