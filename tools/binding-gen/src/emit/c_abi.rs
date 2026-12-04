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
//! | enum, newtype, object | the type's typedef: an object is a handle |
//! | flags of `e` | `mln_<e>_flags` |
//! | record, union in a field | the struct by value |
//! | text or JSON parameter, field or callback parameter | `mln_buffer_view` |
//! | optional field | its value's type, set by its bit or as none |
//! | record, union or registration parameter | `const T*`, never null |
//! | options parameter | `const T*`, where null means the defaults |
//! | list parameter or field | `const T*` and its C count |
//! | bytes parameter or field | `const uint8_t*` and its C size |
//! | `&self` | the owner's handle, named for its C receiver |
//! | returned object or record | `T* out_<receiver>` |
//! | returned text or JSON | `char* out_x`, `x_capacity`, `out_x_length` |
//! | returned completion | `const mln_completion* completion` |
//!
//! Every function returns `mln_status` and takes `mln_diagnostic*
//! out_diagnostic` last, but the release that a single-phase object gains,
//! which returns nothing.
//!
//! Some members have fixed names, which every consumer may name too: a
//! sized struct's `size`; a union's `kind` and `data`; a registration's
//! [`REGISTRATION_CALLBACK`], `user_data`, `release_user_data` and `queue`;
//! an options type's presence mask `fields`; and the out parameter
//! `out_<receiver>`.
//!
//! Every handle can be stale and every delivery queue released, so any C
//! function that takes either can fail with `MLN_STATUS_INVALID_STATE`, even
//! where the model's function can't fail ([`queued_registrations`]).

use mln_ffi_model::index::Index as Model;
use mln_ffi_model::schema::{
    ErrorKind, Field, Function, IdWidth, Param, Pass, Phases, Prim, REGISTRATION_CALLBACK, Role, TypeDef, TypeKind,
    TypeRef,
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
        format!("{} {name}", self.c())
    }

    /// The type as C spells it.
    pub(crate) fn c(&self) -> String {
        match self {
            Self::Scalar(c, _) => (*c).to_owned(),
            Self::Named(name) => name.clone(),
            Self::Void => "void".to_owned(),
            Self::Pointer { to, mutable: false } => format!("const {}*", to.c()),
            Self::Pointer { to, mutable: true } => format!("{}*", to.c()),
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
        TypeRef::Ref(id) => {
            let def = model.ty(id)?;
            let name = || CType::named(def.c.name.clone());
            match (&def.kind, place) {
                (
                    TypeKind::Record { .. }
                    | TypeKind::Union { .. }
                    | TypeKind::Options { .. }
                    | TypeKind::Registration { .. },
                    Place::Param,
                ) => Ok(CType::pointer(name(), false)),
                (
                    TypeKind::Enum { .. } | TypeKind::Flags { .. } | TypeKind::Newtype { .. } | TypeKind::Object { .. },
                    _,
                )
                | (TypeKind::Record { .. } | TypeKind::Union { .. }, Place::Field | Place::CallbackParam) => Ok(name()),
                _ => Err(format!("no C form for a `{id}` in a {}", place.what())),
            }
        }
        TypeRef::Optional(inner) => {
            // A field's own form is its bit's, or the record's rule's, and an
            // object's none is the null handle wherever it is.
            let object = matches!(&**inner, TypeRef::Ref(id) if matches!(model.ty(id)?.kind, TypeKind::Object { .. }));
            if object && place == Place::Field {
                value(model, inner, place)
            } else {
                Err(format!("no C form for an optional {inner:?} in a {} yet", place.what()))
            }
        }
        _ => Err(format!("no C form for {ty:?} in a {}", place.what())),
    }
}

/// The word that names the buffer parameters of `function`'s returned text
/// or JSON, `x` in `out_x`, `x_capacity` and `out_x_length`, if it returns
/// either.
pub(crate) fn returned_text(function: &Function) -> Option<&'static str> {
    match function.result {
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

/// The members of a record's struct, in ABI order.
///
/// # Errors
///
/// When a field has no C form.
pub(crate) fn record_members(model: &Model<'_>, sized: bool, fields: &[Field]) -> Result<Vec<Member>, String> {
    let mut members = Vec::new();
    if sized {
        members.push(Member::new("size", size()));
    }
    for field in fields {
        members.extend(field_members(model, field)?);
    }
    Ok(members)
}

/// The members that `field` is.
///
/// # Errors
///
/// When its type has no C form in a field.
pub(crate) fn field_members(model: &Model<'_>, field: &Field) -> Result<Vec<Member>, String> {
    let count = field.c.as_ref().and_then(|c| c.count.as_deref());
    members(model, &field.name, &field.ty, count)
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
/// synchronous, and then its fields.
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
    for field in fields {
        members.extend(field_members(model, field)?);
    }
    Ok(members)
}

/// A callback typedef's parameters: the user data, then the callback's.
///
/// # Errors
///
/// When a parameter has no C form.
pub(crate) fn callback_params(model: &Model<'_>, params: &[Param]) -> Result<Vec<Member>, String> {
    let mut members = vec![Member::new("user_data", CType::pointer(CType::Void, true))];
    for param in params {
        members.push(Member::new(&param.name, value(model, &param.ty, Place::CallbackParam)?));
    }
    Ok(members)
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

/// The out parameter that a function writes a value to, whose type's
/// receiver is `receiver`.
pub(crate) fn out(receiver: &str) -> String {
    format!("out_{receiver}")
}

/// The status that a C function returns for an error of `kind`.
pub(crate) fn status(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::InvalidArgument => "MLN_STATUS_INVALID_ARGUMENT",
        ErrorKind::InvalidState => "MLN_STATUS_INVALID_STATE",
        ErrorKind::Unsupported => "MLN_STATUS_UNSUPPORTED",
        ErrorKind::Failed => "MLN_STATUS_NATIVE_ERROR",
        ErrorKind::Cancelled => "MLN_STATUS_CANCELLED",
        ErrorKind::Busy => "MLN_STATUS_BUSY",
        ErrorKind::TargetLost => "MLN_STATUS_TARGET_LOST",
        ErrorKind::NotFound => "MLN_STATUS_NOT_FOUND",
        ErrorKind::AlreadyExists => "MLN_STATUS_ALREADY_EXISTS",
    }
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Returns {
    /// `mln_status`, with `out_diagnostic` last.
    Status,
    /// Nothing: a single-phase object's release.
    Void,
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
    if function.consumes {
        return not_yet("a consuming receiver");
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
            (_, Pass::Consumed) => return not_yet(&format!("the consumed `{}`", param.name)),
            (TypeRef::Optional(_), _) => return not_yet(&format!("the optional `{}`", param.name)),
            (TypeRef::List(_) | TypeRef::Bytes, _) => {
                params.extend(members(model, &param.name, &param.ty, param.c_count.as_deref())?);
            }
            _ => params.push(Member::new(&param.name, value(model, &param.ty, Place::Param)?)),
        }
    }
    match &function.result {
        None => {}
        Some(TypeRef::Optional(_)) => return not_yet("an optional result"),
        Some(TypeRef::Completion(value)) => {
            if let Some(value) = value {
                completion_value(model, value).map_err(|error| format!("`{}`: {error}", function.id))?;
            }
            params.push(Member::new("completion", CType::pointer(CType::named("mln_completion"), false)));
        }
        Some(TypeRef::String | TypeRef::Json) => {
            let name = returned_text(function).unwrap_or("text");
            params.push(Member::new(format!("out_{name}"), CType::pointer(CType::Scalar("char", "c_char"), true)));
            params.push(Member::new(format!("{name}_capacity"), scalar(Prim::Usize)));
            params.push(Member::new(format!("out_{name}_length"), CType::pointer(scalar(Prim::Usize), true)));
        }
        Some(TypeRef::Ref(id)) => {
            let def = model.ty(id)?;
            // The library would lend the memory of the record's text, bytes
            // and lists to its caller, and the model doesn't say for how long.
            if let TypeKind::Record { fields, .. } = &def.kind
                && fields.iter().any(|field| holds_memory(&field.ty))
            {
                return not_yet(&format!("a returned `{id}` that holds text, bytes or lists"));
            }
            let ty = CType::named(def.c.name.clone());
            params.push(Member::new(out(receiver(def)?), CType::pointer(ty, true)));
        }
        Some(other) => return Err(format!("`{}`: no C form for a returned {other:?}", function.id)),
    }
    params.push(Member::new("out_diagnostic", CType::pointer(CType::named("mln_diagnostic"), true)));
    Ok(Signature { returns: Returns::Status, params })
}

/// The C type of the one item that a completion's result points to on
/// success, `mln_completion_result.value`, for a completion of `ty`.
///
/// # Errors
///
/// When `ty` has no C form there yet: only a primitive or a record that
/// holds no memory of its own has one, as the result lends what it points to
/// only until the callback returns.
pub(crate) fn completion_value(model: &Model<'_>, ty: &TypeRef) -> Result<CType, String> {
    match ty {
        TypeRef::Prim(prim) => Ok(scalar(*prim)),
        TypeRef::Ref(id) => {
            let def = model.ty(id)?;
            match &def.kind {
                TypeKind::Record { fields, .. } if !fields.iter().any(|field| holds_memory(&field.ty)) => {
                    Ok(CType::named(def.c.name.clone()))
                }
                _ => Err(format!("no C form for a completion with a `{id}` yet")),
            }
        }
        other => Err(format!("no C form for a completion with a {other:?} yet")),
    }
}

/// Whether a value of `ty` points to memory of its own.
fn holds_memory(ty: &TypeRef) -> bool {
    match ty {
        TypeRef::String | TypeRef::Json | TypeRef::Bytes | TypeRef::List(_) => true,
        TypeRef::Optional(inner) => holds_memory(inner),
        _ => false,
    }
}

/// A function of a module's C API.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ModuleFunction<'a> {
    /// A function of the model.
    Function(&'a Function),
    /// The release that single-phase object `owner` gains.
    Release(&'a TypeDef),
}

/// The functions of `module` in source order, with each single-phase
/// object's release after its last constructor, or after the module's
/// functions for an object that has none.
pub(crate) fn module_functions<'a>(model: &Model<'a>, module: &str) -> Vec<ModuleFunction<'a>> {
    let functions: Vec<&Function> = model.api.functions.iter().filter(|function| function.module == module).collect();
    let mut releases: Vec<&TypeDef> = model
        .api
        .types
        .iter()
        .filter(|def| def.module == module && matches!(def.kind, TypeKind::Object { phases: Phases::One }))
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
    use mln_ffi_model::schema::{Api, CField, CNames, Doc, Execution, FORMAT, Overflow, Repr, Stream};

    use super::*;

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
                    TypeKind::Flags { of: "log_severity".to_owned(), offset: 0, constants: Vec::new() },
                ),
                def("logical_size", TypeKind::Record { sized: true, fields: fields(&["width", "height"]) }),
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
            errors: Vec::new(),
            completion_errors: Vec::new(),
            platforms: None,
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
        // An optional object is its handle, which is null for none, and an
        // optional parameter has no form yet.
        let optional = |ty| TypeRef::Optional(Box::new(ty));
        assert_eq!(
            value(&model, &optional(r("style_expression")), Place::Field).map(|ty| ty.c()),
            Ok("mln_style_expression".into())
        );
        for (inner, place) in [
            (r("style_expression"), Place::Param),
            (TypeRef::String, Place::Param),
            (TypeRef::Prim(Prim::F64), Place::Field),
            (r("log_severity"), Place::Field),
        ] {
            assert!(value(&model, &optional(inner.clone()), place).is_err(), "{inner:?} {place:?}");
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
                    "log_set_async_severity_mask",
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
        for (function, returns, params) in cases {
            let signature = signature(&model, &function).unwrap();
            assert_eq!(signature.returns, returns, "{}", function.id);
            assert_eq!(declared(&signature), params, "{}", function.id);
        }
        let not_yet = [
            Function { consumes: true, ..function(Some("style_expression"), "merge", Vec::new(), None) },
            function(
                None,
                "take",
                vec![Param {
                    pass: Pass::Consumed,
                    ..param("expression", TypeRef::Ref("style_expression".to_owned()))
                }],
                None,
            ),
            function(None, "set", vec![param("name", TypeRef::Optional(Box::new(TypeRef::String)))], None),
            function(None, "get", Vec::new(), Some(TypeRef::Optional(Box::new(TypeRef::String)))),
            function(None, "read", Vec::new(), Some(TypeRef::Completion(Some(Box::new(TypeRef::Json))))),
        ];
        for function in not_yet {
            let error = signature(&model, &function).err().unwrap_or_default();
            assert!(error.contains("no C form for"), "{}: {error}", function.id);
        }
        let release = single_phase_release(model.ty("style_expression").unwrap()).unwrap();
        assert_eq!(
            (release.returns, declared(&release)),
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
                c: Some(CField { bit: None, count }),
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
}
