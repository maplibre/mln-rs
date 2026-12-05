//! Move the camera, and set how the map shows and limits its view.

use mln_engine::camera::{CameraUpdate, GesturePhase};
use mln_runtime::{CameraFitArea, CameraFitUpdate};
use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;

use crate::api::map::{
    CameraOptions, ConstrainMode, EdgeInsets, LatLng, LatLngBounds, LogicalSize, Map, MapUpdate, NorthOrientation,
    Quaternion, ScreenPoint, UnitBezier, Vec3,
};
use crate::api::style::CanonicalTileId;
use crate::vocab::{Completion, Json};
use crate::{camera, ffi};

/// How a camera change animates.
#[ffi::options]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AnimationOptions {
    /// How long the change takes, in milliseconds.
    #[ffi(bit = 0)]
    pub duration_ms: Option<f64>,
    /// The average speed of a [fly](CameraUpdateMode::Fly), in screens per
    /// second. A [duration](AnimationOptions::duration_ms) overrides it.
    #[ffi(bit = 1)]
    pub velocity: Option<f64>,
    /// The zoom level at the peak of a [fly](CameraUpdateMode::Fly).
    #[ffi(bit = 2)]
    pub min_zoom: Option<f64>,
    /// The longest a [fly](CameraUpdateMode::Fly) may take, in milliseconds.
    /// A fly whose duration, set or derived from the
    /// [velocity](AnimationOptions::velocity), is longer moves the camera at
    /// once instead, and so does one too slow for the library to time,
    /// without it. Other changes ignore it.
    #[ffi(bit = 5)]
    pub max_duration_ms: Option<f64>,
    /// The timing curve of the change.
    #[ffi(bit = 3)]
    pub easing: Option<UnitBezier>,
    /// An ID that [`Map::cancel_camera_transitions_with_id`] cancels the
    /// change by. Several changes can share one.
    #[ffi(bit = 4)]
    pub transition_id: Option<u64>,
}

/// How a camera command moves the camera.
#[ffi::remote(mln_engine::camera::CameraUpdateMode)]
#[repr(u32)]
pub enum CameraUpdateMode {
    /// Moves the camera at once, whatever the animation's duration.
    Jump = 0,
    /// Animates the camera straight to the target.
    Ease = 1,
    /// Zooms out, travels to the target, and zooms back in.
    Fly = 2,
}

/// How a camera change ended.
///
/// A change that ends in more than one way reports
/// [`Cancelled`](Self::Cancelled) if any of it was cancelled, and otherwise
/// [`Replaced`](Self::Replaced) if any of it was replaced.
#[ffi::remote(mln_engine::camera::TransitionOutcome)]
#[repr(u32)]
pub enum CameraTransitionOutcome {
    /// The camera finished the change.
    Completed = 0,
    /// [`Map::cancel_camera_transitions`],
    /// [`Map::cancel_camera_transitions_with_id`], a gesture that a gesture
    /// recognizer begins or cancels, [`Map::set_free_camera_options`], or a
    /// resize that moved the camera back inside its bounds stopped the
    /// change.
    Cancelled = 1,
    /// The map was released before the change ended.
    Closed = 2,
    /// A later camera change set every field that a part of the change was
    /// still animating, so that part stopped. Its other parts keep
    /// animating, and the change reports this outcome when they end, unless
    /// one was cancelled.
    ///
    /// A later change that sets only some of those fields leaves the change
    /// animating the rest. A fly's center and zoom count as one field, and so
    /// do an anchored change's center and the fields that the anchor holds in
    /// place.
    Replaced = 3,
}

/// The end of a camera change, which the change's command completes with.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CameraTransitionEnd {
    pub outcome: CameraTransitionOutcome,
    /// The generation of the first map snapshot that shows where the change
    /// left the camera, or 0 when the map was released first.
    pub generation: u64,
}

impl From<mln_engine::camera::TransitionEnd> for CameraTransitionEnd {
    fn from(end: mln_engine::camera::TransitionEnd) -> Self {
        Self { outcome: end.outcome, generation: end.generation }
    }
}

/// A change to the camera from where it is now.
#[ffi::options(c_mask = "camera_delta")]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraDelta {
    /// Moves the map's content this far on the screen, as a drag does.
    #[ffi(bit = 0)]
    pub offset: Option<ScreenPoint>,
    /// Multiplies the map's scale. 2 zooms in by one level.
    #[ffi(bit = 1)]
    pub scale: Option<f64>,
    /// Degrees to add to the bearing.
    #[ffi(bit = 2)]
    pub bearing: Option<f64>,
    /// Degrees to add to the pitch.
    #[ffi(bit = 3)]
    pub pitch: Option<f64>,
    /// The screen point that the [scale](CameraDelta::scale),
    /// [bearing](CameraDelta::bearing), and [pitch](CameraDelta::pitch) keep
    /// in place. It needs one of them, and it combines with an
    /// [offset](CameraDelta::offset) only in a change without a duration.
    #[ffi(bit = 4)]
    pub anchor: Option<ScreenPoint>,
}

/// Options for finding the camera that fits an area.
///
/// The area fits inside the view inset by the camera's padding and by the
/// [margin](CameraFitOptions::margin). Together, the left and right insets
/// must add up to less than the map's width, and the top and bottom to less
/// than its height.
#[ffi::options]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraFitOptions {
    /// Space to leave between the area and each edge of the padded view.
    /// Without it, none. An uneven margin moves the area off the camera's
    /// center.
    #[ffi(bit = 0)]
    pub margin: Option<EdgeInsets>,
    /// The camera's padding. Without it, the camera keeps the padding that
    /// the map's camera animations head for, or else the map's padding.
    #[ffi(bit = 1)]
    pub padding: Option<EdgeInsets>,
    /// The rotation from north, in degrees. Without it, the map's.
    #[ffi(bit = 2)]
    pub bearing: Option<f64>,
    /// The tilt toward the horizon, in degrees. Without it, the map's.
    #[ffi(bit = 3)]
    pub pitch: Option<f64>,
    /// The highest zoom that the fit may choose, as for an area too small to
    /// fill the view. Without it, the map's maximum zoom.
    #[ffi(bit = 4)]
    pub max_zoom: Option<f64>,
}

/// Limits on the camera, for [`Map::set_bounds`].
#[ffi::options]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoundOptions {
    /// The area that the camera's center stays within.
    #[ffi(bit = 0)]
    pub bounds: Option<LatLngBounds>,
    #[ffi(bit = 1)]
    pub min_zoom: Option<f64>,
    #[ffi(bit = 2)]
    pub max_zoom: Option<f64>,
    /// The lowest pitch, in degrees.
    #[ffi(bit = 3)]
    pub min_pitch: Option<f64>,
    /// The highest pitch, in degrees.
    #[ffi(bit = 4)]
    pub max_pitch: Option<f64>,
    /// Whether to remove the area that limits the camera's center, which
    /// can't be combined with [bounds](BoundOptions::bounds). False changes
    /// nothing.
    #[ffi(bit = 5)]
    pub unbounded: Option<bool>,
}

/// The camera's position and orientation in three dimensions.
#[ffi::options]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FreeCameraOptions {
    /// The camera's position in the map's world, which is 1 wide: (0, 0) is
    /// its northwest corner and (1, 1) its southeast corner. `z` is the
    /// altitude in the same units.
    ///
    /// On a Mercator map these are Web Mercator units. When the map's style
    /// projection is a registered one, such as `identity`, they are that
    /// projection's, as a frame's world coordinates are: (0, 0) is the
    /// top-left corner of its tile 0/0/0, (1, 1) is its bottom-right corner,
    /// and `z` counts the projection's units as meters.
    #[ffi(bit = 0)]
    pub position: Option<Vec3>,
    /// The camera's rotation from looking straight down with north at the
    /// top of the screen.
    #[ffi(bit = 1)]
    pub orientation: Option<Quaternion>,
}

/// Settings that skew the map or draw it without perspective.
#[ffi::options]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProjectionModeOptions {
    /// Whether the map draws without perspective.
    #[ffi(bit = 0)]
    pub axonometric: Option<bool>,
    #[ffi(bit = 1)]
    pub x_skew: Option<f64>,
    #[ffi(bit = 2)]
    pub y_skew: Option<f64>,
}

/// How the map orients and constrains its view.
#[ffi::options]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapViewportOptions {
    #[ffi(bit = 0)]
    pub north_orientation: Option<NorthOrientation>,
    #[ffi(bit = 1)]
    pub constrain_mode: Option<ConstrainMode>,
    #[ffi(bit = 2)]
    pub frustum_offset: Option<EdgeInsets>,
    /// Whether the camera's center stands on the terrain, in place of the
    /// center altitude it's given, the style's included. On at first.
    #[ffi(bit = 3)]
    pub center_clamped_to_ground: Option<bool>,
    /// Whether drags and zooms on a globe turn the bearing to keep the
    /// planet's orientation, which lets a drag carry the camera over a pole.
    /// Off at first.
    #[ffi(bit = 4)]
    pub globe_free_bearing: Option<bool>,
}

/// How the map picks the tiles to load.
///
/// The level of detail lowers away from the camera, so the map loads fewer
/// tiles when the pitch is high.
#[ffi::options]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapTileOptions {
    /// How many zoom levels lower the map also loads tiles for, so it can
    /// show a coarse map while the current tiles load, up to 255. 0 loads
    /// only the current tiles.
    #[ffi(bit = 0)]
    pub prefetch_zoom_delta: Option<u32>,
    /// The radius around the view point, in tiles, that keeps full detail.
    #[ffi(bit = 1)]
    pub lod_min_radius: Option<f64>,
    /// Scales the distance to the view point. Above 1 lowers the detail.
    #[ffi(bit = 2)]
    pub lod_scale: Option<f64>,
    /// The pitch, in degrees, above which the map lowers the detail.
    #[ffi(bit = 3)]
    pub lod_pitch_threshold: Option<f64>,
    /// Zoom levels to add for picking the detail. Below 0 loads fewer tiles.
    #[ffi(bit = 4)]
    pub lod_zoom_shift: Option<f64>,
    /// [`TileLodMode::Distance`](crate::api::map::TileLodMode::Distance)
    /// ignores the [minimum radius](MapTileOptions::lod_min_radius).
    #[ffi(bit = 5)]
    pub lod_mode: Option<crate::api::map::TileLodMode>,
}

/// A map's camera, with the snapshot generation that it matches.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraQueryResult {
    pub generation: u64,
    pub camera: crate::api::map::Camera,
}

#[ffi::export]
impl Map {
    /// Logs debugging information about the map's style and sources.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = command)]
    pub fn dump_debug_logs(&self) -> Result<Completion<MapUpdate>, Error> {
        Ok(self.inner().dump_debug_logs()?.map(MapUpdate::from))
    }

    /// Sets how the map orients and constrains its view.
    ///
    /// Settings that the options leave out keep their values.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the
    ///   [frustum offset](MapViewportOptions::frustum_offset) isn't finite and
    ///   at least 0.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = command)]
    pub fn set_viewport_options(&self, options: MapViewportOptions) -> Result<Completion<MapUpdate>, Error> {
        let options = options.try_into()?;
        Ok(self.inner().set_viewport_options(options)?.map(MapUpdate::from))
    }

    /// Sets how the map picks the tiles to load, and at what detail.
    ///
    /// Settings that the options leave out keep their values.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the
    ///   [prefetch zoom delta](MapTileOptions::prefetch_zoom_delta) is above
    ///   255, or a number isn't finite.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = command)]
    pub fn set_tile_options(&self, options: MapTileOptions) -> Result<Completion<MapUpdate>, Error> {
        let options = options.try_into()?;
        Ok(self.inner().set_tile_options(options)?.map(MapUpdate::from))
    }

    /// Moves the camera, at once or with an animation, and completes once
    /// the change ends.
    ///
    /// Camera fields that the camera options leave out keep their values,
    /// and the change stops any running animation of the fields that it sets.
    /// A [jump](CameraUpdateMode::Jump) ends as soon as the camera moves.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when a part of the camera or the
    ///   animation is out of range, such as a number that isn't finite.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = command)]
    pub fn update_camera(
        &self,
        mode: CameraUpdateMode,
        options: CameraOptions,
        animation: AnimationOptions,
    ) -> Result<Completion<CameraTransitionEnd>, Error> {
        let update = CameraUpdate {
            mode,
            camera: options.try_into()?,
            animation: animation.try_into()?,
            phase: GesturePhase::None,
        };
        Ok(self.inner().update_camera_transition(update)?.map(CameraTransitionEnd::from))
    }

    /// Moves the camera relative to where it is, and completes once the
    /// change ends.
    ///
    /// The delta can pan the map's content by an offset on the screen, scale
    /// the zoom, and add to the bearing and pitch. An anchor keeps one screen
    /// point in place while the scale, bearing, or pitch changes.
    ///
    /// A delta that replaces an animated one starts from where that animation
    /// left the camera, so the rest of the replaced change never happens. To
    /// reach an exact camera, use [`update_camera`](Self::update_camera).
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when a part of the delta or the
    ///   animation is out of range, or an anchor has no
    ///   [scale](CameraDelta::scale), [bearing](CameraDelta::bearing), or
    ///   [pitch](CameraDelta::pitch) to hold in place.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = command)]
    pub fn apply_camera_delta(
        &self,
        delta: CameraDelta,
        animation: AnimationOptions,
    ) -> Result<Completion<CameraTransitionEnd>, Error> {
        let delta = camera::camera_delta(delta, animation)?;
        Ok(self.inner().apply_camera_delta_transition(delta)?.map(CameraTransitionEnd::from))
    }

    /// Stops every running camera animation where it is.
    ///
    /// Each stopped change ends as
    /// [cancelled](CameraTransitionOutcome::Cancelled).
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = command)]
    pub fn cancel_camera_transitions(&self) -> Result<Completion<MapUpdate>, Error> {
        Ok(self.inner().cancel_camera_transitions()?.map(MapUpdate::from))
    }

    /// Stops the running camera animations whose
    /// [transition ID](AnimationOptions::transition_id) is `transition_id`.
    ///
    /// Other animations keep running. Each stopped change ends as
    /// [cancelled](CameraTransitionOutcome::Cancelled).
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = command)]
    pub fn cancel_camera_transitions_with_id(&self, transition_id: u64) -> Result<Completion<MapUpdate>, Error> {
        Ok(self.inner().cancel_camera_transitions_with_id(transition_id)?.map(MapUpdate::from))
    }

    /// Reads the map's camera, after the map applies the commands sent
    /// before.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = query)]
    pub fn get_camera(&self) -> Result<Completion<CameraQueryResult>, Error> {
        Ok(self
            .inner()
            .camera()?
            .map(|queried| CameraQueryResult { generation: queried.generation, camera: queried.camera.into() }))
    }

    /// Computes a camera that fits `bounds` in the map's view.
    ///
    /// The camera sets the center, zoom, padding, bearing, and pitch, so
    /// moving to it shows the view that it fits. Its zoom stays within the
    /// map's zoom limits.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the bounds aren't on the globe
    ///   or their southwest isn't south and west of their northeast, or a
    ///   part of the fit is out of range.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the padding and margin leave no
    ///   room for the area.
    #[ffi(execution = query)]
    pub fn camera_for_lat_lng_bounds(
        &self,
        bounds: LatLngBounds,
        fit_options: CameraFitOptions,
    ) -> Result<Completion<CameraOptions>, Error> {
        self.camera_for(CameraFitArea::Bounds(bounds.try_into()?), fit_options)
    }

    /// Computes a camera that fits `coordinates` in the map's view, as
    /// [`camera_for_lat_lng_bounds`](Self::camera_for_lat_lng_bounds) does.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when there are no coordinates, one
    ///   isn't on the globe, or a part of the fit is out of range.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the padding and margin leave no
    ///   room for the area.
    #[ffi(execution = query)]
    pub fn camera_for_lat_lngs(
        &self,
        coordinates: &[LatLng],
        fit_options: CameraFitOptions,
    ) -> Result<Completion<CameraOptions>, Error> {
        self.camera_for(camera::coordinates_area(coordinates)?, fit_options)
    }

    /// Computes a camera that fits a GeoJSON geometry in the map's view, as
    /// [`camera_for_lat_lng_bounds`](Self::camera_for_lat_lng_bounds) does.
    ///
    /// The geometry is a GeoJSON geometry object with at least one
    /// coordinate, not a feature.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the geometry isn't a GeoJSON
    ///   geometry with a coordinate, or a part of the fit is out of range.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the padding and margin leave no
    ///   room for the area.
    #[ffi(execution = query)]
    pub fn camera_for_geometry(
        &self,
        geometry: Json,
        fit_options: CameraFitOptions,
    ) -> Result<Completion<CameraOptions>, Error> {
        self.camera_for(camera::geometry_area(geometry)?, fit_options)
    }

    /// Moves the camera to fit `bounds` in the map's view, at once or with
    /// an animation, and completes once the change ends.
    ///
    /// The camera is the one that
    /// [`camera_for_lat_lng_bounds`](Self::camera_for_lat_lng_bounds)
    /// computes after the commands sent before this one apply. Animations of
    /// the padding, bearing, and pitch that the fit leaves out keep running,
    /// unless the change's center stops them, as
    /// [`CameraTransitionOutcome::Replaced`] describes.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the bounds aren't on the globe
    ///   or their southwest isn't south and west of their northeast, or a
    ///   part of the fit or the animation is out of range.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the padding and margin leave no
    ///   room for the area. The camera doesn't move.
    #[ffi(execution = command)]
    pub fn fit_camera_to_lat_lng_bounds(
        &self,
        bounds: LatLngBounds,
        mode: CameraUpdateMode,
        fit_options: CameraFitOptions,
        animation: AnimationOptions,
    ) -> Result<Completion<CameraTransitionEnd>, Error> {
        self.fit_camera(CameraFitArea::Bounds(bounds.try_into()?), mode, fit_options, animation)
    }

    /// Moves the camera to fit `coordinates` in the map's view, as
    /// [`Self::fit_camera_to_lat_lng_bounds`]
    /// does.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when there are no coordinates, one
    ///   isn't on the globe, or a part of the fit or the animation is out of
    ///   range.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the padding and margin leave no
    ///   room for the area. The camera doesn't move.
    #[ffi(execution = command)]
    pub fn fit_camera_to_lat_lngs(
        &self,
        coordinates: &[LatLng],
        mode: CameraUpdateMode,
        fit_options: CameraFitOptions,
        animation: AnimationOptions,
    ) -> Result<Completion<CameraTransitionEnd>, Error> {
        self.fit_camera(camera::coordinates_area(coordinates)?, mode, fit_options, animation)
    }

    /// Moves the camera to fit a GeoJSON geometry in the map's view, as
    /// [`Self::fit_camera_to_lat_lng_bounds`]
    /// does.
    ///
    /// The geometry is a GeoJSON geometry object with at least one
    /// coordinate, not a feature.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the geometry isn't a GeoJSON
    ///   geometry with a coordinate, or a part of the fit or the animation is
    ///   out of range.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the padding and margin leave no
    ///   room for the area. The camera doesn't move.
    #[ffi(execution = command)]
    pub fn fit_camera_to_geometry(
        &self,
        geometry: Json,
        mode: CameraUpdateMode,
        fit_options: CameraFitOptions,
        animation: AnimationOptions,
    ) -> Result<Completion<CameraTransitionEnd>, Error> {
        self.fit_camera(camera::geometry_area(geometry)?, mode, fit_options, animation)
    }

    /// Computes the area that the map would show with a camera.
    ///
    /// Camera fields that the options leave out come from the map's camera.
    /// The longitudes can fall outside -180 to 180, so a view across the
    /// antimeridian gives one continuous range.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when a part of the camera is out of
    ///   range.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = query)]
    pub fn lat_lng_bounds_for_camera(&self, options: CameraOptions) -> Result<Completion<LatLngBounds>, Error> {
        let camera = options.try_into()?;
        Ok(self.inner().lat_lng_bounds_for_camera(camera)?.map(LatLngBounds::from))
    }

    /// Limits the camera's center to an area, and its zoom and pitch to
    /// ranges.
    ///
    /// Limits that the options leave out keep their values. When the camera
    /// is outside the new limits, it moves inside them.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the options both set and remove
    ///   the bounds, a number isn't finite, or a minimum is above its maximum.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidArgument`], changing nothing, when the minimum
    ///   zoom would be above the maximum zoom, the minimum pitch above the
    ///   maximum pitch, or the maximum zoom below the lowest zoom that the map
    ///   can show at its size.
    #[ffi(execution = command)]
    pub fn set_bounds(&self, options: BoundOptions) -> Result<Completion<MapUpdate>, Error> {
        let options = options.try_into()?;
        Ok(self.inner().set_bounds(options)?.map(MapUpdate::from))
    }

    /// Places the camera at a position and orientation in space.
    ///
    /// The map adjusts them to a camera that it can show. It stops the
    /// running camera animations first, which end as
    /// [cancelled](CameraTransitionOutcome::Cancelled).
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the position isn't finite, or
    ///   the orientation isn't finite or has no length.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = command)]
    pub fn set_free_camera_options(&self, options: FreeCameraOptions) -> Result<Completion<MapUpdate>, Error> {
        let options = options.try_into()?;
        Ok(self.inner().set_free_camera_options(options)?.map(MapUpdate::from))
    }

    /// Sets whether the map draws in perspective or axonometric projection,
    /// and how much it skews the view.
    ///
    /// Settings that the options leave out keep their values.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when a skew isn't finite.
    /// - [`ErrorKind::InvalidState`] when the map was released.
    #[ffi(execution = command)]
    pub fn set_projection_mode(&self, options: ProjectionModeOptions) -> Result<Completion<MapUpdate>, Error> {
        let mode = options.try_into()?;
        Ok(self.inner().set_projection_mode(mode)?.map(MapUpdate::from))
    }
}

impl Map {
    fn camera_for(&self, area: CameraFitArea, fit: CameraFitOptions) -> Result<Completion<CameraOptions>, Error> {
        let fit = fit.try_into()?;
        Ok(self.inner().camera_for(area, fit)?.map(CameraOptions::from))
    }

    fn fit_camera(
        &self,
        area: CameraFitArea,
        mode: CameraUpdateMode,
        fit: CameraFitOptions,
        animation: AnimationOptions,
    ) -> Result<Completion<CameraTransitionEnd>, Error> {
        let update = CameraFitUpdate { mode, fit: fit.try_into()?, animation: animation.try_into()? };
        Ok(self.inner().fit_camera_transition(area, &update)?.map(CameraTransitionEnd::from))
    }
}

/// Computes the camera that shows exactly one tile on a square map.
///
/// Jump a map in [`MapMode::Tile`](crate::api::map::MapMode::Tile) to the
/// camera to render the tile, where `logical_size` is the map's size. The
/// camera centers the tile, zooms until the tile fills the map, and looks
/// straight down with north up and no padding. The map keeps its camera
/// within its zoom limits, so for a deep tile, raise the maximum zoom past
/// the camera's with [`Map::set_bounds`].
///
/// # Errors
///
/// - [`ErrorKind::InvalidArgument`] when `logical_size` isn't square, or is
///   wider than 512 pixels. For denser tiles, raise the map's scale factor
///   instead.
/// - [`ErrorKind::InvalidArgument`] when the tile's column or row isn't less
///   than 2 to the power of its zoom level, or when the tile can't fill the
///   map at a zoom from 0 to 25.5, as for tile 0/0/0 on a 256-pixel map.
#[ffi::export]
#[ffi(c_result = "camera")]
pub fn for_tile(tile: CanonicalTileId, logical_size: LogicalSize) -> Result<CameraOptions, Error> {
    camera::camera_for_tile(tile, logical_size)
}
