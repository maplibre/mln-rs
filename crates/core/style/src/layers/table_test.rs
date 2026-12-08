use crate::layer::{LayerStyle, PropertyScope};
use crate::layers::{Background, Fill};
use crate::property::table::{Properties, PropertyTable};

#[rustfmt::skip]
#[path = "spec_table_test.rs"]
mod spec;

#[test]
fn each_layer_type_s_table_has_the_spec_s_properties_in_its_slots() {
    for (layer_type, table, spec) in spec::SPEC_TABLES {
        assert_eq!(table.iter().collect::<Vec<_>>(), spec, "{layer_type}");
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

#[test]
fn a_slot_visits_the_field_of_its_half_of_the_table_and_a_slot_past_the_last_visits_nothing() {
    let fill = LayerStyle::<Fill>::new("f".to_owned(), "s".to_owned());
    let background = LayerStyle::<Background>::new("b".to_owned(), String::new());
    let fill_table = <LayerStyle<Fill> as Properties>::TABLE;
    let background_table = <LayerStyle<Background> as Properties>::TABLE;
    let slot_of = |table: &PropertyTable, name| table.find(name, None).unwrap();
    let past_the_last = |table: &PropertyTable| table.iter().count();
    assert_eq!(fill.field(slot_of(fill_table, "fill-color")).map(|f| f.scope()), Some(PropertyScope::Paint));
    assert_eq!(fill.field(slot_of(fill_table, "fill-sort-key")).map(|f| f.scope()), Some(PropertyScope::Layout));
    assert!(fill.field(past_the_last(fill_table)).is_none());
    assert!(background.field(past_the_last(background_table)).is_none());
}
