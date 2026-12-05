//! Rust types as the model's type references.

use syn::{GenericArgument, PathArguments, ReturnType, Type, TypeParamBound};

use super::Errors;
use crate::naming::snake;
use crate::schema::{IdWidth, Pass, Prim, TypeRef};

/// Where a type is.
#[derive(Clone, Copy, Default)]
pub(crate) struct TypeCx<'a> {
    /// The impl's type, which `Self` names.
    pub(crate) owner: Option<&'a syn::Ident>,
}

/// The type reference of `ty`, an owned value's type, or `None` after
/// reporting why it has none.
pub(crate) fn lower(ty: &Type, cx: TypeCx<'_>, errors: &mut Errors) -> Option<TypeRef> {
    match ty {
        Type::Paren(inner) => lower(&inner.elem, cx, errors),
        Type::Group(inner) => lower(&inner.elem, cx, errors),
        Type::Reference(_) => {
            errors.at(ty, "only a parameter is borrowed: use an owned type");
            None
        }
        Type::Path(path) if path.qself.is_none() => {
            let Some(segment) = path.path.segments.last() else {
                errors.at(ty, "unsupported type");
                return None;
            };
            let name = segment.ident.to_string();
            let args = generic_types(&segment.arguments);
            if let Some(prim) = Prim::from_rust(&name) {
                return no_args(ty, &args, errors).then_some(TypeRef::Prim(prim));
            }
            match name.as_str() {
                "String" => no_args(ty, &args, errors).then_some(TypeRef::String),
                "Json" => no_args(ty, &args, errors).then_some(TypeRef::Json),
                "NativePointer" => no_args(ty, &args, errors).then_some(TypeRef::NativePointer),
                "WebObject" => no_args(ty, &args, errors).then_some(TypeRef::WebObject),
                "ErrorKind" => no_args(ty, &args, errors).then_some(TypeRef::ErrorKind),
                "Wake" => no_args(ty, &args, errors).then_some(TypeRef::Wake),
                "NativeId" => match one_arg(ty, &args, errors)? {
                    Type::Path(width) if width.path.is_ident("u32") => Some(TypeRef::NativeId(IdWidth::U32)),
                    Type::Path(width) if width.path.is_ident("u64") => Some(TypeRef::NativeId(IdWidth::U64)),
                    _ => {
                        errors.at(ty, "a native ID is `NativeId<u32>` or `NativeId<u64>`");
                        None
                    }
                },
                "Option" => {
                    let item = lower(one_arg(ty, &args, errors)?, cx, errors)?;
                    optional(item, ty, errors)
                }
                "Vec" => match one_arg(ty, &args, errors)? {
                    item if is_u8(item) => Some(TypeRef::Bytes),
                    item => Some(TypeRef::List(Box::new(lower(item, cx, errors)?))),
                },
                "Box" => {
                    errors.at(ty, "a `Box<dyn Callback>` is a registration's callback field, and nothing else");
                    None
                }
                "Completion" => {
                    errors.at(ty, "a `Completion` is only returned, as `Result<Completion<T>, Error>`");
                    None
                }
                "Started" => {
                    errors.at(ty, "`Started` is only returned, as `Result<Started<Object>, Error>`");
                    None
                }
                "Result" => {
                    errors.at(ty, "only a function returns a `Result`");
                    None
                }
                "Error" => {
                    errors.at(ty, "`Error` is only the error of a returned `Result<_, Error>`");
                    None
                }
                "Self" => {
                    if let Some(owner) = cx.owner {
                        Some(TypeRef::Ref(snake(&owner.to_string())))
                    } else {
                        errors.at(ty, "`Self` names an impl's type");
                        None
                    }
                }
                _ if !matches!(segment.arguments, PathArguments::None) => {
                    errors.at(ty, "a type of the binding surface isn't generic");
                    None
                }
                _ => Some(TypeRef::Ref(snake(&name))),
            }
        }
        _ => {
            errors.at(
                ty,
                "unsupported type: use a primitive, `String`, `Json`, `Option`, `Vec` or a type of the surface",
            );
            None
        }
    }
}

/// The type reference of a parameter's type `ty`, and how it passes: a
/// reference, `&str`, `&[T]` or `&Object`, or an `Option` of one, lends its
/// value, and another type is owned. The extractor, which knows which types
/// are objects, tells a consumed object from an owned value.
pub(crate) fn param(ty: &Type, cx: TypeCx<'_>, errors: &mut Errors) -> Option<(TypeRef, Pass)> {
    let lowered = match ty {
        Type::Paren(inner) => return param(&inner.elem, cx, errors),
        Type::Group(inner) => return param(&inner.elem, cx, errors),
        Type::Reference(reference) => (borrowed(reference, cx, errors)?, Pass::Lent),
        _ => match path_named(ty, "Option").map(generic_types).as_deref() {
            Some([Type::Reference(reference)]) => (optional(borrowed(reference, cx, errors)?, ty, errors)?, Pass::Lent),
            _ => (lower(ty, cx, errors)?, Pass::Owned),
        },
    };
    if has_error_kind(&lowered.0) {
        errors.at(ty, ERROR_KIND);
        return None;
    }
    optional_rule(&lowered.0, ty, "parameter", errors).then_some(lowered)
}

/// Why an `ErrorKind` is out of place.
pub(crate) const ERROR_KIND: &str =
    "an `ErrorKind` is a value only as a record's `Option<ErrorKind>` field, whose none is no error";

/// Whether `ty` holds an `ErrorKind`.
pub(crate) fn has_error_kind(ty: &TypeRef) -> bool {
    match ty {
        TypeRef::ErrorKind => true,
        TypeRef::List(inner)
        | TypeRef::Optional(inner)
        | TypeRef::Completion(Some(inner))
        | TypeRef::Started(inner) => has_error_kind(inner),
        _ => false,
    }
}

/// The type reference of the value that `reference` lends.
fn borrowed(reference: &syn::TypeReference, cx: TypeCx<'_>, errors: &mut Errors) -> Option<TypeRef> {
    if reference.mutability.is_some() {
        errors.at(reference, "a parameter is borrowed shared, never `&mut`");
        return None;
    }
    match &*reference.elem {
        Type::Path(path) if path.path.is_ident("str") => Some(TypeRef::String),
        Type::Slice(slice) if is_u8(&slice.elem) => Some(TypeRef::Bytes),
        Type::Slice(slice) => lower(&slice.elem, cx, errors).map(|item| TypeRef::List(Box::new(item))),
        elem @ Type::Path(_) => {
            let ty = lower(elem, cx, errors)?;
            if matches!(ty, TypeRef::Ref(_)) {
                return Some(ty);
            }
            errors.at(reference, BORROWED);
            None
        }
        _ => {
            errors.at(reference, BORROWED);
            None
        }
    }
}

const BORROWED: &str = "a borrowed parameter is `&str`, `&[T]` or an object's `&Object`";

/// `Option<item>`, which can't nest.
fn optional(item: TypeRef, at: &Type, errors: &mut Errors) -> Option<TypeRef> {
    if matches!(item, TypeRef::Optional(_)) {
        errors.at(at, "`Option<Option<_>>` has no meaning in other languages");
        return None;
    }
    Some(TypeRef::Optional(Box::new(item)))
}

/// Checks that an optional parameter or result, `what`, holds a value that
/// every binding can leave out: a primitive, text, JSON, a platform object or
/// a type of the surface, which the extractor checks. A list's none is the
/// empty list, and a platform object's is null or 0.
///
/// JSON's none is a binding's null, which is also what JSON `null` decodes
/// to, so a binding can't tell the two apart: `Option<Json>` belongs where
/// `null` means none, and a function whose `null` differs from none fails
/// with `ErrorKind::NotFound` for none instead. The rule is the surface's,
/// as only its docs say what `null` means.
fn optional_rule(ty: &TypeRef, at: &Type, what: &str, errors: &mut Errors) -> bool {
    let TypeRef::Optional(inner) = ty else { return true };
    match &**inner {
        TypeRef::Prim(_)
        | TypeRef::String
        | TypeRef::Json
        | TypeRef::Ref(_)
        | TypeRef::NativePointer
        | TypeRef::NativeId(_)
        | TypeRef::WebObject => true,
        TypeRef::List(_) | TypeRef::Bytes => {
            errors.at(at, format!("an empty list is none: take the list itself as the {what}, not `Option<Vec<_>>`"));
            false
        }
        _ => {
            errors.at(
                at,
                format!("an `Option` {what} holds a primitive, text, JSON, a platform object or a type of the surface"),
            );
            false
        }
    }
}

/// Whether `ty` is `u8`.
fn is_u8(ty: &Type) -> bool {
    matches!(ty, Type::Path(path) if path.path.is_ident("u8"))
}

/// What a function returns, and whether it is fallible, from its return
/// type. A `Completion` is returned only inside `Result<_, Error>`.
pub(crate) fn lower_return(
    output: &ReturnType,
    cx: TypeCx<'_>,
    errors: &mut Errors,
) -> Option<(Option<TypeRef>, bool)> {
    let ReturnType::Type(_, ty) = output else { return Some((None, false)) };
    let result = |ty: &Type, errors: &mut Errors| {
        let lowered = lower(ty, cx, errors)?;
        if has_error_kind(&lowered) {
            errors.at(ty, ERROR_KIND);
            return None;
        }
        optional_rule(&lowered, ty, "result", errors).then_some(lowered)
    };
    if let Some(args) = path_named(ty, "Result") {
        let args = generic_types(args);
        let [ok, error] = args.as_slice() else {
            errors.at(ty, "a function returns `Result<T, Error>`");
            return None;
        };
        if !path_named(error, "Error").is_some_and(|args| matches!(args, PathArguments::None)) {
            errors.at(error, "a function fails with `mln_style::error::Error`");
            return None;
        }
        if let Some(args) = path_named(ok, "Completion") {
            let value = match generic_types(args).as_slice() {
                [value] if is_unit(value) => None,
                [value] => Some(Box::new(result(value, errors)?)),
                _ => {
                    errors.at(ok, "a completion is `Completion<T>`");
                    return None;
                }
            };
            return Some((Some(TypeRef::Completion(value)), true));
        }
        if let Some(args) = path_named(ok, "Started") {
            let args = generic_types(args);
            let [object] = args.as_slice() else {
                errors.at(ok, "`Started` is `Started<Object>`");
                return None;
            };
            return Some((Some(TypeRef::Started(Box::new(lower(object, cx, errors)?))), true));
        }
        if is_unit(ok) {
            return Some((None, true));
        }
        return Some((Some(result(ok, errors)?), true));
    }
    if is_unit(ty) {
        return Some((None, false));
    }
    Some((Some(result(ty, errors)?), false))
}

/// The trait of `Box<dyn Trait>`.
/// The callback of a registration's field, `Box<dyn Callback>` or
/// `Option<Box<dyn Callback>>`, and whether it is optional.
pub(crate) fn registration_callback(ty: &Type) -> Option<(&syn::Ident, bool)> {
    if let Some(callback) = callback_box(ty) {
        return Some((callback, false));
    }
    let inner = generic_types(path_named(ty, "Option")?);
    let [inner] = inner.as_slice() else { return None };
    callback_box(inner).map(|callback| (callback, true))
}

pub(crate) fn callback_box(ty: &Type) -> Option<&syn::Ident> {
    let args = path_named(ty, "Box")?;
    let [Type::TraitObject(object)] = generic_types(args).as_slice() else { return None };
    object.bounds.iter().find_map(|bound| match bound {
        TypeParamBound::Trait(bound) => bound.path.segments.last().map(|segment| &segment.ident),
        _ => None,
    })
}

/// Whether a reference's type can hold "none" itself, as empty text, no
/// error, a platform object's null or 0, or a null handle: `Some(true)` or
/// `Some(false)` when the reference shows it, and `None` for a type of the
/// surface, which only an object can.
pub(crate) fn encodes_none(ty: &TypeRef) -> Option<bool> {
    match ty {
        TypeRef::String
        | TypeRef::Json
        | TypeRef::ErrorKind
        | TypeRef::NativePointer
        | TypeRef::NativeId(_)
        | TypeRef::WebObject => Some(true),
        TypeRef::Ref(_) => None,
        _ => Some(false),
    }
}

/// Whether `ty` is `()`.
pub(crate) fn is_unit(ty: &Type) -> bool {
    matches!(ty, Type::Tuple(tuple) if tuple.elems.is_empty())
}

/// The generic arguments of the type path whose last segment is `name`.
pub(crate) fn path_named<'a>(ty: &'a Type, name: &str) -> Option<&'a PathArguments> {
    let Type::Path(path) = ty else { return None };
    let segment = path.path.segments.last()?;
    (path.qself.is_none() && segment.ident == name).then_some(&segment.arguments)
}

fn generic_types(arguments: &PathArguments) -> Vec<&Type> {
    match arguments {
        PathArguments::AngleBracketed(args) => args
            .args
            .iter()
            .filter_map(|arg| match arg {
                GenericArgument::Type(ty) => Some(ty),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn no_args(ty: &Type, args: &[&Type], errors: &mut Errors) -> bool {
    if !args.is_empty() {
        errors.at(ty, "this type takes no generic arguments");
    }
    args.is_empty()
}

fn one_arg<'a>(ty: &Type, args: &[&'a Type], errors: &mut Errors) -> Option<&'a Type> {
    if let [arg] = args {
        Some(arg)
    } else {
        errors.at(ty, "this type takes one generic argument");
        None
    }
}

#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::*;

    #[test]
    fn rust_types_become_type_references() {
        let owner: syn::Ident = parse_quote!(StyleExpression);
        let cx = TypeCx { owner: Some(&owner) };
        let r = |id: &str| TypeRef::Ref(id.to_owned());
        let cases: [(Type, TypeRef); 10] = [
            (parse_quote!(u32), TypeRef::Prim(Prim::U32)),
            (parse_quote!(f64), TypeRef::Prim(Prim::F64)),
            (parse_quote!(String), TypeRef::String),
            (parse_quote!(Json), TypeRef::Json),
            (parse_quote!(Option<Json>), TypeRef::Optional(Box::new(TypeRef::Json))),
            (parse_quote!(Vec<String>), TypeRef::List(Box::new(TypeRef::String))),
            (parse_quote!(Vec<u8>), TypeRef::Bytes),
            (parse_quote!(Self), r("style_expression")),
            (parse_quote!(crate::api::map::LogicalSize), r("logical_size")),
            (parse_quote!(NativeId<u64>), TypeRef::NativeId(IdWidth::U64)),
        ];
        for (ty, expected) in cases {
            let mut errors = Errors::default();
            assert_eq!(lower(&ty, cx, &mut errors), Some(expected), "{}", quote::quote!(#ty));
            assert_eq!(errors.len(), 0);
        }
    }

    #[test]
    fn parameters_pass_owned_or_lent() {
        let owner: syn::Ident = parse_quote!(StyleExpression);
        let cx = TypeCx { owner: Some(&owner) };
        let r = |id: &str| TypeRef::Ref(id.to_owned());
        let optional = |ty| TypeRef::Optional(Box::new(ty));
        let cases: [(Type, TypeRef, Pass); 12] = [
            (parse_quote!(u32), TypeRef::Prim(Prim::U32), Pass::Owned),
            (parse_quote!(String), TypeRef::String, Pass::Owned),
            (parse_quote!(&str), TypeRef::String, Pass::Lent),
            (parse_quote!(&[LatLng]), TypeRef::List(Box::new(r("lat_lng"))), Pass::Lent),
            (parse_quote!(&[u8]), TypeRef::Bytes, Pass::Lent),
            (parse_quote!(&Self), r("style_expression"), Pass::Lent),
            (parse_quote!(Registry), r("registry"), Pass::Owned),
            (parse_quote!(Option<&Registry>), optional(r("registry")), Pass::Lent),
            (parse_quote!(Option<Json>), optional(TypeRef::Json), Pass::Owned),
            (parse_quote!(Option<u32>), optional(TypeRef::Prim(Prim::U32)), Pass::Owned),
            (parse_quote!(Option<LatLng>), optional(r("lat_lng")), Pass::Owned),
            (parse_quote!(Option<NativePointer>), optional(TypeRef::NativePointer), Pass::Owned),
        ];
        for (ty, expected, pass) in cases {
            let mut errors = Errors::default();
            assert_eq!(param(&ty, cx, &mut errors), Some((expected, pass)), "{}", quote::quote!(#ty));
            assert_eq!(errors.len(), 0);
        }
    }

    #[test]
    fn types_outside_the_vocabulary_are_errors() {
        let cases: [(Type, &str); 8] = [
            (parse_quote!(&str), "only a parameter is borrowed"),
            (parse_quote!(Completion<()>), "only returned"),
            (parse_quote!(Result<u32, Error>), "only a function returns"),
            (parse_quote!(Option<Option<u32>>), "Option<Option<_>>"),
            (parse_quote!(HashMap<String, u32>), "isn't generic"),
            (parse_quote!(Box<dyn LogCallback>), "registration's callback field"),
            (parse_quote!((u32, u32)), "unsupported type"),
            (parse_quote!(NativeId<u16>), "NativeId<u32>"),
        ];
        for (ty, message) in cases {
            let mut errors = Errors::default();
            assert_eq!(lower(&ty, TypeCx::default(), &mut errors), None);
            let error = errors.finish(()).unwrap_err().to_string();
            assert!(error.contains(message), "{}: {error}", quote::quote!(#ty));
        }
        let cases: [(Type, &str); 8] = [
            (parse_quote!(&mut String), "never `&mut`"),
            (parse_quote!(&Json), "`&str`, `&[T]` or an object's `&Object`"),
            (parse_quote!(Option<ErrorKind>), "only as a record's `Option<ErrorKind>` field"),
            (parse_quote!(Option<Vec<String>>), "an empty list is none"),
            (parse_quote!(Option<&[u8]>), "an empty list is none"),
            (parse_quote!(Option<Wake>), "a platform object or a type of the surface"),
            (parse_quote!(Option<&Option<Registry>>), "or an object's `&Object`"),
            (parse_quote!(Self), "names an impl's type"),
        ];
        for (ty, message) in cases {
            let mut errors = Errors::default();
            assert_eq!(param(&ty, TypeCx::default(), &mut errors), None);
            let error = errors.finish(()).unwrap_err().to_string();
            assert!(error.contains(message), "{}: {error}", quote::quote!(#ty));
        }
    }

    #[test]
    fn returns_lower_with_their_fallibility() {
        let cases: [(ReturnType, Option<TypeRef>, bool); 7] = [
            (parse_quote!(), None, false),
            (parse_quote!(-> u32), Some(TypeRef::Prim(Prim::U32)), false),
            (parse_quote!(-> Result<(), Error>), None, true),
            (parse_quote!(-> Result<Completion<()>, Error>), Some(TypeRef::Completion(None)), true),
            (
                parse_quote!(-> Result<Completion<Json>, Error>),
                Some(TypeRef::Completion(Some(Box::new(TypeRef::Json)))),
                true,
            ),
            (parse_quote!(-> Option<String>), Some(TypeRef::Optional(Box::new(TypeRef::String))), false),
            (parse_quote!(-> Option<f64>), Some(TypeRef::Optional(Box::new(TypeRef::Prim(Prim::F64)))), false),
        ];
        for (output, result, fallible) in cases {
            let mut errors = Errors::default();
            assert_eq!(lower_return(&output, TypeCx::default(), &mut errors), Some((result, fallible)));
            assert_eq!(errors.len(), 0);
        }
        let cases: [(ReturnType, &str); 3] = [
            (parse_quote!(-> Result<u32, String>), "fails with `mln_style::error::Error`"),
            (parse_quote!(-> ErrorKind), "only as a record's"),
            (parse_quote!(-> Result<Option<Vec<u32>>, Error>), "an empty list is none"),
        ];
        for (output, message) in cases {
            let mut errors = Errors::default();
            assert_eq!(lower_return(&output, TypeCx::default(), &mut errors), None);
            let error = errors.finish(()).unwrap_err().to_string();
            assert!(error.contains(message), "{error}");
        }
    }
}
