//! Built-in Lab probes, one module per plugin or capability group.

mod camera_and_projection;
mod camera_scale;
mod color_expressions;
mod debug_overlays;
mod image_process;
mod live_style_state;
mod location_puck;
mod network_and_cache;
mod ngon;
mod opening_hours;
mod projections;
mod regex;

use crate::lab::Probe;

/// Returns every registered Lab probe in display order.
#[must_use]
pub(crate) fn all_probes() -> Vec<Box<dyn Probe>> {
    vec![
        // Layer plugins
        Box::new(location_puck::LocationPuckProbe::default()),
        Box::new(ngon::NgonProbe::default()),
        Box::new(image_process::ImageProcessProbe::default()),
        Box::new(debug_overlays::DebugOverlaysProbe::default()),
        // Expression plugins
        Box::new(opening_hours::OpeningHoursProbe::default()),
        Box::new(camera_scale::CameraScaleProbe::default()),
        Box::new(color_expressions::ColorExpressionsProbe::default()),
        Box::new(regex::RegexProbe::default()),
        // Projections
        Box::new(projections::ProjectionsProbe::default()),
        // Programmatic API
        Box::new(camera_and_projection::CameraAndProjectionProbe::default()),
        Box::new(live_style_state::LiveStyleStateProbe::default()),
        // Runtime & storage (native-only)
        Box::new(network_and_cache::NetworkAndCacheProbe::default()),
    ]
}

#[cfg(test)]
mod tests {
    use mln_style::Style;
    use mln_style::hash::HashSet;

    use super::*;
    use crate::lab::{HostCapabilities, Lab};
    use crate::registry;

    #[test]
    fn every_probe_has_a_unique_id_and_serializable_controls() {
        let lab = Lab::new(HostCapabilities { network_and_cache: true });
        let snapshot = lab.snapshot();
        assert_ne!(snapshot.probes.len(), 0);

        let mut ids = HashSet::default();
        for item in &snapshot.probes {
            assert!(ids.insert(item.id.as_str()), "duplicate probe id: {}", item.id);
            assert_ne!(item.title, "");
            assert_ne!(item.summary, "");
        }

        let json = serde_json::to_string(&snapshot).expect("LabSnapshot serializes to JSON");
        let round_trip: crate::lab::LabSnapshot = serde_json::from_str(&json).expect("LabSnapshot deserializes");
        assert_eq!(round_trip, snapshot);

        // Web host hides native-only runtime probes.
        let web_lab = Lab::new(HostCapabilities { network_and_cache: false });
        assert!(web_lab.snapshot().probes.iter().all(|p| p.id != "network-cache"));
    }

    #[test]
    fn standalone_probe_styles_parse_against_lab_registry() {
        let reg = registry();
        let style_reg = reg.style();

        let img = image_process::ImageProcessProbe::default();
        Style::from_json(style_reg, &img.build_style_json()).expect("image-process style parses");

        let colors = color_expressions::ColorExpressionsProbe::default();
        Style::from_json(style_reg, &colors.build_style_json()).expect("color-expressions style parses");

        let proj = projections::ProjectionsProbe::default();
        Style::from_json(style_reg, &proj.build_planar_style()).expect("planar style parses");
        Style::from_json(style_reg, &projections::ProjectionsProbe::build_epsg4326_style())
            .expect("EPSG:4326 style parses");
        Style::from_json(style_reg, &projections::ProjectionsProbe::build_epsg3413_style())
            .expect("EPSG:3413 style parses");
    }

    #[test]
    fn opening_hours_default_timestamp_is_wednesday_afternoon() {
        let probe = opening_hours::OpeningHoursProbe::default();
        assert_eq!(probe.unix_seconds(), crate::DEFAULT_OPENING_HOURS_UNIX_SECONDS);
    }
}
