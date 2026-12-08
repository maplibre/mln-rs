//! The data items: objects, records, options, enumerations, flags, unions,
//! newtypes, remote mirrors and constants.

use std::collections::BTreeMap;

use proc_macro2::TokenStream;
use quote::ToTokens;
use syn::{Attribute, Expr, ExprLit, ExprUnary, Item, ItemEnum, ItemStruct, Lit, UnOp};

use super::attrs::{self, FlagsArgs, Key, ObjectArgs, OptionsArgs, RecordArgs, RemoteArgs, UnionArgs};
use super::docs::{self, Allowed};
use super::types::{self, TypeCx};
use super::{Context, Errors, ItemKind, Lowered, forbid_cfg, no_args, no_generics, require_pub};
use crate::c::Overrides;
use crate::naming::snake;
use crate::schema::{
    Bit, Constant, Doc, EnumValue, Field, FlagBit, FlagConstant, Phases, Prim, Repr, TypeDef, TypeKind, TypeRef,
    Variant,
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
    let doc = docs::item(
        &item.attrs,
        &item.ident,
        Some(&item.ident.to_string()),
        Allowed { errors: false, release: true },
        errors,
    )
    .doc;
    let mut lowered = one(cx.type_def(&item.ident, doc, TypeKind::Object { phases: Phases::One }));
    if let Some(receiver) = args.c_receiver {
        lowered.overrides.receivers.insert(lowered.types[0].id.clone(), receiver);
    }
    if let Some(release) = args.c_release {
        lowered.overrides.releases.insert(lowered.types[0].id.clone(), release);
    }
    Some(lowered)
}

pub(super) fn record(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    let args = RecordArgs::parse(args).map_err(|error| errors.push(error)).unwrap_or_default();
    let item = expect_struct(item, ItemKind::Record, errors)?;
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let (fields, counts) = fields(item, FieldsOf::Record, errors);
    linked_fields(item, &fields, errors);
    let mut lowered = counted(cx.type_def(&item.ident, doc, TypeKind::Record { sized: args.sized, fields }), counts);
    let id = lowered.types[0].id.clone();
    if let Some(mask) = args.c_mask {
        lowered.overrides.masks.insert(id.clone(), mask);
    }
    if let Some(receiver) = args.c_receiver {
        lowered.overrides.receivers.insert(id, receiver);
    }
    Some(lowered)
}

pub(super) fn options(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    let args = OptionsArgs::parse(args).map_err(|error| errors.push(error)).unwrap_or_default();
    let item = expect_struct(item, ItemKind::Options, errors)?;
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let (fields, counts) = fields(item, FieldsOf::Options, errors);
    linked_fields(item, &fields, errors);
    let mut lowered = counted(cx.type_def(&item.ident, doc, TypeKind::Options { sized: args.sized, fields }), counts);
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
        errors.at(item, "`#[ffi::flags]` is on `pub struct Xs(u32);` or `pub struct Xs(u64);`");
        return None;
    };
    common(item, errors);
    let repr = match &item.fields {
        syn::Fields::Unnamed(fields) if fields.unnamed.len() == 1 => match &fields.unnamed[0].ty {
            syn::Type::Path(ty) if ty.path.is_ident("u32") => Some(Repr::U32),
            syn::Type::Path(ty) if ty.path.is_ident("u64") => Some(Repr::U64),
            _ => None,
        },
        _ => None,
    };
    if repr.is_none() {
        errors.at(&item.fields, "a flags type is a tuple struct of its bits: `pub struct Xs(u32);` or `(u64)`");
    }
    let doc = type_doc(&item.attrs, &item.ident, errors);
    let args = args?;
    let repr = repr.unwrap_or(Repr::U32);
    let mut bits: Vec<FlagBit> = Vec::new();
    for (index, bit) in args.bits.iter().enumerate() {
        let rust = bit.name.to_string();
        if !rust.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
            errors.at(&bit.name, "a bit is a constant of its flags type, whose name is in upper snake case");
        }
        // Written in upper snake case, which camel case's word breaks would
        // split again at a digit, as in `D3D12`.
        let name = rust.to_ascii_lowercase();
        if bit.bit >= repr.bits() {
            errors.push(syn::Error::new(bit.span, format!("a bit of a `u{0}` is less than {0}", repr.bits())));
        }
        if bits.iter().any(|known| known.name == name) {
            errors.at(&bit.name, "bit named twice");
        }
        if let Some(other) = args.bits[..index].iter().find(|known| known.bit == bit.bit) {
            errors.push(syn::Error::new(bit.span, format!("{} has bit {} already", other.name, bit.bit)));
        }
        bits.push(FlagBit { name, bit: bit.bit, doc: bit.doc(errors) });
    }
    bits.sort_by_key(|bit| bit.bit);
    if args.of.is_some() && repr == Repr::U64 {
        errors.at(&item.fields, "the flags of an enum are a `u32`, as the enum is");
    }
    let mut constants: Vec<FlagConstant> = Vec::new();
    for constant in &args.constants {
        let name = constant.name.to_string().to_ascii_lowercase();
        if constant.name == "NONE" {
            errors.at(&constant.name, "`NONE`, the empty set, is every flags type's own");
        } else if constants.iter().any(|known| known.name == name) || bits.iter().any(|bit| bit.name == name) {
            errors.at(&constant.name, "constant named twice");
        }
        if constant.values.is_empty() {
            errors.at(&constant.name, "a constant names at least one value");
        }
        // An enum's values are in camel case, and bits in upper snake case.
        let values: Vec<String> = constant
            .values
            .iter()
            .map(|value| {
                let value = value.to_string();
                if args.of.is_some() { snake(&value) } else { value.to_ascii_lowercase() }
            })
            .collect();
        if args.of.is_none() {
            for (value, ident) in values.iter().zip(&constant.values) {
                if !bits.iter().any(|bit| bit.name == *value) {
                    errors.at(ident, "a constant names the flags' bits");
                }
            }
        }
        constants.push(FlagConstant { name, values, c: String::new(), doc: constant.doc(errors) });
    }
    let kind = TypeKind::Flags {
        of: args.of.as_ref().map(|of| snake(&of.to_string())),
        offset: args.offset,
        repr,
        bits,
        constants,
    };
    let mut lowered = one(cx.type_def(&item.ident, doc, kind));
    if let Some(prefix) = args.c_bit_prefix {
        lowered.overrides.flag_prefixes.insert(lowered.types[0].id.clone(), prefix);
    }
    Some(lowered)
}

pub(super) fn union(cx: &Context<'_>, args: TokenStream, item: &Item, errors: &mut Errors) -> Option<Lowered> {
    let args = UnionArgs::parse(args).map_err(|error| errors.push(error)).unwrap_or_default();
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
                let ty = &fields.unnamed[0].ty;
                let payload = types::lower(ty, TypeCx::default(), errors);
                if payload.as_ref().is_some_and(types::has_error_kind) {
                    errors.at(ty, types::ERROR_KIND);
                }
                payload.map(Some)
            }
            syn::Fields::Unit => Some(None),
            syn::Fields::Unnamed(_) | syn::Fields::Named(_) => {
                errors.at(variant, "a union variant holds one payload, `Variant(Payload) = n`, or none, `Variant = n`");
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
                doc: docs::member(&variant.attrs, &variant.ident, Some(&item.ident.to_string()), errors),
            });
        }
    }
    let mut lowered =
        one(cx.type_def(&item.ident, doc, TypeKind::Union { repr: Repr::U32, sized: args.sized, variants }));
    if let Some(kind) = args.c_kind {
        lowered.overrides.kinds.insert(lowered.types[0].id.clone(), kind);
    }
    Some(lowered)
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
    // A newtype of a platform object holds none as its object does.
    let Some(inner @ (TypeRef::Prim(_) | TypeRef::NativePointer | TypeRef::NativeId(_) | TypeRef::WebObject)) = inner
    else {
        errors.at(
            &item.fields,
            "a newtype is a tuple struct of one primitive or platform object: `pub struct X(pub u64);`",
        );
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
            let doc = docs::member(&variant.attrs, &variant.ident, Some(&item.ident.to_string()), errors);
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
        let allowed: &[Key] = match of {
            FieldsOf::Record => &[Key::Bit, Key::CCount, Key::Capacity],
            FieldsOf::Options => &[Key::Bit, Key::CCount],
            FieldsOf::Registration | FieldsOf::Mirror => &[Key::CCount],
        };
        let helpers = attrs::helpers(&field.attrs, allowed, "this field", errors);
        if of == FieldsOf::Registration && types::registration_callback(&field.ty).is_some() {
            continue;
        }
        let doc = docs::member(&field.attrs, ident, Some(&item.ident.to_string()), errors);
        let Some(ty) = types::lower(&field.ty, TypeCx::default(), errors) else { continue };
        if let Some(count) = count(&ty, helpers.c_count, errors) {
            counts.push((ident.to_string(), count));
        }
        let capacity = helpers.capacity.and_then(|constant| {
            if !matches!(ty, TypeRef::List(_)) {
                errors.at(&constant, "only a list field holds its items inline, up to a `capacity`");
                return None;
            }
            Some(snake(&constant.to_string()))
        });
        let error_kind = match (&ty, of) {
            (TypeRef::Optional(inner), FieldsOf::Record | FieldsOf::Mirror) => {
                **inner != TypeRef::ErrorKind && types::has_error_kind(inner)
            }
            (ty, _) => types::has_error_kind(ty),
        };
        if error_kind {
            errors.at(&field.ty, types::ERROR_KIND);
        }
        let bit = match of {
            FieldsOf::Options => options_bit(&ty, helpers.bit, &field.ty, errors),
            FieldsOf::Record => match options_bit(&ty, helpers.bit, &field.ty, errors) {
                Bit::Set(bit) => Bit::Set(bit),
                Bit::None(()) | Bit::Absent => Bit::Absent,
            },
            FieldsOf::Registration | FieldsOf::Mirror => {
                if let TypeRef::Optional(inner) = &ty
                    && types::encodes_none(inner) == Some(false)
                {
                    errors.at(
                        &field.ty,
                        "a registration's `Option` field holds text, JSON, a platform object or an object, which \
                         can hold none itself",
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
        fields.push(Field { name: ident.to_string(), ty, bit, capacity, c: None, doc });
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

/// An options' or record's field's bit: an `Option` has one unless its type
/// can hold none, a `Vec` defaults to empty, and other fields are required.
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

/// Checks that the docs of `item` and its fields link each of `fields` that
/// they name.
fn linked_fields(item: &ItemStruct, fields: &[Field], errors: &mut Errors) {
    let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
    docs::unlinked_fields(&item.attrs, &item.ident, &names, errors);
    for field in &item.fields {
        if let Some(ident) = &field.ident {
            docs::unlinked_fields(&field.attrs, ident, &names, errors);
        }
    }
}

pub(super) fn type_doc(attrs: &[Attribute], ident: &syn::Ident, errors: &mut Errors) -> Doc {
    docs::item(attrs, ident, Some(&ident.to_string()), Allowed { errors: false, release: false }, errors).doc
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
