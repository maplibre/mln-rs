// The property table of a layer type, the light or the sky, and the
// function that maps its slots to fields: a layer type's `visit`, which its
// `StyleLayerType` impl forwards to, or the light's or sky's `Properties`
// impl.

use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};

use crate::rust::tokens;
use crate::spec::Property;
use crate::types::{is_data_driven, snake};

/// One property of a table: its spec entry, whether it is a paint property,
/// and the path of its field from the owner (`paint.fill_color`).
pub(crate) struct Entry<'a> {
    pub(crate) property: &'a Property,
    pub(crate) paint: bool,
    pub(crate) field: String,
}

impl Entry<'_> {
    fn info(&self) -> TokenStream {
        let (scope, name) = (format_ident!("{}", self.scope()), &self.property.name);
        let flags = [
            ("data_driven", is_data_driven(self.property)),
            ("tokens", self.property.flag("tokens")),
            ("overridable", self.property.flag("overridable")),
            ("cross_faded", self.property.property_type() == Some("cross-faded-data-driven")),
            ("interpolated", self.property.interpolated()),
            ("elevation", self.property.expression_parameter("elevation")),
        ];
        let flags = flags.iter().filter(|(_, on)| *on).map(|(flag, _)| format_ident!("{flag}"));
        quote! { PropertyInfo::#scope(#name) #(.#flags())* }
    }

    fn scope(&self) -> &'static str {
        if self.paint { "paint" } else { "layout" }
    }
}

/// The entries of a layer type: paint properties, then layout properties.
pub(crate) fn layer_entries<'a>(paint: &'a [Property], layout: &'a [Property]) -> Vec<Entry<'a>> {
    let paint =
        paint.iter().map(|property| Entry { property, paint: true, field: format!("paint.{}", snake(&property.name)) });
    let layout = layout.iter().map(|property| Entry {
        property,
        paint: false,
        field: format!("layout.{}", snake(&property.name)),
    });
    paint.chain(layout).collect()
}

/// How the table's slots map to fields.
pub(crate) enum Visit {
    /// A free `visit` function over the layer type's style data.
    Function,
    /// `impl Properties` for the owner.
    Impl,
}

/// The `use` paths the table needs.
pub(crate) fn imports(visit: &Visit) -> Vec<String> {
    let mut paths: Vec<String> = ["PropertyInfo", "PropertyTable", "PropertyVisitor"]
        .iter()
        .map(|item| format!("crate::property::table::{item}"))
        .collect();
    if matches!(visit, Visit::Impl) {
        paths.push("crate::property::table::Properties".into());
    }
    paths
}

/// `PROPERTIES`, and `visit` or `impl Properties for {owner}`.
pub(crate) fn emit(owner: &str, entries: &[Entry<'_>], visit: &Visit) -> TokenStream {
    let infos = entries.iter().map(Entry::info);
    let mut by_name: Vec<usize> = (0..entries.len()).collect();
    by_name.sort_by_key(|&slot| entries[slot].property.name.as_str());
    let by_name =
        by_name.iter().map(|&slot| Literal::u8_unsuffixed(u8::try_from(slot).expect("at most 256 properties")));
    let arms = entries.iter().enumerate().map(|(slot, entry)| {
        let (scope, field) = (format_ident!("{}", entry.scope()), tokens(&entry.field));
        let slot = Literal::usize_unsuffixed(slot);
        quote! { #slot => visitor.#scope(|s| &s.#field, |s| &mut s.#field), }
    });
    let body = quote! {
        Some(match slot {
            #(#arms)*
            _ => return None,
        })
    };
    let owner = tokens(owner);
    let visit = match visit {
        Visit::Function => quote! {
            /// Calls `visitor` with the field of the property in `slot`.
            pub(crate) fn visit<V: PropertyVisitor<#owner>>(slot: usize, visitor: V) -> Option<V::Output> {
                #body
            }
        },
        Visit::Impl => quote! {
            impl Properties for #owner {
                const TABLE: &'static PropertyTable = &PROPERTIES;

                fn visit<V: PropertyVisitor<Self>>(slot: usize, visitor: V) -> Option<V::Output> {
                    #body
                }
            }
        },
    };
    quote! {
        /// The properties, by slot.
        pub(crate) static PROPERTIES: PropertyTable = PropertyTable::new(&[#(#infos),*], &[#(#by_name),*]);

        #visit
    }
}
