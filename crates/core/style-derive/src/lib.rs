//! `#[derive(PropertySet)]` for `mln_style`: the stages of a layer type's
//! paint or layout properties, from one struct generic over the stage.
//!
//! ```ignore
//! #[derive(Clone, Debug, Default, PartialEq, PropertySet)]
//! #[property_set(paint)]
//! pub struct DotPaintProperties<S: Stage = Transitionable> {
//!     #[property(data_driven, default = 5.0_f32)]
//!     pub dot_radius: S::Of<f32>,
//!     #[property(default = Color::black())]
//!     pub dot_color: S::Of<Color>,
//! }
//! ```
//!
//! Each field holds what its stage makes of one property. A paint set's
//! stages are `Transitionable`, as the style sets it, `Transitioning`, in
//! transition from earlier values, and `PossiblyEvaluated`, evaluated at a
//! zoom. A layout set's are `Unevaluated`, `PossiblyEvaluated` and
//! `Evaluated`, the value for one feature. The struct has one type parameter,
//! bounded by `Stage`, whose default is the home stage: `Transitionable` for
//! paint, `Unevaluated` for layout. A field's type is one of:
//!
//! - `S::Of<T>`: a property whose values evaluate to `T`.
//! - `S::ColorRamp`: a `color_ramp` property, which evaluates to `Color`.
//!   Paint only.
//! - `S::Derived<T>`: a value that the style doesn't set, which takes
//!   another property's and transitions with the style's default
//!   transition. Paint only, with `derived_from`. It holds nothing at
//!   `Transitionable`.
//!
//! The struct derives `Clone`, `Debug`, `Default` and `PartialEq` itself,
//! which the traits that the derive implements need. It gets:
//!
//! - at its home stage, `default_<field>()`, the default of each property;
//! - `mln_style::layer::PaintSet` or `LayoutSet` at its home stage;
//! - `Wire` at `Transitionable` and `PossiblyEvaluated`, or `Unevaluated`
//!   and `PossiblyEvaluated`;
//! - the methods that evaluate it from one stage to the next.
//!
//! Attributes:
//!
//! - `#[property_set(paint)]` or `#[property_set(layout)]` on the struct
//!   says which properties it holds.
//! - `#[property_set(crate = path)]` names the `mln_style` crate by `path`.
//!   Without it, the expansion names `mln_style` through the first of the
//!   deriving package's dependencies that reaches it: `mln-rs-style`
//!   itself, `mln-rs-engine` or `mln-rs`.
//! - `#[property(default = expr)]` on each field gives the property's
//!   default, a `T`, or a `Color` for a `color_ramp` property.
//! - `#[property(kind)]` gives the property's style-spec kind: `constant`,
//!   the default, `data_driven`, `integer_zoom` for a data-driven property
//!   that evaluates at the integer zoom below, `cross_faded`,
//!   `cross_faded_data_driven`, `cross_faded_or_data_driven`, which
//!   cross-fades a value that doesn't read the feature, or `color_ramp`,
//!   which an `S::ColorRamp` field has and no other.
//! - `#[property(derived_from = field)]` on an `S::Derived<T>` field names
//!   the property it takes its value from.
//!
//! A set has at least one property and at most 64 data-driven ones, for
//! `constants_mask`.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

use proc_macro::TokenStream;
use proc_macro_crate::{FoundCrate, crate_name};
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{
    Data, DeriveInput, Error, Expr, Fields, GenericArgument, GenericParam, Ident, Path, PathArguments, Type,
    parse_macro_input,
};

#[proc_macro_derive(PropertySet, attributes(property_set, property))]
pub fn derive_property_set(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match parse(&input) {
        Ok(set) => expand(&set).into(),
        Err(error) => error.to_compile_error().into(),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Paint,
    Layout,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Constant,
    DataDriven,
    IntegerZoom,
    CrossFaded,
    CrossFadedDataDriven,
    CrossFadedOrDataDriven,
    ColorRamp,
}

impl Kind {
    const NAMES: [(&str, Kind); 7] = [
        ("constant", Kind::Constant),
        ("data_driven", Kind::DataDriven),
        ("integer_zoom", Kind::IntegerZoom),
        ("cross_faded", Kind::CrossFaded),
        ("cross_faded_data_driven", Kind::CrossFadedDataDriven),
        ("cross_faded_or_data_driven", Kind::CrossFadedOrDataDriven),
        ("color_ramp", Kind::ColorRamp),
    ];

    fn named(ident: &Ident) -> Option<Kind> {
        Kind::NAMES.iter().find(|(name, _)| ident == name).map(|(_, kind)| *kind)
    }

    fn data_driven(self) -> bool {
        matches!(self, Kind::DataDriven | Kind::IntegerZoom | Kind::CrossFadedDataDriven | Kind::CrossFadedOrDataDriven)
    }

    /// The `Evaluated` constructor that evaluates a property of the kind.
    fn evaluation(self) -> &'static str {
        match self {
            Kind::IntegerZoom => "integer_zoom",
            Kind::CrossFaded => "cross_faded",
            Kind::CrossFadedDataDriven => "cross_faded_per_feature",
            Kind::CrossFadedOrDataDriven => "cross_faded_or_per_feature",
            Kind::Constant | Kind::DataDriven | Kind::ColorRamp => "plain",
        }
    }
}

enum Slot {
    Of(Type),
    ColorRamp,
    Derived(Type),
}

struct Property {
    field: Ident,
    kind: Kind,
    default: Expr,
    slot: Slot,
    source: Option<Ident>,
}

struct PropertySet {
    name: Ident,
    scope: Scope,
    krate: TokenStream2,
    properties: Vec<Property>,
}

/// Records `value` in `slot`, or fails at `span` if an earlier attribute
/// already gave it.
fn once<T>(slot: &mut Option<T>, value: T, span: Span, what: &str) -> syn::Result<()> {
    if slot.is_some() {
        return Err(Error::new(span, format!("a second {what}")));
    }
    *slot = Some(value);
    Ok(())
}

fn parse(input: &DeriveInput) -> syn::Result<PropertySet> {
    let mut scope = None;
    let mut krate = None;
    for attr in input.attrs.iter().filter(|attr| attr.path().is_ident("property_set")) {
        attr.parse_nested_meta(|meta| {
            let span = meta.path.span();
            if meta.path.is_ident("paint") {
                once(&mut scope, Scope::Paint, span, "`paint` or `layout`")
            } else if meta.path.is_ident("layout") {
                once(&mut scope, Scope::Layout, span, "`paint` or `layout`")
            } else if meta.path.is_ident("crate") {
                let path: Path = meta.value()?.parse()?;
                once(&mut krate, quote! { #path }, span, "`crate`")
            } else {
                Err(meta.error("expected `paint`, `layout` or `crate`"))
            }
        })?;
    }
    let name = input.ident.clone();
    let scope = scope.ok_or_else(|| {
        Error::new_spanned(&name, "a property set needs `#[property_set(paint)]` or `#[property_set(layout)]`")
    })?;
    let krate = match krate {
        Some(krate) => krate,
        None => style_path()?,
    };
    let stage = stage_parameter(input)?;

    let Data::Struct(data) = &input.data else {
        return Err(Error::new_spanned(&name, "a property set is a struct"));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(Error::new_spanned(&name, "a property set has named fields"));
    };
    let mut properties = Vec::new();
    for field in &fields.named {
        let Some(ident) = field.ident.clone() else { continue };
        properties.push(property(ident, field, &stage, scope)?);
    }
    if properties.is_empty() {
        return Err(Error::new_spanned(&name, "a property set has at least one property"));
    }
    check_sources(&properties)?;
    if let Some(property) = properties.iter().filter(|property| property.kind.data_driven()).nth(64) {
        return Err(Error::new_spanned(&property.field, "a property set has at most 64 data-driven properties"));
    }
    Ok(PropertySet { name, scope, krate, properties })
}

/// The struct's one type parameter, the stage.
fn stage_parameter(input: &DeriveInput) -> syn::Result<Ident> {
    let message = "a property set has one type parameter, the stage: `<S: Stage = Transitionable>` for paint or \
                   `<S: Stage = Unevaluated>` for layout";
    let mut params = input.generics.params.iter();
    match (params.next(), params.next()) {
        (Some(GenericParam::Type(param)), None) => Ok(param.ident.clone()),
        (_, Some(param)) | (Some(param), None) => Err(Error::new_spanned(param, message)),
        (None, None) => Err(Error::new_spanned(&input.ident, message)),
    }
}

fn property(field: Ident, input: &syn::Field, stage: &Ident, scope: Scope) -> syn::Result<Property> {
    let mut kind = None;
    let mut default = None;
    let mut source = None;
    for attr in input.attrs.iter().filter(|attr| attr.path().is_ident("property")) {
        attr.parse_nested_meta(|meta| {
            let span = meta.path.span();
            if meta.path.is_ident("default") {
                once(&mut default, meta.value()?.parse::<Expr>()?, span, "`default`")
            } else if meta.path.is_ident("derived_from") {
                once(&mut source, meta.value()?.parse::<Ident>()?, span, "`derived_from`")
            } else if let Some(named) = meta.path.get_ident().and_then(Kind::named) {
                once(&mut kind, (named, span), span, "kind")
            } else {
                Err(meta.error(
                    "expected `default`, `derived_from` or a kind: `constant`, `data_driven`, `integer_zoom`, \
                     `cross_faded`, `cross_faded_data_driven`, `cross_faded_or_data_driven` or `color_ramp`",
                ))
            }
        })?;
    }
    let default = default.ok_or_else(|| Error::new_spanned(&field, "a property needs `#[property(default = ..)]`"))?;
    let slot = slot(&input.ty, stage)?;
    let kind = match (&slot, kind) {
        (Slot::ColorRamp, None | Some((Kind::ColorRamp, _))) => Kind::ColorRamp,
        (Slot::ColorRamp, Some((_, span))) => {
            return Err(Error::new(span, "an `S::ColorRamp` field is a `color_ramp` property"));
        }
        (_, Some((Kind::ColorRamp, _))) => {
            return Err(Error::new_spanned(&input.ty, "a `color_ramp` property is an `S::ColorRamp` field"));
        }
        (_, kind) => kind.map_or(Kind::Constant, |(kind, _)| kind),
    };
    match (&slot, &source) {
        (Slot::Derived(_), None) => {
            return Err(Error::new_spanned(&field, "an `S::Derived<T>` field needs `#[property(derived_from = ..)]`"));
        }
        (Slot::Of(_) | Slot::ColorRamp, Some(source)) => {
            return Err(Error::new_spanned(source, "only an `S::Derived<T>` field is derived from another"));
        }
        _ => {}
    }
    if scope == Scope::Layout {
        match slot {
            Slot::ColorRamp => return Err(Error::new_spanned(&input.ty, "a layout set has no `S::ColorRamp` field")),
            Slot::Derived(_) => return Err(Error::new_spanned(&input.ty, "a layout set has no `S::Derived<T>` field")),
            Slot::Of(_) => {}
        }
    }
    Ok(Property { field, kind, default, slot, source })
}

/// What a field's type, `S::Of<T>`, `S::ColorRamp` or `S::Derived<T>`,
/// holds.
fn slot(ty: &Type, stage: &Ident) -> syn::Result<Slot> {
    let error =
        || Error::new_spanned(ty, format!("expected `{stage}::Of<T>`, `{stage}::ColorRamp` or `{stage}::Derived<T>`"));
    let Type::Path(path) = ty else { return Err(error()) };
    let segments = &path.path.segments;
    if path.qself.is_some()
        || path.path.leading_colon.is_some()
        || segments.len() != 2
        || segments[0].ident != *stage
        || !segments[0].arguments.is_none()
    {
        return Err(error());
    }
    let last = &segments[1];
    let argument = || match &last.arguments {
        PathArguments::AngleBracketed(arguments) if arguments.args.len() == 1 => match &arguments.args[0] {
            GenericArgument::Type(ty) => Ok(ty.clone()),
            _ => Err(error()),
        },
        _ => Err(error()),
    };
    if last.ident == "Of" {
        Ok(Slot::Of(argument()?))
    } else if last.ident == "Derived" {
        Ok(Slot::Derived(argument()?))
    } else if last.ident == "ColorRamp" && last.arguments.is_none() {
        Ok(Slot::ColorRamp)
    } else {
        Err(error())
    }
}

/// Each `derived_from` names an `S::Of<T>` field of the set.
fn check_sources(properties: &[Property]) -> syn::Result<()> {
    for source in properties.iter().filter_map(|property| property.source.as_ref()) {
        match properties.iter().find(|property| property.field == *source) {
            Some(Property { slot: Slot::Of(_), .. }) => {}
            Some(_) => return Err(Error::new_spanned(source, "a value is derived from an `S::Of<T>` field")),
            None => return Err(Error::new_spanned(source, format!("no field `{source}` in this set"))),
        }
    }
    Ok(())
}

/// The path of `mln_style` from the package that derives `PropertySet`: its
/// own dependency on `mln-rs-style`, or the re-export of `mln-rs-engine` or
/// `mln-rs`, by the name the package gives the dependency, or by its
/// library's name where the package doesn't rename it. `::mln_style` where
/// it depends on none of them, which the compiler then reports as a missing
/// crate.
fn style_path() -> syn::Result<TokenStream2> {
    const PATHS: [(&str, &str, &str); 3] = [
        ("mln-rs-style", "mln_style", ""),
        ("mln-rs-engine", "mln_engine", "::__private::mln_style"),
        ("mln-rs", "mln_rs", "::mln_style"),
    ];
    for (package, library, rest) in PATHS {
        let name = match crate_name(package) {
            Ok(FoundCrate::Name(name)) if name != package.replace('-', "_") => name,
            Ok(_) => library.to_owned(),
            Err(_) => continue,
        };
        let path: Path = syn::parse_str(&format!("::{name}{rest}"))?;
        return Ok(quote! { #path });
    }
    Ok(quote! { ::mln_style })
}

fn expand(set: &PropertySet) -> TokenStream2 {
    let body = match set.scope {
        Scope::Paint => expand_paint(set),
        Scope::Layout => expand_layout(set),
    };
    let krate = &set.krate;
    quote! {
        const _: () = {
            use #krate::property::value::StyleValue as _;
            #body
        };
    }
}

/// The type of a property's values.
fn value_type(krate: &TokenStream2, property: &Property) -> TokenStream2 {
    match &property.slot {
        Slot::Of(ty) | Slot::Derived(ty) => quote! { #ty },
        Slot::ColorRamp => quote! { #krate::color::Color },
    }
}

fn evaluation(krate: &TokenStream2, property: &Property) -> TokenStream2 {
    let constructor = format_ident!("{}", property.kind.evaluation());
    quote! { #krate::property::evaluated::Evaluated::#constructor }
}

fn default_fn(property: &Property) -> Ident {
    format_ident!("default_{}", property.field)
}

/// `default_<field>()` for each property.
fn defaults(krate: &TokenStream2, properties: &[Property]) -> TokenStream2 {
    let defaults = properties.iter().map(|property| {
        let (name, ty, default) = (default_fn(property), value_type(krate, property), &property.default);
        let doc = format!("The default of `{}`.", property.field.to_string().replace('_', "-"));
        quote! {
            #[doc = #doc]
            #[must_use]
            pub fn #name() -> #ty {
                #default
            }
        }
    });
    quote! { #(#defaults)* }
}

/// The methods of a stage whose fields each evaluate to a value or one per
/// feature: `value` reads that from a field.
fn evaluated_methods(krate: &TokenStream2, properties: &[Property], value: &TokenStream2) -> TokenStream2 {
    let fields: Vec<_> = properties.iter().map(|property| &property.field).collect();
    quote! {
        /// The combined dependencies of the values.
        pub fn dependencies(&self) -> #krate::expression::Dependency {
            #krate::expression::Dependency::NONE #(| self.#fields #value.dependencies())*
        }

        /// Adds the global-state keys that the values read to `refs`.
        pub fn collect_global_state_refs(&self, refs: &mut #krate::collections::VecSet<::std::string::String>) {
            #(if let ::core::option::Option::Some(property_refs) = self.#fields #value.global_state_refs() {
                refs.extend(property_refs.iter().cloned());
            })*
        }

        /// Adds the host functions that the values call to `refs`.
        pub fn collect_host_function_refs(&self, refs: &mut #krate::collections::VecSet<::std::string::String>) {
            #(if let ::core::option::Option::Some(property_refs) = self.#fields #value.host_function_refs() {
                refs.extend(property_refs.iter().cloned());
            })*
        }
    }
}

/// `constants_mask` of the `PossiblyEvaluated` stage.
fn constants_mask(properties: &[Property]) -> TokenStream2 {
    let data_driven: Vec<_> =
        properties.iter().filter(|property| property.kind.data_driven()).map(|property| &property.field).collect();
    let bits = 0..data_driven.len() as u32;
    quote! {
        /// Bit i is set when the i-th data-driven property is the same for
        /// every feature.
        #[must_use]
        pub fn constants_mask(&self) -> u64 {
            0 #(| (u64::from(self.#data_driven.is_constant()) << #bits))*
        }
    }
}

/// `Wire` for `name<stage>`, which writes `properties` in order.
fn wire(set: &PropertySet, stage: &TokenStream2, properties: &[&Property]) -> TokenStream2 {
    let (krate, name) = (&set.krate, &set.name);
    let wire = quote! { #krate::__private::mln_wire };
    let fields: Vec<_> = properties.iter().map(|property| &property.field).collect();
    quote! {
        #[automatically_derived]
        impl #wire::Wire for #name<#stage> {
            fn write(&self, w: &mut #wire::Writer<'_>) {
                #(#wire::Wire::write(&self.#fields, w);)*
            }

            fn read(r: &mut #wire::Reader<'_>) -> ::core::option::Option<Self> {
                let mut value: Self = ::core::default::Default::default();
                #(#wire::read_into(&mut value.#fields, r)?;)*
                ::core::option::Option::Some(value)
            }
        }
    }
}

fn expand_paint(set: &PropertySet) -> TokenStream2 {
    let (krate, name, properties) = (&set.krate, &set.name, set.properties.as_slice());
    let st = quote! { #krate::property::stage };
    let dependency = quote! { #krate::expression::Dependency };
    let refs = quote! { #krate::collections::VecSet<::std::string::String> };
    let parameters = quote! { #krate::property::evaluation::PropertyEvaluationParameters };
    let transition_parameters = quote! { #krate::property::transition::TransitionParameters };
    let transitionable = quote! { #krate::property::set::Transitionable };
    let transitioning = quote! { #krate::property::set::Transitioning };

    let styled: Vec<&Property> = properties.iter().filter(|property| property.source.is_none()).collect();
    let fields: Vec<_> = properties.iter().map(|property| &property.field).collect();
    let styled_fields: Vec<_> = styled.iter().map(|property| &property.field).collect();
    let evaluations: Vec<_> = properties.iter().map(|property| evaluation(krate, property)).collect();
    let default_fns: Vec<_> = properties.iter().map(default_fn).collect();

    let transitioned = properties.iter().map(|property| {
        let field = &property.field;
        match &property.source {
            None => quote! { #field: self.#field.transition(parameters, prior.#field) },
            Some(source) => quote_spanned! {source.span()=>
                #field: #transitionable::new(self.#source.value.clone()).transition(parameters, prior.#field)
            },
        }
    });
    let untransitioned = properties.iter().map(|property| {
        let field = &property.field;
        let source = property.source.as_ref().unwrap_or(field);
        quote_spanned! {source.span()=> #field: #transitioning::new(self.#source.value.clone()) }
    });

    let defaults = defaults(krate, properties);
    let transition_methods = evaluated_methods(krate, properties, &quote! { .value() });
    let frame_methods = evaluated_methods(krate, properties, &quote! {});
    let constants_mask = constants_mask(properties);
    let wire_set = wire(set, &quote! { #st::Transitionable }, &styled);
    let wire_frame = wire(set, &quote! { #st::PossiblyEvaluated }, &properties.iter().collect::<Vec<_>>());

    quote! {
        impl #name<#st::Transitionable> {
            #defaults

            /// The set's values in transition from `prior`.
            pub fn transitioned(&self, parameters: &#transition_parameters, prior: #name<#st::Transitioning>) -> #name<#st::Transitioning> {
                #name { #(#transitioned,)* }
            }

            /// The set's values, with nothing to transition from.
            pub fn untransitioned(&self) -> #name<#st::Transitioning> {
                #name { #(#untransitioned,)* }
            }

            /// Whether a property is data-driven in one set and not the
            /// other, or data-driven in both with different values.
            pub fn has_data_driven_property_difference(&self, other: &Self) -> bool {
                #(self.#styled_fields.value.has_data_driven_property_difference(&other.#styled_fields.value))||*
            }

            /// The combined dependencies of the values.
            pub fn dependencies(&self) -> #dependency {
                #dependency::NONE #(| self.#styled_fields.value.dependencies())*
            }
        }

        #[automatically_derived]
        impl #krate::layer::PaintSet for #name<#st::Transitionable> {
            type Evaluated = #name<#st::PossiblyEvaluated>;
            type Unevaluated = #name<#st::Transitioning>;

            fn untransitioned(&self) -> Self::Unevaluated {
                Self::untransitioned(self)
            }

            fn transitioned(&self, parameters: &#transition_parameters, prior: Self::Unevaluated) -> Self::Unevaluated {
                Self::transitioned(self, parameters, prior)
            }

            fn evaluate_with_previous(
                unevaluated: &mut Self::Unevaluated,
                parameters: &#parameters,
                previous: &Self::Evaluated,
            ) -> Self::Evaluated {
                unevaluated.evaluate_with_previous(parameters, previous)
            }

            fn has_transition(unevaluated: &Self::Unevaluated) -> bool {
                unevaluated.has_transition()
            }

            fn dependencies(unevaluated: &Self::Unevaluated) -> #dependency {
                unevaluated.dependencies()
            }

            fn evaluated_dependencies(evaluated: &Self::Evaluated) -> #dependency {
                evaluated.dependencies()
            }

            fn constants_mask(evaluated: &Self::Evaluated) -> u64 {
                evaluated.constants_mask()
            }

            fn collect_evaluated_global_state_refs(evaluated: &Self::Evaluated, refs: &mut #refs) {
                evaluated.collect_global_state_refs(refs);
            }

            fn collect_evaluated_host_function_refs(evaluated: &Self::Evaluated, refs: &mut #refs) {
                evaluated.collect_host_function_refs(refs);
            }
        }

        impl #name<#st::Transitioning> {
            /// Whether a value is still in transition.
            pub fn has_transition(&self) -> bool {
                #(self.#fields.has_transition())||*
            }

            /// Evaluates each property for a frame.
            pub fn evaluate(&mut self, parameters: &#parameters) -> #name<#st::PossiblyEvaluated> {
                #name { #(#fields: self.#fields.evaluate(#evaluations, parameters, #name::<#st::Transitionable>::#default_fns()),)* }
            }

            /// Evaluates each property, or copies its value from
            /// `previous` where it can't have changed.
            pub fn evaluate_with_previous(&mut self, parameters: &#parameters, previous: &#name<#st::PossiblyEvaluated>) -> #name<#st::PossiblyEvaluated> {
                #name {
                    #(#fields: self.#fields.evaluate_with_previous(
                        #evaluations,
                        parameters,
                        #name::<#st::Transitionable>::#default_fns(),
                        &previous.#fields,
                    ),)*
                }
            }

            #transition_methods
        }

        impl #name<#st::PossiblyEvaluated> {
            #frame_methods
            #constants_mask
        }

        #wire_set
        #wire_frame
    }
}

fn expand_layout(set: &PropertySet) -> TokenStream2 {
    let (krate, name, properties) = (&set.krate, &set.name, set.properties.as_slice());
    let st = quote! { #krate::property::stage };
    let dependency = quote! { #krate::expression::Dependency };
    let refs = quote! { #krate::collections::VecSet<::std::string::String> };
    let parameters = quote! { #krate::property::evaluation::PropertyEvaluationParameters };

    let fields: Vec<_> = properties.iter().map(|property| &property.field).collect();
    let evaluations: Vec<_> = properties.iter().map(|property| evaluation(krate, property)).collect();
    let default_fns: Vec<_> = properties.iter().map(default_fn).collect();

    let defaults = defaults(krate, properties);
    let layout_methods = evaluated_methods(krate, properties, &quote! {});
    let frame_methods = evaluated_methods(krate, properties, &quote! {});
    let constants_mask = constants_mask(properties);
    let all: Vec<_> = properties.iter().collect();
    let wire_layout = wire(set, &quote! { #st::Unevaluated }, &all);
    let wire_frame = wire(set, &quote! { #st::PossiblyEvaluated }, &all);

    quote! {
        impl #name<#st::Unevaluated> {
            #defaults

            /// Evaluates each property for a frame.
            pub fn evaluate(&self, parameters: &#parameters) -> #name<#st::PossiblyEvaluated> {
                #name { #(#fields: self.#fields.evaluate(#evaluations, parameters, Self::#default_fns()),)* }
            }

            #layout_methods
            #constants_mask
        }

        #[automatically_derived]
        impl #krate::layer::LayoutSet for #name<#st::Unevaluated> {
            fn dependencies(&self) -> #dependency {
                Self::dependencies(self)
            }

            fn collect_global_state_refs(&self, refs: &mut #refs) {
                Self::collect_global_state_refs(self, refs);
            }

            fn collect_host_function_refs(&self, refs: &mut #refs) {
                Self::collect_host_function_refs(self, refs);
            }
        }

        impl #name<#st::PossiblyEvaluated> {
            /// The value of each property for the feature in `context`.
            pub fn evaluate_all(&self, context: &#krate::expression::EvaluationContext<'_>) -> #name<#st::Evaluated> {
                #name { #(#fields: self.#fields.evaluate(context),)* }
            }

            #frame_methods
            #constants_mask
        }

        #wire_layout
        #wire_frame
    }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
