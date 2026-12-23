//! An illustrative terrain-following route around the Monument Valley buttes.

use std::sync::Arc;

use geojson::{GeoJson, Geometry, GeometryValue, Position};
use mln_builtins::sources::geojson as geojson_source;
use mln_engine::camera::{CameraOptions, CameraUpdate, CameraUpdateMode};
use mln_style::geo::LatLng;
use mln_style::sources::geojson::GeoJSONOptions;
use mln_style::types::HeightMode;
use serde_json::json;

use crate::lab::{Control, ControlValue, HostState, LabEffect, Probe, ProbeCx, ProbeMeta, SegmentOption};

const FLIGHT: &str = "lab-flight";
const TRACK: &str = "lab-ground-track";
const EDGE: &str = "lab-flight-edge";
const ALIGNMENT: &str = "org.maplibre.mlnrs:line-pitch-alignment";

// Synthetic waypoints, in longitude and latitude. Both ends have a
// vertical leg between the terrain and cruising height.
const PATH: [[f64; 2]; 16] = [
    [-110.099, 36.9835],
    [-110.096, 36.987],
    [-110.092, 36.9886],
    [-110.0914, 36.991],
    [-110.094, 36.993],
    [-110.098, 36.992],
    [-110.0995, 36.989],
    [-110.091, 36.981],
    [-110.087, 36.978],
    [-110.082, 36.98],
    [-110.079, 36.984],
    [-110.069, 36.984],
    [-110.065, 36.9865],
    [-110.066, 36.991],
    [-110.071, 36.992],
    [-110.075, 36.988],
];

pub(crate) struct DroneFlight {
    clearance: f64,
    alignment: String,
    track: bool,
}

impl Default for DroneFlight {
    fn default() -> Self {
        Self { clearance: 240.0, alignment: "viewport".into(), track: true }
    }
}

impl DroneFlight {
    fn route(&self) -> GeoJson {
        let mut coordinates = Vec::with_capacity(PATH.len() + 2);
        coordinates.push(Position::from(PATH[0]));
        coordinates.extend(PATH.map(|[x, y]| Position::from([x, y, self.clearance])));
        coordinates.push(Position::from(PATH[PATH.len() - 1]));
        GeoJson::Geometry(Geometry::new(GeometryValue::LineString { coordinates }))
    }

    fn attach(&self, cx: &mut ProbeCx<'_>) {
        if cx.map.source(FLIGHT).is_some() {
            return;
        }
        cx.add_source_json(
            TRACK,
            &json!({
                "type": "geojson", "data": { "type": "LineString", "coordinates": PATH }
            })
            .to_string(),
        );
        cx.add_layer_json(
            &json!({
                "id": TRACK, "source": TRACK, "type": "line",
                "layout": { "visibility": if self.track { "visible" } else { "none" } },
                "paint": { "line-color": "#fff9df", "line-width": 3, "line-dasharray": [2, 2] }
            })
            .to_string(),
            None,
        );
        cx.add_source_json(
            FLIGHT,
            &json!({
                "type": "geojson", "heightMode": "ground", "lineMetrics": true, "data": self.route()
            })
            .to_string(),
        );
        for (id, paint) in [
            (EDGE, json!({ "line-color": "#102039", "line-width": 10 })),
            (
                FLIGHT,
                json!({
                    "line-width": 6,
                    "line-gradient": ["interpolate", ["linear"], ["line-progress"],
                        0, "#15c1ff", 0.48, "#23ffbc", 1, "#ffdf42"]
                }),
            ),
        ] {
            cx.add_layer_json(
                &json!({
                    "id": id, "type": "line", "source": FLIGHT, "paint": paint,
                    "layout": { "line-join": "round", "line-cap": "round", (ALIGNMENT): self.alignment }
                })
                .to_string(),
                None,
            );
        }
    }
}

impl Probe for DroneFlight {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "drone-flight",
            title: "Drone flight",
            icon: "navigation",
            description: "Raise a flight path above the buttes of Monument Valley.",
            needs_tap: false,
            owns_style: false,
        }
    }

    fn controls(&self, _: &HostState) -> Vec<Control> {
        vec![
            Control::stat("route", "Simulated flight · Blue takeoff to yellow landing"),
            Control::slider("clearance", "Height above ground", self.clearance, 0.0, 500.0, 10.0, " m"),
            Control::segmented(
                "alignment",
                "Line faces",
                &self.alignment,
                vec![SegmentOption::new("viewport", "Screen"), SegmentOption::new("map", "Map")],
            ),
            Control::switch("track", "Show ground track", self.track),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::LoadCatalogStyle("satellite-3d"));
        self.attach(cx);
        cx.camera(CameraUpdate {
            mode: CameraUpdateMode::Jump,
            camera: CameraOptions {
                center: LatLng::new(36.985, -110.0835).ok(),
                zoom: Some(13.7),
                pitch: Some(60.0),
                bearing: Some(20.0),
                roll: Some(0.0),
                ..Default::default()
            },
            ..Default::default()
        });
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("clearance", ControlValue::Number(meters)) => {
                self.clearance = meters.clamp(0.0, 500.0);
                let options = Arc::new(GeoJSONOptions {
                    height_mode: Some(HeightMode::Ground),
                    line_metrics: true,
                    ..Default::default()
                });
                cx.edit_style(|style| {
                    let data = geojson_source::create_geojson_data(self.route(), &options)?;
                    style.apply(geojson_source::set_data(FLIGHT, Some(data)))
                });
            }
            ("alignment", ControlValue::String(alignment)) => {
                self.alignment = alignment;
                for layer in [EDGE, FLIGHT] {
                    cx.set_layer_property(layer, ALIGNMENT, &json!(self.alignment).to_string());
                }
            }
            ("track", ControlValue::Bool(show)) => {
                self.track = show;
                cx.set_layer_property(TRACK, "visibility", if show { r#""visible""# } else { r#""none""# });
            }
            _ => {}
        }
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        for layer in [FLIGHT, EDGE, TRACK] {
            cx.remove_layer(layer);
        }
        cx.remove_source(FLIGHT);
        cx.remove_source(TRACK);
    }
}

#[cfg(test)]
mod tests {
    use mln_engine::{Context, ContextOptions, MapOptions};

    use super::*;
    use crate::lab::Lab;

    #[test]
    fn changing_clearance_moves_the_flight_and_leaves_the_ground_track_in_place() {
        let context = Context::with_registry(&ContextOptions::default(), crate::registry()).unwrap();
        let mut map = context.create_map(MapOptions::default()).unwrap();
        map.set_style_json(r#"{"version":8,"sources":{},"layers":[]}"#).unwrap();
        let mut lab = Lab::new();
        lab.select_probe(Some("drone-flight"), &mut map);
        lab.on_style_loaded(&mut map);
        lab.set_control("clearance", ControlValue::Number(320.0), &mut map);
        lab.set_control("alignment", ControlValue::String("map".into()), &mut map);
        let flight = geojson_source::geojson_data(map.source(FLIGHT).unwrap()).unwrap();
        assert_eq!(flight.height_range().unwrap().max, 320.0);
        for layer in [EDGE, FLIGHT] {
            assert_eq!(map.style().layer_property_json(layer, ALIGNMENT).unwrap().as_deref(), Some(r#""map""#));
        }
        assert!(map.style().layer(TRACK).is_some());
        lab.select_probe(None, &mut map);
        assert!(map.source(FLIGHT).is_none());
        assert!(map.source(TRACK).is_none());
    }
}
