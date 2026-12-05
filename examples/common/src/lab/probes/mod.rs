//! Registered showcases, one self-contained module per scene.

mod bike_share;
mod city_flights;
mod earth_orbit;
mod earthquakes;
mod floor_plan;
mod night_lines;
mod open_now;
mod street_names;
mod transit;
mod true_width;
mod your_location;

use crate::lab::Probe;

/// Returns every registered showcase in gallery display order.
#[must_use]
pub(crate) fn all_probes() -> Vec<Box<dyn Probe>> {
    vec![
        Box::new(open_now::OpenNowProbe::default()),
        Box::new(night_lines::NightLinesProbe::default()),
        Box::new(true_width::TrueWidthProbe::default()),
        Box::new(earthquakes::EarthquakesProbe::default()),
        Box::new(your_location::YourLocationProbe::default()),
        Box::new(transit::TransitProbe::default()),
        Box::new(street_names::StreetNamesProbe::default()),
        Box::new(bike_share::BikeShareProbe::default()),
        Box::new(city_flights::CityFlightsProbe::default()),
        Box::new(earth_orbit::EarthOrbitProbe::default()),
        Box::new(floor_plan::FloorPlanProbe::default()),
    ]
}

#[cfg(test)]
mod tests {
    use mln_style::Style;
    use mln_style::hash::HashSet;

    use super::*;
    use crate::lab::{HostCapabilities, HostState, Lab};
    use crate::registry;

    #[test]
    fn every_showcase_has_a_unique_id_plain_copy_and_serializable_controls() {
        let lab = Lab::new(HostCapabilities { network_and_cache: true });
        let snapshot = lab.snapshot();
        assert_eq!(snapshot.showcases.len(), 11);

        let forbidden = ["org.", "EPSG", "expression", "shader", "fragment", "GeoJSON", "HOST"];
        let mut ids = HashSet::default();
        for item in &snapshot.showcases {
            assert!(ids.insert(item.id.as_str()), "duplicate showcase id: {}", item.id);
            assert_ne!(item.title, "");
            assert_ne!(item.icon, "");
            assert!(item.description.chars().count() <= 70, "description too long: {}", item.description);
            for term in forbidden {
                assert!(!item.title.contains(term), "jargon '{term}' in title: {}", item.title);
                assert!(!item.description.contains(term), "jargon '{term}' in description: {}", item.description);
            }
        }

        let host = HostState::default();
        for probe in all_probes() {
            for control in probe.controls(&host) {
                for term in forbidden {
                    assert!(!control.label.contains(term), "jargon '{term}' in label: {}", control.label);
                }
            }
        }

        let json = serde_json::to_string(&snapshot).expect("LabSnapshot serializes to JSON");
        let round_trip: crate::lab::LabSnapshot = serde_json::from_str(&json).expect("LabSnapshot deserializes");
        assert_eq!(round_trip, snapshot);
    }

    #[test]
    fn standalone_showcase_styles_parse_against_lab_registry() {
        let reg = registry();
        let style_reg = reg.style();

        let mut night = night_lines::NightLinesProbe::default();
        Style::from_json(style_reg, &night.build_style_json()).expect("night-lines neon style parses");
        night.look = "shorelines".to_owned();
        Style::from_json(style_reg, &night.build_style_json()).expect("night-lines shorelines style parses");

        Style::from_json(style_reg, &earth_orbit::EarthOrbitProbe::build_world_style(true))
            .expect("earth-orbit day style parses");
        Style::from_json(style_reg, &earth_orbit::EarthOrbitProbe::build_world_style(false))
            .expect("earth-orbit night style parses");
        Style::from_json(style_reg, &earth_orbit::EarthOrbitProbe::build_polar_style())
            .expect("earth-orbit polar style parses");

        let plan = floor_plan::FloorPlanProbe::default();
        Style::from_json(style_reg, &plan.build_style_json()).expect("floor-plan style parses");

        let true_width = true_width::TrueWidthProbe::default();
        Style::from_json(style_reg, &true_width.build_style_json()).expect("true-width style parses");

        let street_names = street_names::StreetNamesProbe::default();
        Style::from_json(style_reg, &street_names.build_style_json()).expect("street-names style parses");
    }

    #[test]
    fn runtime_overlay_layers_validate_against_lab_registry() {
        let reg = registry();
        let style_reg = reg.style();
        let base_doc = r#"{
            "version": 8,
            "sources": {
                "lab-transit-hubs": { "type": "geojson", "data": { "type": "FeatureCollection", "features": [] } },
                "lab-transit-ferries": { "type": "geojson", "data": { "type": "FeatureCollection", "features": [] } }
            },
            "layers": []
        }"#;
        let mut style = Style::from_json(style_reg, base_doc).expect("base style with sources");

        // `your-location`: verifies real `puck-*` paint properties parse cleanly.
        let puck = your_location::YourLocationProbe::default();
        style.add_layer_json(&puck.puck_layer_json(), None).expect("location puck layer parses");

        // `transit`: verifies real `ngon-corners` / `ngon-rotate` paint properties parse cleanly.
        style.add_layer_json(&transit::TransitProbe::hubs_layer_json(), None).expect("transit hubs ngon layer parses");
        style
            .add_layer_json(&transit::TransitProbe::ferries_layer_json(), None)
            .expect("transit ferries ngon layer parses");
    }

    #[test]
    fn open_now_default_timestamp_is_wednesday_afternoon() {
        let probe = open_now::OpenNowProbe::default();
        assert_eq!(probe.unix_seconds(), crate::DEFAULT_OPENING_HOURS_UNIX_SECONDS);
    }
}
