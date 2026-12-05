//! Showcase: "Earth from orbit" (`mln-rs-projections`: `EPSG:4326` & `EPSG:3413`).
//!
//! NASA GIBS global satellite imagery projected in equirectangular and Arctic
//! polar stereographic views.

use mln_engine::camera::{CameraOptions, CameraUpdate, CameraUpdateMode};
use mln_projections::{EPSG_3413_NAME, EPSG_4326_NAME};
use mln_style::geo::LatLng;

use crate::lab::{Control, ControlValue, HostState, LabEffect, Probe, ProbeCx, ProbeMeta, SegmentOption};

pub(crate) struct EarthOrbitProbe {
    view: String,
    imagery: String,
}

impl Default for EarthOrbitProbe {
    fn default() -> Self {
        Self { view: "world".to_owned(), imagery: "day".to_owned() }
    }
}

impl EarthOrbitProbe {
    pub(crate) fn build_world_style(day: bool) -> String {
        let layer_name = if day { "BlueMarble_ShadedRelief_Bathymetry" } else { "VIIRS_Black_Marble" };
        let bg = if day { "#0b192c" } else { "#04070d" };
        serde_json::json!({
            "version": 8,
            "name": "Earth from orbit",
            "projection": { "type": EPSG_4326_NAME },
            "sources": {
                "gibs": {
                    "type": "raster",
                    "tiles": [
                        format!("https://gibs.earthdata.nasa.gov/wms/epsg4326/best/wms.cgi?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&SRS=EPSG:4326&BBOX={{bbox}}&WIDTH=512&HEIGHT=512&FORMAT=image/jpeg&LAYERS={layer_name}")
                    ],
                    "tileSize": 512,
                    "maxzoom": 6,
                    "attribution": "Imagery: NASA GIBS"
                },
                "coastlines": {
                    "type": "raster",
                    "tiles": [
                        "https://gibs.earthdata.nasa.gov/wms/epsg4326/best/wms.cgi?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&SRS=EPSG:4326&BBOX={bbox}&WIDTH=512&HEIGHT=512&FORMAT=image/png&TRANSPARENT=TRUE&LAYERS=Coastlines_15m"
                    ],
                    "tileSize": 512,
                    "maxzoom": 6
                }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": bg } },
                { "id": "gibs", "type": "raster", "source": "gibs" },
                { "id": "coastlines", "type": "raster", "source": "coastlines", "paint": { "raster-opacity": 0.45 } }
            ]
        })
        .to_string()
    }

    pub(crate) fn build_polar_style() -> String {
        serde_json::json!({
            "version": 8,
            "name": "Arctic from orbit",
            "projection": { "type": EPSG_3413_NAME },
            "sources": {
                "blue-marble": {
                    "type": "raster",
                    "tiles": [
                        "https://gibs.earthdata.nasa.gov/wms/epsg3413/best/wms.cgi?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&SRS=EPSG:3413&BBOX={bbox}&WIDTH=512&HEIGHT=512&FORMAT=image/png&TRANSPARENT=TRUE&LAYERS=BlueMarble_ShadedRelief_Bathymetry"
                    ],
                    "tileSize": 512,
                    "maxzoom": 6,
                    "attribution": "Imagery: NASA GIBS"
                },
                "coastlines": {
                    "type": "raster",
                    "tiles": [
                        "https://gibs.earthdata.nasa.gov/wms/epsg3413/best/wms.cgi?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&SRS=EPSG:3413&BBOX={bbox}&WIDTH=512&HEIGHT=512&FORMAT=image/png&TRANSPARENT=TRUE&LAYERS=Coastlines"
                    ],
                    "tileSize": 512,
                    "maxzoom": 6
                }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "#06111e" } },
                { "id": "blue-marble", "type": "raster", "source": "blue-marble" },
                { "id": "coastlines", "type": "raster", "source": "coastlines" }
            ]
        })
        .to_string()
    }

    fn load_current(&self, cx: &mut ProbeCx<'_>) {
        // Clear any user projection override so the style's own projection takes effect.
        cx.emit(LabEffect::SetProjection(None));
        if self.view == "polar" {
            cx.emit(LabEffect::LoadStyleJson { json: Self::build_polar_style(), dark: true });
            if let Ok(center) = LatLng::new(78.0, -40.0) {
                cx.camera(CameraUpdate {
                    mode: CameraUpdateMode::Jump,
                    camera: CameraOptions {
                        center: Some(center),
                        zoom: Some(1.3),
                        bearing: Some(0.0),
                        pitch: Some(0.0),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            }
        } else {
            cx.emit(LabEffect::LoadStyleJson { json: Self::build_world_style(self.imagery == "day"), dark: true });
            if let Ok(center) = LatLng::new(22.0, 10.0) {
                cx.camera(CameraUpdate {
                    mode: CameraUpdateMode::Jump,
                    camera: CameraOptions {
                        center: Some(center),
                        zoom: Some(1.5),
                        bearing: Some(0.0),
                        pitch: Some(0.0),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            }
        }
    }
}

impl Probe for EarthOrbitProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "earth-orbit",
            title: "Earth from orbit",
            icon: "globe",
            description: "NASA satellite imagery flattened two ways.",
            needs_tap: false,
            owns_style: true,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let mut controls = vec![Control::segmented(
            "view",
            "View",
            &self.view,
            vec![SegmentOption::new("world", "World"), SegmentOption::new("polar", "North Pole")],
        )];
        if self.view == "world" {
            controls.push(Control::segmented(
                "imagery",
                "Imagery",
                &self.imagery,
                vec![SegmentOption::new("day", "Blue Marble"), SegmentOption::new("night", "Night Lights")],
            ));
        }
        controls.push(Control::stat("source", "Live satellite imagery from NASA GIBS"));
        controls
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.load_current(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("view", ControlValue::String(v)) => {
                self.view = v;
                self.load_current(cx);
            }
            ("imagery", ControlValue::String(v)) => {
                self.imagery = v;
                self.load_current(cx);
            }
            _ => {}
        }
    }
}
