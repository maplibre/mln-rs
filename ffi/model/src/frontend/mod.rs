//! The parser of one annotated item of the binding surface.
//!
//! An item carries one item attribute, `#[ffi::<kind>(args)]`, and its
//! fields, variants, methods and parameters may carry helpers,
//! `#[ffi(key = value)]`. [`lower`] checks the item against its kind's rules
//! and turns it into model items, with the C names that it overrides
//! (`crate::c`). References to other items are by id, the snake case of
//! their Rust names, and intra-doc links are `[[RustPath]]` until the
//! extractor resolves them to ids. The `c` keys stay empty until the
//! extractor projects the model into C.
//!
//! Helpers follow the item attribute: rustc resolves the attributes before
//! it, where `ffi` names the macro crate rather than an attribute.

pub mod attrs;
mod callbacks;
mod docs;
mod functions;
mod items;
mod types;

use core::fmt::Display;

use proc_macro2::TokenStream;
use quote::ToTokens;
use syn::{Attribute, Item};

use crate::c::Overrides;
use crate::schema::{CNames, Constant, Doc, Function, TypeDef, TypeKind};

/// The item attributes, `#[ffi::<kind>]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    /// A `Clone + Send + Sync` handle to state the library owns.
    Object,
    /// An inherent impl whose functions are exported, or a free function.
    Export,
    /// A struct of fields; `record(sized)` begins with a size in C.
    Record,
    /// A struct of settings, each with its default.
    Options,
    /// A `#[repr(u32)]` enum with explicit discriminants.
    Enumeration,
    /// A set of an enum's values or of its own bits, on `pub struct Xs(u32);`
    /// or `(u64)`.
    Flags,
    /// A `#[repr(u32)]` enum whose variants each hold one payload or none.
    Union,
    /// A tuple struct of one primitive.
    Newtype,
    /// A trait of one `&self` method that a host implements.
    Callback,
    /// A struct of a `Box<dyn Callback>` and its settings.
    Registration,
    /// A mirror of another crate's type.
    Remote,
    /// `pub const NAME: <integer> = <literal>;`.
    Constant,
}

impl ItemKind {
    /// Every kind, with its attribute's name.
    pub const ALL: [(&'static str, Self); 12] = [
        ("object", Self::Object),
        ("export", Self::Export),
        ("record", Self::Record),
        ("options", Self::Options),
        ("enumeration", Self::Enumeration),
        ("flags", Self::Flags),
        ("union", Self::Union),
        ("newtype", Self::Newtype),
        ("callback", Self::Callback),
        ("registration", Self::Registration),
        ("remote", Self::Remote),
        ("constant", Self::Constant),
    ];

    /// The kind whose attribute is `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(known, _)| *known == name).map(|&(_, kind)| kind)
    }

    /// The attribute's name.
    #[must_use]
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|&&(_, kind)| kind == self).map_or("", |&(name, _)| name)
    }
}

/// The kind of `attr` when it is an item attribute, `#[ffi::<kind>]`. An
/// attribute of the `ffi` crate that names no kind is `Some(Err)`.
#[must_use]
pub fn item_attr(attr: &Attribute) -> Option<syn::Result<ItemKind>> {
    let path = attr.path();
    if path.segments.len() != 2 || path.segments[0].ident != "ffi" {
        return None;
    }
    let name = path.segments[1].ident.to_string();
    Some(ItemKind::from_name(&name).ok_or_else(|| {
        let kinds: Vec<_> = ItemKind::ALL.iter().map(|(name, _)| *name).collect();
        syn::Error::new_spanned(
            path,
            format!("`ffi::{name}` isn't an attribute of the binding surface: use one of {}", kinds.join(", ")),
        )
    }))
}

/// An item attribute's arguments: what follows its path, or nothing.
#[must_use]
pub fn attr_args(attr: &Attribute) -> TokenStream {
    match &attr.meta {
        syn::Meta::Path(_) => TokenStream::new(),
        syn::Meta::List(list) => list.tokens.clone(),
        syn::Meta::NameValue(value) => value.value.to_token_stream(),
    }
}

/// The model items of one annotated item.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lowered {
    pub types: Vec<TypeDef>,
    pub functions: Vec<Function>,
    pub constants: Vec<Constant>,
    /// The C names that the item gives instead of the rules' own.
    pub overrides: Overrides,
}

/// Checks `item`, which carries `#[ffi::<kind>(args)]`, against its kind's
/// rules and returns its model items, in module `module`. `item`'s
/// attributes are its others: an adapter macro receives them so, and the
/// extractor takes the item attribute out first.
///
/// # Errors
///
/// Every rule that the item breaks, each at its span.
pub fn lower(kind: ItemKind, args: TokenStream, item: &Item, module: &str) -> syn::Result<Lowered> {
    let mut errors = Errors::default();
    if let Some(attrs) = item_attrs(item) {
        for attr in attrs {
            if item_attr(attr).is_some() {
                errors.at(attr, "an item carries one `#[ffi::*]` item attribute");
            }
        }
    }
    let cx = Context { module };
    let lowered = match kind {
        ItemKind::Object => items::object(&cx, args, item, &mut errors),
        ItemKind::Export => functions::export(&cx, args, item, &mut errors),
        ItemKind::Record => items::record(&cx, args, item, &mut errors),
        ItemKind::Options => items::options(&cx, args, item, &mut errors),
        ItemKind::Enumeration => items::enumeration(&cx, args, item, &mut errors),
        ItemKind::Flags => items::flags(&cx, args, item, &mut errors),
        ItemKind::Union => items::union(&cx, args, item, &mut errors),
        ItemKind::Newtype => items::newtype(&cx, args, item, &mut errors),
        ItemKind::Callback => callbacks::callback(&cx, args, item, &mut errors),
        ItemKind::Registration => callbacks::registration(&cx, args, item, &mut errors),
        ItemKind::Remote => items::remote(&cx, args, item, &mut errors),
        ItemKind::Constant => items::constant(&cx, args, item, &mut errors),
    };
    errors.finish(lowered.unwrap_or_default())
}

/// The doc of a module of the surface, from its file's inner doc comments,
/// which has a summary and no sections.
///
/// # Errors
///
/// When the doc has no summary or has sections, at `at`.
pub fn module_doc(attrs: &[Attribute], at: proc_macro2::Span) -> syn::Result<Doc> {
    docs::module(attrs, at)
}

/// Removes the `#[ffi(..)]` helpers from `item` and from its fields,
/// variants, methods and parameters, which leaves what rustc compiles.
pub fn strip_helpers(item: &mut Item) {
    fn strip(attrs: &mut Vec<Attribute>) {
        attrs.retain(|attr| !attr.path().is_ident("ffi"));
    }
    fn strip_sig(sig: &mut syn::Signature) {
        for input in &mut sig.inputs {
            if let syn::FnArg::Typed(typed) = input {
                strip(&mut typed.attrs);
            }
        }
    }
    fn strip_fields(fields: &mut syn::Fields) {
        fields.iter_mut().for_each(|field| strip(&mut field.attrs));
    }
    match item {
        Item::Struct(item) => {
            strip(&mut item.attrs);
            strip_fields(&mut item.fields);
        }
        Item::Enum(item) => {
            strip(&mut item.attrs);
            for variant in &mut item.variants {
                strip(&mut variant.attrs);
                strip_fields(&mut variant.fields);
            }
        }
        Item::Impl(item) => {
            strip(&mut item.attrs);
            for member in &mut item.items {
                if let syn::ImplItem::Fn(function) = member {
                    strip(&mut function.attrs);
                    strip_sig(&mut function.sig);
                }
            }
        }
        Item::Trait(item) => {
            strip(&mut item.attrs);
            for member in &mut item.items {
                if let syn::TraitItem::Fn(function) = member {
                    strip(&mut function.attrs);
                    strip_sig(&mut function.sig);
                }
            }
        }
        Item::Fn(item) => {
            strip(&mut item.attrs);
            strip_sig(&mut item.sig);
        }
        Item::Const(item) => strip(&mut item.attrs),
        _ => {}
    }
}

/// What the lowering of an item knows about where it is.
pub(crate) struct Context<'a> {
    pub(crate) module: &'a str,
}

impl Context<'_> {
    /// A type of this module, named `ident`.
    pub(crate) fn type_def(&self, ident: &syn::Ident, doc: Doc, kind: TypeKind) -> TypeDef {
        TypeDef {
            id: crate::naming::snake(&ident.to_string()),
            module: self.module.to_owned(),
            rust: self.rust(&ident.to_string()),
            remote: None,
            c: CNames::default(),
            doc,
            kind,
        }
    }

    /// The Rust path under `api` of an item of this module.
    pub(crate) fn rust(&self, path: &str) -> String {
        format!("{}::{path}", self.module)
    }
}

/// The errors of a lowering, gathered so that one pass reports them all.
#[derive(Default)]
pub(crate) struct Errors(Option<syn::Error>);

impl Errors {
    pub(crate) fn push(&mut self, error: syn::Error) {
        match &mut self.0 {
            Some(errors) => errors.combine(error),
            None => self.0 = Some(error),
        }
    }

    /// An error at the span of `tokens`.
    pub(crate) fn at(&mut self, tokens: impl ToTokens, message: impl Display) {
        self.push(syn::Error::new_spanned(tokens, message));
    }

    /// How many errors there are, to tell whether a step added any.
    pub(crate) fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |errors| errors.clone().into_iter().count())
    }

    pub(crate) fn finish<T>(self, value: T) -> syn::Result<T> {
        match self.0 {
            Some(errors) => Err(errors),
            None => Ok(value),
        }
    }
}

/// The attributes of an item of a kind that the surface has.
fn item_attrs(item: &Item) -> Option<&[Attribute]> {
    match item {
        Item::Struct(item) => Some(&item.attrs),
        Item::Enum(item) => Some(&item.attrs),
        Item::Impl(item) => Some(&item.attrs),
        Item::Trait(item) => Some(&item.attrs),
        Item::Fn(item) => Some(&item.attrs),
        Item::Const(item) => Some(&item.attrs),
        _ => None,
    }
}

/// Rejects `#[cfg]` and `#[cfg_attr]`: a declaration of the surface exists
/// on every target.
pub(crate) fn forbid_cfg(attrs: &[Attribute], errors: &mut Errors) {
    for attr in attrs {
        if attr.path().is_ident("cfg") || attr.path().is_ident("cfg_attr") {
            errors.at(
                attr,
                "the binding surface exists on every target: gate inside the body, and fail with \
                 `ErrorKind::Unsupported` where it can't work",
            );
        }
    }
}

/// Rejects arguments where a kind takes none.
pub(crate) fn no_args(kind: ItemKind, args: TokenStream, errors: &mut Errors) {
    if !args.is_empty() {
        errors.at(args, format!("`#[ffi::{}]` takes no arguments", kind.name()));
    }
}

/// Rejects generics: every language binds a concrete type.
pub(crate) fn no_generics(generics: &syn::Generics, errors: &mut Errors) {
    if !generics.params.is_empty() || generics.where_clause.is_some() {
        errors.at(generics, "an item of the binding surface can't be generic");
    }
}

/// Requires `pub` visibility, which adapters in other crates need.
pub(crate) fn require_pub(vis: &syn::Visibility, at: impl ToTokens, what: &str, errors: &mut Errors) {
    if !matches!(vis, syn::Visibility::Public(_)) {
        errors.at(at, format!("{what} must be `pub`"));
    }
}

#[cfg(test)]
mod tests;
