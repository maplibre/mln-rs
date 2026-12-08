use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};

use crate::rust::tokens;
use crate::spec::{Property, Scope};
use crate::types::{is_data_driven, snake};

/// One property of a table: its spec entry, its scope, and the path of its
/// field from the owner (`paint.fill_color`).
pub(crate) struct Entry<'a> {
    pub(crate) property: &'a Property,
    pub(crate) scope: Scope,
    pub(crate) field: String,
}

impl Entry<'_> {
    pub(crate) fn info(&self) -> TokenStream {
        let (scope, name) = (format_ident!("{}", self.scope.name()), &self.property.name);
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
}

/// The entries of a layer type: paint properties, then layout properties.
pub(crate) fn layer_entries<'a>(paint: &'a [Property], layout: &'a [Property]) -> Vec<Entry<'a>> {
    let entry = |scope: Scope, property| Entry {
        property,
        scope,
        field: format!("{}.{}", scope.name(), snake(&property.name)),
    };
    let paint = paint.iter().map(|property| entry(Scope::Paint, property));
    let layout = layout.iter().map(|property| entry(Scope::Layout, property));
    paint.chain(layout).collect()
}

/// The `use` paths of the table.
pub(crate) fn imports() -> Vec<String> {
    let mut imports: Vec<String> = [
        "crate::conversion::Convertible",
        "crate::conversion::Error",
        "crate::expression::Functions",
        "crate::property::transition::PropertyTransition",
        "std::sync::Arc",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    imports.extend(
        ["FieldRef", "Properties", "PropertyInfo", "PropertyTable", "set_paint_field"]
            .iter()
            .map(|item| format!("crate::property::table::{item}")),
    );
    imports
}

/// `PROPERTIES`, and `impl Properties for {owner}`.
pub(crate) fn emit(owner: &str, entries: &[Entry<'_>]) -> TokenStream {
    let infos = entries.iter().map(Entry::info);
    let mut by_name: Vec<usize> = (0..entries.len()).collect();
    by_name.sort_by_key(|&slot| entries[slot].property.name.as_str());
    let by_name =
        by_name.iter().map(|&slot| Literal::u8_unsuffixed(u8::try_from(slot).expect("at most 256 properties")));
    let ref_arms = entries.iter().enumerate().map(|(slot, entry)| {
        let (scope, field) = (format_ident!("{}", entry.scope.name()), tokens(&entry.field));
        let slot = Literal::usize_unsuffixed(slot);
        quote! { #slot => FieldRef::#scope(&self.#field), }
    });
    let set_arms = entries.iter().enumerate().map(|(slot, entry)| {
        let field = tokens(&entry.field);
        let slot = Literal::usize_unsuffixed(slot);
        quote! { #slot => set_paint_field(&mut self.#field, value, functions, info), }
    });
    let trans_arms = entries.iter().enumerate().map(|(slot, entry)| {
        let field = tokens(&entry.field);
        let slot = Literal::usize_unsuffixed(slot);
        quote! { #slot => self.#field.options = options, }
    });
    let owner = tokens(owner);
    quote! {
        /// The properties, by slot.
        pub(crate) static PROPERTIES: PropertyTable = PropertyTable::new(&[#(#infos),*], &[#(#by_name),*]);

        impl Properties for #owner {
            const TABLE: &'static PropertyTable = &PROPERTIES;

            fn field(&self, slot: usize) -> Option<FieldRef<'_>> {
                Some(match slot {
                    #(#ref_arms)*
                    _ => return None,
                })
            }

            fn set_slot(
                &mut self,
                slot: usize,
                value: &Convertible<'_>,
                functions: &Arc<Functions>,
                info: &PropertyInfo,
            ) -> Result<(), Error> {
                match slot {
                    #(#set_arms)*
                    _ => Ok(()),
                }
            }

            fn set_transition_slot(&mut self, slot: usize, options: PropertyTransition) {
                match slot {
                    #(#trans_arms)*
                    _ => {}
                }
            }
        }
    }
}
