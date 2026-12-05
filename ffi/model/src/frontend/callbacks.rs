//! Callbacks, which hosts implement, and the registrations that carry them.

use proc_macro2::TokenStream;
use syn::{FnArg, Item, Pat, TraitItem, TypeParamBound};

use super::attrs::{self, CallbackArgs, Key, RegistrationArgs};
use super::items::{self, FieldsOf, counted, fields, type_doc};
use super::types::{self, TypeCx};
use super::{Context, Errors, Lowered, docs, forbid_cfg, no_generics, require_pub};
use crate::naming::snake;
use crate::schema::{Param, Pass, REGISTRATION_CALLBACK, TypeKind, TypeRef};

pub(super) fn callback(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    let args = CallbackArgs::parse(args).map_err(|error| errors.push(error)).ok();
    let Item::Trait(item) = item else {
        errors.at(item, "`#[ffi::callback]` is on a trait: `pub trait X: Send + Sync { fn call(&self, ..); }`");
        return None;
    };
    forbid_cfg(&item.attrs, errors);
    no_generics(&item.generics, errors);
    require_pub(&item.vis, &item.ident, "a callback", errors);
    attrs::helpers(&item.attrs, &[], "a callback", errors);
    let bound = |name: &str| {
        item.supertraits.iter().any(|bound| {
            matches!(bound, TypeParamBound::Trait(bound) if bound.path.segments.last().is_some_and(|last| last.ident == name))
        })
    };
    if !bound("Send") || !bound("Sync") {
        errors.at(&item.ident, "a callback is called from the library's threads: `pub trait X: Send + Sync`");
    }
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let methods: Vec<_> = item
        .items
        .iter()
        .filter_map(|member| {
            if let TraitItem::Fn(method) = member {
                Some(method)
            } else {
                errors.at(member, "a callback's trait holds its method only");
                None
            }
        })
        .collect();
    let [method] = methods.as_slice() else {
        errors.at(&item.ident, "a callback's trait has one method");
        return None;
    };
    forbid_cfg(&method.attrs, errors);
    let method_doc = docs::member(&method.attrs, &method.sig.ident, None, errors);
    attrs::helpers(&method.attrs, &[], "a callback's method", errors);
    no_generics(&method.sig.generics, errors);
    let mut receiver = false;
    let mut params = Vec::new();
    let mut counts = Vec::new();
    for input in &method.sig.inputs {
        match input {
            FnArg::Receiver(this) => {
                receiver = this.reference.is_some() && this.mutability.is_none() && this.colon_token.is_none();
            }
            FnArg::Typed(typed) => {
                let Pat::Ident(name) = &*typed.pat else {
                    errors.at(&typed.pat, "a parameter is a plain name");
                    continue;
                };
                let helpers = attrs::helpers(&typed.attrs, &[Key::CCount], "a parameter", errors);
                if let Some((ty, pass)) = types::param(&typed.ty, TypeCx::default(), errors) {
                    let name = name.ident.to_string();
                    if let Some(count) = items::count(&ty, helpers.c_count, errors) {
                        counts.push((name.clone(), count));
                    }
                    let unwrapped = match &ty {
                        TypeRef::Optional(inner) => inner,
                        ty => ty,
                    };
                    if pass == Pass::Owned && matches!(unwrapped, TypeRef::String | TypeRef::List(_) | TypeRef::Bytes) {
                        errors.at(
                            &typed.ty,
                            "a callback borrows its text, lists and bytes, which stay valid until it returns: take \
                             `&str` or `&[T]`",
                        );
                    }
                    params.push(Param { name, ty, pass, c_count: None });
                }
            }
        }
    }
    if !receiver {
        errors.at(&method.sig, "a callback's method takes `&self`");
    }
    let (returns, fallible) = types::lower_return(&method.sig.output, TypeCx::default(), errors)?;
    if fallible {
        errors.at(&method.sig.output, "a callback returns its value: the library can't act on a host's error");
    }
    let args = args?;
    if returns.is_some() && !args.synchronous {
        errors.at(&method.sig.output, "only a synchronous callback returns a value: the library waits for no other");
    }
    let kind = TypeKind::Callback {
        method: method.sig.ident.to_string(),
        method_doc,
        params,
        returns,
        reentrant: args.reentrant,
        synchronous: args.synchronous,
        stream: args.stream,
        rules: args.rules.map(|rules| snake(&rules.to_string())),
    };
    Some(counted(cx.type_def(&item.ident, doc, kind), counts))
}

pub(super) fn registration(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    let args = RegistrationArgs::parse(args).map_err(|error| errors.push(error)).unwrap_or_default();
    let Item::Struct(item) = item else {
        errors.at(item, "`#[ffi::registration]` is on a struct");
        return None;
    };
    forbid_cfg(&item.attrs, errors);
    no_generics(&item.generics, errors);
    require_pub(&item.vis, &item.ident, "a registration", errors);
    attrs::helpers(&item.attrs, &[], "a registration", errors);
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let callbacks: Vec<_> =
        item.fields.iter().filter_map(|field| Some((field, types::registration_callback(&field.ty)?))).collect();
    let [(field, (callback, optional_callback))] = callbacks.as_slice() else {
        errors.at(&item.ident, "a registration has one `Box<dyn Callback>` or `Option<Box<dyn Callback>>` field");
        return None;
    };
    if field.ident.as_ref().is_none_or(|ident| ident != REGISTRATION_CALLBACK) {
        errors.at(field, "a registration's callback field is named `callback`");
    }
    let (fields, counts) = fields(item, FieldsOf::Registration, errors);
    let revoke = args.revoke.map(|path| {
        let segments: Vec<String> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        match segments.as_slice() {
            [owner, method] => format!("{}.{method}", snake(owner)),
            [function] => format!("{}::{function}", cx.module),
            _ => String::new(),
        }
    });
    let kind = TypeKind::Registration {
        callback: snake(&callback.to_string()),
        optional_callback: *optional_callback,
        fields,
        revoke,
    };
    Some(counted(cx.type_def(&item.ident, doc, kind), counts))
}
