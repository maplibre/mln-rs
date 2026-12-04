//! Rust types as the model's type references.

use syn::{GenericArgument, PathArguments, ReturnType, Type, TypeParamBound};

use super::Errors;
use crate::naming::snake;
use crate::schema::{IdWidth, Prim, TypeRef};

/// Where a type is.
#[derive(Clone, Copy, Default)]
pub(crate) struct TypeCx<'a> {
    /// The impl's type, which `Self` names.
    pub(crate) owner: Option<&'a syn::Ident>,
    /// Whether `&str` and `&[T]` may appear: in parameters, which are
    /// borrowed for the call.
    pub(crate) borrowed: bool,
}

/// The type reference of `ty`, or `None` after reporting why it has none.
pub(crate) fn lower(ty: &Type, cx: TypeCx<'_>, errors: &mut Errors) -> Option<TypeRef> {
    match ty {
        Type::Paren(inner) => lower(&inner.elem, cx, errors),
        Type::Group(inner) => lower(&inner.elem, cx, errors),
        Type::Reference(reference) => {
            if !cx.borrowed {
                errors.at(ty, "only a parameter is borrowed: use an owned type");
                return None;
            }
            if reference.mutability.is_some() {
                errors.at(ty, "a parameter is borrowed shared, never `&mut`");
                return None;
            }
            match &*reference.elem {
                Type::Path(path) if path.path.is_ident("str") => Some(TypeRef::String),
                Type::Slice(slice) => lower(&slice.elem, TypeCx { borrowed: false, ..cx }, errors)
                    .map(|item| TypeRef::List(Box::new(item))),
                _ => {
                    errors.at(ty, "a borrowed parameter is `&str` or `&[T]`");
                    None
                }
            }
        }
        Type::Path(path) if path.qself.is_none() => {
            let Some(segment) = path.path.segments.last() else {
                errors.at(ty, "unsupported type");
                return None;
            };
            let name = segment.ident.to_string();
            let args = generic_types(&segment.arguments);
            let inner = cx_owned(cx);
            if let Some(prim) = Prim::from_rust(&name) {
                return no_args(ty, &args, errors).then_some(TypeRef::Prim(prim));
            }
            match name.as_str() {
                "String" => no_args(ty, &args, errors).then_some(TypeRef::String),
                "Json" => no_args(ty, &args, errors).then_some(TypeRef::Json),
                "NativePointer" => no_args(ty, &args, errors).then_some(TypeRef::NativePointer),
                "WebObject" => no_args(ty, &args, errors).then_some(TypeRef::WebObject),
                "NativeId" => match one_arg(ty, &args, errors)? {
                    Type::Path(width) if width.path.is_ident("u32") => Some(TypeRef::NativeId(IdWidth::U32)),
                    Type::Path(width) if width.path.is_ident("u64") => Some(TypeRef::NativeId(IdWidth::U64)),
                    _ => {
                        errors.at(ty, "a native ID is `NativeId<u32>` or `NativeId<u64>`");
                        None
                    }
                },
                "Option" => {
                    let item = lower(one_arg(ty, &args, errors)?, inner, errors)?;
                    if matches!(item, TypeRef::Optional(_)) {
                        errors.at(ty, "`Option<Option<_>>` has no meaning in other languages");
                        return None;
                    }
                    Some(TypeRef::Optional(Box::new(item)))
                }
                "Vec" => Some(TypeRef::List(Box::new(lower(one_arg(ty, &args, errors)?, inner, errors)?))),
                "Box" => {
                    errors.at(ty, "a `Box<dyn Callback>` is a registration's callback field, and nothing else");
                    None
                }
                "Completion" => {
                    errors.at(ty, "a `Completion` is only returned, as `Result<Completion<T>, Error>`");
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

/// What a function returns, and whether it is fallible, from its return
/// type. A `Completion` is returned only inside `Result<_, Error>`.
pub(crate) fn lower_return(
    output: &ReturnType,
    cx: TypeCx<'_>,
    errors: &mut Errors,
) -> Option<(Option<TypeRef>, bool)> {
    let ReturnType::Type(_, ty) = output else { return Some((None, false)) };
    let cx = cx_owned(cx);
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
                [value] => Some(Box::new(lower(value, cx, errors)?)),
                _ => {
                    errors.at(ok, "a completion is `Completion<T>`");
                    return None;
                }
            };
            return Some((Some(TypeRef::Completion(value)), true));
        }
        if is_unit(ok) {
            return Some((None, true));
        }
        return Some((Some(lower(ok, cx, errors)?), true));
    }
    if is_unit(ty) {
        return Some((None, false));
    }
    Some((Some(lower(ty, cx, errors)?), false))
}

/// The trait of `Box<dyn Trait>`.
pub(crate) fn callback_box(ty: &Type) -> Option<&syn::Ident> {
    let args = path_named(ty, "Box")?;
    let [Type::TraitObject(object)] = generic_types(args).as_slice() else { return None };
    object.bounds.iter().find_map(|bound| match bound {
        TypeParamBound::Trait(bound) => bound.path.segments.last().map(|segment| &segment.ident),
        _ => None,
    })
}

/// Whether a reference's type can hold "none" itself, as empty text, an
/// empty list or a null handle: `Some(true)` or `Some(false)` when the
/// reference shows it, and `None` for a type of the surface, which only an
/// object can.
pub(crate) fn encodes_none(ty: &TypeRef) -> Option<bool> {
    match ty {
        TypeRef::String | TypeRef::Json | TypeRef::List(_) => Some(true),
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

fn cx_owned(cx: TypeCx<'_>) -> TypeCx<'_> {
    TypeCx { borrowed: false, ..cx }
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
        let cx = TypeCx { owner: Some(&owner), borrowed: true };
        let r = |id: &str| TypeRef::Ref(id.to_owned());
        let cases: [(Type, TypeRef); 11] = [
            (parse_quote!(u32), TypeRef::Prim(Prim::U32)),
            (parse_quote!(f64), TypeRef::Prim(Prim::F64)),
            (parse_quote!(String), TypeRef::String),
            (parse_quote!(&str), TypeRef::String),
            (parse_quote!(Json), TypeRef::Json),
            (parse_quote!(Option<Json>), TypeRef::Optional(Box::new(TypeRef::Json))),
            (parse_quote!(Vec<String>), TypeRef::List(Box::new(TypeRef::String))),
            (parse_quote!(&[LatLng]), TypeRef::List(Box::new(r("lat_lng")))),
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
    fn types_outside_the_vocabulary_are_errors() {
        let cases: [(Type, &str); 9] = [
            (parse_quote!(&str), "only a parameter is borrowed"),
            (parse_quote!(Completion<()>), "only returned"),
            (parse_quote!(Result<u32, Error>), "only a function returns"),
            (parse_quote!(Option<Option<u32>>), "Option<Option<_>>"),
            (parse_quote!(HashMap<String, u32>), "isn't generic"),
            (parse_quote!(Box<dyn LogCallback>), "registration's callback field"),
            (parse_quote!((u32, u32)), "unsupported type"),
            (parse_quote!(NativeId<u16>), "NativeId<u32>"),
            (parse_quote!(Self), "names an impl's type"),
        ];
        for (ty, message) in cases {
            let mut errors = Errors::default();
            assert_eq!(lower(&ty, TypeCx::default(), &mut errors), None);
            let error = errors.finish(()).unwrap_err().to_string();
            assert!(error.contains(message), "{}: {error}", quote::quote!(#ty));
        }
    }

    #[test]
    fn returns_lower_with_their_fallibility() {
        let cases: [(ReturnType, Option<TypeRef>, bool); 5] = [
            (parse_quote!(), None, false),
            (parse_quote!(-> u32), Some(TypeRef::Prim(Prim::U32)), false),
            (parse_quote!(-> Result<(), Error>), None, true),
            (parse_quote!(-> Result<Completion<()>, Error>), Some(TypeRef::Completion(None)), true),
            (
                parse_quote!(-> Result<Completion<Json>, Error>),
                Some(TypeRef::Completion(Some(Box::new(TypeRef::Json)))),
                true,
            ),
        ];
        for (output, result, fallible) in cases {
            let mut errors = Errors::default();
            assert_eq!(lower_return(&output, TypeCx::default(), &mut errors), Some((result, fallible)));
            assert_eq!(errors.len(), 0);
        }
        let mut errors = Errors::default();
        assert_eq!(lower_return(&parse_quote!(-> Result<u32, String>), TypeCx::default(), &mut errors), None);
        assert!(errors.finish(()).unwrap_err().to_string().contains("fails with `mln_style::error::Error`"));
    }
}
