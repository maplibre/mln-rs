//! Exported functions: an inherent impl's functions, or a free function.
//!
//! A function's role comes from its shape. An associated function that
//! returns `Self` or `Result<Self, Error>` is a constructor. On an object,
//! `release(&self) -> Result<Completion<()>, Error>` and
//! `dispose(&self) -> Result<(), Error>` together make the object
//! two-phase; one without the other is an error. The dispose of an object
//! with `after_release` methods returns `Result<Completion<()>, Error>`
//! instead, which the extractor checks across the object's impls. A function that takes
//! `&self` is a method, and one that takes `self` a method that consumes
//! its receiver. A `&self` method with `#[ffi(retires)]` ends its object
//! once it succeeds.

use proc_macro2::TokenStream;
use syn::ext::IdentExt as _;
use syn::{FnArg, Item, Pat, Signature, Visibility};

use super::attrs::{self, Key};
use super::docs::{self, Allowed};
use super::types::{self, TypeCx};
use super::{Context, Errors, ItemKind, Lowered, forbid_cfg, items, no_args, no_generics};
use crate::c::Overrides;
use crate::naming::snake;
use crate::schema::{Execution, Function, Param, Role, TypeRef};

pub(super) fn export(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    no_args(ItemKind::Export, args, errors);
    match item {
        Item::Impl(block) => {
            forbid_cfg(&block.attrs, errors);
            no_generics(&block.generics, errors);
            attrs::helpers(&block.attrs, &[], "an impl", errors);
            if let Some((_, path, _)) = &block.trait_ {
                errors.at(path, "`#[ffi::export]` is on an inherent impl, not a trait's");
                return None;
            }
            let syn::Type::Path(owner) = &*block.self_ty else {
                errors.at(&block.self_ty, "an exported impl is of a type of the binding surface");
                return None;
            };
            let Some(owner) = owner.path.get_ident() else {
                errors.at(&block.self_ty, "an exported impl names its type alone, as `impl StyleExpression`");
                return None;
            };
            let mut functions = Vec::new();
            let mut overrides = Overrides::default();
            for member in &block.items {
                let syn::ImplItem::Fn(function) = member else {
                    errors.at(member, "an exported impl holds functions only: put other items in a plain impl");
                    continue;
                };
                let parts = Parts { attrs: &function.attrs, vis: &function.vis, sig: &function.sig };
                if let Some(function) = lower_fn(cx, Some(owner), &parts, &mut overrides, errors) {
                    functions.push(function);
                }
            }
            let has = |role| functions.iter().any(|function: &Function| function.role == role);
            if has(Role::Release) != has(Role::Dispose) {
                errors.at(
                    &block.self_ty,
                    "a two-phase object has both `release` and `dispose`, and a single-phase object neither",
                );
            }
            Some(Lowered { functions, overrides, ..Lowered::default() })
        }
        Item::Fn(function) => {
            let parts = Parts { attrs: &function.attrs, vis: &function.vis, sig: &function.sig };
            let mut overrides = Overrides::default();
            let function = lower_fn(cx, None, &parts, &mut overrides, errors)?;
            Some(Lowered { functions: vec![function], overrides, ..Lowered::default() })
        }
        _ => {
            errors.at(item, "`#[ffi::export]` is on an inherent impl or a free function");
            None
        }
    }
}

/// What lowering reads of a function.
struct Parts<'a> {
    attrs: &'a [syn::Attribute],
    vis: &'a Visibility,
    sig: &'a Signature,
}

/// The function of `parts`, with the C names it gives in `overrides`.
fn lower_fn(
    cx: &Context<'_>,
    owner: Option<&syn::Ident>,
    parts: &Parts<'_>,
    overrides: &mut Overrides,
    errors: &mut Errors,
) -> Option<Function> {
    let Parts { attrs, vis, sig } = *parts;
    let start = errors.len();
    forbid_cfg(attrs, errors);
    super::require_pub(vis, &sig.ident, "an exported function", errors);
    no_generics(&sig.generics, errors);
    if let Some(token) = &sig.asyncness {
        errors.at(token, "an exported function returns a `Completion` rather than being `async`");
    }
    if let Some(token) = &sig.unsafety {
        errors.at(token, "an exported function is safe");
    }
    if let Some(variadic) = &sig.variadic {
        errors.at(variadic, "an exported function isn't variadic");
    }
    let helpers = attrs::helpers(
        attrs,
        &[
            Key::Execution,
            Key::Platforms,
            Key::CName,
            Key::CResult,
            Key::ResultLen,
            Key::Stream,
            Key::ThreadBound,
            Key::AfterRelease,
            Key::Retires,
        ],
        "a function",
        errors,
    );
    let owner_name = owner.map(ToString::to_string);
    let doc = docs::item(attrs, &sig.ident, owner_name.as_deref(), Allowed { errors: true, release: false }, errors);

    let mut receiver = false;
    let mut consumes = false;
    let mut params = Vec::new();
    let mut counts = Vec::new();
    for input in &sig.inputs {
        match input {
            FnArg::Receiver(this) => {
                if this.mutability.is_some() || this.colon_token.is_some() {
                    errors.at(this, "an exported method takes `&self`, or `self` when it consumes the object");
                }
                receiver = true;
                consumes = this.reference.is_none();
            }
            FnArg::Typed(typed) => {
                let Pat::Ident(name) = &*typed.pat else {
                    errors.at(&typed.pat, "a parameter is a plain name");
                    continue;
                };
                let param_helpers = attrs::helpers(&typed.attrs, &[Key::CCount], "a parameter", errors);
                if let Some((ty, pass)) = types::param(&typed.ty, TypeCx { owner }, errors) {
                    let name = name.ident.unraw().to_string();
                    if let Some(count) = items::count(&ty, param_helpers.c_count, errors) {
                        counts.push((name.clone(), count));
                    }
                    params.push(Param { name, ty, pass, c_count: None });
                }
            }
        }
    }
    if receiver && owner.is_none() {
        // syn parses `self` in a free function; rustc rejects it.
        return None;
    }
    let (result, fallible) = types::lower_return(&sig.output, TypeCx { owner }, errors)?;
    let name = sig.ident.unraw().to_string();
    let completes = matches!(result, Some(TypeRef::Completion(_) | TypeRef::Started(_)));

    let owner_id = owner.map(|owner| snake(&owner.to_string()));
    let role = match (&owner_id, receiver) {
        (None, _) => Role::Free,
        // A method that retires its object may be named for how it ends it,
        // as a frame's `release` is.
        (Some(_), true) if name == "release" && !helpers.retires => {
            if consumes || !params.is_empty() || result != Some(TypeRef::Completion(None)) || !fallible {
                errors.at(sig, "`release` is `pub fn release(&self) -> Result<Completion<()>, Error>`");
            }
            Role::Release
        }
        (Some(_), true) if name == "dispose" && !helpers.retires => {
            let ends = matches!(result, None | Some(TypeRef::Completion(None)));
            if consumes || !params.is_empty() || !ends || !fallible {
                errors.at(
                    sig,
                    "`dispose` is `pub fn dispose(&self) -> Result<(), Error>`, or `Result<Completion<()>, Error>` \
                     for an object with `after_release` methods",
                );
            }
            Role::Dispose
        }
        (Some(_), true) => Role::Method,
        (Some(owner_id), false) => {
            let constructs = match &result {
                Some(TypeRef::Ref(id)) => id == owner_id,
                Some(TypeRef::Started(object)) => matches!(&**object, TypeRef::Ref(id) if id == owner_id),
                _ => false,
            };
            if !constructs {
                errors.at(
                    &sig.ident,
                    "an associated function without `&self` is a constructor, which returns `Self`, `Result<Self, \
                     Error>` or `Result<Started<Self>, Error>`",
                );
            }
            Role::Constructor
        }
    };

    // A dispose's completion stays with the binding, which retires the
    // handle once it resolves: the call itself returns at once.
    let completes = completes && role != Role::Dispose;
    let execution = match (role, helpers.execution, completes) {
        (Role::Release, None, _) => Execution::Lifecycle,
        (Role::Release, Some((_, span)), _) => {
            errors.push(syn::Error::new(span, "`release` runs as a lifecycle function, which it says itself"));
            Execution::Lifecycle
        }
        (_, Some((execution, _)), true) => execution,
        (_, None, true) => {
            errors.at(
                &sig.output,
                "a function that returns a `Completion` or `Started` says how it runs: `#[ffi(execution = command | \
                 query | operation | snapshot)]`",
            );
            Execution::Immediate
        }
        (_, Some((Execution::Snapshot, _)), false) => Execution::Snapshot,
        (_, Some((_, span)), false) => {
            errors.push(syn::Error::new(
                span,
                "only a function that returns a `Completion` or `Started` runs asynchronously",
            ));
            Execution::Immediate
        }
        (_, None, false) => Execution::Immediate,
    };
    // A method that may fail for its thread, or for a release, says so
    // through its error.
    if (helpers.thread_bound || helpers.after_release) && (role != Role::Method || !fallible) {
        errors.at(&sig.ident, "only a method that returns a `Result` is `thread_bound` or `after_release`");
    }
    // A method that ends its object retires the handle only once it
    // succeeds, which a failure tells it.
    if helpers.retires && (role != Role::Method || consumes || !fallible || completes) {
        errors.at(
            &sig.ident,
            "only a `&self` method that returns a `Result` of no `Completion` or `Started` `retires` its object",
        );
    }
    if !fallible && !doc.errors.is_empty() {
        errors.at(&sig.ident, "an infallible function has no `# Errors`");
    }
    if !completes && !doc.completion_errors.is_empty() {
        errors.at(&sig.ident, "only a function that returns a `Completion` or `Started` has `# Completion errors`");
    }
    // C writes a list that has the length of a list parameter to its
    // caller's array of that length.
    let result_len = helpers.result_len.as_ref().and_then(|param| {
        let name = param.unraw().to_string();
        let ok = match params.iter().find(|known| known.name == name) {
            Some(Param { ty: TypeRef::List(_), .. }) => matches!(result, Some(TypeRef::List(_))),
            _ => false,
        };
        if !ok {
            errors.at(param, "`result_len` names the list parameter whose length the returned list has");
        }
        ok.then_some(name)
    });
    // C writes a returned value other than text to an out parameter, which a
    // primitive's type can't name, but returns a scalar of an infallible free
    // function of no parameters itself.
    let direct = owner.is_none() && params.is_empty() && !fallible;
    match (&result, &helpers.c_result) {
        (Some(TypeRef::Prim(_)), None) if !direct => errors.at(
            &sig.output,
            "C returns the value through an out parameter, which a primitive can't name: `#[ffi(c_result = \"..\")]`",
        ),
        (Some(TypeRef::Optional(inner)), None) if matches!(**inner, TypeRef::Prim(_)) => errors.at(
            &sig.output,
            "C returns the value through an out parameter, which a primitive can't name: `#[ffi(c_result = \"..\")]`",
        ),
        (
            None | Some(TypeRef::String | TypeRef::Json | TypeRef::Completion(_) | TypeRef::Started(_)),
            Some((_, span)),
        ) => {
            errors
                .push(syn::Error::new(*span, "only a value that C returns through an out parameter has a `c_result`"));
        }
        _ => {}
    }
    if errors.len() != start {
        return None;
    }

    let rust_name = sig.ident.to_string();
    let (id, rust) = match (&owner_id, owner) {
        (Some(owner_id), Some(owner)) => (format!("{owner_id}.{name}"), cx.rust(&format!("{owner}::{rust_name}"))),
        _ => (format!("{}::{name}", cx.module), cx.rust(&rust_name)),
    };
    if let Some((c_name, _)) = helpers.c_name {
        overrides.symbols.insert(id.clone(), c_name);
    }
    if let Some((c_result, _)) = helpers.c_result {
        overrides.results.insert(id.clone(), c_result);
    }
    for (param, count) in counts {
        overrides.counts.insert((id.clone(), param), count);
    }
    Some(Function {
        id,
        name,
        module: cx.module.to_owned(),
        owner: owner_id,
        rust,
        c: String::new(),
        role,
        execution,
        consumes,
        params,
        result,
        fallible,
        result_len,
        c_result: None,
        errors: doc.errors,
        completion_errors: doc.completion_errors,
        platforms: helpers.platforms,
        stream_name: helpers.stream.map(|(name, _)| name),
        thread_bound: helpers.thread_bound,
        after_release: helpers.after_release,
        retires: helpers.retires,
        doc: doc.doc,
    })
}
