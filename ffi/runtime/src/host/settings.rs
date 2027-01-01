//! Translate a complete settings patch before posting it to the map.

use std::time::Duration;

use mln_engine::camera::{
    AxisElasticity, BearingLimit, CameraDetents, CameraElasticity, CameraMomentum, CameraNotches,
    CameraSettingsOptions, ConstrainMode, Detent, GlobePanMode, MomentumDecay, MomentumDecayModel, MomentumEasing,
    Notch, PaddingKeep, PitchLimit,
};
use mln_engine::map::MapSnapshot;
use mln_rpc::api::camera::{Position, Quaternion, UnitBezier};
use mln_rpc::api::settings as wire;
use mln_rpc::types::WireColor;
use mln_style::constants::DEFAULT_STYLE_TRANSITION_EASE;
use mln_style::geo::LatLngBounds;

use crate::host::error::Error;
use crate::host::mailbox::camera;
use crate::host::{abi, geo, view};
use crate::{EventMask, MapSettings, TileOptions, ViewportOptions};

fn pitch_limit(value: wire::PitchLimit) -> Result<PitchLimit, Error> {
    match value {
        wire::PitchLimit::Fixed(pitch) => {
            if !pitch.is_finite() {
                return Err(Error::invalid_argument("max_pitch must be finite"));
            }
            Ok(PitchLimit::Fixed(pitch))
        }
        wire::PitchLimit::Curve(wire::PitchCurve { low_zoom, high_zoom, low_pitch, high_pitch, curve }) => {
            if ![low_zoom, high_zoom, low_pitch, high_pitch].into_iter().all(f64::is_finite) {
                return Err(Error::invalid_argument("max_pitch curve values must be finite"));
            }
            if low_zoom >= high_zoom {
                return Err(Error::invalid_argument("max_pitch curve low_zoom must be less than high_zoom"));
            }
            if low_pitch > high_pitch {
                return Err(Error::invalid_argument("max_pitch curve low_pitch must be at most high_pitch"));
            }
            Ok(PitchLimit::Curve {
                low_zoom,
                high_zoom,
                low_pitch,
                high_pitch,
                curve: abi::unit_bezier(curve, "max_pitch.curve")?,
            })
        }
    }
}

fn wire_pitch(value: PitchLimit) -> wire::PitchLimit {
    match value {
        PitchLimit::Fixed(pitch) => wire::PitchLimit::Fixed(pitch),
        PitchLimit::Curve { low_zoom, high_zoom, low_pitch, high_pitch, curve } => {
            let [x1, y1, x2, y2] = curve.control_points();
            wire::PitchLimit::Curve(wire::PitchCurve {
                low_zoom,
                high_zoom,
                low_pitch,
                high_pitch,
                curve: UnitBezier { x1, y1, x2, y2 },
            })
        }
    }
}

fn bearing_limit(value: wire::BearingLimit) -> Result<BearingLimit, Error> {
    match value {
        wire::BearingLimit::Free => Ok(BearingLimit::Free),
        wire::BearingLimit::Locked(bearing) if bearing.is_finite() => Ok(BearingLimit::Locked { bearing }),
        wire::BearingLimit::LockedBelow(wire::BearingLock { min_zoom, bearing })
            if min_zoom.is_finite() && bearing.is_finite() =>
        {
            Ok(BearingLimit::LockedBelow { min_zoom, bearing })
        }
        _ => Err(Error::invalid_argument("bearing_limit values must be finite")),
    }
}

fn wire_bearing(value: BearingLimit) -> wire::BearingLimit {
    match value {
        BearingLimit::Free => wire::BearingLimit::Free,
        BearingLimit::Locked { bearing } => wire::BearingLimit::Locked(bearing),
        BearingLimit::LockedBelow { min_zoom, bearing } => {
            wire::BearingLimit::LockedBelow(wire::BearingLock { min_zoom, bearing })
        }
    }
}

fn axis_elasticity(axis: wire::AxisElasticity, name: &str) -> Result<AxisElasticity, Error> {
    if !axis.max_overscroll.is_finite() || axis.max_overscroll < 0.0 {
        return Err(Error::invalid_argument(format!("{name}.max_overscroll must be finite and non-negative")));
    }
    if !axis.resistance.is_finite() || axis.resistance < 0.0 || axis.resistance > 1.0 {
        return Err(Error::invalid_argument(format!("{name}.resistance must be finite and in [0, 1]")));
    }
    if !axis.damping_ratio.is_finite() || axis.damping_ratio < 0.0 {
        return Err(Error::invalid_argument(format!("{name}.damping_ratio must be finite and non-negative")));
    }
    if axis.max_overscroll > 0.0 {
        if axis.resistance == 0.0 {
            return Err(Error::invalid_argument(format!(
                "{name}.resistance must be positive when max_overscroll is positive"
            )));
        }
        if axis.response_ms == 0 || axis.damping_ratio == 0.0 {
            return Err(Error::invalid_argument(format!(
                "{name} response_ms and damping_ratio must be positive when max_overscroll is positive"
            )));
        }
    }
    Ok(AxisElasticity {
        max_overscroll: axis.max_overscroll,
        resistance: axis.resistance,
        response: Duration::from_millis(axis.response_ms),
        damping_ratio: axis.damping_ratio,
    })
}

fn camera_elasticity(elasticity: wire::CameraElasticity) -> Result<CameraElasticity, Error> {
    Ok(CameraElasticity {
        zoom: axis_elasticity(elasticity.zoom, "elasticity.zoom")?,
        pitch: axis_elasticity(elasticity.pitch, "elasticity.pitch")?,
        bearing: axis_elasticity(elasticity.bearing, "elasticity.bearing")?,
        pan: axis_elasticity(elasticity.pan, "elasticity.pan")?,
    })
}

fn from_axis_elasticity(axis: AxisElasticity) -> wire::AxisElasticity {
    wire::AxisElasticity {
        max_overscroll: axis.max_overscroll,
        resistance: axis.resistance,
        response_ms: u64::try_from(axis.response.as_millis()).unwrap_or(u64::MAX),
        damping_ratio: axis.damping_ratio,
    }
}

fn from_camera_elasticity(elasticity: CameraElasticity) -> wire::CameraElasticity {
    wire::CameraElasticity {
        zoom: from_axis_elasticity(elasticity.zoom),
        pitch: from_axis_elasticity(elasticity.pitch),
        bearing: from_axis_elasticity(elasticity.bearing),
        pan: from_axis_elasticity(elasticity.pan),
    }
}

fn axis_detent(d: wire::AxisDetent, axis: &str) -> Result<Detent, Error> {
    let snap_duration = abi::duration_ms(d.snap_duration_ms, &format!("detents.{axis}.snap_duration_ms"))?;
    let detent = Detent {
        spacing: d.spacing,
        offset: d.offset,
        width: d.width,
        strength: d.strength,
        snap_tolerance: d.snap_tolerance,
        snap_duration,
    };
    detent.validate().map_err(|error| Error::invalid_argument(format!("detents.{axis}: {}", error.message())))?;
    Ok(detent)
}

fn camera_detents(d: wire::CameraDetents) -> Result<CameraDetents, Error> {
    Ok(CameraDetents {
        zoom: axis_detent(d.zoom, "zoom")?,
        bearing: axis_detent(d.bearing, "bearing")?,
        pitch: axis_detent(d.pitch, "pitch")?,
    })
}

fn from_camera_detents(d: CameraDetents) -> wire::CameraDetents {
    let axis = |detent: Detent| wire::AxisDetent {
        spacing: detent.spacing,
        offset: detent.offset,
        width: detent.width,
        strength: detent.strength,
        snap_tolerance: detent.snap_tolerance,
        snap_duration_ms: detent.snap_duration.as_secs_f64() * 1000.0,
    };
    wire::CameraDetents { zoom: axis(d.zoom), bearing: axis(d.bearing), pitch: axis(d.pitch) }
}

fn notches(input: wire::CameraNotches) -> Result<CameraNotches, Error> {
    let axis = |entries: Vec<wire::AxisNotch>| {
        entries.into_iter().map(|wire::AxisNotch { spacing, offset, kind }| Notch { spacing, offset, kind }).collect()
    };
    let result = CameraNotches { zoom: axis(input.zoom), pitch: axis(input.pitch), bearing: axis(input.bearing) };
    result.validate()?;
    Ok(result)
}

fn wire_notches(input: &CameraNotches) -> wire::CameraNotches {
    let axis = |entries: &[Notch]| {
        entries.iter().map(|&Notch { spacing, offset, kind }| wire::AxisNotch { spacing, offset, kind }).collect()
    };
    wire::CameraNotches { zoom: axis(&input.zoom), pitch: axis(&input.pitch), bearing: axis(&input.bearing) }
}

fn axis_momentum(input: wire::AxisMomentum, axis: &str) -> Result<MomentumDecay, Error> {
    let wire::AxisMomentum { model, min_speed, max_speed, max_distance } = input;
    let model = match model {
        wire::MomentumModel::Friction(f) => MomentumDecayModel::Friction {
            half_life: abi::positive_duration_ms(f.half_life_ms, &format!("momentum.{axis}.half_life_ms"))?,
            stop_speed: f.stop_speed,
        },
        wire::MomentumModel::Curve(c) => {
            let UnitBezier { x1, y1, x2, y2 } = c.easing;
            MomentumDecayModel::Curve {
                reference_speed: c.reference_speed,
                duration: abi::positive_duration_ms(c.duration_ms, &format!("momentum.{axis}.duration_ms"))?,
                exponent: c.duration_exponent,
                easing: MomentumEasing { x1, y1, x2, y2 },
            }
        }
    };
    let decay = MomentumDecay { model, min_speed, max_speed, max_distance };
    decay.validate().map_err(|error| Error::invalid_argument(format!("momentum.{axis}: {}", error.message())))?;
    Ok(decay)
}

fn momentum(m: &wire::CameraMomentum) -> Result<CameraMomentum, Error> {
    Ok(CameraMomentum {
        pan: m.pan.map(|v| axis_momentum(v, "pan")).transpose()?,
        zoom: m.zoom.map(|v| axis_momentum(v, "zoom")).transpose()?,
        pitch: m.pitch.map(|v| axis_momentum(v, "pitch")).transpose()?,
        bearing: m.bearing.map(|v| axis_momentum(v, "bearing")).transpose()?,
    })
}

fn wire_momentum(m: &CameraMomentum) -> wire::CameraMomentum {
    let axis = |MomentumDecay { model, min_speed, max_speed, max_distance }| {
        let model = match model {
            MomentumDecayModel::Friction { half_life, stop_speed } => wire::MomentumModel::Friction(wire::Friction {
                half_life_ms: half_life.as_secs_f64() * 1000.0,
                stop_speed,
            }),
            MomentumDecayModel::Curve { reference_speed, duration, exponent, easing } => {
                let MomentumEasing { x1, y1, x2, y2 } = easing;
                wire::MomentumModel::Curve(wire::MomentumCurve {
                    reference_speed,
                    duration_ms: duration.as_secs_f64() * 1000.0,
                    duration_exponent: exponent,
                    easing: UnitBezier { x1, y1, x2, y2 },
                })
            }
        };
        wire::AxisMomentum { model, min_speed, max_speed, max_distance }
    };
    wire::CameraMomentum {
        pan: m.pan.map(axis),
        zoom: m.zoom.map(axis),
        pitch: m.pitch.map(axis),
        bearing: m.bearing.map(axis),
    }
}

pub(crate) fn decode(input: wire::MapSettings) -> Result<MapSettings, Error> {
    let viewport = ViewportOptions {
        padding: input.padding.map(|v| view::insets(v, "padding")).transpose()?,
        padding_keep: match input.padding_keep {
            Some(wire::PaddingKeep::Picture) => PaddingKeep::Picture,
            None | Some(wire::PaddingKeep::Center) => PaddingKeep::Center,
        },
        north_orientation: input.north_orientation.map(view::orientation),
        frustum_offset: input.frustum_offset.map(|v| view::insets(v, "frustum offset")).transpose()?,
        center_clamped_to_ground: input.center_clamped_to_ground,
        camera_projection: input.camera_projection.map(view::projection).transpose()?,
    };
    let prefetch_zoom_delta = input
        .prefetch_zoom_delta
        .map(|delta| {
            u8::try_from(delta).map_err(|_| Error::invalid_argument("prefetch_zoom_delta must be at most 255"))
        })
        .transpose()?;
    let lod_zoom_tolerance = input.lod_zoom_tolerance;
    let lod_zoom_shift = input.lod_zoom_shift;
    if lod_zoom_tolerance.is_some_and(|v| !v.is_finite() || v < 0.0) {
        return Err(Error::invalid_argument("lod_zoom_tolerance must be finite and not negative"));
    }
    if lod_zoom_shift.is_some_and(|v| !v.is_finite()) {
        return Err(Error::invalid_argument("lod_zoom_shift must be finite"));
    }
    let tiles = TileOptions { prefetch_zoom_delta, lod_zoom_tolerance, lod_zoom_shift };
    let bounds = match input.bounds {
        Some(wire::CameraBounds::Unbounded) => Some(LatLngBounds::infinite()),
        Some(wire::CameraBounds::Bounded(value)) => Some(geo::bounds(value)?),
        None => None,
    };
    let constrain_mode = input.constrain_mode.map(|mode| match mode {
        wire::ConstrainMode::None => ConstrainMode::None,
        wire::ConstrainMode::HeightOnly => ConstrainMode::HeightOnly,
        wire::ConstrainMode::WidthAndHeight => ConstrainMode::WidthAndHeight,
        wire::ConstrainMode::Screen => ConstrainMode::Screen,
    });
    let globe_pan_mode = input.globe_pan_mode.map(|mode| match mode {
        wire::GlobePanMode::Turntable => GlobePanMode::Turntable,
        wire::GlobePanMode::Trackball => GlobePanMode::Trackball,
    });
    let wire::MapSettings { min_zoom, max_zoom, min_pitch, .. } = input;
    if ![min_zoom, max_zoom, min_pitch].into_iter().flatten().all(f64::is_finite) {
        return Err(Error::invalid_argument("bound numeric fields must be finite"));
    }
    let max_pitch = input.max_pitch.map(pitch_limit).transpose()?;
    if let (Some(min), Some(max)) = (min_zoom, max_zoom)
        && min > max
    {
        return Err(Error::invalid_argument("min_zoom must be less than or equal to max_zoom"));
    }
    if let (Some(min), Some(max)) = (min_pitch, max_pitch)
        && min > max.max()
    {
        return Err(Error::invalid_argument("min_pitch must be less than or equal to max_pitch"));
    }
    let camera = CameraSettingsOptions {
        bounds,
        constrain_mode,
        globe_pan_mode,
        min_zoom,
        max_zoom,
        min_pitch,
        max_pitch,
        bearing: input.bearing_limit.map(bearing_limit).transpose()?,
        elasticity: input.elasticity.map(camera_elasticity).transpose()?,
        detents: input.detents.map(camera_detents).transpose()?,
        notches: input.notches.map(notches).transpose()?,
        momentum: input.momentum.as_ref().map(momentum).transpose()?,
        animation: input.bounds_animation.map(camera::animation).transpose()?,
    };
    Ok(MapSettings {
        map: mln_engine::map::MapSettings {
            viewport,
            tiles,
            camera,
            transition_easing: input.transition_easing.map(|v| abi::unit_bezier(v, "transition_easing")).transpose()?,
            placement_transitions: input.enable_placement_transitions,
            clear_color: input.clear_color.map(|v| abi::color(v, "clear_color")).transpose()?,
            antialiasing_sample_count: input.antialiasing_sample_count,
        },
        event_mask: input
            .event_mask
            .map(|bits| {
                EventMask::from_bits(bits).ok_or_else(|| Error::invalid_argument("event mask contains unknown bits"))
            })
            .transpose()?,
    })
}

pub(crate) fn snapshot(snapshot: &MapSnapshot, event_mask: u64) -> wire::MapSnapshot {
    let tile = &snapshot.tile;
    let settings = &snapshot.camera_settings;
    let [x, y, z] = snapshot.free_camera.position.to_array();
    let [qx, qy, qz, qw] = snapshot.free_camera.orientation.to_array();
    let [x1, y1, x2, y2] = snapshot.host_transition.easing.map_or(DEFAULT_STYLE_TRANSITION_EASE, Into::into);
    let [r, g, b, a] = snapshot.clear_color.to_srgb();
    wire::MapSnapshot {
        generation: snapshot.generation,
        fully_loaded: snapshot.fully_loaded,
        gesture_in_progress: snapshot.gesture_in_progress,
        transition_in_progress: snapshot.transition_in_progress,
        event_mask,
        latest_render_update_generation: snapshot.update_generation,
        tile: wire::TileSettings {
            prefetch_zoom_delta: u32::from(tile.prefetch_zoom_delta),
            lod_zoom_tolerance: tile.lod_zoom_tolerance,
            lod_zoom_shift: tile.lod_zoom_shift,
        },
        camera_settings: wire::CameraSettings {
            bounds: settings
                .bounds
                .map_or(wire::CameraBounds::Unbounded, |bounds| wire::CameraBounds::Bounded(geo::wire_bounds(bounds))),
            constrain_mode: match settings.constrain_mode {
                ConstrainMode::None => wire::ConstrainMode::None,
                ConstrainMode::HeightOnly => wire::ConstrainMode::HeightOnly,
                ConstrainMode::WidthAndHeight => wire::ConstrainMode::WidthAndHeight,
                ConstrainMode::Screen => wire::ConstrainMode::Screen,
            },
            min_zoom: settings.min_zoom,
            max_zoom: settings.max_zoom,
            min_pitch: settings.min_pitch,
            max_pitch: wire_pitch(settings.max_pitch),
            bearing_limit: wire_bearing(settings.bearing),
            globe_pan_mode: match settings.globe_pan_mode {
                GlobePanMode::Turntable => wire::GlobePanMode::Turntable,
                GlobePanMode::Trackball => wire::GlobePanMode::Trackball,
            },
            elasticity: from_camera_elasticity(settings.elasticity),
            detents: from_camera_detents(settings.detents),
            notches: wire_notches(&settings.notches),
            momentum: wire_momentum(&settings.momentum),
        },
        free_camera: wire::FreeCamera {
            position: Position { x, y, z },
            orientation: Quaternion { x: qx, y: qy, z: qz, w: qw },
        },
        view: view::wire_view(&snapshot.view),
        globe_rendering: snapshot.globe_rendering,
        transitions: wire::TransitionSettings {
            easing: UnitBezier { x1, y1, x2, y2 },
            enable_placement_transitions: snapshot.host_transition.placement_transitions,
        },
        north_direction: view::true_north(snapshot.north_direction),
        clear_color: WireColor { r, g, b, a },
        antialiasing_sample_count: snapshot.antialiasing_sample_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_patch_preserves_every_setting() {
        assert_eq!(decode(wire::MapSettings::default()).unwrap(), MapSettings::default());
    }

    #[test]
    fn a_patch_can_explicitly_disable_motion_and_clear_bounds() {
        let patch = wire::MapSettings {
            bounds: Some(wire::CameraBounds::Unbounded),
            momentum: Some(wire::CameraMomentum::default()),
            notches: Some(wire::CameraNotches::default()),
            enable_placement_transitions: Some(false),
            ..Default::default()
        };
        let settings = decode(patch).unwrap().map;
        assert_eq!(settings.camera.bounds, Some(LatLngBounds::infinite()));
        assert_eq!(settings.camera.momentum, Some(CameraMomentum::NONE));
        assert_eq!(settings.camera.notches, Some(CameraNotches::NONE));
        assert_eq!(settings.placement_transitions, Some(false));
    }

    #[test]
    fn changing_bounds_carries_the_animation_and_its_cancellation_group() {
        let patch = wire::MapSettings {
            min_zoom: Some(5.0),
            bounds_animation: Some(mln_rpc::api::camera::Animation {
                duration_ms: Some(125.5),
                transition_id: Some(7),
                ..Default::default()
            }),
            ..Default::default()
        };
        let animation = decode(patch).unwrap().map.camera.animation.unwrap();
        assert_eq!(animation.duration, Some(Duration::from_micros(125_500)));
        assert_eq!(animation.transition_id, Some(7));
    }
}
