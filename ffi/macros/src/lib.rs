//! The attribute macros of ffi/runtime's binding surface (`ffi::object`,
//! `ffi::record` and the rest), which ffi/runtime imports as `ffi`.
//!
//! Each macro checks its item with `mln_ffi_model`'s front-end, the parser
//! that tools/binding-gen extracts the surface with, and reports what the
//! item breaks as compile errors at their spans. It then emits the item
//! without its `#[ffi(..)]` helpers, an `FfiType` impl, and constant checks
//! that only rustc can make: that every field, parameter and result type is
//! of the binding vocabulary, that objects are `Clone + Send + Sync +
//! 'static`, options `Default`, and a synchronous callback's rule table an
//! implementation of the callback. An object gains `PartialEq`, `Eq` and
//! `Hash` by its identity, an enumeration `Enumeration`, a flags type its
//! set API, and a remote mirror becomes a re-export of the type it mirrors,
//! with checks that the mirror has the type's shape. A constant stays as it
//! is, with a check that its type is of the vocabulary.
//!
//! The generated code names `crate::vocab`, so the macros serve ffi/runtime
//! only.

use mln_ffi_model::frontend::attrs::{CallbackArgs, FlagsArgs, RemoteArgs};
use mln_ffi_model::frontend::{self, ItemKind};
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{ToTokens, quote};
use syn::visit_mut::VisitMut;
use syn::{Fields, FnArg, Item, ReturnType, Type};

/// A handle to state that the library owns: a `Clone + Send + Sync` newtype
/// of an `Arc`, `pub struct X(Arc<Inner>);`, which gains `PartialEq`, `Eq`
/// and `Hash` by the `Arc`'s identity. Its teardown is its `#[ffi::export]`
/// impl's: `release` and `dispose` make it two-phase, and neither makes it
/// single-phase. `object(c_receiver = "..")` names its receiver in C.
#[proc_macro_attribute]
pub fn object(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(ItemKind::Object, args.into(), item.into()).into()
}

/// Exports the functions of an inherent impl, or a free function.
///
/// Helpers: `#[ffi(execution = command | query | operation | snapshot)]` on
/// a function that returns a `Completion`, `#[ffi(platforms(..))]`,
/// `#[ffi(c_name = "..")]`, the C symbol without `mln_`,
/// `#[ffi(c_result = "..")]`, the word of the C out parameter of its result,
/// which a returned primitive needs, and `#[ffi(c_count = "..")]` on a list
/// parameter.
#[proc_macro_attribute]
pub fn export(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(ItemKind::Export, args.into(), item.into()).into()
}

/// A struct of public fields. `record(sized)` begins with a size in C. An
/// `Option` field carries `#[ffi(bit = n)]` unless its type can hold none
/// itself. `record(c_mask = "..")` names the stem of its C presence mask,
/// and `record(c_receiver = "..")` the word that names its values in C.
#[proc_macro_attribute]
pub fn record(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(ItemKind::Record, args.into(), item.into()).into()
}

/// A `Default` struct of a call's settings. An `Option` field carries
/// `#[ffi(bit = n)]` unless its type can hold none itself.
/// `options(c_mask = "..")` names the stem of its C presence mask, and
/// `options(unsized)` is one that is only a field or a union's payload.
#[proc_macro_attribute]
pub fn options(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(ItemKind::Options, args.into(), item.into()).into()
}

/// A `#[repr(u32)]` enum whose discriminants are its ABI values.
#[proc_macro_attribute]
pub fn enumeration(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(ItemKind::Enumeration, args.into(), item.into()).into()
}

/// A set of an enumeration's values, on `pub struct Xs(u32);`:
/// `flags(of = E, offset = N, constants(NAME = [A, B], ..))`. A value's bit
/// is `1 << (value - offset)`, and a value below the offset has none. Or a
/// set of its own bits, on `pub struct Xs(u32);` or `(u64)`:
/// `flags(bits(A = 0, B = 1), constants(NAME = [A, B], ..))`, each bit a
/// constant of the type. `flags(c_bit_prefix = "..")` names the stem of its
/// C names.
#[proc_macro_attribute]
pub fn flags(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(ItemKind::Flags, args.into(), item.into()).into()
}

/// A `#[repr(u32)]` enum whose variants each hold one payload or none.
/// `union(sized)` begins with a size in C, and `union(c_kind = "..")` names
/// its C kind enum. Helper: `#[ffi(platforms(..))]` on a variant.
#[proc_macro_attribute]
pub fn union(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(ItemKind::Union, args.into(), item.into()).into()
}

/// A tuple struct of one primitive, or of one platform object, which holds
/// none as the object does.
#[proc_macro_attribute]
pub fn newtype(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(ItemKind::Newtype, args.into(), item.into()).into()
}

/// A `Send + Sync` trait of one `&self` method, which a host implements:
/// `callback(reentrant = false, synchronous, rules = Rules)`, where `Rules`
/// is a record or options type of the surface that implements the trait,
/// or `callback(stream(capacity = N, overflow = drop_oldest | drop_newest,
/// item = Name))`, where `Name` names the record that each queued call
/// becomes in bindings that hide the library's threads.
#[proc_macro_attribute]
pub fn callback(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(ItemKind::Callback, args.into(), item.into()).into()
}

/// A struct of one `Box<dyn Callback>` and its settings:
/// `registration(revoke = f)`, where `f` names the function that revokes it,
/// a free function of the module or `Object::method`, or `registration`.
#[proc_macro_attribute]
pub fn registration(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(ItemKind::Registration, args.into(), item.into()).into()
}

/// A mirror of another crate's enum or struct, `remote(path)`, which
/// becomes `pub use path as Name;`.
#[proc_macro_attribute]
pub fn remote(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(ItemKind::Remote, args.into(), item.into()).into()
}

/// A named integer: `pub const NAME: <integer> = <literal>;`.
#[proc_macro_attribute]
pub fn constant(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(ItemKind::Constant, args.into(), item.into()).into()
}

fn expand(kind: ItemKind, args: TokenStream2, item: TokenStream2) -> TokenStream2 {
    let mut item: Item = match syn::parse2(item) {
        Ok(item) => item,
        Err(error) => return error.to_compile_error(),
    };
    let checked = frontend::lower(kind, args.clone(), &item, "");
    // Generation reads the helpers, such as options' bits.
    let generated = match (&checked, kind) {
        (Err(_), _) => TokenStream2::new(),
        (Ok(_), ItemKind::Remote) => {
            frontend::strip_helpers(&mut item);
            return remote_item(args, &item);
        }
        (Ok(_), _) => generate(kind, args, &item),
    };
    frontend::strip_helpers(&mut item);
    let errors = checked.err().map(|errors| errors.to_compile_error());
    quote!(#errors #item #generated)
}

/// What a checked item gains.
fn generate(kind: ItemKind, args: TokenStream2, item: &Item) -> TokenStream2 {
    match (kind, item) {
        (ItemKind::Object, Item::Struct(item)) => {
            let ident = &item.ident;
            // A parameter borrows an object as `&Object`.
            let lent = ffi_type(quote!(&#ident), true);
            let ffi_type = ffi_type(ident, true);
            // Clones of an object are equal, and objects made apart differ.
            quote! {
                #ffi_type
                #lent
                const _: () = crate::vocab::assert_object::<#ident>();

                impl ::core::cmp::PartialEq for #ident {
                    fn eq(&self, other: &Self) -> bool {
                        ::core::ptr::eq(
                            ::std::sync::Arc::as_ptr(&self.0).cast::<()>(),
                            ::std::sync::Arc::as_ptr(&other.0).cast::<()>(),
                        )
                    }
                }

                impl ::core::cmp::Eq for #ident {}

                impl ::core::hash::Hash for #ident {
                    fn hash<H: ::core::hash::Hasher>(&self, state: &mut H) {
                        ::core::hash::Hash::hash(&::std::sync::Arc::as_ptr(&self.0).cast::<()>(), state);
                    }
                }
            }
        }
        (ItemKind::Registration, Item::Struct(item)) => {
            // An options type's `Option<Registration>` field is none as a
            // null pointer to it.
            let ffi_type = ffi_type(&item.ident, true);
            let checks = assert_types(item.fields.iter().map(|field| field.ty.clone()));
            quote!(#ffi_type #checks)
        }
        (ItemKind::Record, Item::Struct(item)) => {
            let ffi_type = ffi_type(&item.ident, false);
            let checks = assert_types(item.fields.iter().map(|field| field.ty.clone()));
            let nullable = nullable_checks(item);
            quote! {
                #ffi_type
                #checks
                const _: () = {
                    #(#nullable)*
                };
            }
        }
        (ItemKind::Options, Item::Struct(item)) => {
            let ident = &item.ident;
            let ffi_type = ffi_type(ident, false);
            let checks = assert_types(item.fields.iter().map(|field| field.ty.clone()));
            let nullable = nullable_checks(item);
            quote! {
                #ffi_type
                #checks
                const _: () = {
                    crate::vocab::assert_default::<#ident>();
                    #(#nullable)*
                };
            }
        }
        (ItemKind::Enumeration, Item::Enum(item)) => {
            let ident = &item.ident;
            let variants: Vec<_> = item.variants.iter().map(|variant| &variant.ident).collect();
            let ffi_type = ffi_type(ident, false);
            quote! {
                #ffi_type
                impl crate::vocab::Enumeration for #ident {
                    const VALUES: &'static [Self] = &[#(Self::#variants),*];

                    fn value(self) -> u32 {
                        self as u32
                    }
                }
            }
        }
        (ItemKind::Flags, Item::Struct(item)) => match FlagsArgs::parse(args) {
            Ok(args) => match &args.of {
                Some(of) => flags_api(&item.ident, of, &args),
                None => bits_api(item, &args),
            },
            Err(error) => error.to_compile_error(),
        },
        (ItemKind::Union, Item::Enum(item)) => {
            let ffi_type = ffi_type(&item.ident, false);
            let checks = assert_types(
                item.variants.iter().flat_map(|variant| variant.fields.iter()).map(|field| field.ty.clone()),
            );
            quote!(#ffi_type #checks)
        }
        (ItemKind::Newtype, Item::Struct(item)) => {
            // A newtype of a platform object holds none as its object does.
            let inner = item.fields.iter().next().map(|field| &field.ty);
            let nullable =
                inner.map_or_else(|| quote!(false), |inner| quote!(<#inner as crate::vocab::FfiType>::NULLABLE));
            let ffi_type = ffi_type(&item.ident, nullable);
            let checks = assert_types(item.fields.iter().map(|field| field.ty.clone()));
            quote!(#ffi_type #checks)
        }
        (ItemKind::Callback, Item::Trait(item)) => {
            let ident = &item.ident;
            let ffi_type = ffi_type(quote!(Box<dyn #ident>), false);
            let mut types = Vec::new();
            for member in &item.items {
                if let syn::TraitItem::Fn(method) = member {
                    signature_types(&method.sig, &mut types);
                }
            }
            let checks = assert_types(types);
            // A synchronous callback's rule table implements it.
            let rules = CallbackArgs::parse(args).ok().and_then(|args| args.rules).map(|rules| {
                quote! {
                    const _: fn() = || {
                        fn implements<T: #ident>() {}
                        implements::<#rules>();
                    };
                }
            });
            quote!(#ffi_type #checks #rules)
        }
        (ItemKind::Export, Item::Impl(block)) => {
            let mut types = Vec::new();
            for member in &block.items {
                if let syn::ImplItem::Fn(function) = member {
                    signature_types(&function.sig, &mut types);
                }
            }
            let mut replace = ReplaceSelf(&block.self_ty);
            for ty in &mut types {
                replace.visit_type_mut(ty);
            }
            assert_types(types)
        }
        (ItemKind::Export, Item::Fn(function)) => {
            let mut types = Vec::new();
            signature_types(&function.sig, &mut types);
            assert_types(types)
        }
        (ItemKind::Constant, Item::Const(constant)) => assert_types([(*constant.ty).clone()]),
        _ => TokenStream2::new(),
    }
}

/// Constant checks that each `Option` field of a record or options type
/// without a bit is of a type that can hold none itself, which only rustc
/// can tell of a type of the surface.
fn nullable_checks(item: &syn::ItemStruct) -> impl Iterator<Item = TokenStream2> + '_ {
    item.fields.iter().filter(|field| !has_bit(field)).filter_map(|field| {
        let syn::PathArguments::AngleBracketed(args) = &option_args(&field.ty)? else { return None };
        let Some(syn::GenericArgument::Type(inner)) = args.args.first() else { return None };
        let message = format!(
            "`{}` needs `#[ffi(bit = n)]`: its type can't hold none itself",
            field.ident.as_ref().map(ToString::to_string).unwrap_or_default()
        );
        Some(quote!(assert!(<#inner as crate::vocab::FfiType>::NULLABLE, #message);))
    })
}

/// Whether a record's or options' field carries `#[ffi(bit = n)]`.
fn has_bit(field: &syn::Field) -> bool {
    field.attrs.iter().filter(|attr| attr.path().is_ident("ffi")).any(|attr| {
        let mut bit = false;
        let _ = attr.parse_nested_meta(|meta| {
            bit |= meta.path.is_ident("bit");
            if meta.input.peek(syn::Token![=]) {
                meta.value()?.parse::<syn::Expr>()?;
            }
            Ok(())
        });
        bit
    })
}

/// The generic arguments of `Option<..>`.
fn option_args(ty: &Type) -> Option<syn::PathArguments> {
    let Type::Path(path) = ty else { return None };
    let last = path.path.segments.last()?;
    (last.ident == "Option").then(|| last.arguments.clone())
}

/// `impl FfiType for ty`, whose `NULLABLE` says whether `Option<ty>` can be
/// encoded without a presence bit.
fn ffi_type(ty: impl ToTokens, nullable: impl ToTokens) -> TokenStream2 {
    quote! {
        impl crate::vocab::sealed::Sealed for #ty {}
        impl crate::vocab::FfiType for #ty {
            const NULLABLE: bool = #nullable;
        }
    }
}

/// A constant check that each of `types` is `FfiType`.
fn assert_types(types: impl IntoIterator<Item = Type>) -> TokenStream2 {
    let types: Vec<_> = types.into_iter().collect();
    if types.is_empty() {
        return TokenStream2::new();
    }
    quote! {
        const _: () = {
            #(crate::vocab::assert_ffi_type::<#types>();)*
        };
    }
}

/// The parameter and result types of a signature.
fn signature_types(sig: &syn::Signature, types: &mut Vec<Type>) {
    for input in &sig.inputs {
        if let FnArg::Typed(typed) = input {
            types.push((*typed.ty).clone());
        }
    }
    if let ReturnType::Type(_, ty) = &sig.output {
        types.push((**ty).clone());
    }
}

/// Replaces `Self` with an impl's type, for checks outside the impl.
struct ReplaceSelf<'a>(&'a Type);

impl VisitMut for ReplaceSelf<'_> {
    fn visit_type_mut(&mut self, ty: &mut Type) {
        if let Type::Path(path) = ty
            && path.qself.is_none()
            && path.path.is_ident("Self")
        {
            *ty = self.0.clone();
            return;
        }
        syn::visit_mut::visit_type_mut(self, ty);
    }
}

/// A flags type's set API and constants, for the flags of the enum `of`.
fn flags_api(ident: &syn::Ident, of: &syn::Ident, args: &FlagsArgs) -> TokenStream2 {
    let of_fn = match args.offset {
        0 => quote! {
            /// The set of `value` alone.
            #[must_use]
            pub const fn of(value: #of) -> Self {
                Self(1 << value as u32)
            }
        },
        offset => quote! {
            /// The set of `value` alone, or the empty set for a value below
            /// the offset, which has no bit.
            #[must_use]
            pub const fn of(value: #of) -> Self {
                match (value as u32).checked_sub(#offset) {
                    Some(shift) => Self(1 << shift),
                    None => Self::NONE,
                }
            }
        },
    };
    let constants = args.constants.iter().map(|constant| {
        let docs = constant.attrs.iter().filter(|attr| attr.path().is_ident("doc"));
        let name = &constant.name;
        let values = &constant.values;
        quote! {
            #(#docs)*
            pub const #name: Self = Self(#(Self::of(#of::#values).0)|*);
        }
    });
    let of_doc = format!("[`{of}`]");
    let from_bits_doc = format!(" The set of `bits`, each of which a value of {of_doc} names.");
    let ffi_type = ffi_type(ident, false);
    quote! {
        impl #ident {
            /// The empty set.
            pub const NONE: Self = Self(0);
            #(#constants)*

            #of_fn

            /// Whether the set holds `value`.
            #[must_use]
            pub const fn contains(self, value: #of) -> bool {
                self.0 & Self::of(value).0 != 0
            }

            /// Adds `value` to the set.
            pub fn insert(&mut self, value: #of) {
                self.0 |= Self::of(value).0;
            }

            /// Whether the set holds no value.
            #[must_use]
            pub const fn is_empty(self) -> bool {
                self.0 == 0
            }

            /// The values in the set, in their declaration order.
            pub fn iter(self) -> impl Iterator<Item = #of> {
                <#of as crate::vocab::Enumeration>::VALUES
                    .iter()
                    .copied()
                    .filter(move |value| self.contains(*value))
            }

            /// The set's bits.
            #[must_use]
            pub const fn bits(self) -> u32 {
                self.0
            }

            #[doc = #from_bits_doc]
            ///
            /// # Errors
            ///
            /// Fails with `ErrorKind::InvalidArgument`, whose message names the
            /// bits `name`, when a bit names no value.
            pub fn from_bits(bits: u32, name: &str) -> Result<Self, crate::vocab::Error> {
                let unknown = bits & !Self::known_bits();
                if unknown != 0 {
                    return Err(crate::vocab::Error::invalid_argument(format!(
                        "{name} has unknown bits {unknown:#x}"
                    )));
                }
                Ok(Self(bits))
            }

            /// The set of the values that `bits` name, without its other
            /// bits.
            #[must_use]
            pub fn from_bits_truncate(bits: u32) -> Self {
                Self(bits & Self::known_bits())
            }

            /// The bits that the values name.
            fn known_bits() -> u32 {
                <#of as crate::vocab::Enumeration>::VALUES
                    .iter()
                    .fold(0, |bits, value| bits | Self::of(*value).0)
            }
        }

        impl FromIterator<#of> for #ident {
            fn from_iter<I: IntoIterator<Item = #of>>(values: I) -> Self {
                let mut set = Self::NONE;
                values.into_iter().for_each(|value| set.insert(value));
                set
            }
        }

        #ffi_type
    }
}

/// A flags type's set API and constants, for flags of their own bits, each
/// of which is a constant of the type.
fn bits_api(item: &syn::ItemStruct, args: &FlagsArgs) -> TokenStream2 {
    let ident = &item.ident;
    let repr = match &item.fields {
        Fields::Unnamed(fields) => fields.unnamed.first().map(|field| field.ty.clone()),
        _ => None,
    };
    let repr = repr.unwrap_or_else(|| syn::parse_quote!(u32));
    let bits = args.bits.iter().map(|bit| {
        let docs = bit.attrs.iter().filter(|attr| attr.path().is_ident("doc"));
        let name = &bit.name;
        let shift = bit.bit;
        quote! {
            #(#docs)*
            pub const #name: Self = Self(1 << #shift);
        }
    });
    let constants = args.constants.iter().map(|constant| {
        let docs = constant.attrs.iter().filter(|attr| attr.path().is_ident("doc"));
        let name = &constant.name;
        let values = &constant.values;
        quote! {
            #(#docs)*
            pub const #name: Self = Self(#(Self::#values.0)|*);
        }
    });
    let names = args.bits.iter().map(|bit| &bit.name);
    let ffi_type = ffi_type(ident, false);
    quote! {
        impl #ident {
            /// The empty set.
            pub const NONE: Self = Self(0);
            #(#bits)*
            #(#constants)*

            /// Whether the set holds every bit of `other`.
            #[must_use]
            pub const fn contains(self, other: Self) -> bool {
                self.0 & other.0 == other.0
            }

            /// Adds the bits of `other` to the set.
            pub fn insert(&mut self, other: Self) {
                self.0 |= other.0;
            }

            /// Removes the bits of `other` from the set.
            pub fn remove(&mut self, other: Self) {
                self.0 &= !other.0;
            }

            /// The set of the bits of both `self` and `other`.
            #[must_use]
            pub const fn union(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }

            /// Whether the set holds no bit.
            #[must_use]
            pub const fn is_empty(self) -> bool {
                self.0 == 0
            }

            /// The set's bits.
            #[must_use]
            pub const fn bits(self) -> #repr {
                self.0
            }

            /// The set of `bits`, each of which a constant of the type names.
            ///
            /// # Errors
            ///
            /// Fails with `ErrorKind::InvalidArgument`, whose message names the
            /// bits `name`, when a bit is unknown.
            pub fn from_bits(bits: #repr, name: &str) -> Result<Self, crate::vocab::Error> {
                let unknown = bits & !Self::KNOWN.0;
                if unknown != 0 {
                    return Err(crate::vocab::Error::invalid_argument(format!(
                        "{name} has unknown bits {unknown:#x}"
                    )));
                }
                Ok(Self(bits))
            }

            /// The set of the known bits of `bits`, without its others.
            #[must_use]
            pub const fn from_bits_truncate(bits: #repr) -> Self {
                Self(bits & Self::KNOWN.0)
            }

            /// Every bit that a constant names.
            const KNOWN: Self = Self(0 #(| Self::#names.0)*);
        }

        #ffi_type
    }
}

/// A remote mirror's re-export of the type it mirrors, with checks that the
/// mirror names each of the type's variants, or each of its fields with its
/// type.
fn remote_item(args: TokenStream2, item: &Item) -> TokenStream2 {
    let path = match RemoteArgs::parse(args) {
        Ok(args) => args.path,
        Err(error) => return error.to_compile_error(),
    };
    let (vis, ident) = match item {
        Item::Enum(item) => (&item.vis, &item.ident),
        Item::Struct(item) => (&item.vis, &item.ident),
        _ => return TokenStream2::new(),
    };
    let reexport = match path.segments.last() {
        Some(last) if last.ident == *ident => quote!(#vis use #path;),
        _ => quote!(#vis use #path as #ident;),
    };
    let ffi_type = ffi_type(ident, false);
    let checks = match item {
        Item::Enum(item) => {
            let variants: Vec<_> = item.variants.iter().map(|variant| &variant.ident).collect();
            let values = item.variants.iter().map(|variant| variant.discriminant.as_ref().map(|(_, value)| value));
            quote! {
                impl crate::vocab::Enumeration for #ident {
                    const VALUES: &'static [Self] = &[#(Self::#variants),*];

                    fn value(self) -> u32 {
                        match self {
                            #(Self::#variants => #values,)*
                        }
                    }
                }
            }
        }
        Item::Struct(item) => {
            let Fields::Named(fields) = &item.fields else { return TokenStream2::new() };
            let names: Vec<_> = fields.named.iter().filter_map(|field| field.ident.as_ref()).collect();
            let types = fields.named.iter().map(|field| &field.ty);
            let checks = assert_types(fields.named.iter().map(|field| field.ty.clone()));
            quote! {
                const _: fn(#ident) = |value| {
                    let #ident { #(#names),* } = value;
                    #(let _: #types = #names;)*
                };
                #checks
            }
        }
        _ => TokenStream2::new(),
    };
    quote! {
        #reexport
        #ffi_type
        #checks
    }
}
