//! The C ABI as the model's C projection lays it out: the model's types as
//! C types, and functions as C parameter lists.
//!
//! It is the contract of every binding that calls the C library directly.
//! The C emitter declares the headers and their exports by it, and an
//! emitter of a direct C consumer, such as Zig's, lowers each call through
//! it rather than restating the layout, so that its calls match what the
//! headers declare. A form that this lowering has no rule for yet is an
//! error, which such an emitter reports and leaves the item out for.
//!
//! | Model | C |
//! |---|---|
//! | primitive | its `<stdint.h>` or C type: `u32` is `uint32_t`, `f64` `double` |
//! | native pointer | `void*` |
//! | native ID | its integer: `uint32_t` or `uint64_t` |
//! | web object | `mln_web_object`, `web.h`'s ID of a JavaScript object |
//! | error kind | `mln_status`, `MLN_STATUS_OK` for none |
//! | enum, newtype, object | the type's typedef: an object is a handle |
//! | flags | their set's typedef, `uint32_t` or `uint64_t` |
//! | record, union or unsized options in a field | the struct by value |
//! | text or JSON parameter, field or callback parameter | `mln_buffer_view` |
//! | optional field | its value's type, set by its bit or as none |
//! | unsized record or union parameter of a callback | the struct by value |
//! | unsized record parameter | the struct by value |
//! | sized record, union or registration parameter, a callback's too | `const T*`, never null |
//! | options parameter | `const T*`, where null means the defaults |
//! | optional object, text or JSON parameter | its value's form: a null handle or empty text is none |
//! | other optional parameter | `const T*` of its value's field form, null for none |
//! | list parameter or field | `const T*` and its C count |
//! | record's list of sized records | also its C stride, `uint32_t` |
//! | record's list with a capacity | `T name[CAP]` and its C count |
//! | bytes parameter or field | `const uint8_t*` and its C size |
//! | `&self` | the owner's handle, named for its C receiver |
//! | returned value but text or a list | `T* out_<c_result>` |
//! | returned options | `T* out_<c_result>`, with the bit of each field that holds a value |
//! | returned optional value but an object or text | also `bool* out_has_<c_result>` |
//! | returned text or JSON | `char* out_x`, `x_capacity`, `out_x_length` |
//! | returned list | `mln_<item>_list* out_<c_result>`, a view |
//! | returned list of a parameter's length | `T* out_<c_result>`, the caller's array of that length |
//! | returned completion | `const mln_completion* completion`, null for none of a command's |
//! | returned `Started<T>` | `T* out_<c_result>` and the completion |
//!
//! A method lends the text, bytes, lists and objects' handles of the value
//! it returns, however deep, and a returned list's items, from its
//! receiver: they stay valid until the next call of the same function on
//! the same handle, from any thread, or until the handle is retired
//! ([`lent_result`]), so a host serializes such calls. An object
//! that a method returns itself is a new handle, the caller's to release.
//! A completion's value is lent until its callback returns
//! ([`completion_value`]). A list that the
//! library lends of sized records gives the distance between its items,
//! which a newer library's larger records make greater than the caller's
//! size of them.
//!
//! Every function returns `mln_status` and takes `mln_diagnostic*
//! out_diagnostic` last, but the release that a single-phase object gains,
//! which returns nothing, and an infallible free function of no parameters
//! that returns a scalar, which returns it ([`Returns::Value`]).
//!
//! Some members have fixed names, which every consumer may name too: a
//! sized struct's `size`; a union's `kind` and `data`; a registration's
//! [`REGISTRATION_CALLBACK`], `user_data`, `release_user_data` and `queue`;
//! a record's or options type's presence mask `fields`; a list view's
//! `size`, `item_size`, `items` and `count` ([`list_members`]); and the out
//! parameters `out_<c_result>` and `out_has_<c_result>`.
//!
//! Every handle can be stale and every delivery queue released, so any C
//! function that takes either can fail with `MLN_STATUS_INVALID_STATE`, even
//! where the model's function can't fail ([`queued_registrations`]).

use mln_ffi_model::c;
use mln_ffi_model::index::Index as Model;
use mln_ffi_model::schema::{
    ErrorKind, Execution, Field, Function, IdWidth, Param, Phases, Prim, REGISTRATION_CALLBACK, Role, TypeDef,
    TypeKind, TypeRef,
};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};

/// A C type, as a header spells it and as bindgen names it in Rust.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CType {
    /// A C or `<stdint.h>` type: its C and Rust names.
    Scalar(&'static str, &'static str),
    /// A typedef of the headers, such as `mln_log_severity`.
    Named(String),
    /// A pointer to const data, or to mutable data.
    Pointer { to: Box<CType>, mutable: bool },
    /// An array of `len` items in a struct, where `len` is a constant's C
    /// name.
    Array { of: Box<CType>, len: String },
    /// `void`, behind a pointer.
    Void,
}

impl CType {
    pub(crate) fn named(name: impl Into<String>) -> Self {
        Self::Named(name.into())
    }

    fn pointer(to: Self, mutable: bool) -> Self {
        Self::Pointer { to: Box::new(to), mutable }
    }

    /// The declaration of `name` of this type: `const mln_log_handler*
    /// handler`.
    pub(crate) fn declare(&self, name: &str) -> String {
        match self {
            Self::Array { of, len } => format!("{} {name}[{len}]", of.c()),
            _ => format!("{} {name}", self.c()),
        }
    }

    /// The type as C spells it.
    pub(crate) fn c(&self) -> String {
        match self {
            Self::Scalar(c, _) => (*c).to_owned(),
            Self::Named(name) => name.clone(),
            Self::Void => "void".to_owned(),
            Self::Pointer { to, mutable: false } => format!("const {}*", to.c()),
            Self::Pointer { to, mutable: true } => format!("{}*", to.c()),
            Self::Array { of, len } => format!("{}[{len}]", of.c()),
        }
    }

    /// The type as bindgen names it, where `c_void` is
    /// `core::ffi::c_void`.
    pub(crate) fn rust(&self) -> TokenStream {
        match self {
            Self::Scalar(_, rust) => {
                let ident = format_ident!("{rust}");
                quote!(#ident)
            }
            Self::Named(name) => {
                let ident = format_ident!("{name}");
                quote!(#ident)
            }
            Self::Void => quote!(c_void),
            Self::Pointer { to, mutable: false } => {
                let to = to.rust();
                quote!(*const #to)
            }
            Self::Pointer { to, mutable: true } => {
                let to = to.rust();
                quote!(*mut #to)
            }
            Self::Array { of, len } => {
                let of = of.rust();
                let len = format_ident!("{len}");
                quote!([#of; #len as usize])
            }
        }
    }
}

/// A primitive's C and Rust names.
pub(crate) fn scalar(prim: Prim) -> CType {
    let (c, rust) = match prim {
        Prim::Bool => ("bool", "bool"),
        Prim::U8 => ("uint8_t", "u8"),
        Prim::U16 => ("uint16_t", "u16"),
        Prim::U32 => ("uint32_t", "u32"),
        Prim::U64 => ("uint64_t", "u64"),
        Prim::I8 => ("int8_t", "i8"),
        Prim::I16 => ("int16_t", "i16"),
        Prim::I32 => ("int32_t", "i32"),
        Prim::I64 => ("int64_t", "i64"),
        Prim::F32 => ("float", "f32"),
        Prim::F64 => ("double", "f64"),
        Prim::Usize => ("size_t", "usize"),
    };
    CType::Scalar(c, rust)
}

/// `uint32_t`, the size of a sized struct.
pub(crate) fn size() -> CType {
    scalar(Prim::U32)
}

/// Where a value is, which decides how it crosses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// A struct's field.
    Field,
    /// A function's parameter.
    Param,
    /// A callback's parameter, which the library lends.
    CallbackParam,
}

/// A C parameter or struct member: its name and type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Member {
    pub(crate) name: String,
    pub(crate) ty: CType,
}

impl Member {
    fn new(name: impl Into<String>, ty: CType) -> Self {
        Self { name: name.into(), ty }
    }
}

/// The C type of `ty` at `place`, as one member. A list parameter is two,
/// so [`signature`] lowers it.
///
/// # Errors
///
/// When `ty` has no C form at `place`.
pub(crate) fn value(model: &Model<'_>, ty: &TypeRef, place: Place) -> Result<CType, String> {
    match ty {
        TypeRef::Prim(prim) => Ok(scalar(*prim)),
        TypeRef::String | TypeRef::Json => Ok(CType::named("mln_buffer_view")),
        TypeRef::NativePointer => Ok(CType::pointer(CType::Void, true)),
        TypeRef::NativeId(IdWidth::U32) => Ok(scalar(Prim::U32)),
        TypeRef::NativeId(IdWidth::U64) => Ok(scalar(Prim::U64)),
        TypeRef::WebObject => Ok(CType::named("mln_web_object")),
        TypeRef::ErrorKind => Ok(CType::named("mln_status")),
        // A wake is only an options field.
        TypeRef::Wake if place == Place::Field => Ok(CType::named("mln_wake")),
        TypeRef::Ref(id) => {
            let def = model.ty(id)?;
            let name = || CType::named(def.c.name.clone());
            match (&def.kind, place) {
                (TypeKind::Record { sized: false, .. } | TypeKind::Enum { .. } |
TypeKind::Flags { .. } | TypeKind::Newtype { .. } | TypeKind::Object { .. },
_) |
(TypeKind::Record { .. } | TypeKind::Union { .. } | TypeKind::Options {
sized: false, .. }, Place::Field) |
(TypeKind::Union { sized: false, .. }, Place::CallbackParam) => Ok(name()),
                (
                    TypeKind::Record { .. }
                    | TypeKind::Union { .. }
                    | TypeKind::Options { sized: true, .. }
                    | TypeKind::Registration { .. },
                    Place::Param,
                )
                // A sized value that a callback takes, which can grow only
                // behind a pointer.
                | (TypeKind::Record { sized: true, .. } | TypeKind::Union { sized: true, .. }, Place::CallbackParam)
                // An options type's registration, null for none, which keeps
                // a size of its own.
                | (TypeKind::Registration { .. }, Place::Field) => Ok(CType::pointer(name(), false)),
                _ => Err(format!("no C form for a `{id}` in a {}", place.what())),
            }
        }
        // A field's none is its bit's, or its value's own. A parameter's is
        // its value's own, the null handle or empty text, or else a null
        // pointer to the value.
        TypeRef::Optional(inner) => {
            if place == Place::Field || holds_none(model, inner)? {
                value(model, inner, place)
            } else {
                Ok(CType::pointer(value(model, inner, Place::Field)?, false))
            }
        }
        _ => Err(format!("no C form for {ty:?} in a {}", place.what())),
    }
}

/// Whether a value of `ty` can hold none itself in C: text and JSON as
/// empty text, a platform object, or a newtype of one, as null or 0, and an
/// object as the null handle.
///
/// # Errors
///
/// When `ty` names a type that the model lacks.
pub(crate) fn holds_none(model: &Model<'_>, ty: &TypeRef) -> Result<bool, String> {
    Ok(match ty {
        TypeRef::String | TypeRef::Json | TypeRef::NativePointer | TypeRef::NativeId(_) | TypeRef::WebObject => true,
        TypeRef::Ref(id) => {
            let kind = &model.ty(id)?.kind;
            matches!(kind, TypeKind::Object { .. }) || kind.is_platform_newtype()
        }
        _ => false,
    })
}

/// The word that names the buffer parameters of `function`'s returned text
/// or JSON, `x` in `out_x`, `x_capacity` and `out_x_length`, if it returns
/// either.
pub(crate) fn returned_text(function: &Function) -> Option<&'static str> {
    let value = match &function.result {
        Some(TypeRef::Optional(inner)) => Some(&**inner),
        result => result.as_ref(),
    };
    match value {
        Some(TypeRef::String) => Some("text"),
        Some(TypeRef::Json) => Some("json"),
        _ => None,
    }
}

/// How a function writes the returned text that [`returned_text`] names
/// `word` to its caller's buffer.
pub(crate) fn returned_text_lifetimes(word: &str) -> String {
    format!(
        "The function writes the result and a terminating NUL to `out_{word}` only when `{word}_capacity` is greater \
         than the result's length. It always sets `out_{word}_length` to the length without the NUL."
    )
}

impl Place {
    fn what(self) -> &'static str {
        match self {
            Self::Field => "field",
            Self::Param => "parameter",
            Self::CallbackParam => "callback's parameter",
        }
    }
}

/// The members of a record's or options type's struct, in ABI order: its
/// size if it is sized, its presence mask `fields` if it has one, and its
/// fields.
///
/// # Errors
///
/// When `def` is neither, or a field has no C form.
pub(crate) fn record_members(model: &Model<'_>, def: &TypeDef) -> Result<Vec<Member>, String> {
    let (TypeKind::Record { sized, fields } | TypeKind::Options { sized, fields }) = &def.kind else {
        return Err(format!("`{}` is neither a record nor options", def.id));
    };
    let mut members = Vec::new();
    if *sized {
        members.push(Member::new("size", size()));
    }
    if let Some(mask) = &def.c.fields {
        members.push(Member::new("fields", CType::named(mask.clone())));
    }
    for field in fields {
        members.extend(field_members(model, field)?);
    }
    Ok(members)
}

/// A union's C form: the members of its data union, one for each variant
/// with a payload, and of its struct: its size if it is sized, its kind,
/// and its data if a variant has a payload.
///
/// # Errors
///
/// When `def` is no union, or a payload has no C form.
pub(crate) fn union_members(model: &Model<'_>, def: &TypeDef) -> Result<(Vec<Member>, Vec<Member>), String> {
    let TypeKind::Union { sized, variants, .. } = &def.kind else {
        return Err(format!("`{}` is no union", def.id));
    };
    let mut data = Vec::new();
    for variant in variants {
        if let Some(payload) = &variant.payload {
            data.push(Member::new(&variant.name, value(model, payload, Place::Field)?));
        }
    }
    let mut members = Vec::new();
    if *sized {
        members.push(Member::new("size", size()));
    }
    let kind = def.c.kind.as_ref().ok_or_else(|| format!("`{}` has no C kind enum", def.id))?;
    members.push(Member::new("kind", CType::named(kind.clone())));
    if let Some(name) = &def.c.data {
        members.push(Member::new("data", CType::named(name.clone())));
    }
    Ok((data, members))
}

/// The members that `field` is.
///
/// # Errors
///
/// When its type has no C form in a field.
pub(crate) fn field_members(model: &Model<'_>, field: &Field) -> Result<Vec<Member>, String> {
    let count = field.c.as_ref().and_then(|c| c.count.as_deref());
    if let (Some(capacity), TypeRef::List(item)) = (&field.capacity, &field.ty) {
        let count = count.ok_or_else(|| format!("the list `{}` has no C count", field.name))?;
        let len = model.constant(capacity).ok_or_else(|| format!("no constant `{capacity}`"))?.c.clone();
        return Ok(vec![
            Member::new(&field.name, CType::Array { of: Box::new(value(model, item, Place::Field)?), len }),
            Member::new(count, scalar(Prim::Usize)),
        ]);
    }
    let mut members = members(model, &field.name, &field.ty, count)?;
    if let Some(stride) = field.c.as_ref().and_then(|c| c.stride.as_deref()) {
        members.push(Member::new(stride, scalar(Prim::U32)));
    }
    Ok(members)
}

/// The members that value `name` of type `ty` is, in a struct or a
/// parameter list: one, or a list's pointer and its C count, `count`. An
/// optional field is its value's members, which its bit or a value that
/// holds none leaves out.
///
/// # Errors
///
/// When `ty` has no C form in a field, or a list has no count.
pub(crate) fn members(model: &Model<'_>, name: &str, ty: &TypeRef, count: Option<&str>) -> Result<Vec<Member>, String> {
    match ty {
        TypeRef::List(item) => {
            let count = count.ok_or_else(|| format!("the list `{name}` has no C count"))?;
            Ok(vec![
                Member::new(name, CType::pointer(value(model, item, Place::Field)?, false)),
                Member::new(count, scalar(Prim::Usize)),
            ])
        }
        TypeRef::Bytes => members(model, name, &TypeRef::List(Box::new(TypeRef::Prim(Prim::U8))), count),
        TypeRef::Optional(inner) => members(model, name, inner, count),
        ty => Ok(vec![Member::new(name, value(model, ty, Place::Field)?)]),
    }
}

/// The members of a registration's struct: its size, callback, user data,
/// the user data's release, its delivery queue unless the callback is
/// synchronous, the fields of the callback's rules ([`rules_fields`]), and
/// then its own fields.
///
/// # Errors
///
/// When a field has no C form.
pub(crate) fn registration_members(
    model: &Model<'_>,
    callback_id: &str,
    synchronous: bool,
    fields: &[Field],
) -> Result<Vec<Member>, String> {
    let mut members = vec![
        Member::new("size", size()),
        Member::new(REGISTRATION_CALLBACK, CType::named(model.ty(callback_id)?.c.name.clone())),
        Member::new("user_data", CType::pointer(CType::Void, true)),
        Member::new("release_user_data", CType::named("mln_user_data_release")),
    ];
    if !synchronous {
        members.push(Member::new("queue", CType::named("mln_delivery_queue")));
    }
    for field in rules_fields(model, callback_id)?.iter().chain(fields) {
        members.extend(field_members(model, field)?);
    }
    Ok(members)
}

/// The fields of the rules that synchronous callback `callback_id` names,
/// which a registration of it holds in place of a nested struct: a host
/// that leaves the callback null gives the rules instead. None for a
/// callback without rules.
///
/// # Errors
///
/// When the rules aren't a record without a presence mask, which C doesn't
/// flatten yet.
pub(crate) fn rules_fields(model: &Model<'_>, callback_id: &str) -> Result<Vec<Field>, String> {
    let TypeKind::Callback { rules, .. } = &model.ty(callback_id)?.kind else {
        return Err(format!("`{callback_id}` is no callback"));
    };
    let Some(rules) = rules else { return Ok(Vec::new()) };
    let def = model.ty(rules)?;
    match &def.kind {
        TypeKind::Record { fields, .. } if def.c.fields.is_none() => Ok(fields.clone()),
        _ => {
            Err(format!("no C form for `{rules}`, the rules of `{callback_id}`, which aren't a record without a mask"))
        }
    }
}

/// Where a synchronous callback `def` writes its result: `out_result`, or
/// for a list of records or a value that holds text, bytes or lists, which
/// the callback's memory would have to outlive it for, `out_response`, which
/// the host answers through [`response_function`]'s function. None for a
/// callback without a result.
///
/// # Errors
///
/// When the result has no C form in a callback, as a list of other items
/// than records has none.
pub(crate) fn callback_out(model: &Model<'_>, def: &TypeDef) -> Result<Option<Member>, String> {
    let TypeKind::Callback { returns: Some(returns), .. } = &def.kind else { return Ok(None) };
    if let TypeRef::List(item) = returns {
        if !matches!(&**item, TypeRef::Ref(id) if matches!(model.ty(id)?.kind, TypeKind::Record { .. })) {
            return Err(format!("no C form for a callback's result {returns:?} yet"));
        }
        return Ok(Some(Member::new("out_response", CType::pointer(CType::named(response(def)), true))));
    }
    if holds_memory(model, returns) {
        if holds_handle(model, returns) {
            return Err(format!("no C form for a callback's result {returns:?}, which holds an object"));
        }
        return Ok(Some(Member::new("out_response", CType::pointer(CType::named(response(def)), true))));
    }
    Ok(Some(Member::new("out_result", CType::pointer(value(model, returns, Place::Field)?, true))))
}

/// Whether callback `def` returns an `mln_status`: a synchronous one that
/// has a result, which the library ignores on a failure. Any other returns
/// nothing, as the library has nothing to do with its status.
pub(crate) fn callback_returns_status(def: &TypeDef) -> bool {
    matches!(def.kind, TypeKind::Callback { synchronous: true, returns: Some(_), .. })
}

/// The C name of the answer that synchronous callback `def` fills, when its
/// result is a list: `mln_<callback>_response`, an opaque struct that only
/// the library makes, whose pointer names the call that it answers.
pub(crate) fn response(def: &TypeDef) -> String {
    format!("{}_response", def.c.name)
}

/// How a synchronous callback answers through its [`response`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answering {
    /// `mln_<callback>_response_push(response, const T* item)` adds an item
    /// to the list that the callback answers with.
    Push,
    /// `mln_<callback>_response_set(response, value)` sets the value that
    /// the callback answers with, in place of an earlier one.
    Set,
}

/// The name, signature and kind of the function that answers through
/// synchronous callback `def`'s [`response`], for a callback whose
/// [`callback_out`] is one: it copies what it's given.
///
/// # Errors
///
/// When the callback has no result, or its item or value has no C form.
pub(crate) fn response_function(model: &Model<'_>, def: &TypeDef) -> Result<(String, Signature, Answering), String> {
    let TypeKind::Callback { returns: Some(returns), .. } = &def.kind else {
        return Err(format!("`{}` answers with nothing", def.id));
    };
    let response_param = Member::new("response", CType::pointer(CType::named(response(def)), true));
    let diagnostic = Member::new("out_diagnostic", CType::pointer(CType::named("mln_diagnostic"), true));
    let (verb, answering, param) = match returns {
        TypeRef::List(item) => {
            ("push", Answering::Push, Member::new("item", CType::pointer(value(model, item, Place::Field)?, false)))
        }
        value_type => ("set", Answering::Set, Member::new("value", value(model, value_type, Place::Param)?)),
    };
    let params = vec![response_param, param, diagnostic];
    Ok((format!("{}_{verb}", response(def)), Signature { returns: Returns::Status, params }, answering))
}

/// A callback typedef's parameters: the user data, then the callback's. A
/// list of records is a pointer to its list view (`mln_<item>_list`), whose
/// stride lets a newer library's items grow, and any other list a pointer
/// to its items and their count.
///
/// # Errors
///
/// When a parameter has no C form.
pub(crate) fn callback_params(model: &Model<'_>, params: &[Param]) -> Result<Vec<Member>, String> {
    let mut members = vec![Member::new("user_data", CType::pointer(CType::Void, true))];
    for param in params {
        match &param.ty {
            TypeRef::List(item) => match &**item {
                TypeRef::Ref(id) if let Some(list) = &model.ty(id)?.c.list => {
                    members.push(Member::new(&param.name, CType::pointer(CType::named(list.clone()), false)));
                }
                TypeRef::Ref(id)
                    if matches!(
                        model.ty(id)?.kind,
                        TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. }
                    ) =>
                {
                    return Err(format!(
                        "no C form for a list of `{id}` without a list view in a callback's parameter"
                    ));
                }
                _ => members.extend(self::members(model, &param.name, &param.ty, param.c_count.as_deref())?),
            },
            ty => members.push(Member::new(&param.name, value(model, ty, Place::CallbackParam)?)),
        }
    }
    Ok(members)
}

/// The members of the view of a lent list of `def`, `mln_<id>_list`: its
/// size, the distance between its items, which a newer library's larger
/// records make greater than the caller's size of them, its items and their
/// count.
///
/// # Errors
///
/// When `def` has no list view, or no C form in a field.
pub(crate) fn list_members(model: &Model<'_>, def: &TypeDef) -> Result<Vec<Member>, String> {
    if def.c.list.is_none() {
        return Err(format!("`{}` has no C list view", def.id));
    }
    let item = value(model, &TypeRef::Ref(def.id.clone()), Place::Field)?;
    Ok(vec![
        Member::new("size", size()),
        Member::new("item_size", size()),
        Member::new("items", CType::pointer(item, false)),
        Member::new("count", scalar(Prim::Usize)),
    ])
}

/// Whether a value of `ty` holds text, bytes or lists, which the library
/// lends rather than gives.
pub(crate) fn holds_memory(model: &Model<'_>, ty: &TypeRef) -> bool {
    ty.holds_memory(&|id| model.ty(id).ok().map(|def| &def.kind))
}

/// Whether `function`'s returned value lends its caller memory from the
/// receiver ([`lent_result_lifetimes`]): a list that C doesn't write to the
/// caller's array, or a value that holds text, bytes or lists, but text
/// itself, which C writes to the caller's buffer.
pub(crate) fn lent_result(model: &Model<'_>, function: &Function) -> bool {
    if function.result_len.is_some() || returned_text(function).is_some() {
        return false;
    }
    match &function.result {
        Some(TypeRef::Completion(_) | TypeRef::Started(_)) | None => false,
        Some(result) => holds_memory(model, result),
    }
}

/// What a method's header says of the handles that it takes: the thread
/// that a thread-bound method belongs to, and how long a method that takes
/// its object after a release does so.
pub(crate) fn receiver_lifetimes(model: &Model<'_>, function: &Function) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    let ends_later = function.role == Role::Dispose && function.result.is_some();
    if !function.thread_bound && !function.after_release && !ends_later {
        return Ok(lines);
    }
    let owner =
        function.owner.as_deref().ok_or_else(|| format!("`{}`: only a method takes its receiver", function.id))?;
    let receiver = receiver(model.ty(owner)?)?;
    if function.thread_bound {
        lines.push(format!(
            "`{receiver}` belongs to the first thread that calls one of its thread-bound functions, until it's \
             released: a call of this function from another thread returns MLN_STATUS_WRONG_THREAD."
        ));
    }
    if ends_later {
        lines.push(format!(
            "The functions that take `{receiver}` after a release take it until the teardown that this starts ends. \
             A dispose while a release or dispose is pending leaves `{receiver}` to that teardown."
        ));
    }
    if function.after_release {
        lines.push(format!(
            "It takes `{receiver}` while a release or dispose of it is pending, until the teardown that it started \
             ends."
        ));
    }
    Ok(lines)
}

/// How long the memory that `function`'s returned value lends stays valid,
/// for a function that [`lent_result`] says lends some.
///
/// # Errors
///
/// When the function names no out parameter.
pub(crate) fn lent_result_lifetimes(model: &Model<'_>, function: &Function) -> Result<String, String> {
    let word = result_word(model, function)?;
    let owner = function.owner.as_deref().ok_or_else(|| format!("`{}` has no receiver to lend from", function.id))?;
    let receiver = receiver(model.ty(owner)?)?;
    let retiring = retiring_methods(model, owner);
    let ends = if retiring.is_empty() {
        format!("`{receiver}` is released")
    } else {
        format!("{} ends `{receiver}`", retiring.join(" or "))
    };
    let mut text = format!(
        "What `out_{word}` points to stays valid until the next call of this function with the same \
         `{receiver}`, from any thread, or until {ends}. Make one such call at a time, and copy what you keep \
         before the next."
    );
    if function.result.as_ref().is_some_and(|result| holds_handle(model, result)) {
        text.push_str(" So do the handles that it holds, which the caller doesn't release.");
    }
    Ok(text)
}

/// The C functions, as `name()`, of the methods that retire the object
/// `owner` in place of a release.
pub(crate) fn retiring_methods(model: &Model<'_>, owner: &str) -> Vec<String> {
    model
        .api
        .functions
        .iter()
        .filter(|function| function.retires && function.owner.as_deref() == Some(owner))
        .map(|function| format!("{}()", function.c))
        .collect()
}

/// Whether a value of `ty` holds an object's handle inside a record,
/// options, union or list, which it lends ([`holds_memory`]).
pub(crate) fn holds_handle(model: &Model<'_>, ty: &TypeRef) -> bool {
    fn inside(model: &Model<'_>, ty: &TypeRef, seen: &mut Vec<String>) -> bool {
        match ty {
            TypeRef::Optional(inner) | TypeRef::List(inner) => inside(model, inner, seen),
            TypeRef::Ref(id) => {
                if seen.contains(id) {
                    return false;
                }
                seen.push(id.clone());
                match model.ty(id).map(|def| &def.kind) {
                    Ok(TypeKind::Object { .. }) => true,
                    Ok(TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. }) => {
                        fields.iter().any(|field| inside(model, &field.ty, seen))
                    }
                    Ok(TypeKind::Union { variants, .. }) => variants
                        .iter()
                        .filter_map(|variant| variant.payload.as_ref())
                        .any(|payload| inside(model, payload, seen)),
                    _ => false,
                }
            }
            _ => false,
        }
    }
    let value = match ty {
        TypeRef::Optional(inner) => &**inner,
        ty => ty,
    };
    // An object itself is a handle of the caller's own.
    if let TypeRef::Ref(id) = value
        && matches!(model.ty(id).map(|def| &def.kind), Ok(TypeKind::Object { .. }))
    {
        return false;
    }
    inside(model, value, &mut Vec::new())
}

/// The word that names a value of `def` in C: an object's receiver, and the
/// parameter of a struct.
///
/// # Errors
///
/// When the model gives `def` no C receiver.
pub(crate) fn receiver(def: &TypeDef) -> Result<&str, String> {
    def.c.receiver.as_deref().ok_or_else(|| format!("`{}` has no C receiver", def.id))
}

/// The out parameter that a function writes a value to, of word `word`.
pub(crate) fn out(word: &str) -> String {
    format!("out_{word}")
}

/// The word of the out parameter that `function` writes its result to: the
/// model's `c_result`, or the receiver of the result's type.
///
/// # Errors
///
/// When the model names none.
pub(crate) fn result_word<'a>(model: &Model<'a>, function: &'a Function) -> Result<&'a str, String> {
    if let Some(word) = &function.c_result {
        return Ok(word);
    }
    let value = match &function.result {
        Some(TypeRef::Optional(inner) | TypeRef::Started(inner)) => Some(&**inner),
        result => result.as_ref(),
    };
    match value {
        Some(TypeRef::Ref(id)) => receiver(model.ty(id)?),
        _ => Err(format!("`{}` names no C out parameter for its result", function.id)),
    }
}

/// Whether `function`'s completion may be null, as a command's is: its
/// caller needn't learn when it finishes.
pub(crate) fn completion_nullable(function: &Function) -> bool {
    function.execution == Execution::Command
}

/// Whether `function` returns its result itself in C.
pub(crate) fn returns_directly(model: &Model<'_>, function: &Function) -> bool {
    c::returns_directly(function, |id| model.ty(id).ok().map(|def| &def.kind))
}

/// The status that a C function returns for an error of `kind`.
pub(crate) fn status(kind: ErrorKind) -> &'static str {
    c::Status::Error(kind).constant()
}

/// The parameters of `function` that register a callback through a
/// delivery queue, which the C function rejects with
/// `MLN_STATUS_INVALID_STATE` once that queue is released: a function that
/// takes one can fail in C whatever the model says.
///
/// # Errors
///
/// When a registration names no callback of the model.
pub(crate) fn queued_registrations<'a>(model: &Model<'_>, function: &'a Function) -> Result<Vec<&'a Param>, String> {
    let mut queued = Vec::new();
    for param in &function.params {
        if let TypeRef::Ref(id) = &param.ty
            && let TypeKind::Registration { callback, .. } = &model.ty(id)?.kind
            && matches!(model.ty(callback)?.kind, TypeKind::Callback { synchronous: false, .. })
        {
            queued.push(param);
        }
    }
    Ok(queued)
}

/// What a C function returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Returns {
    /// `mln_status`, with `out_diagnostic` last.
    Status,
    /// Nothing: a single-phase object's release.
    Void,
    /// The function's scalar result, of an infallible free function of no
    /// parameters.
    Value(CType),
}

/// The C form of a function: what it returns and its parameters.
pub(crate) struct Signature {
    pub(crate) returns: Returns,
    pub(crate) params: Vec<Member>,
}

/// The C signature of `function`.
///
/// # Errors
///
/// When a parameter or the result has no C form.
pub(crate) fn signature(model: &Model<'_>, function: &Function) -> Result<Signature, String> {
    let not_yet = |what: &str| Err(format!("`{}`: no C form for {what} yet", function.id));
    if let Some(result) = &function.result
        && returns_directly(model, function)
    {
        return Ok(Signature { returns: Returns::Value(value(model, result, Place::Field)?), params: Vec::new() });
    }
    if function.consumes && lent_result(model, function) {
        return Err(format!("`{}` consumes its receiver, so it has no handle to lend its result from", function.id));
    }
    if function.retires && lent_result(model, function) {
        return Err(format!("`{}` retires its receiver, so it has no handle to lend its result from", function.id));
    }
    let mut params = Vec::new();
    if let Some(owner) = &function.owner
        && function.role != Role::Constructor
    {
        let owner = model.ty(owner)?;
        params.push(Member::new(receiver(owner)?, CType::named(owner.c.name.clone())));
    }
    for param in &function.params {
        match (&param.ty, param.pass) {
            (TypeRef::List(_) | TypeRef::Bytes, _) => {
                params.extend(members(model, &param.name, &param.ty, param.c_count.as_deref())?);
            }
            _ => params.push(Member::new(&param.name, value(model, &param.ty, Place::Param)?)),
        }
    }
    let optional = matches!(function.result, Some(TypeRef::Optional(_)));
    let result = match &function.result {
        // A dispose's completion stays with the binding.
        _ if function.role == Role::Dispose => None,
        Some(TypeRef::Optional(inner)) => Some(&**inner),
        result => result.as_ref(),
    };
    let completion = Member::new("completion", CType::pointer(CType::named("mln_completion"), false));
    match result {
        None => {}
        Some(TypeRef::Completion(value)) => {
            if let Some(value) = value {
                completion_value(model, value).map_err(|error| format!("`{}`: {error}", function.id))?;
            }
            params.push(completion);
        }
        Some(TypeRef::Started(object)) => {
            let word = result_word(model, function)?;
            params.push(Member::new(out(word), CType::pointer(value(model, object, Place::Field)?, true)));
            params.push(completion);
        }
        Some(TypeRef::List(item)) => {
            let word = result_word(model, function)?;
            let ty = if function.result_len.is_some() {
                value(model, item, Place::Field)?
            } else {
                let TypeRef::Ref(id) = &**item else {
                    return not_yet(&format!("a returned list of {item:?}"));
                };
                let def = model.ty(id)?;
                CType::named(def.c.list.clone().ok_or_else(|| format!("`{id}` has no C list view"))?)
            };
            params.push(Member::new(out(word), CType::pointer(ty, true)));
        }
        Some(TypeRef::String | TypeRef::Json) => {
            let name = returned_text(function).unwrap_or("text");
            params.push(Member::new(format!("out_{name}"), CType::pointer(CType::Scalar("char", "c_char"), true)));
            params.push(Member::new(format!("{name}_capacity"), scalar(Prim::Usize)));
            params.push(Member::new(format!("out_{name}_length"), CType::pointer(scalar(Prim::Usize), true)));
        }
        Some(value @ (TypeRef::Prim(_) | TypeRef::Ref(_))) => {
            // A method lends the memory of the value's text, bytes and lists
            // from its receiver.
            if holds_memory(model, value) && function.owner.is_none() {
                return Err(format!("`{}`: a free function has no receiver to lend memory from", function.id));
            }
            let word = result_word(model, function)?;
            // Options cross only as parameters and fields but when returned.
            let ty = match value {
                TypeRef::Ref(id) if matches!(model.ty(id)?.kind, TypeKind::Options { .. }) => {
                    CType::named(model.ty(id)?.c.name.clone())
                }
                value => self::value(model, value, Place::Field)?,
            };
            params.push(Member::new(out(word), CType::pointer(ty, true)));
            if optional && !holds_none(model, value)? {
                params.push(Member::new(c::has(word), CType::pointer(scalar(Prim::Bool), true)));
            }
        }
        Some(other) => return Err(format!("`{}`: no C form for a returned {other:?}", function.id)),
    }
    params.push(Member::new("out_diagnostic", CType::pointer(CType::named("mln_diagnostic"), true)));
    Ok(Signature { returns: Returns::Status, params })
}

/// How many items a completion's result lends as its value, by the form
/// of the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ValueCount {
    /// One item.
    One,
    /// One item, or none for none.
    Optional,
    /// Any number of items, each `value_size` bytes apart.
    List,
}

/// The value of a completion as its result lends it,
/// `mln_completion_result.value`: the C type of its items and how many
/// there are. The items, and what they point to, stay valid until the
/// callback returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompletionValue {
    pub(crate) item: CType,
    pub(crate) count: ValueCount,
}

/// The value that a completion of `ty` lends its callback.
///
/// # Errors
///
/// When `ty` has no C form there yet, as an object has none.
pub(crate) fn completion_value(model: &Model<'_>, ty: &TypeRef) -> Result<CompletionValue, String> {
    let (item, count) = match ty {
        TypeRef::Optional(inner) => (&**inner, ValueCount::Optional),
        TypeRef::List(inner) => (&**inner, ValueCount::List),
        TypeRef::Bytes => (&TypeRef::Prim(Prim::U8), ValueCount::List),
        ty => (ty, ValueCount::One),
    };
    let item = match item {
        TypeRef::Ref(id) => {
            let def = model.ty(id)?;
            match &def.kind {
                TypeKind::Record { .. }
                | TypeKind::Options { .. }
                | TypeKind::Union { .. }
                | TypeKind::Enum { .. }
                | TypeKind::Flags { .. }
                | TypeKind::Newtype { .. } => CType::named(def.c.name.clone()),
                _ => return Err(format!("no C form for a completion with a `{id}` yet")),
            }
        }
        TypeRef::Prim(_) | TypeRef::String | TypeRef::Json | TypeRef::NativeId(_) | TypeRef::WebObject => {
            value(model, item, Place::Field)?
        }
        other => return Err(format!("no C form for a completion with a {other:?} yet")),
    };
    Ok(CompletionValue { item, count })
}

/// A function of a module's C API.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ModuleFunction<'a> {
    /// A function of the model.
    Function(&'a Function),
    /// The release that single-phase object `owner` gains.
    Release(&'a TypeDef),
}

/// Checks that no struct of the C API holds a sized record, options type
/// or union by value, as a field, an item of a fixed list or a union's
/// payload: a sized type can grow, which would move every member after it,
/// so a struct embeds only types that never grow, and a later release
/// extends the struct that holds one instead. A record that C flattens
/// ([`flattened_only`]) is no struct.
///
/// # Errors
///
/// For each struct that holds a sized type by value, the first.
pub(crate) fn check_embedding(model: &Model<'_>) -> Result<(), String> {
    let sized = |ty: &TypeRef| -> Option<String> {
        let TypeRef::Ref(id) = (match ty {
            TypeRef::Optional(inner) => &**inner,
            ty => ty,
        }) else {
            return None;
        };
        match model.ty(id).ok()?.kind {
            TypeKind::Record { sized: true, .. }
            | TypeKind::Options { sized: true, .. }
            | TypeKind::Union { sized: true, .. } => Some(id.clone()),
            _ => None,
        }
    };
    for def in &model.api.types {
        let held: Vec<(&str, &TypeRef)> = match &def.kind {
            TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                if flattened_only(model, def) {
                    continue;
                }
                fields
                    .iter()
                    .map(|field| match (&field.ty, &field.capacity) {
                        (TypeRef::List(item), Some(_)) => (field.name.as_str(), &**item),
                        (ty, _) => (field.name.as_str(), ty),
                    })
                    .collect()
            }
            TypeKind::Union { variants, .. } => {
                variants.iter().filter_map(|variant| Some((variant.name.as_str(), variant.payload.as_ref()?))).collect()
            }
            _ => continue,
        };
        for (name, ty) in held {
            if let Some(id) = sized(ty) {
                return Err(format!(
                    "`{}.{name}` holds a sized `{id}` by value, which couldn't grow without moving what follows it: \
                     make `{id}` unsized, and grow what holds it instead",
                    def.id
                ));
            }
        }
    }
    Ok(())
}

/// Whether `def` is a record that C flattens wherever it appears, and no
/// other item names, so that it has no C form: a stream's item, as C calls
/// the stream's callback with each item's fields as its parameters, or a
/// synchronous callback's rules, whose fields its registrations hold.
pub(crate) fn flattened_only(model: &Model<'_>, def: &TypeDef) -> bool {
    fn names(ty: &TypeRef, id: &str) -> bool {
        match ty {
            TypeRef::Ref(other) => other == id,
            TypeRef::List(inner) | TypeRef::Optional(inner) | TypeRef::Started(inner) => names(inner, id),
            TypeRef::Completion(inner) => inner.as_deref().is_some_and(|inner| names(inner, id)),
            _ => false,
        }
    }
    let id = def.id.as_str();
    let item = model.api.types.iter().any(|other| match &other.kind {
        TypeKind::Callback { stream: Some(stream), .. } => stream.item == id && !stream.batch,
        TypeKind::Callback { rules, .. } => rules.as_deref() == Some(id),
        _ => false,
    });
    if !item || !matches!(def.kind, TypeKind::Record { .. }) {
        return false;
    }
    let in_types = model.api.types.iter().any(|other| match &other.kind {
        TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } | TypeKind::Registration { fields, .. } => {
            fields.iter().any(|field| names(&field.ty, id))
        }
        TypeKind::Union { variants, .. } => {
            variants.iter().filter_map(|variant| variant.payload.as_ref()).any(|ty| names(ty, id))
        }
        TypeKind::Newtype { inner } => names(inner, id),
        TypeKind::Callback { params, returns, .. } => {
            params.iter().any(|param| names(&param.ty, id)) || returns.as_ref().is_some_and(|ty| names(ty, id))
        }
        TypeKind::Object { .. } | TypeKind::Enum { .. } | TypeKind::Flags { .. } => false,
    });
    let in_functions = model.api.functions.iter().any(|function| {
        function.params.iter().any(|param| names(&param.ty, id))
            || function.result.as_ref().is_some_and(|ty| names(ty, id))
    });
    !in_types && !in_functions
}

/// The functions of `module` in source order, with each single-phase
/// object's release after its last constructor, or after the module's
/// functions for an object that has none. An object that its methods retire
/// has no release.
pub(crate) fn module_functions<'a>(model: &Model<'a>, module: &str) -> Vec<ModuleFunction<'a>> {
    let functions: Vec<&Function> = model.api.functions.iter().filter(|function| function.module == module).collect();
    let mut releases: Vec<&TypeDef> = model
        .api
        .types
        .iter()
        .filter(|def| {
            def.module == module
                && matches!(def.kind, TypeKind::Object { phases: Phases::One })
                && def.c.release.is_some()
        })
        .collect();
    let mut out = Vec::new();
    for (index, function) in functions.iter().enumerate() {
        out.push(ModuleFunction::Function(function));
        let constructs = |other: &&Function| other.role == Role::Constructor && other.owner == function.owner;
        if let Some(owner) = &function.owner
            && constructs(function)
            && !functions[index + 1..].iter().any(constructs)
            && let Some(position) = releases.iter().position(|release| release.id == *owner)
        {
            out.push(ModuleFunction::Release(releases.remove(position)));
        }
    }
    out.extend(releases.into_iter().map(ModuleFunction::Release));
    out
}

/// The release of single-phase object `owner`, which takes its handle and
/// returns nothing.
///
/// # Errors
///
/// When the object has no C receiver.
pub(crate) fn single_phase_release(owner: &TypeDef) -> Result<Signature, String> {
    Ok(Signature {
        returns: Returns::Void,
        params: vec![Member::new(receiver(owner)?, CType::named(owner.c.name.clone()))],
    })
}

#[cfg(test)]
mod tests {
    use mln_ffi_model::c::{Overrides, project};
    use mln_ffi_model::schema::{Api, CField, CNames, Doc, FORMAT, Overflow, Pass, Repr, Stream};

    use super::*;

    /// The model's statuses are the values of `mln_status` in base.h, which
    /// defines them.
    #[test]
    #[cfg_attr(
        any(target_os = "android", target_env = "ohos"),
        ignore = "reads the C headers, which the device's copy of this package lacks"
    )]
    fn statuses_are_the_headers() {
        let manifest = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
        let base = std::fs::read_to_string(manifest.join("../../ffi/c/include/maplibre_native_c/base.h")).unwrap();
        let declared: Vec<(String, i32)> = base
            .lines()
            .filter_map(|line| {
                let (name, value) = line.trim().strip_suffix(',')?.split_once(" = ")?;
                Some((name.strip_prefix("MLN_STATUS_").map(|_| name.to_owned())?, value.parse().ok()?))
            })
            .collect();
        let model: Vec<(String, i32)> =
            c::Status::ALL.iter().map(|status| (status.constant().to_owned(), status.value())).collect();
        assert_eq!(declared, model);
    }

    fn def(id: &str, kind: TypeKind) -> TypeDef {
        TypeDef {
            id: id.to_owned(),
            module: "logging".to_owned(),
            rust: String::new(),
            remote: None,
            c: CNames::default(),
            doc: Doc::default(),
            kind,
        }
    }

    /// `api` with its C names.
    fn projected(mut api: Api) -> Api {
        project(&mut api, &Overrides::default()).unwrap();
        api
    }

    fn api() -> Api {
        let fields = |names: &[&str]| -> Vec<Field> {
            names
                .iter()
                .map(|name| Field {
                    name: (*name).to_owned(),
                    ty: TypeRef::Prim(Prim::U32),
                    bit: mln_ffi_model::schema::Bit::Absent,
                    capacity: None,
                    c: None,
                    doc: Doc::default(),
                })
                .collect()
        };
        projected(Api {
            format: FORMAT,
            epoch: 0,
            modules: Vec::new(),
            types: vec![
                def("log_severity", TypeKind::Enum { repr: Repr::U32, values: Vec::new() }),
                def(
                    "log_severities",
                    TypeKind::Flags {
                        of: Some("log_severity".to_owned()),
                        offset: 0,
                        repr: Repr::U32,
                        bits: Vec::new(),
                        constants: Vec::new(),
                    },
                ),
                def("logical_size", TypeKind::Record { sized: true, fields: fields(&["width", "height"]) }),
                def("lat_lng", TypeKind::Record { sized: false, fields: fields(&["latitude", "longitude"]) }),
                def("style_expression", TypeKind::Object { phases: Phases::One }),
                def(
                    "log_callback",
                    TypeKind::Callback {
                        method: "log".to_owned(),
                        method_doc: Doc::default(),
                        params: Vec::new(),
                        returns: None,
                        reentrant: false,
                        synchronous: false,
                        stream: Some(Stream {
                            capacity: 1,
                            overflow: Overflow::DropOldest,
                            item: "log_message".to_owned(),
                            batch: false,
                        }),
                        rules: None,
                    },
                ),
            ],
            functions: Vec::new(),
            constants: Vec::new(),
        })
    }

    fn function(owner: Option<&str>, name: &str, params: Vec<Param>, result: Option<TypeRef>) -> Function {
        Function {
            id: name.to_owned(),
            name: name.to_owned(),
            module: "logging".to_owned(),
            owner: owner.map(ToOwned::to_owned),
            rust: String::new(),
            c: String::new(),
            role: if owner.is_some() { Role::Method } else { Role::Free },
            execution: Execution::Immediate,
            consumes: false,
            params,
            result,
            fallible: true,
            result_len: None,
            c_result: None,
            errors: Vec::new(),
            completion_errors: Vec::new(),
            platforms: None,
            stream_name: None,
            thread_bound: false,
            after_release: false,
            retires: false,
            doc: Doc::default(),
        }
    }

    fn declared(signature: &Signature) -> Vec<String> {
        signature.params.iter().map(|param| param.ty.declare(&param.name)).collect()
    }

    #[test]
    fn values_lower_by_where_they_are() {
        let api = api();
        let model = Model::new(&api);
        let r = |id: &str| TypeRef::Ref(id.to_owned());
        let cases = [
            (TypeRef::Prim(Prim::I64), Place::CallbackParam, "int64_t"),
            (TypeRef::String, Place::CallbackParam, "mln_buffer_view"),
            (TypeRef::Json, Place::Param, "mln_buffer_view"),
            (TypeRef::String, Place::Field, "mln_buffer_view"),
            (r("log_severity"), Place::Field, "mln_log_severity"),
            (r("log_severities"), Place::Param, "mln_log_severity_flags"),
            (r("logical_size"), Place::Field, "mln_logical_size"),
            (r("logical_size"), Place::Param, "const mln_logical_size*"),
            (r("style_expression"), Place::Param, "mln_style_expression"),
            (TypeRef::NativePointer, Place::Field, "void*"),
            (TypeRef::NativeId(IdWidth::U64), Place::Field, "uint64_t"),
            (TypeRef::WebObject, Place::Field, "mln_web_object"),
        ];
        for (ty, place, expected) in cases {
            assert_eq!(value(&model, &ty, place).map(|ty| ty.c()), Ok(expected.to_owned()), "{ty:?} {place:?}");
        }
        assert!(value(&model, &r("log_callback"), Place::Param).is_err());
        // A field's none is its bit's or its value's, an object's or text's
        // its value's, and another value's a null pointer to it.
        let optional = |ty| TypeRef::Optional(Box::new(ty));
        let cases = [
            (optional(r("style_expression")), Place::Field, "mln_style_expression"),
            (optional(r("style_expression")), Place::Param, "mln_style_expression"),
            (optional(TypeRef::String), Place::Param, "mln_buffer_view"),
            (optional(TypeRef::Prim(Prim::F64)), Place::Field, "double"),
            (optional(TypeRef::Prim(Prim::F64)), Place::Param, "const double*"),
            (optional(TypeRef::Prim(Prim::I64)), Place::CallbackParam, "const int64_t*"),
            (optional(r("log_severity")), Place::Param, "const mln_log_severity*"),
            (optional(r("logical_size")), Place::Param, "const mln_logical_size*"),
            (optional(r("lat_lng")), Place::Param, "const mln_lat_lng*"),
            (r("lat_lng"), Place::Param, "mln_lat_lng"),
            (optional(TypeRef::ErrorKind), Place::Field, "mln_status"),
        ];
        for (ty, place, expected) in cases {
            assert_eq!(value(&model, &ty, place).map(|ty| ty.c()), Ok(expected.to_owned()), "{ty:?} {place:?}");
        }
    }

    #[test]
    fn functions_take_their_receiver_values_outputs_and_diagnostic() {
        let api = api();
        let model = Model::new(&api);
        let param = |name: &str, ty| Param { name: name.to_owned(), ty, pass: Pass::Owned, c_count: None };
        let cases = [
            (
                function(
                    None,
                    "log_set_async_severities",
                    vec![param("mask", TypeRef::Ref("log_severities".to_owned()))],
                    None,
                ),
                Returns::Status,
                vec!["mln_log_severity_flags mask", "mln_diagnostic* out_diagnostic"],
            ),
            (
                function(Some("style_expression"), "evaluate", Vec::new(), Some(TypeRef::Json)),
                Returns::Status,
                vec![
                    "mln_style_expression expression",
                    "char* out_json",
                    "size_t json_capacity",
                    "size_t* out_json_length",
                    "mln_diagnostic* out_diagnostic",
                ],
            ),
            (
                function(
                    Some("style_expression"),
                    "get_size",
                    vec![
                        Param {
                            c_count: Some("id_count".to_owned()),
                            pass: Pass::Lent,
                            ..param("ids", TypeRef::List(Box::new(TypeRef::Prim(Prim::U32))))
                        },
                        Param { c_count: Some("pixels_size".to_owned()), ..param("pixels", TypeRef::Bytes) },
                    ],
                    Some(TypeRef::Ref("logical_size".to_owned())),
                ),
                Returns::Status,
                vec![
                    "mln_style_expression expression",
                    "const uint32_t* ids",
                    "size_t id_count",
                    "const uint8_t* pixels",
                    "size_t pixels_size",
                    "mln_logical_size* out_size",
                    "mln_diagnostic* out_diagnostic",
                ],
            ),
            (
                function(None, "run", Vec::new(), Some(TypeRef::Completion(None))),
                Returns::Status,
                vec!["const mln_completion* completion", "mln_diagnostic* out_diagnostic"],
            ),
            (
                function(
                    None,
                    "count",
                    Vec::new(),
                    Some(TypeRef::Completion(Some(Box::new(TypeRef::Prim(Prim::U64))))),
                ),
                Returns::Status,
                vec!["const mln_completion* completion", "mln_diagnostic* out_diagnostic"],
            ),
        ];
        let optional = |ty| Some(TypeRef::Optional(Box::new(ty)));
        let more = [
            (
                function(None, "set", vec![param("name", TypeRef::Optional(Box::new(TypeRef::String)))], None),
                Returns::Status,
                vec!["mln_buffer_view name", "mln_diagnostic* out_diagnostic"],
            ),
            (
                function(None, "get", Vec::new(), optional(TypeRef::String)),
                Returns::Status,
                vec![
                    "char* out_text",
                    "size_t text_capacity",
                    "size_t* out_text_length",
                    "mln_diagnostic* out_diagnostic",
                ],
            ),
            (
                Function {
                    c_result: Some("zoom".to_owned()),
                    ..function(Some("style_expression"), "get_zoom", Vec::new(), optional(TypeRef::Prim(Prim::F64)))
                },
                Returns::Status,
                vec![
                    "mln_style_expression expression",
                    "double* out_zoom",
                    "bool* out_has_zoom",
                    "mln_diagnostic* out_diagnostic",
                ],
            ),
            (
                function(None, "get_center", Vec::new(), Some(TypeRef::Ref("lat_lng".to_owned()))),
                Returns::Status,
                vec!["mln_lat_lng* out_lng", "mln_diagnostic* out_diagnostic"],
            ),
            (
                Function { fallible: false, ..function(None, "version", Vec::new(), Some(TypeRef::Prim(Prim::U32))) },
                Returns::Value(scalar(Prim::U32)),
                Vec::new(),
            ),
        ];
        for (function, returns, params) in cases.into_iter().chain(more) {
            let signature = signature(&model, &function).unwrap();
            assert_eq!(signature.returns, returns, "{}", function.id);
            assert_eq!(declared(&signature), params, "{}", function.id);
        }
        // A consumed object crosses as its handle, as a consuming receiver
        // does.
        let consuming = [
            (
                Function { consumes: true, ..function(Some("style_expression"), "merge", Vec::new(), None) },
                vec!["mln_style_expression expression", "mln_diagnostic* out_diagnostic"],
            ),
            (
                function(
                    None,
                    "take",
                    vec![Param {
                        pass: Pass::Consumed,
                        ..param("expression", TypeRef::Ref("style_expression".to_owned()))
                    }],
                    None,
                ),
                vec!["mln_style_expression expression", "mln_diagnostic* out_diagnostic"],
            ),
        ];
        for (function, params) in consuming {
            let signature = signature(&model, &function).unwrap();
            assert_eq!(declared(&signature), params, "{}", function.id);
        }
        let release = single_phase_release(model.ty("style_expression").unwrap()).unwrap();
        assert_eq!(
            (release.returns.clone(), declared(&release)),
            (Returns::Void, vec!["mln_style_expression expression".to_owned()])
        );
    }

    #[test]
    fn fields_lower_to_their_members() {
        let api = api();
        let model = Model::new(&api);
        let r = |id: &str| TypeRef::Ref(id.to_owned());
        let cases = [
            (
                "available_images",
                TypeRef::List(Box::new(TypeRef::String)),
                vec!["const mln_buffer_view* available_images", "size_t available_image_count"],
            ),
            ("feature", TypeRef::Optional(Box::new(TypeRef::Json)), vec!["mln_buffer_view feature"]),
            ("expression", TypeRef::Optional(Box::new(r("style_expression"))), vec!["mln_style_expression expression"]),
            ("size", TypeRef::Optional(Box::new(r("logical_size"))), vec!["mln_logical_size size"]),
            ("pixels", TypeRef::Bytes, vec!["const uint8_t* pixels", "size_t pixels_size"]),
        ];
        for (name, ty, expected) in cases {
            let count = match ty {
                TypeRef::List(_) => Some("available_image_count".to_owned()),
                TypeRef::Bytes => Some("pixels_size".to_owned()),
                _ => None,
            };
            let field = Field {
                name: name.to_owned(),
                ty,
                bit: mln_ffi_model::schema::Bit::Absent,
                capacity: None,
                c: Some(CField { bit: None, count, stride: None }),
                doc: Doc::default(),
            };
            let members = field_members(&model, &field).unwrap();
            let declared: Vec<String> = members.iter().map(|member| member.ty.declare(&member.name)).collect();
            assert_eq!(declared, expected, "{name}");
        }
    }

    #[test]
    fn a_single_phase_objects_release_follows_its_last_constructor() {
        let mut api = api();
        api.types.push(def("registry", TypeKind::Object { phases: Phases::One }));
        let mut api = projected(api);
        let constructor = |name: &str| Function {
            role: Role::Constructor,
            ..function(Some("style_expression"), name, Vec::new(), Some(TypeRef::Ref("style_expression".to_owned())))
        };
        api.functions = vec![
            constructor("create"),
            function(Some("style_expression"), "get_info", Vec::new(), None),
            constructor("parse"),
            function(Some("style_expression"), "evaluate", Vec::new(), Some(TypeRef::Json)),
        ];
        let model = Model::new(&api);
        let order: Vec<String> = module_functions(&model, "logging")
            .into_iter()
            .map(|function| match function {
                ModuleFunction::Function(function) => function.name.clone(),
                ModuleFunction::Release(owner) => format!("{} release", owner.id),
            })
            .collect();
        assert_eq!(order, ["create", "get_info", "parse", "style_expression release", "evaluate", "registry release"]);
    }

    /// The surface of the lent shapes: a sized record that holds text, a
    /// record of a list of them, one of a list of fixed capacity, and the
    /// functions that return them.
    fn lending_api() -> Api {
        let mut api = api();
        let field = |name: &str, ty: TypeRef| Field {
            name: name.to_owned(),
            ty,
            bit: mln_ffi_model::schema::Bit::Absent,
            capacity: None,
            c: None,
            doc: Doc::default(),
        };
        let r = |id: &str| TypeRef::Ref(id.to_owned());
        let list = |ty: TypeRef| TypeRef::List(Box::new(ty));
        api.types.extend([
            def(
                "region",
                TypeKind::Record {
                    sized: true,
                    fields: vec![field("id", TypeRef::Prim(Prim::I64)), field("name", TypeRef::String)],
                },
            ),
            def("region_batch", TypeKind::Record { sized: false, fields: vec![field("regions", list(r("region")))] }),
            def(
                "zoom_levels",
                TypeKind::Record {
                    sized: false,
                    fields: vec![Field {
                        capacity: Some("max_zoom_levels".to_owned()),
                        ..field("levels", list(TypeRef::Prim(Prim::U16)))
                    }],
                },
            ),
            def("registry", TypeKind::Object { phases: Phases::One }),
        ]);
        api.constants.push(mln_ffi_model::schema::Constant {
            id: "max_zoom_levels".to_owned(),
            module: "logging".to_owned(),
            rust: String::new(),
            ty: Prim::U32,
            value: 8,
            c: String::new(),
            doc: Doc::default(),
        });
        let method = |name: &str, result| function(Some("style_expression"), name, Vec::new(), Some(result));
        api.functions = vec![
            method("regions", list(r("region"))),
            Function {
                result_len: Some("ids".to_owned()),
                ..function(
                    Some("style_expression"),
                    "measure",
                    vec![Param {
                        name: "ids".to_owned(),
                        ty: list(TypeRef::Prim(Prim::I64)),
                        pass: Pass::Lent,
                        c_count: None,
                    }],
                    Some(list(TypeRef::Prim(Prim::U64))),
                )
            },
            method("get_region", r("region")),
            Function {
                role: Role::Constructor,
                execution: Execution::Operation,
                ..function(Some("registry"), "load", Vec::new(), Some(TypeRef::Started(Box::new(r("registry")))))
            },
            Function { execution: Execution::Command, ..method("set_limit", TypeRef::Completion(None)) },
            function(None, "get_any_region", Vec::new(), Some(r("region"))),
        ];
        let mut overrides = Overrides::default();
        overrides.counts.insert(("measure".to_owned(), "ids".to_owned()), "id_count".to_owned());
        overrides.results.insert("measure".to_owned(), "sizes".to_owned());
        project(&mut api, &overrides).unwrap();
        api
    }

    #[test]
    fn lent_results_lower_to_views_caller_arrays_and_handles() {
        let api = lending_api();
        let model = Model::new(&api);
        let of = |name: &str| api.functions.iter().find(|function| function.name == name).unwrap();
        let cases = [
            (
                "regions",
                vec![
                    "mln_style_expression expression",
                    "mln_region_list* out_regions",
                    "mln_diagnostic* out_diagnostic",
                ],
            ),
            (
                "measure",
                vec![
                    "mln_style_expression expression",
                    "const int64_t* ids",
                    "size_t id_count",
                    "uint64_t* out_sizes",
                    "mln_diagnostic* out_diagnostic",
                ],
            ),
            (
                "get_region",
                vec!["mln_style_expression expression", "mln_region* out_region", "mln_diagnostic* out_diagnostic"],
            ),
            (
                "load",
                vec![
                    "mln_registry* out_registry",
                    "const mln_completion* completion",
                    "mln_diagnostic* out_diagnostic",
                ],
            ),
            (
                "set_limit",
                vec![
                    "mln_style_expression expression",
                    "const mln_completion* completion",
                    "mln_diagnostic* out_diagnostic",
                ],
            ),
        ];
        for (name, expected) in cases {
            let signature = signature(&model, of(name)).unwrap();
            assert_eq!(declared(&signature), expected, "{name}");
        }
        // A method's result that holds memory lends it from the receiver; a
        // free function has none to lend it from.
        let lends: Vec<bool> = ["regions", "measure", "get_region", "load", "set_limit"]
            .into_iter()
            .map(|name| lent_result(&model, of(name)))
            .collect();
        assert_eq!(lends, [true, false, true, false, false]);
        assert!(signature(&model, of("get_any_region")).err().unwrap_or_default().contains("no receiver"));
        assert_eq!(
            lent_result_lifetimes(&model, of("get_region")).as_deref(),
            Ok("What `out_region` points to stays valid until the next call of this function with the same \
                 `expression`, from any thread, or until `expression` is released. Make one such call at a time, and \
                 copy what you keep before the next.")
        );
        let nullable: Vec<bool> = ["set_limit", "load"].into_iter().map(|name| completion_nullable(of(name))).collect();
        assert_eq!(nullable, [true, false]);
    }

    #[test]
    fn lent_lists_carry_their_stride_and_fixed_lists_their_capacity() {
        let api = lending_api();
        let model = Model::new(&api);
        let members = |id: &str| -> Vec<String> {
            let def = model.ty(id).unwrap();
            record_members(&model, def).unwrap().iter().map(|member| member.ty.declare(&member.name)).collect()
        };
        assert_eq!(
            members("region_batch"),
            ["const mln_region* regions", "size_t region_count", "uint32_t region_size"]
        );
        assert_eq!(members("zoom_levels"), ["uint16_t levels[MLN_MAX_ZOOM_LEVELS]", "size_t level_count"]);
        let view: Vec<String> = list_members(&model, model.ty("region").unwrap())
            .unwrap()
            .iter()
            .map(|member| member.ty.declare(&member.name))
            .collect();
        assert_eq!(view, ["uint32_t size", "uint32_t item_size", "const mln_region* items", "size_t count"]);
        assert!(list_members(&model, model.ty("lat_lng").unwrap()).is_err());
        // A list of fixed capacity is inside its struct: no memory to lend.
        assert!(!holds_memory(&model, &TypeRef::Ref("zoom_levels".to_owned())));
        assert!(holds_memory(&model, &TypeRef::Ref("region_batch".to_owned())));
    }

    #[test]
    fn completion_values_lend_their_items_by_form() {
        let api = lending_api();
        let model = Model::new(&api);
        let r = |id: &str| TypeRef::Ref(id.to_owned());
        let cases = [
            (TypeRef::Prim(Prim::U64), "uint64_t", ValueCount::One),
            (TypeRef::Json, "mln_buffer_view", ValueCount::One),
            (r("region"), "mln_region", ValueCount::One),
            (TypeRef::Optional(Box::new(r("region"))), "mln_region", ValueCount::Optional),
            (TypeRef::Optional(Box::new(TypeRef::String)), "mln_buffer_view", ValueCount::Optional),
            (TypeRef::List(Box::new(r("region"))), "mln_region", ValueCount::List),
            (TypeRef::Bytes, "uint8_t", ValueCount::List),
            (r("log_severity"), "mln_log_severity", ValueCount::One),
        ];
        for (ty, item, count) in cases {
            let value = completion_value(&model, &ty).unwrap();
            assert_eq!((value.item.c(), value.count), (item.to_owned(), count), "{ty:?}");
        }
        assert!(completion_value(&model, &r("style_expression")).is_err());
    }
}
