//! The Camera popover's controls: camera angles and camera limits, available
//! whatever showcase is active.

use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};

use super::LabEffect;
use super::schema::{
    BearingLimitPreset, CameraField, Control, ControlValue, HostState, PitchLimitPreset, SegmentOption,
};

/// The controls, with the sliders following the host's live camera.
pub(super) fn controls(host: &HostState) -> Vec<Control> {
    let cam = host.camera;
    vec![
        Control::slider("pitch", "Tilt", cam.pitch, 0.0, 85.0, 1.0, "°").with_live(CameraField::Pitch),
        Control::slider("bearing", "Bearing", cam.bearing, -180.0, 180.0, 1.0, "°").with_live(CameraField::Bearing),
        Control::slider("roll", "Roll", cam.roll, -45.0, 45.0, 1.0, "°").with_live(CameraField::Roll),
        Control::slider("fov", "Field of view", cam.fov, 20.0, 70.0, 1.0, "°").with_live(CameraField::Fov),
        Control::segmented_compact(
            "pitch-limit",
            "Pitch limit",
            host.pitch_limit.as_str(),
            vec![
                SegmentOption::new("dynamic", "Dynamic"),
                SegmentOption::new("fixed", "Fixed"),
                SegmentOption::new("flat", "Flat"),
            ],
        ),
        Control::segmented_compact(
            "bearing-limit",
            "Bearing limit",
            host.bearing_limit.as_str(),
            vec![
                SegmentOption::new("auto", "Auto"),
                SegmentOption::new("free", "Free"),
                SegmentOption::new("locked", "North"),
            ],
        ),
        Control::segmented_compact(
            "globe-pan",
            "Globe pan",
            if host.globe_trackball { "trackball" } else { "turntable" },
            vec![SegmentOption::new("turntable", "Turntable"), SegmentOption::new("trackball", "Trackball")],
        ),
        Control::switch("elastic-limits", "Elastic limits", host.elastic_limits),
    ]
}

/// What the host does for a change to one of [`controls`], if it names one.
pub(super) fn on_control(id: &str, value: ControlValue) -> Option<LabEffect> {
    let camera = match (id, value) {
        ("pitch", ControlValue::Number(v)) => CameraOptions { pitch: Some(v), ..Default::default() },
        ("bearing", ControlValue::Number(v)) => CameraOptions { bearing: Some(v), ..Default::default() },
        ("roll", ControlValue::Number(v)) => CameraOptions { roll: Some(v), ..Default::default() },
        ("fov", ControlValue::Number(v)) => CameraOptions { fov: Some(v), ..Default::default() },
        ("pitch-limit", ControlValue::String(preset)) => {
            return PitchLimitPreset::parse(&preset).map(LabEffect::SetPitchLimit);
        }
        ("bearing-limit", ControlValue::String(preset)) => {
            return BearingLimitPreset::parse(&preset).map(LabEffect::SetBearingLimit);
        }
        ("globe-pan", ControlValue::String(mode)) => match mode.as_str() {
            "turntable" => return Some(LabEffect::SetGlobeTrackball(false)),
            "trackball" => return Some(LabEffect::SetGlobeTrackball(true)),
            _ => return None,
        },
        ("elastic-limits", ControlValue::Bool(on)) => return Some(LabEffect::SetElasticLimits(on)),
        _ => return None,
    };
    Some(LabEffect::Camera(Box::new(CameraUpdate {
        mode: CameraUpdateMode::Jump,
        camera,
        animation: AnimationOptions::default(),
        phase: GesturePhase::None,
    })))
}
