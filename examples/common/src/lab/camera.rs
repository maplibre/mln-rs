//! The Camera popover's controls: the camera's angles and globe free bearing,
//! available whatever showcase is active.

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};

use super::LabEffect;
use super::schema::{CameraField, Control, ControlValue, HostState};

/// The controls, with the sliders following the host's live camera.
pub(super) fn controls(host: &HostState) -> Vec<Control> {
    let cam = host.camera;
    vec![
        Control::slider("pitch", "Tilt", cam.pitch, 0.0, 85.0, 1.0, "°").with_live(CameraField::Pitch),
        Control::slider("bearing", "Bearing", cam.bearing, -180.0, 180.0, 1.0, "°").with_live(CameraField::Bearing),
        Control::slider("roll", "Roll", cam.roll, -45.0, 45.0, 1.0, "°").with_live(CameraField::Roll),
        Control::slider("fov", "Field of view", cam.fov, 20.0, 70.0, 1.0, "°").with_live(CameraField::Fov),
        Control::switch("free-bearing", "Free bearing on globe", host.free_bearing),
    ]
}

/// What the host does for a change to one of [`controls`], if it names one.
pub(super) fn on_control(id: &str, value: ControlValue) -> Option<LabEffect> {
    let camera = match (id, value) {
        ("pitch", ControlValue::Number(v)) => CameraOptions { pitch: Some(v), ..Default::default() },
        ("bearing", ControlValue::Number(v)) => CameraOptions { bearing: Some(v), ..Default::default() },
        ("roll", ControlValue::Number(v)) => CameraOptions { roll: Some(v), ..Default::default() },
        ("fov", ControlValue::Number(v)) => CameraOptions { fov: Some(v), ..Default::default() },
        ("free-bearing", ControlValue::Bool(on)) => return Some(LabEffect::SetFreeBearing(on)),
        _ => return None,
    };
    Some(LabEffect::Camera(Box::new(CameraUpdate {
        mode: CameraUpdateMode::Jump,
        camera,
        animation: AnimationOptions::default(),
        phase: GesturePhase::None,
    })))
}
