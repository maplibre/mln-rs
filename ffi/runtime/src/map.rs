//! Maps' values as the core's: the JSON that callers pass to a map, its
//! fallback font faces and the state of its features, the features that the
//! state selects, and the map's snapshot and views.

use mln_engine::camera::{AxonometricMode, ProjectionMode as CoreProjectionMode, ViewProjection, Viewport};
use mln_engine::map::MapSnapshot as CoreSnapshot;
use mln_runtime::FeatureState;
use mln_style::error::Error;
use mln_style::feature::{Identifier, Value};
use mln_style::geo::LatLngBounds as CoreBounds;
use mln_style::types::ProjectionDefinition as CoreDefinition;

use crate::api::map::{
    CameraBounds, FeatureId, FeatureStateSelector, FrameProjection, FreeCamera, LogicalExtent, Map, MapSnapshot,
    MapTileSettings, MapView, MapViewport, Mat4, ProjectionDefinition, ProjectionMode, Quaternion, Vec3, Vec4,
};
use crate::vocab::Json;
use crate::{camera, parse_thread};

/// The scale factor that the caller gave for one that the runtime reports:
/// the map's first, `initial`, which the runtime keeps at single precision,
/// or one that a session's resize gave the runtime as it is.
#[must_use]
pub fn exact_scale_factor(initial: f64, reported: f64) -> f64 {
    if reported == f64::from(initial as f32) { initial } else { reported }
}

/// The snapshot of `map`, which reports the map's scale factor as its
/// caller gave it.
pub(crate) fn snapshot(map: &Map) -> Result<MapSnapshot, Error> {
    let snapshot = map.inner().snapshot()?;
    let mut snapshot = MapSnapshot::from_core(&snapshot, map.inner().event_mask().into());
    snapshot.view.extent.scale_factor = exact_scale_factor(map.initial_scale_factor(), map.inner().scale_factor());
    Ok(snapshot)
}

impl MapSnapshot {
    fn from_core(snapshot: &CoreSnapshot, event_mask: crate::api::runtime::RuntimeEvents) -> Self {
        let tile = &snapshot.tile;
        let bounds = &snapshot.bounds;
        let [x, y, z] = snapshot.free_camera.position.to_array();
        let [qx, qy, qz, qw] = snapshot.free_camera.orientation.to_array();
        Self {
            generation: snapshot.generation,
            fully_loaded: snapshot.fully_loaded,
            gesture_in_progress: snapshot.gesture_in_progress,
            transition_in_progress: snapshot.transition_in_progress,
            event_mask,
            latest_render_update_generation: snapshot.update_generation,
            tile: MapTileSettings {
                prefetch_zoom_delta: u32::from(tile.prefetch_zoom_delta),
                lod_min_radius: tile.lod_min_radius,
                lod_scale: tile.lod_scale,
                lod_pitch_threshold: tile.lod_pitch_threshold,
                lod_zoom_shift: tile.lod_zoom_shift,
                lod_mode: tile.lod_mode,
            },
            bounds: CameraBounds {
                bounds: bounds.bounds.unwrap_or_else(CoreBounds::world).into(),
                unbounded: bounds.bounds.is_none(),
                min_zoom: bounds.min_zoom,
                max_zoom: bounds.max_zoom,
                min_pitch: bounds.min_pitch,
                max_pitch: bounds.max_pitch,
            },
            free_camera: FreeCamera {
                position: Vec3 { x, y, z },
                orientation: Quaternion { x: qx, y: qy, z: qz, w: qw },
            },
            view: MapView::from(&snapshot.view),
            globe_rendering: snapshot.globe_rendering,
        }
    }
}

/// A map's view. A view in a registered projection draws flat, which the
/// binding surface's view records as Mercator.
impl From<&mln_engine::camera::MapView> for MapView {
    fn from(view: &mln_engine::camera::MapView) -> Self {
        let viewport = &view.viewport;
        let mode = &view.projection_mode;
        let projection = match &view.projection {
            ViewProjection::BuiltIn(definition) => *definition,
            ViewProjection::Registered(_) => CoreDefinition::default(),
        };
        Self {
            camera: view.camera.into(),
            extent: LogicalExtent {
                width: view.extent.size.width,
                height: view.extent.size.height,
                scale_factor: view.extent.scale_factor,
            },
            projection_mode: ProjectionMode {
                axonometric: mode.axonometric.unwrap_or_default().as_bool(),
                x_skew: mode.x_skew.unwrap_or_default(),
                y_skew: mode.y_skew.unwrap_or_default(),
            },
            viewport: MapViewport {
                north_orientation: viewport.north_orientation.into(),
                constrain_mode: viewport.constrain_mode,
                frustum_offset: viewport.frustum_offset.into(),
                center_clamped_to_ground: viewport.center_clamped_to_ground,
                globe_free_bearing: viewport.globe_free_bearing,
            },
            projection: ProjectionDefinition {
                from: projection.from,
                to: projection.to,
                transition: projection.transition,
            },
        }
    }
}

/// The view in the built-in projection that it records, with a camera
/// centered on the globe and insets that are finite and at least 0.
/// [`mln_engine::camera::MapView::to_state`] checks the ranges that only a
/// whole view decides.
impl TryFrom<MapView> for mln_engine::camera::MapView {
    type Error = Error;

    fn try_from(view: MapView) -> Result<Self, Error> {
        let MapView { camera, extent, projection_mode, viewport, projection } = view;
        Ok(Self {
            camera: camera.try_into()?,
            extent: mln_engine::camera::LogicalExtent {
                size: mln_style::size::Size::new(extent.width, extent.height),
                scale_factor: extent.scale_factor,
            },
            projection_mode: CoreProjectionMode {
                axonometric: Some(AxonometricMode::from(projection_mode.axonometric)),
                x_skew: Some(projection_mode.x_skew),
                y_skew: Some(projection_mode.y_skew),
            },
            viewport: Viewport {
                north_orientation: viewport.north_orientation.into(),
                constrain_mode: viewport.constrain_mode,
                frustum_offset: camera::edge_insets(viewport.frustum_offset, "the view's frustum offset")?,
                center_clamped_to_ground: viewport.center_clamped_to_ground,
                globe_free_bearing: viewport.globe_free_bearing,
            },
            projection: ViewProjection::BuiltIn(CoreDefinition::between(
                projection.from,
                projection.to,
                projection.transition,
            )),
        })
    }
}

/// The selector, checked to name a source, and a feature by a finite number
/// if by a number.
impl TryFrom<FeatureStateSelector> for mln_runtime::FeatureStateSelector {
    type Error = Error;

    fn try_from(selector: FeatureStateSelector) -> Result<Self, Error> {
        let FeatureStateSelector { source_id, source_layer_id, feature_id, state_key } = selector;
        if source_id.is_empty() {
            return Err(Error::invalid_argument("a feature state selector's source ID must not be empty"));
        }
        let feature_id = feature_id.map(|id| match id {
            FeatureId::String(id) => Ok(Identifier::String(id)),
            FeatureId::UnsignedInteger(id) => Ok(Identifier::Uint(id)),
            FeatureId::SignedInteger(id) => Ok(Identifier::Int(id)),
            FeatureId::Number(id) if id.is_finite() => Ok(Identifier::Double(id)),
            FeatureId::Number(_) => Err(Error::invalid_argument("a feature ID's number must be finite")),
        });
        Ok(Self {
            source_id,
            source_layer_id: source_layer_id.filter(|id| !id.is_empty()),
            feature_id: feature_id.transpose()?,
            state_key: state_key.filter(|key| !key.is_empty()),
        })
    }
}

/// A feature's state as a JSON object.
pub(crate) fn feature_state_json(state: FeatureState) -> Json {
    Json(mln_style::conversion::value_to_json(&Value::Object(state)).to_string())
}

/// Whether `tag` is spelled as a BCP 47 language tag: subtags of one to
/// eight ASCII letters and digits, joined by hyphens. A POSIX locale, such
/// as `en_US.UTF-8`, isn't.
pub(crate) fn is_language_tag(tag: &str) -> bool {
    tag.split('-').all(|subtag| (1..=8).contains(&subtag.len()) && subtag.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Checks the fallback font faces that `json` names on the parse thread, so
/// that a caller can reject them before it creates a map with them. `name`
/// names them in diagnostics.
///
/// # Errors
///
/// An invalid argument when `json` isn't a valid list of font faces. A
/// failure when the parse thread can't run it.
pub fn check_fallback_font_faces(json: &str, name: &'static str) -> Result<(), Error> {
    let json = json.to_owned();
    parse_thread::run(move || mln_style::parse_fallback_font_faces(&json).map(drop))?
        .map_err(|error| Error::invalid_argument(format!("{name} is invalid: {}", error.message)))
}

/// The feature state that the JSON object `json` holds, parsed on the parse
/// thread.
///
/// # Errors
///
/// An invalid argument when `json` is empty, isn't JSON, or isn't an
/// object. A failure when the parse thread can't run it.
pub fn feature_state(json: &str) -> Result<FeatureState, Error> {
    if json.is_empty() {
        return Err(Error::invalid_argument("feature state must not be empty"));
    }
    let json = json.to_owned();
    parse_thread::run(move || match serde_json::from_str(&json) {
        Ok(serde_json::Value::Object(members)) => Ok(members
            .iter()
            .map(|(key, member)| (key.clone(), mln_style::conversion::json_to_value(member)))
            .collect()),
        Ok(_) => Err(Error::invalid_argument("feature state must be a JSON object")),
        Err(error) => Err(Error::invalid_argument(format!("feature state isn't valid JSON: {error}"))),
    })?
}

impl From<&mln_runtime::FrameProjection> for FrameProjection {
    fn from(projection: &mln_runtime::FrameProjection) -> Self {
        let column = |index: usize| {
            let [x, y, z, w] = projection.matrix.col(index).to_array();
            Vec4 { x, y, z, w }
        };
        Self {
            matrix: Mat4 { x: column(0), y: column(1), z: column(2), w: column(3) },
            clip_depth_range: projection.clip_depth_range,
            near_distance: projection.near_distance,
            far_distance: projection.far_distance,
            far_depth: projection.far_depth,
            globe: projection.globe,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_feature_state_is_one_json_object() {
        let state = feature_state(r#"{"hover":true,"rank":2}"#).unwrap();
        assert_eq!(state.get("hover"), Some(&Value::Bool(true)));
        for (json, expected) in [
            ("", "feature state must not be empty"),
            ("[]", "feature state must be a JSON object"),
            ("{", "feature state isn't valid JSON"),
        ] {
            let message = feature_state(json).unwrap_err().message;
            assert!(message.starts_with(expected), "{message}");
        }
    }

    #[test]
    fn fallback_font_faces_that_dont_parse_are_invalid() {
        let message = check_fallback_font_faces("{", "fallback font faces").unwrap_err().message;
        assert!(message.starts_with("fallback font faces is invalid"), "{message}");
    }
}
