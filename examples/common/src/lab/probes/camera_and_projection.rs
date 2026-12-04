//! Probe for programmatic camera animations, viewport options, and built-in
//! projection modes (Flat, Globe, Handoff).

use std::time::Duration;

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_engine::geo::EdgeInsets;
use mln_style::geo::{LatLng, LatLngBounds};

use crate::catalog::ProjectionOverride;
use crate::lab::{
    ButtonStyle, ChoiceOption, Control, ControlValue, HostState, LabEffect, Probe, ProbeCategory, ProbeCx, ProbeMeta,
};

pub(crate) struct CameraAndProjectionProbe {
    pitch: f64,
    bearing: f64,
    roll: f64,
    fov: f64,
    padding: f64,
}

impl Default for CameraAndProjectionProbe {
    fn default() -> Self {
        Self { pitch: 0.0, bearing: 0.0, roll: 0.0, fov: 36.87, padding: 0.0 }
    }
}

impl CameraAndProjectionProbe {
    fn apply_camera(&self, cx: &mut ProbeCx<'_>, mode: CameraUpdateMode, duration_ms: u64) {
        cx.camera(CameraUpdate {
            mode,
            camera: CameraOptions {
                pitch: Some(self.pitch),
                bearing: Some(self.bearing),
                roll: Some(self.roll),
                fov: Some(self.fov),
                padding: Some(EdgeInsets::new(self.padding, self.padding, self.padding, self.padding)),
                ..Default::default()
            },
            animation: AnimationOptions::new(Duration::from_millis(duration_ms)),
            phase: GesturePhase::None,
        });
    }
}

impl Probe for CameraAndProjectionProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "camera-projection",
            title: "Camera & Projection",
            category: ProbeCategory::Programmatic,
            summary: "Switch Flat / Globe / Handoff projections, toggle globe free bearing, and drive fly-to, ease-to, fit-bounds, pitch, roll, FOV, and padding.",
            checklist: &[
                "Switch to Globe and enable Free bearing, then drag over the North Pole",
                "Test Fly to Tokyo and Fit Europe Bounds animations",
                "Adjust Roll, FOV, and Padding sliders and verify camera pivot",
            ],
            needs_tap: false,
            owns_style: false,
            requires_network_and_cache: false,
        }
    }

    fn controls(&self, host: &HostState) -> Vec<Control> {
        vec![
            Control::choice(
                "projection",
                "Projection",
                &host.projection,
                vec![
                    ChoiceOption::new("style", "Style default"),
                    ChoiceOption::new("flat", "Flat (Web Mercator)"),
                    ChoiceOption::new("globe", "Globe (sphere at all zooms)"),
                    ChoiceOption::new("handoff", "Handoff (globe -> flat z11–12)"),
                ],
            ),
            Control::toggle("free-bearing", "Free bearing on the globe", host.free_bearing)
                .with_hint("Drags and zooms turn bearing with the planet and carry on over poles"),
            Control::slider("pitch", "Pitch", self.pitch, 0.0, 85.0, 1.0, "°"),
            Control::slider("bearing", "Bearing", self.bearing, -180.0, 180.0, 5.0, "°"),
            Control::slider("roll", "Roll", self.roll, -45.0, 45.0, 1.0, "°"),
            Control::slider("fov", "Field of view", self.fov, 20.0, 70.0, 1.0, "°"),
            Control::slider("padding", "Edge padding", self.padding, 0.0, 180.0, 10.0, " px"),
            Control::button("fly-tokyo", "Fly to Tokyo", ButtonStyle::Primary),
            Control::button("ease-canyon", "Ease to Grand Canyon (3D)", ButtonStyle::Secondary),
            Control::button("fit-europe", "Fit Europe bounds", ButtonStyle::Secondary),
            Control::button("reset", "Reset north, roll & padding", ButtonStyle::Secondary),
        ]
    }

    fn activate(&mut self, _cx: &mut ProbeCx<'_>) {}

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("projection", ControlValue::String(key)) => {
                let spec = ProjectionOverride::from_key(&key).spec_type().map(str::to_owned);
                cx.emit(LabEffect::SetProjection(spec));
            }
            ("free-bearing", ControlValue::Bool(on)) => {
                cx.emit(LabEffect::SetFreeBearing(on));
            }
            ("pitch", ControlValue::Number(v)) => {
                self.pitch = v;
                self.apply_camera(cx, CameraUpdateMode::Jump, 0);
            }
            ("bearing", ControlValue::Number(v)) => {
                self.bearing = v;
                self.apply_camera(cx, CameraUpdateMode::Jump, 0);
            }
            ("roll", ControlValue::Number(v)) => {
                self.roll = v;
                self.apply_camera(cx, CameraUpdateMode::Jump, 0);
            }
            ("fov", ControlValue::Number(v)) => {
                self.fov = v;
                self.apply_camera(cx, CameraUpdateMode::Jump, 0);
            }
            ("padding", ControlValue::Number(v)) => {
                self.padding = v;
                self.apply_camera(cx, CameraUpdateMode::Ease, 250);
            }
            ("fly-tokyo", ControlValue::Trigger) => {
                self.pitch = 55.0;
                self.bearing = -25.0;
                if let Ok(center) = LatLng::new(35.6812, 139.7671) {
                    cx.camera(CameraUpdate {
                        mode: CameraUpdateMode::Fly,
                        camera: CameraOptions {
                            center: Some(center),
                            zoom: Some(13.5),
                            pitch: Some(self.pitch),
                            bearing: Some(self.bearing),
                            ..Default::default()
                        },
                        animation: AnimationOptions::new(Duration::from_millis(2200)),
                        phase: GesturePhase::None,
                    });
                }
            }
            ("ease-canyon", ControlValue::Trigger) => {
                self.pitch = 68.0;
                self.bearing = 35.0;
                cx.emit(LabEffect::LoadCatalogStyle("liberty-3d"));
                if let Ok(center) = LatLng::new(36.1069, -112.1129) {
                    cx.camera(CameraUpdate {
                        mode: CameraUpdateMode::Ease,
                        camera: CameraOptions {
                            center: Some(center),
                            zoom: Some(12.2),
                            pitch: Some(self.pitch),
                            bearing: Some(self.bearing),
                            ..Default::default()
                        },
                        animation: AnimationOptions::new(Duration::from_millis(1200)),
                        phase: GesturePhase::None,
                    });
                }
            }
            ("fit-europe", ControlValue::Trigger) => {
                if let (Ok(sw), Ok(ne)) = (LatLng::new(36.0, -10.0), LatLng::new(60.0, 26.0)) {
                    let bounds = LatLngBounds::hull(sw, ne);
                    let pad = self.padding.max(40.0);
                    cx.emit(LabEffect::FitBounds {
                        bounds,
                        padding: EdgeInsets::new(pad, pad, pad, pad),
                        duration_ms: 900,
                    });
                }
            }
            ("reset", ControlValue::Trigger) => {
                self.pitch = 0.0;
                self.bearing = 0.0;
                self.roll = 0.0;
                self.fov = 36.87;
                self.padding = 0.0;
                self.apply_camera(cx, CameraUpdateMode::Ease, 450);
            }
            _ => {}
        }
    }
}
