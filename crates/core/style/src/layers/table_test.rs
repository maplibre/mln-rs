//! Each layer type's property table, as its sets derive it, against the
//! properties the spec lists, in `spec_table_test.rs`, which
//! //tools/style-codegen writes, and the fields that its slots visit.

use crate::layer::{PropertyScope, StyleLayerType};
use crate::layers::{Background, Fill};
use crate::property::set::Transitionable;
use crate::property::table::PropertyVisitor;
use crate::property::value::StyleValue;

#[rustfmt::skip]
#[path = "spec_table_test.rs"]
mod spec;

#[test]
fn each_layer_type_s_table_has_the_spec_s_properties_in_its_slots() {
    for (layer_type, table, spec) in spec::SPEC_TABLES {
        assert_eq!(table.iter().copied().collect::<Vec<_>>(), spec, "{layer_type}");
    }
}

#[test]
fn each_layer_type_s_table_finds_each_property_by_name_in_its_slot() {
    for (layer_type, table, spec) in spec::SPEC_TABLES {
        for (slot, info) in spec.iter().enumerate() {
            assert_eq!(table.find(info.name, None), Some(slot), "{layer_type}: {}", info.name);
        }
    }
}

/// Visits a slot's field and says whether it is paint or layout.
struct Scope;

impl<S> PropertyVisitor<S> for Scope {
    type Output = PropertyScope;

    fn paint<V: StyleValue>(
        self,
        _: fn(&S) -> &Transitionable<V>,
        _: fn(&mut S) -> &mut Transitionable<V>,
    ) -> PropertyScope {
        PropertyScope::Paint
    }

    fn layout<V: StyleValue>(self, _: fn(&S) -> &V, _: fn(&mut S) -> &mut V) -> PropertyScope {
        PropertyScope::Layout
    }
}

/// Fill has 10 paint properties and one layout property, `fill-sort-key`;
/// background has 3 paint properties and no layout set.
#[test]
fn a_slot_visits_the_field_of_its_half_of_the_table_and_a_slot_past_the_last_visits_nothing() {
    let fill: fn(usize, Scope) -> Option<PropertyScope> = Fill::visit_property;
    let background: fn(usize, Scope) -> Option<PropertyScope> = Background::visit_property;
    let cases = [
        ("fill", fill, 0, Some(PropertyScope::Paint)),
        ("fill", fill, 10, Some(PropertyScope::Layout)),
        ("fill", fill, 11, None),
        ("background", background, 3, None),
    ];
    for (layer_type, visit_property, slot, scope) in cases {
        assert_eq!(visit_property(slot, Scope), scope, "{layer_type}, slot {slot}");
    }
}
