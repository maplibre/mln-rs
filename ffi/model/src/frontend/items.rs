//! The data items: objects, records, options, enumerations, flags, unions,
//! newtypes, remote mirrors and constants.

use std::collections::BTreeMap;

use proc_macro2::TokenStream;
use quote::ToTokens;
use syn::{Attribute, Expr, ExprLit, ExprUnary, Item, ItemEnum, ItemStruct, Lit, UnOp};

use super::attrs::{self, FlagsArgs, Key, ObjectArgs, OptionsArgs, RecordArgs, RemoteArgs};
use super::docs::{self, Allowed};
use super::types::{self, TypeCx};
use super::{Context, Errors, ItemKind, Lowered, forbid_cfg, no_args, no_generics, require_pub};
use crate::c::Overrides;
use crate::naming::snake;
use crate::schema::{
    Bit, Constant, Doc, EnumValue, Field, FlagConstant, Phases, Prim, Repr, TypeDef, TypeKind, TypeRef, Variant,
};

pub(super) fn object(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    let args = ObjectArgs::parse(args).map_err(|error| errors.push(error)).unwrap_or_default();
    let item = expect_struct(item, ItemKind::Object, errors)?;
    // An object compares by the identity of its `Arc`.
    let is_arc = matches!(&item.fields, syn::Fields::Unnamed(fields) if fields.unnamed.len() == 1
        && types::path_named(&fields.unnamed[0].ty, "Arc").is_some());
    if !is_arc {
        errors.at(
            &item.fields,
            "an object is a newtype of an `Arc`, whose identity is the object's: `pub struct X(Arc<Inner>);`",
        );
    }
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let mut lowered = one(cx.type_def(&item.ident, doc, TypeKind::Object { phases: Phases::One }));
    if let Some(receiver) = args.c_receiver {
        lowered.overrides.receivers.insert(lowered.types[0].id.clone(), receiver);
    }
    Some(lowered)
}

pub(super) fn record(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    let args = RecordArgs::parse(args).map_err(|error| errors.push(error)).unwrap_or_default();
    let item = expect_struct(item, ItemKind::Record, errors)?;
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let (fields, counts) = fields(item, FieldsOf::Record, errors);
    Some(counted(cx.type_def(&item.ident, doc, TypeKind::Record { sized: args.sized, fields }), counts))
}

pub(super) fn options(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    let args = OptionsArgs::parse(args).map_err(|error| errors.push(error)).unwrap_or_default();
    let item = expect_struct(item, ItemKind::Options, errors)?;
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let (fields, counts) = fields(item, FieldsOf::Options, errors);
    let mut lowered = counted(cx.type_def(&item.ident, doc, TypeKind::Options { fields }), counts);
    if let Some(mask) = args.c_mask {
        lowered.overrides.masks.insert(lowered.types[0].id.clone(), mask);
    }
    Some(lowered)
}

pub(super) fn constant(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    no_args(ItemKind::Constant, args, errors);
    let Item::Const(item) = item else {
        errors.at(item, "`#[ffi::constant]` is on `pub const NAME: <integer> = <literal>;`");
        return None;
    };
    forbid_cfg(&item.attrs, errors);
    no_generics(&item.generics, errors);
    require_pub(&item.vis, &item.ident, "an item of the binding surface", errors);
    attrs::helpers(&item.attrs, &[], "a constant", errors);
    let name = item.ident.to_string();
    if !name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
        errors.at(&item.ident, "a constant's name is in upper snake case");
    }
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let ty = match &*item.ty {
        syn::Type::Path(path) => path.path.get_ident().and_then(|ident| Prim::from_rust(&ident.to_string())),
        _ => None,
    };
    let Some((ty, (min, max))) = ty.and_then(|ty| Some((ty, ty.range()?))) else {
        errors.at(&item.ty, "a constant of the binding surface is an integer: `u32`, `i64` and the like");
        return None;
    };
    let value = match &*item.expr {
        Expr::Lit(ExprLit { lit: Lit::Int(value), .. }) => value.base10_parse::<i128>().ok(),
        Expr::Unary(ExprUnary { op: UnOp::Neg(_), expr, .. }) => match &**expr {
            Expr::Lit(ExprLit { lit: Lit::Int(value), .. }) => value.base10_parse::<i128>().ok().map(|value| -value),
            _ => None,
        },
        _ => None,
    };
    let Some(value) = value else {
        errors.at(&item.expr, "a constant's value is an integer literal, which every language can spell");
        return None;
    };
    if !(min..=max).contains(&value) {
        errors.at(&item.expr, format!("{value} doesn't fit a `{}`", item.ty.to_token_stream()));
        return None;
    }
    let constant = Constant {
        id: snake(&name),
        module: cx.module.to_owned(),
        rust: cx.rust(&name),
        ty,
        value,
        c: String::new(),
        doc,
    };
    Some(Lowered { constants: vec![constant], ..Lowered::default() })
}

pub(super) fn enumeration(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    no_args(ItemKind::Enumeration, args, errors);
    let Item::Enum(item) = item else {
        errors.at(item, "`#[ffi::enumeration]` is on an enum");
        return None;
    };
    Some(one(enum_def(cx, item, errors)))
}

pub(super) fn flags(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    let args = FlagsArgs::parse(args).map_err(|error| errors.push(error)).ok();
    let Item::Struct(item) = item else {
        errors.at(item, "`#[ffi::flags]` is on `pub struct Xs(u32);`");
        return None;
    };
    common(item, errors);
    let is_bits = matches!(&item.fields, syn::Fields::Unnamed(fields)
        if fields.unnamed.len() == 1 && matches!(&fields.unnamed[0].ty, syn::Type::Path(ty) if ty.path.is_ident("u32")));
    if !is_bits {
        errors.at(&item.fields, "a flags type is a tuple struct of its bits: `pub struct Xs(u32);`");
    }
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let args = args?;
    let mut constants: Vec<FlagConstant> = Vec::new();
    for constant in &args.constants {
        let name = snake(&constant.name.to_string());
        if constant.name == "NONE" {
            errors.at(&constant.name, "`NONE`, the empty set, is every flags type's own");
        } else if constants.iter().any(|known| known.name == name) {
            errors.at(&constant.name, "constant named twice");
        }
        if constant.values.is_empty() {
            errors.at(&constant.name, "a constant names at least one value");
        }
        let values = constant.values.iter().map(|value| snake(&value.to_string())).collect();
        constants.push(FlagConstant { name, values, c: String::new(), doc: constant.doc(errors) });
    }
    let kind = TypeKind::Flags { of: snake(&args.of.to_string()), offset: args.offset, constants };
    Some(one(cx.type_def(&item.ident, doc, kind)))
}

pub(super) fn union(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    no_args(ItemKind::Union, args, errors);
    let Item::Enum(item) = item else {
        errors.at(item, "`#[ffi::union]` is on an enum");
        return None;
    };
    common_enum(item, errors);
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let mut variants = Vec::new();
    let mut values = Values::default();
    for variant in &item.variants {
        forbid_cfg(&variant.attrs, errors);
        let helpers = attrs::helpers(&variant.attrs, &[Key::Platforms], "a union variant", errors);
        let value = values.discriminant(variant, errors);
        let payload = match &variant.fields {
            syn::Fields::Unnamed(fields) if fields.unnamed.len() == 1 => {
                types::lower(&fields.unnamed[0].ty, TypeCx::default(), errors)
            }
            _ => {
                errors.at(variant, "a union variant holds one payload: `Variant(Payload) = n`");
                None
            }
        };
        if let (Some(value), Some(payload)) = (value, payload) {
            variants.push(Variant {
                name: snake(&variant.ident.to_string()),
                value,
                c: String::new(),
                payload,
                platforms: helpers.platforms,
                doc: docs::member(&variant.attrs, &variant.ident, errors),
            });
        }
    }
    Some(one(cx.type_def(&item.ident, doc, TypeKind::Union { repr: Repr::U32, variants })))
}

pub(super) fn newtype(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    no_args(ItemKind::Newtype, args, errors);
    let item = expect_struct(item, ItemKind::Newtype, errors)?;
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let inner = match &item.fields {
        syn::Fields::Unnamed(fields) if fields.unnamed.len() == 1 => {
            types::lower(&fields.unnamed[0].ty, TypeCx::default(), errors)
        }
        _ => None,
    };
    let Some(inner @ TypeRef::Prim(_)) = inner else {
        errors.at(&item.fields, "a newtype is a tuple struct of one primitive: `pub struct X(pub u64);`");
        return None;
    };
    Some(one(cx.type_def(&item.ident, doc, TypeKind::Newtype { inner })))
}

pub(super) fn remote(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    let args = RemoteArgs::parse(args).map_err(|error| errors.push(error)).ok();
    let mut counts = Vec::new();
    let mut def = match item {
        Item::Enum(item) => enum_def(cx, item, errors),
        Item::Struct(item) => {
            common(item, errors);
            if !matches!(item.fields, syn::Fields::Named(_)) {
                errors.at(&item.fields, "a remote struct mirrors its type's named fields");
            }
            let doc = type_doc(&item.attrs, &item.ident, errors);
            let fields;
            (fields, counts) = self::fields(item, FieldsOf::Mirror, errors);
            cx.type_def(&item.ident, doc, TypeKind::Record { sized: false, fields })
        }
        _ => {
            errors.at(item, "`#[ffi::remote]` mirrors an enum or a struct");
            return None;
        }
    };
    let path = args?.path;
    let segments: Vec<_> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
    def.remote = Some(segments.join("::"));
    Some(counted(def, counts))
}

/// An enumeration, from a local enum or a remote mirror.
fn enum_def(cx: &Context<'_>, item: &ItemEnum, errors: &mut Errors) -> TypeDef {
    common_enum(item, errors);
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let mut values = Values::default();
    let mut list = Vec::new();
    for variant in &item.variants {
        forbid_cfg(&variant.attrs, errors);
        attrs::helpers(&variant.attrs, &[], "an enumeration's value", errors);
        if !matches!(variant.fields, syn::Fields::Unit) {
            errors.at(variant, "an enumeration's values hold no data: a union's variants do");
        }
        if let Some(value) = values.discriminant(variant, errors) {
            let doc = docs::member(&variant.attrs, &variant.ident, errors);
            list.push(EnumValue { name: snake(&variant.ident.to_string()), value, c: String::new(), doc });
        }
    }
    cx.type_def(&item.ident, doc, TypeKind::Enum { repr: Repr::U32, values: list })
}

/// The ABI values of an enum's variants, which are unique.
#[derive(Default)]
struct Values(BTreeMap<u32, String>);

impl Values {
    fn discriminant(&mut self, variant: &syn::Variant, errors: &mut Errors) -> Option<u32> {
        let Some((_, Expr::Lit(ExprLit { lit: Lit::Int(value), .. }))) = &variant.discriminant else {
            errors.at(&variant.ident, "each value has an explicit discriminant, which is its ABI value: `Name = 1`");
            return None;
        };
        let parsed = value.base10_parse::<u32>().map_err(|error| errors.push(error)).ok()?;
        if let Some(other) = self.0.insert(parsed, variant.ident.to_string()) {
            errors.at(value, format!("{other} has this value already"));
        }
        Some(parsed)
    }
}

/// Which struct's fields.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FieldsOf {
    Record,
    Options,
    Registration,
    /// A remote mirror's, which only rustc's checks read.
    Mirror,
}

/// The fields of a struct, but a registration's callback field, and the C
/// counts that its list fields give, by field.
pub(super) fn fields(item: &ItemStruct, of: FieldsOf, errors: &mut Errors) -> (Vec<Field>, Vec<(String, String)>) {
    let syn::Fields::Named(named) = &item.fields else {
        if of != FieldsOf::Mirror {
            errors.at(&item.fields, "a struct of the binding surface has named fields");
        }
        return (Vec::new(), Vec::new());
    };
    let mut bits: BTreeMap<u32, String> = BTreeMap::new();
    let mut fields = Vec::new();
    let mut counts = Vec::new();
    for field in &named.named {
        let Some(ident) = &field.ident else { continue };
        forbid_cfg(&field.attrs, errors);
        if of != FieldsOf::Mirror {
            require_pub(&field.vis, ident, "a field", errors);
        }
        let allowed: &[Key] = if of == FieldsOf::Options { &[Key::Bit, Key::CCount] } else { &[Key::CCount] };
        let helpers = attrs::helpers(&field.attrs, allowed, "this field", errors);
        if of == FieldsOf::Registration && types::callback_box(&field.ty).is_some() {
            continue;
        }
        let doc = docs::member(&field.attrs, ident, errors);
        let Some(ty) = types::lower(&field.ty, TypeCx::default(), errors) else { continue };
        if let Some(count) = count(&ty, helpers.c_count, errors) {
            counts.push((ident.to_string(), count));
        }
        let bit = match of {
            FieldsOf::Options => options_bit(&ty, helpers.bit, &field.ty, errors),
            FieldsOf::Record | FieldsOf::Registration | FieldsOf::Mirror => {
                if let TypeRef::Optional(inner) = &ty
                    && types::encodes_none(inner) == Some(false)
                {
                    errors.at(
                        &field.ty,
                        "a record's `Option` field holds text, JSON or an object, which can hold none itself",
                    );
                }
                Bit::Absent
            }
        };
        if let (Some(bit), Some((_, span))) = (bit.get(), helpers.bit)
            && let Some(other) = bits.insert(bit, ident.to_string())
        {
            errors.push(syn::Error::new(span, format!("{other} has bit {bit} already")));
        }
        fields.push(Field { name: ident.to_string(), ty, bit, c: None, doc });
    }
    (fields, counts)
}

/// The C count that a field or parameter of type `ty` gives, which only a
/// list or bytes may.
pub(super) fn count(ty: &TypeRef, count: Option<(String, proc_macro2::Span)>, errors: &mut Errors) -> Option<String> {
    let (count, span) = count?;
    let list = match ty {
        TypeRef::Optional(inner) => &**inner,
        ty => ty,
    };
    if matches!(list, TypeRef::List(_) | TypeRef::Bytes) {
        Some(count)
    } else {
        errors.push(syn::Error::new(span, "only a list or bytes have a C count"));
        None
    }
}

/// An options field's bit: an `Option` has one unless its type can hold
/// none, a `Vec` defaults to empty, and other fields are required.
fn options_bit(ty: &TypeRef, bit: Option<(u32, proc_macro2::Span)>, at: &syn::Type, errors: &mut Errors) -> Bit {
    match (ty, bit) {
        (TypeRef::Optional(_), Some((bit, _))) => Bit::Set(bit),
        (TypeRef::Optional(inner), None) => {
            if types::encodes_none(inner) == Some(false) {
                errors.at(at, "an `Option` field has `#[ffi(bit = n)]` unless its type can hold none itself");
            }
            Bit::None(())
        }
        (TypeRef::List(_), Some((_, span))) => {
            errors.push(syn::Error::new(span, "a list field defaults to empty, and has no bit"));
            Bit::None(())
        }
        (_, Some((_, span))) => {
            errors.push(syn::Error::new(span, "only an `Option` field has a bit: a field of another type is required"));
            Bit::None(())
        }
        (_, None) => Bit::None(()),
    }
}

fn expect_struct<'a>(item: &'a Item, kind: ItemKind, errors: &mut Errors) -> Option<&'a ItemStruct> {
    let Item::Struct(item) = item else {
        errors.at(item, format!("`#[ffi::{}]` is on a struct", kind.name()));
        return None;
    };
    common(item, errors);
    Some(item)
}

fn common(item: &ItemStruct, errors: &mut Errors) {
    forbid_cfg(&item.attrs, errors);
    no_generics(&item.generics, errors);
    require_pub(&item.vis, &item.ident, "an item of the binding surface", errors);
    attrs::helpers(&item.attrs, &[], "this item", errors);
}

fn common_enum(item: &ItemEnum, errors: &mut Errors) {
    forbid_cfg(&item.attrs, errors);
    no_generics(&item.generics, errors);
    require_pub(&item.vis, &item.ident, "an item of the binding surface", errors);
    attrs::helpers(&item.attrs, &[], "this item", errors);
    if !has_repr_u32(&item.attrs) {
        errors.at(&item.ident, "an enum of the binding surface is `#[repr(u32)]`");
    }
}

fn has_repr_u32(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("repr"))
        .any(|attr| attr.parse_args::<syn::Ident>().is_ok_and(|repr| repr == "u32"))
}

pub(super) fn type_doc(attrs: &[Attribute], ident: &syn::Ident, errors: &mut Errors) -> Doc {
    docs::item(attrs, ident, Some(&ident.to_string()), Allowed { errors: false }, errors).doc
}

fn one(def: TypeDef) -> Lowered {
    Lowered { types: vec![def], ..Lowered::default() }
}

/// The lowering of `def`, whose fields give the C `counts`.
pub(super) fn counted(def: TypeDef, counts: Vec<(String, String)>) -> Lowered {
    let mut overrides = Overrides::default();
    for (field, count) in counts {
        overrides.counts.insert((def.id.clone(), field), count);
    }
    Lowered { types: vec![def], overrides, ..Lowered::default() }
}
