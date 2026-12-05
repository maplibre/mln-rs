//! `trampolines.rs` of the exports: for the browser build, a function for
//! each callback typedef of the generated headers, with its signature, that
//! forwards its call to the JavaScript host's dispatcher (`crate::web`), as
//! the host can't put its own functions in the module's function table.
//!
//! A trampoline calls `dispatch(name, arguments)` with the typedef's name
//! and its arguments: integers of up to 32 bits, floats and addresses as
//! numbers, 64-bit integers as `BigInt`s, a function as its table index, and
//! a struct passed by value as the address of the parameter, which lives
//! until the dispatcher returns. `pointer(name)` gives a trampoline's
//! address by its typedef's name. tools/c-abi-gen writes the same for the
//! handwritten headers' callback typedefs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use mln_ffi_model::index::Index as Model;
use mln_ffi_model::schema::TypeKind;
use quote::{format_ident, quote};

use super::rust::{head, items as print, member_ident};
use super::signatures::{core_uses, note};
use super::types::RustItem;
use crate::emit::c_abi::{CType, Member};

/// How a trampoline hands a value of a C type to JavaScript.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Value {
    /// A number: an integer of up to 32 bits, or a float.
    Number,
    /// A `BigInt`: a 64-bit integer.
    BigInt,
    Bool,
    /// An address, a number.
    Pointer,
    /// A function's table index, a number.
    Function,
    /// A struct by value, as the address of the parameter.
    Struct,
}

/// The values of the C library's own types that the generated headers
/// name, which the model doesn't declare.
const PRIMITIVES: &[(&str, Value)] = &[
    ("mln_buffer_view", Value::Struct),
    ("mln_completion", Value::Struct),
    ("mln_delivery_queue", Value::BigInt),
    ("mln_diagnostic", Value::Struct),
    ("mln_status", Value::Number),
    ("mln_user_data_release", Value::Function),
    ("mln_wake", Value::Struct),
    ("mln_web_object", Value::Number),
];

/// `trampolines.rs` of the callbacks among `items`, the Rust items of every
/// generated header.
///
/// # Errors
///
/// When a callback has a parameter or result that a trampoline can't pass,
/// or the trampolines don't parse as Rust, which is the emitter's bug.
pub(crate) fn file(model: &Model<'_>, items: &[RustItem]) -> Result<String, String> {
    let values = values(model, items);
    let mut named = BTreeSet::new();
    let mut core = BTreeSet::new();
    let mut functions = Vec::new();
    let mut arms = Vec::new();
    for item in items {
        let RustItem::Callback { name, params, status } = item else { continue };
        let ident = format_ident!("{name}");
        let mut parameters = Vec::new();
        let mut arguments = Vec::new();
        for param in params {
            let argument = member_ident(&param.name);
            let ty = param.ty.rust();
            parameters.push(quote! { #argument: #ty });
            arguments.push(match value(&param.ty, &values).ok_or_else(|| unpassable(name, param))? {
                Value::Number | Value::BigInt | Value::Bool => quote! { JsValue::from(#argument) },
                Value::Pointer => quote! { JsValue::from(#argument as usize) },
                Value::Function => {
                    quote! { JsValue::from(#argument.map_or(0, |function| function as *const () as usize)) }
                }
                Value::Struct => quote! { JsValue::from(&raw const #argument as usize) },
            });
            note(&param.ty, &mut named, &mut core);
        }
        let call = quote! { dispatch(#name, &[#(#arguments),*]) };
        let (output, body) = if *status {
            named.insert("mln_status".to_owned());
            (quote! { -> mln_status }, quote! { #call.as_f64().unwrap_or(0.0) as mln_status })
        } else {
            (quote! {}, quote! { let _ = #call; })
        };
        let doc = format!(" `{name}`, forwarded to the host's dispatcher.");
        functions.push(quote! {
            #[doc = #doc]
            unsafe extern "C" fn #ident(#(#parameters),*) #output {
                #body
            }
        });
        arms.push(quote! { #name => Some(#ident as *const () as usize) });
    }
    let source = quote! {
        #(#functions)*

        /// The address of the trampoline of the callback typedef `name`: its
        /// index in the module's function table.
        pub(crate) fn pointer(name: &str) -> Option<usize> {
            match name {
                #(#arms,)*
                _ => None,
            }
        }
    };
    let file: syn::File = syn::parse2(source).map_err(|error| format!("the trampolines don't parse: {error}"))?;
    let mut uses = String::new();
    uses.push_str(&core_uses(&core));
    uses.push_str("use wasm_bindgen::JsValue;\n\n");
    if !named.is_empty() {
        let named: Vec<String> = named.into_iter().collect();
        let _ = writeln!(uses, "use crate::generated::types::{{{}}};", named.join(", "));
    }
    uses.push_str("use crate::web::dispatch;\n\n");
    Ok(format!(
        "{}{uses}{}",
        head(
            "For the browser build, a trampoline for each callback typedef of the generated headers, which forwards \
             its call to the JavaScript host's dispatcher: the host can't put its own functions in the module's \
             function table."
        ),
        print(file)
    ))
}

/// The error of a parameter that a trampoline can't pass.
fn unpassable(callback: &str, param: &Member) -> String {
    format!("`{callback}`'s `{}` is a {}, which a trampoline can't pass", param.name, param.ty.c())
}

/// The value of each typedef that the headers name: the model's types, its
/// objects' handles and the C library's primitives.
fn values<'a>(model: &'a Model<'_>, items: &'a [RustItem]) -> BTreeMap<&'a str, Value> {
    let mut values: BTreeMap<&str, Value> = PRIMITIVES.iter().copied().collect();
    for def in &model.api.types {
        if matches!(def.kind, TypeKind::Object { .. }) {
            values.insert(&def.c.name, Value::BigInt);
        }
    }
    let mut aliases = Vec::new();
    for item in items {
        match item {
            RustItem::Struct { name, .. } | RustItem::Opaque { name } => {
                values.insert(name, Value::Struct);
            }
            RustItem::Callback { name, .. } => {
                values.insert(name, Value::Function);
            }
            RustItem::Alias { name, ty } => aliases.push((name.as_str(), ty)),
            RustItem::Const { .. } | RustItem::Known { .. } => {}
        }
    }
    // An alias can name another, in any order.
    loop {
        let before = values.len();
        for (name, ty) in &aliases {
            if !values.contains_key(name)
                && let Some(value) = value(ty, &values)
            {
                values.insert(name, value);
            }
        }
        if values.len() == before {
            return values;
        }
    }
}

/// The value of `ty`, or `None` when a trampoline can't pass it.
fn value(ty: &CType, values: &BTreeMap<&str, Value>) -> Option<Value> {
    match ty {
        CType::Scalar(_, "u64" | "i64") => Some(Value::BigInt),
        CType::Scalar(_, "bool") => Some(Value::Bool),
        CType::Scalar(..) => Some(Value::Number),
        CType::Named(name) => values.get(name.as_str()).copied(),
        CType::Pointer { .. } => Some(Value::Pointer),
        CType::Array { .. } | CType::Void => None,
    }
}
