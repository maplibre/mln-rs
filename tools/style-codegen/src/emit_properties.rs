use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use crate::defaults::default_expr;
use crate::emit_table::Visit;
use crate::rust::{file, imports_for, tokens};
use crate::spec::{LayerSpec, Property};
use crate::types::{EvaluatedType, camelize, evaluated_type, is_color_ramp, is_data_driven, snake};

/// The kind of a property in `#[property(..)]`, and its value type.
pub(crate) fn kind_and_type(property: &Property, layout: bool) -> (&'static str, String) {
    if is_color_ramp(property) {
        return ("color_ramp", "Color".into());
    }
    let kind = if layout {
        if is_data_driven(property) { "data_driven" } else { "constant" }
    } else {
        match property.property_type() {
            Some("data-driven") => "data_driven",
            Some("cross-faded-data-driven") if evaluated_type(property) == EvaluatedType::Image => {
                "cross_faded_data_driven"
            }
            Some("cross-faded-data-driven") => "cross_faded_or_data_driven",
            Some("cross-faded") => "cross_faded",
            _ => "constant",
        }
    };
    (kind, evaluated_type(property).rust())
}

/// A field of a set, with its `#[property(..)]`.
fn field(property: &Property, layout: bool) -> TokenStream {
    let name = format_ident!("{}", snake(&property.name));
    let (kind, t) = kind_and_type(property, layout);
    let (ty, default) = if kind == "color_ramp" {
        (quote! { S::ColorRamp }, quote! { Color::default() })
    } else {
        let t = tokens(&t);
        (quote! { S::Of<#t> }, tokens(&default_expr(property)))
    };
    let kind = (kind != "constant").then(|| {
        let kind = format_ident!("{kind}");
        quote! { #kind, }
    });
    quote! {
        #[property(#kind default = #default)]
        pub #name: #ty,
    }
}

/// The struct of a layer type's paint or layout properties, and the module
/// that names its stages as `properties!` did.
fn set(layer_type: &str, name: &str, layout: bool, properties: &[Property]) -> TokenStream {
    let (scope, home) = if layout { ("layout", "Unevaluated") } else { ("paint", "Transitionable") };
    let doc = format!(" The {scope} properties of a {layer_type} layer.");
    let (scope, home) = (format_ident!("{scope}"), format_ident!("{home}"));
    let name = format_ident!("{name}");
    let fields = properties.iter().map(|property| field(property, layout));
    let derived = (!layout && properties.iter().any(|p| p.name == "line-width")).then(|| {
        quote! {
            /// The line shaders also read the width at the integer zoom below.
            #[property(integer_zoom, default = 1.0_f32, derived_from = line_width)]
            pub line_floor_width: S::Derived<f32>,
        }
    });
    let stages = if layout {
        [("Unevaluated", "Unevaluated"), ("PossiblyEvaluated", "PossiblyEvaluated"), ("Values", "Evaluated")]
    } else {
        [
            ("Transitionable", "Transitionable"),
            ("Unevaluated", "Transitioning"),
            ("PossiblyEvaluated", "PossiblyEvaluated"),
        ]
    };
    let aliases = stages.iter().map(|(alias, stage)| {
        let (alias, stage) = (format_ident!("{alias}"), format_ident!("{stage}"));
        quote! { pub type #alias = super::#name<super::#stage>; }
    });
    let module = format_ident!("{name}Properties");
    quote! {
        #[doc = #doc]
        #[derive(Clone, Debug, Default, PartialEq, PropertySet)]
        #[property_set(#scope, crate = crate)]
        pub struct #name<S: Stage = #home> {
            #(#fields)*
            #derived
        }

        /// The stages of the set, by the names `properties!` gave them.
        #[expect(non_snake_case, reason = "named as a type: the module stands for the layer's set of properties")]
        pub mod #module {
            #(#aliases)*
        }
    }
}

/// `heatmap-color`'s default, which the renderer falls back to when the
/// style leaves the property undefined.
fn default_heatmap_color(property: &Property) -> TokenStream {
    let default = property.default().expect("heatmap-color has a default");
    assert!(default.is_array(), "heatmap-color's default is not an array");
    let default = tokens(&serde_json::to_string(default).expect("JSON"));
    quote! {
        /// The default `heatmap-color`.
        #[must_use]
        #[expect(clippy::expect_used, reason = "the generated style-spec default always converts")]
        pub fn default_heatmap_color() -> ColorRampPropertyValue {
            let mut error = Error::default();
            let raw_value = serde_json::json!(#default);
            convert_color_ramp_property_value(&Convertible::from(&raw_value), &mut error, &Functions::with_builtins())
                .expect("the heatmap-color default converts")
        }
    }
}

pub(crate) fn emit(layer: &LayerSpec) -> String {
    let t = camelize(&layer.kind);
    let has_layout = !layer.layout_properties.is_empty();

    let mut imports = vec![
        "crate::layer::LayerStyle".to_owned(),
        format!("crate::layers::{t}"),
        "crate::property::stage::PropertySet".into(),
        "crate::property::stage::Stage".into(),
        "crate::property::stage::Transitionable".into(),
        "crate::property::stage::Transitioning".into(),
        "crate::property::stage::PossiblyEvaluated".into(),
    ];
    if has_layout {
        imports.push("crate::property::stage::Unevaluated".into());
        imports.push("crate::property::stage::Evaluated".into());
    }
    imports.extend(crate::emit_table::imports(&Visit::Function));
    imports.extend(imports_for(layer.paint_properties.iter().chain(&layer.layout_properties)));
    let heatmap_color = layer.paint_properties.iter().find(|p| p.name == "heatmap-color");
    if heatmap_color.is_some() {
        imports.extend(
            [
                "crate::property::color_ramp::ColorRampPropertyValue",
                "crate::property::color_ramp::convert_color_ramp_property_value",
                "crate::expression::Functions",
                "crate::conversion::Convertible",
                "crate::conversion::Error",
            ]
            .map(str::to_owned),
        );
    }

    let layout = has_layout.then(|| set(&layer.kind, &format!("{t}Layout"), true, &layer.layout_properties));
    let paint = set(&layer.kind, &format!("{t}Paint"), false, &layer.paint_properties);
    let entries = crate::emit_table::layer_entries(&layer.paint_properties, &layer.layout_properties);
    let table = crate::emit_table::emit(&format!("LayerStyle<{t}>"), &entries, &Visit::Function);
    let heatmap_color = heatmap_color.map(default_heatmap_color);
    file(
        imports,
        &quote! {
            #layout
            #paint
            #table
            #heatmap_color
        },
    )
}
