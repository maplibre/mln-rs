//! Showcase: "City flights" (Camera API).
//!
//! One-click scenic flights and live-synced camera sliders that follow every
//! mouse, touch, and trackpad gesture.

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_engine::geo::EdgeInsets;
use mln_style::geo::{LatLng, LatLngBounds};

use crate::lab::{CameraField, Control, ControlValue, HostState, LabEffect, PlaceItem, Probe, ProbeCx, ProbeMeta};

#[derive(Default)]
pub(crate) struct CityFlightsProbe {
    active_place: Option<String>,
}

impl CityFlightsProbe {
    fn jump_camera(cx: &mut ProbeCx<'_>, options: CameraOptions) {
        cx.camera(CameraUpdate {
            mode: CameraUpdateMode::Jump,
            camera: options,
            animation: AnimationOptions::default(),
            phase: GesturePhase::None,
        });
    }
}

impl Probe for CityFlightsProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "city-flights",
            title: "City flights",
            icon: "compass",
            description: "Fly between landmarks and adjust live camera angles.",
            needs_tap: false,
            owns_style: false,
        }
    }

    fn controls(&self, host: &HostState) -> Vec<Control> {
        let cam = host.camera;
        vec![
            Control::places(
                "places",
                "Destinations",
                vec![
                    PlaceItem::new("manhattan", "Lower Manhattan", "3D skyline"),
                    PlaceItem::new("canyon", "Grand Canyon", "3D terrain"),
                    PlaceItem::new("tokyo", "Central Tokyo", "Fly-to arc"),
                    PlaceItem::new("alps", "Matterhorn, Alps", "3D ridges"),
                    PlaceItem::new("europe", "Western Europe", "Fit bounds"),
                ],
                self.active_place.clone(),
            ),
            Control::slider("pitch", "Tilt", cam.pitch, 0.0, 85.0, 1.0, "°").with_live(CameraField::Pitch),
            Control::slider("bearing", "Bearing", cam.bearing, -180.0, 180.0, 1.0, "°").with_live(CameraField::Bearing),
            Control::slider("roll", "Roll", cam.roll, -45.0, 45.0, 1.0, "°").with_live(CameraField::Roll),
            Control::slider("fov", "Field of view", cam.fov, 20.0, 70.0, 1.0, "°").with_live(CameraField::Fov),
            Control::switch("free-bearing", "Free bearing on globe", host.free_bearing),
        ]
    }

    fn activate(&mut self, _cx: &mut ProbeCx<'_>) {}

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("places", ControlValue::String(place)) => {
                self.active_place = Some(place.clone());
                match place.as_str() {
                    "manhattan" => {
                        if let Ok(center) = LatLng::new(40.7082, -74.0112) {
                            cx.camera(CameraUpdate {
                                mode: CameraUpdateMode::Fly,
                                camera: CameraOptions {
                                    center: Some(center),
                                    zoom: Some(15.2),
                                    pitch: Some(62.0),
                                    bearing: Some(28.0),
                                    roll: Some(0.0),
                                    ..Default::default()
                                },
                                animation: AnimationOptions::new(Duration::from_millis(1900)),
                                phase: GesturePhase::None,
                            });
                        }
                    }
                    "canyon" => {
                        cx.emit(LabEffect::LoadCatalogStyle("liberty-3d"));
                        if let Ok(center) = LatLng::new(36.1069, -112.1129) {
                            cx.camera(CameraUpdate {
                                mode: CameraUpdateMode::Ease,
                                camera: CameraOptions {
                                    center: Some(center),
                                    zoom: Some(12.2),
                                    pitch: Some(68.0),
                                    bearing: Some(35.0),
                                    roll: Some(0.0),
                                    ..Default::default()
                                },
                                animation: AnimationOptions::new(Duration::from_millis(1200)),
                                phase: GesturePhase::None,
                            });
                        }
                    }
                    "tokyo" => {
                        if let Ok(center) = LatLng::new(35.6812, 139.7671) {
                            cx.camera(CameraUpdate {
                                mode: CameraUpdateMode::Fly,
                                camera: CameraOptions {
                                    center: Some(center),
                                    zoom: Some(13.6),
                                    pitch: Some(54.0),
                                    bearing: Some(-22.0),
                                    roll: Some(0.0),
                                    ..Default::default()
                                },
                                animation: AnimationOptions::new(Duration::from_millis(2100)),
                                phase: GesturePhase::None,
                            });
                        }
                    }
                    "alps" => {
                        cx.emit(LabEffect::LoadCatalogStyle("satellite-3d"));
                        if let Ok(center) = LatLng::new(45.9766, 7.6585) {
                            cx.camera(CameraUpdate {
                                mode: CameraUpdateMode::Ease,
                                camera: CameraOptions {
                                    center: Some(center),
                                    zoom: Some(12.5),
                                    pitch: Some(72.0),
                                    bearing: Some(210.0),
                                    roll: Some(0.0),
                                    ..Default::default()
                                },
                                animation: AnimationOptions::new(Duration::from_millis(1300)),
                                phase: GesturePhase::None,
                            });
                        }
                    }
                    "europe" => {
                        if let (Ok(sw), Ok(ne)) = (LatLng::new(36.0, -10.0), LatLng::new(60.0, 26.0)) {
                            cx.emit(LabEffect::FitBounds {
                                bounds: LatLngBounds::hull(sw, ne),
                                padding: EdgeInsets::new(48.0, 48.0, 48.0, 48.0),
                                duration_ms: 900,
                            });
                        }
                    }
                    _ => {}
                }
            }
            ("pitch", ControlValue::Number(v)) => {
                Self::jump_camera(cx, CameraOptions { pitch: Some(v), ..Default::default() });
            }
            ("bearing", ControlValue::Number(v)) => {
                Self::jump_camera(cx, CameraOptions { bearing: Some(v), ..Default::default() });
            }
            ("roll", ControlValue::Number(v)) => {
                Self::jump_camera(cx, CameraOptions { roll: Some(v), ..Default::default() });
            }
            ("fov", ControlValue::Number(v)) => {
                Self::jump_camera(cx, CameraOptions { fov: Some(v), ..Default::default() });
            }
            ("free-bearing", ControlValue::Bool(on)) => {
                cx.emit(LabEffect::SetFreeBearing(on));
            }
            _ => {}
        }
    }
}
