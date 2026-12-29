//! Camera commands report when they apply and optionally when motion ends.

use mln_engine::camera::{
    AnimationOptions, CameraDelta, CameraOptions, CameraUpdate, CameraUpdateMode, FreeCameraOptions, GesturePhase,
    TransitionEnd, TransitionOutcome,
};
use mln_engine::geo::Focus;
use mln_rpc::api::camera as wire;
use mln_rpc::api::events::Notice;
use mln_rpc::types::WireScreenPoint;
use mln_style::geometry::for_each_point;
use mln_style::unitbezier::UnitBezier;

use super::Reply;
use crate::host::error::Error;
use crate::host::{abi, geo, view};
use crate::{CameraFitArea, CameraFitOptions};

pub(super) fn end_notice(
    reply: Option<&Reply<()>>,
    map: u64,
    token: Option<u64>,
) -> Result<Option<impl FnOnce(Result<TransitionEnd, mln_style::error::Error>) + Send + 'static + use<>>, Error> {
    let Some(token) = token else { return Ok(None) };
    let sink = reply.ok_or_else(|| Error::invalid_argument("transition end needs a mailbox"))?;
    let mailbox = std::sync::Arc::clone(&sink.mailbox);
    Ok(Some(move |result: Result<TransitionEnd, mln_style::error::Error>| {
        let end = result.unwrap_or(TransitionEnd { outcome: TransitionOutcome::Cancelled, generation: 0 });
        let outcome = match end.outcome {
            TransitionOutcome::Completed => wire::TransitionOutcome::Completed,
            TransitionOutcome::Cancelled => wire::TransitionOutcome::Cancelled,
            TransitionOutcome::Replaced => wire::TransitionOutcome::Replaced,
            TransitionOutcome::Closed => wire::TransitionOutcome::Closed,
        };
        mailbox.notify(&Notice::TransitionEnd(wire::TransitionEnd {
            map: mln_rpc::api::MapHandle(map),
            token,
            outcome,
            generation: end.generation,
        }));
    }))
}

pub(crate) fn animation(input: wire::Animation) -> Result<AnimationOptions, Error> {
    if input.velocity.is_some_and(|v| !v.is_finite() || v <= 0.0) {
        return Err(Error::invalid_argument("animation velocity must be positive and finite"));
    }
    if input.min_zoom.is_some_and(|n| !n.is_finite()) {
        return Err(Error::invalid_argument("animation min_zoom must be finite"));
    }
    let easing = input
        .easing
        .map(|curve| {
            let wire::UnitBezier { x1, y1, x2, y2 } = curve;
            abi::unit_bezier(curve, "animation easing").map(|_| UnitBezier::new(x1, y1, x2, y2))
        })
        .transpose()?;
    Ok(AnimationOptions {
        duration: input.duration_ms.map(|ms| abi::duration_ms(ms, "animation duration_ms")).transpose()?,
        max_duration: input.max_duration_ms.map(|ms| abi::duration_ms(ms, "animation max_duration_ms")).transpose()?,
        velocity: input.velocity,
        min_zoom: input.min_zoom,
        easing,
        transition_id: input.transition_id,
    })
}

pub(super) fn mode(value: wire::CameraMode) -> CameraUpdateMode {
    match value {
        wire::CameraMode::Jump => CameraUpdateMode::Jump,
        wire::CameraMode::Ease => CameraUpdateMode::Ease,
        wire::CameraMode::Fly => CameraUpdateMode::Fly,
    }
}

fn focus(value: mln_rpc::api::view::Focus) -> Result<Focus, Error> {
    let focus = Focus::new(value.x, value.y);
    if !focus.is_valid() {
        return Err(Error::invalid_argument("camera focus must be within 0 and 1"));
    }
    Ok(focus)
}

pub(super) fn options(input: wire::CameraOptions) -> Result<CameraOptions, Error> {
    let wire::CameraOptions {
        center,
        center_altitude,
        focus: target,
        anchor,
        zoom,
        bearing,
        pitch,
        roll,
        field_of_view,
    } = input;
    if ![center_altitude, zoom, bearing, pitch, roll, field_of_view].into_iter().flatten().all(f64::is_finite) {
        return Err(Error::invalid_argument("camera numeric fields must be finite"));
    }
    Ok(CameraOptions {
        center: center.map(geo::wire_lat_lng).transpose()?,
        focus: target.map(focus).transpose()?,
        anchor: anchor.map(geo::wire_screen_point).transpose()?,
        center_altitude,
        zoom,
        bearing,
        pitch,
        roll,
        fov: field_of_view,
    })
}

pub(super) fn wire_options(input: CameraOptions) -> wire::CameraOptions {
    wire::CameraOptions {
        center: input.center.map(view::coordinate),
        center_altitude: input.center_altitude,
        focus: input.focus.map(|p| mln_rpc::api::view::Focus { x: p.x, y: p.y }),
        anchor: input.anchor.map(|p| WireScreenPoint { x: p.x, y: p.y }),
        zoom: input.zoom,
        bearing: input.bearing,
        pitch: input.pitch,
        roll: input.roll,
        field_of_view: input.fov,
    }
}

pub(super) fn update(input: &wire::CameraUpdate) -> Result<CameraUpdate, Error> {
    Ok(CameraUpdate {
        mode: mode(input.mode),
        camera: options(input.camera)?,
        animation: animation(input.animation)?,
        phase: GesturePhase::None,
    })
}

pub(super) fn delta(input: wire::CameraDelta) -> Result<CameraDelta, Error> {
    let delta = CameraDelta {
        offset: input.offset.map(geo::wire_screen_point).transpose()?,
        scale: input.scale,
        bearing: input.bearing,
        pitch: input.pitch,
        anchor: input.anchor.map(geo::wire_screen_point).transpose()?,
        animation: animation(input.animation)?,
        ..CameraDelta::default()
    };
    delta.validate().map_err(|error| Error::invalid_argument(error.to_string()))?;
    Ok(delta)
}

pub(super) fn fit(input: wire::CameraFit) -> Result<(CameraFitArea, CameraFitOptions), Error> {
    let area = match input.area {
        wire::FitArea::Bounds(value) => CameraFitArea::Bounds(geo::bounds(value)?),
        wire::FitArea::Coordinates(points) => {
            if points.is_empty() {
                return Err(Error::invalid_argument("camera fit requires at least one coordinate"));
            }
            CameraFitArea::Coordinates(points.into_iter().map(geo::wire_lat_lng).collect::<Result<_, _>>()?)
        }
        wire::FitArea::GeometryJson(json) => {
            let input = match json {
                mln_rpc::api::JsonInput::Text(text) => mln_wire::json::JsonInput::Text(text),
                mln_rpc::api::JsonInput::Wire(wire) => mln_wire::json::JsonInput::Wire(wire),
            };
            let geometry = geo::geometry(input, "geometry")?;
            let mut empty = true;
            for_each_point(&geometry, &mut |_| empty = false);
            if empty {
                return Err(Error::invalid_argument("geometry must contain at least one coordinate"));
            }
            CameraFitArea::Geometry(geometry)
        }
    };
    if ![input.bearing, input.pitch, input.max_zoom].into_iter().flatten().all(f64::is_finite) {
        return Err(Error::invalid_argument("camera fit bearing, pitch and max_zoom must be finite"));
    }
    let options = CameraFitOptions {
        margin: view::insets(input.margin.unwrap_or_default(), "margin")?,
        focus: input.focus.map(focus).transpose()?,
        center: input.center.map(geo::wire_lat_lng).transpose()?,
        bearing: input.bearing,
        pitch: input.pitch,
        max_zoom: input.max_zoom,
    };
    Ok((area, options))
}

pub(super) fn free(input: wire::FreeCameraOptions) -> Result<FreeCameraOptions, Error> {
    let position = input.position.map(|p| glam::DVec3::new(p.x, p.y, p.z));
    if position.is_some_and(|p| !p.is_finite()) {
        return Err(Error::invalid_argument("free camera position values must be finite"));
    }
    let orientation = input.orientation.map(|q| glam::DQuat::from_xyzw(q.x, q.y, q.z, q.w));
    if let Some(q) = orientation {
        if !q.is_finite() {
            return Err(Error::invalid_argument("free camera orientation values must be finite"));
        }
        if q.length_squared() == 0.0 {
            return Err(Error::invalid_argument("free camera orientation must not be zero length"));
        }
    }
    Ok(FreeCameraOptions { position, orientation })
}
