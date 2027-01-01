//! Conversions in the published map view or an explicit view resolved against
//! the same map's registry.

use mln_engine::camera::{
    Camera, CameraProjection, LogicalExtent, MapView, NorthDirection, Pole, ViewConverter, ViewProjection, Viewport,
};
use mln_engine::geo::{EdgeInsets, Focus, NorthOrientation};
use mln_rpc::api::view as wire;
use mln_rpc::types::{WireLatLng, WireScreenPoint};
use mln_style::StyleRegistry;
use mln_style::geo::{LatLng, WrapMode};
use mln_style::geometry::Point;
use mln_style::size::Size;
use mln_style::types::{ProjectionDefinition, ProjectionName};

use crate::host::error::Error;
use crate::host::{geo, map};

fn converter_for(handle: u64, view: Option<wire::MapView>) -> Result<ViewConverter, Error> {
    let map = map::resolve(handle)?;
    let view = view.map(|v| resolve_view(&v, map.map.registry().style())).transpose()?;
    Ok(map.map.view_converter(view.as_ref())?)
}

pub(crate) fn orientation(value: wire::ViewNorth) -> NorthOrientation {
    match value {
        wire::ViewNorth::Up => NorthOrientation::Upwards,
        wire::ViewNorth::Right => NorthOrientation::Rightwards,
        wire::ViewNorth::Down => NorthOrientation::Downwards,
        wire::ViewNorth::Left => NorthOrientation::Leftwards,
    }
}

pub(crate) fn projection(value: wire::CameraProjection) -> Result<CameraProjection, Error> {
    match value {
        wire::CameraProjection::Perspective => Ok(CameraProjection::Perspective),
        wire::CameraProjection::Oblique(offset) => {
            if !offset.x.is_finite() || !offset.y.is_finite() {
                return Err(Error::invalid_argument("camera projection height_offset must be finite"));
            }
            Ok(CameraProjection::oblique(offset.x, offset.y))
        }
    }
}

pub(crate) fn insets(value: wire::EdgeInsets, name: &str) -> Result<EdgeInsets, Error> {
    let wire::EdgeInsets { top, left, bottom, right } = value;
    if ![top, left, bottom, right].iter().all(|value| value.is_finite() && *value >= 0.0) {
        return Err(Error::invalid_argument(format!("{name} values must be finite and greater than or equal to 0")));
    }
    Ok(EdgeInsets { top, left, bottom, right })
}

fn resolve_view(view: &wire::MapView, registry: &StyleRegistry) -> Result<MapView, Error> {
    let camera = view.camera;
    let viewport = view.viewport;
    let name = |name: &str| if name.is_empty() { ProjectionName::MERCATOR } else { ProjectionName::from(name) };
    let definition = ProjectionDefinition::between(
        name(&view.projection.from),
        name(&view.projection.to),
        view.projection.transition,
    );
    let projection = ViewProjection::from_definition(&definition, camera.zoom, registry)?;
    let focus = Focus::new(camera.focus.x, camera.focus.y);
    if !focus.is_valid() {
        return Err(Error::invalid_argument("view camera focus must be within 0 and 1"));
    }
    Ok(MapView {
        camera: Camera {
            center: geo::wire_lat_lng(camera.center)?,
            center_altitude: camera.center_altitude,
            focus,
            zoom: camera.zoom,
            bearing: camera.bearing,
            pitch: camera.pitch,
            roll: camera.roll,
            fov: camera.field_of_view,
        },
        extent: LogicalExtent::new(Size::new(view.extent.width, view.extent.height), view.extent.scale_factor),
        viewport: Viewport {
            padding: insets(viewport.padding, "view padding")?,
            north_orientation: orientation(viewport.north_orientation),
            frustum_offset: insets(viewport.frustum_offset, "view frustum offset")?,
            center_clamped_to_ground: viewport.center_clamped_to_ground,
            camera_projection: self::projection(viewport.camera_projection)?,
        },
        projection,
    })
}

pub(crate) fn coordinate(value: LatLng) -> WireLatLng {
    WireLatLng { latitude: value.latitude(), longitude: value.longitude() }
}

fn wire_insets(value: EdgeInsets) -> wire::EdgeInsets {
    wire::EdgeInsets { top: value.top, left: value.left, bottom: value.bottom, right: value.right }
}

pub(crate) fn wire_camera(camera: Camera) -> wire::Camera {
    wire::Camera {
        center: coordinate(camera.center),
        center_altitude: camera.center_altitude,
        focus: wire::Focus { x: camera.focus.x, y: camera.focus.y },
        zoom: camera.zoom,
        bearing: camera.bearing,
        pitch: camera.pitch,
        roll: camera.roll,
        field_of_view: camera.fov,
    }
}

pub(crate) fn wire_view(view: &MapView) -> wire::MapView {
    let viewport = &view.viewport;
    let definition = view.projection.definition();
    wire::MapView {
        camera: wire_camera(view.camera),
        extent: mln_rpc::api::LogicalExtent {
            width: view.extent.size.width,
            height: view.extent.size.height,
            scale_factor: view.extent.scale_factor,
        },
        viewport: wire::Viewport {
            padding: wire_insets(viewport.padding),
            north_orientation: match viewport.north_orientation {
                NorthOrientation::Upwards => wire::ViewNorth::Up,
                NorthOrientation::Rightwards => wire::ViewNorth::Right,
                NorthOrientation::Downwards => wire::ViewNorth::Down,
                NorthOrientation::Leftwards => wire::ViewNorth::Left,
            },
            frustum_offset: wire_insets(viewport.frustum_offset),
            center_clamped_to_ground: viewport.center_clamped_to_ground,
            camera_projection: match viewport.camera_projection {
                CameraProjection::Perspective => wire::CameraProjection::Perspective,
                CameraProjection::Oblique { height_offset } => {
                    wire::CameraProjection::Oblique(WireScreenPoint { x: height_offset.x, y: height_offset.y })
                }
            },
        },
        projection: wire::ProjectionDefinition {
            from: definition.from.as_str().to_owned(),
            to: definition.to.as_str().to_owned(),
            transition: definition.transition,
        },
    }
}

pub(crate) fn map_view(handle: u64) -> Result<wire::MapView, Error> {
    Ok(wire_view(&map::resolve(handle)?.map.snapshot()?.view))
}

pub(crate) fn pixels_for_lat_lngs(
    handle: u64,
    input: wire::ProjectCoordinates,
) -> Result<Vec<wire::ProjectedPoint>, Error> {
    let converter = converter_for(handle, input.view)?;
    input
        .coordinates
        .into_iter()
        .map(|value| {
            let projected = converter.pixel_for_lat_lng(&geo::wire_lat_lng(value)?);
            Ok(wire::ProjectedPoint {
                point: WireScreenPoint { x: projected.point.x, y: projected.point.y },
                camera_distance: projected.camera_distance,
                occluded: projected.occluded,
            })
        })
        .collect()
}

fn wrap_mode(wrapped: bool) -> WrapMode {
    if wrapped { WrapMode::Wrapped } else { WrapMode::Unwrapped }
}

pub(crate) fn lat_lngs_for_pixels(handle: u64, input: wire::UnprojectPixels) -> Result<Vec<WireLatLng>, Error> {
    let converter = converter_for(handle, input.view)?;
    let mode = wrap_mode(input.wrapped);
    input
        .points
        .into_iter()
        .map(|p| Ok(coordinate(converter.lat_lng_for_pixel(&geo::wire_screen_point(p)?, mode)?)))
        .collect()
}

pub(crate) fn world_points_for_lat_lngs(
    handle: u64,
    input: wire::ProjectCoordinates,
) -> Result<Vec<wire::WorldPoint>, Error> {
    let converter = converter_for(handle, input.view)?;
    let coordinates = input.coordinates.into_iter().map(geo::wire_lat_lng).collect::<Result<Vec<_>, _>>()?;
    Ok(converter
        .world_points_for_lat_lngs(&coordinates)
        .into_iter()
        .map(|p| wire::WorldPoint { x: p.x, y: p.y })
        .collect())
}

pub(crate) fn lat_lngs_for_world_points(handle: u64, input: wire::UnprojectWorld) -> Result<Vec<WireLatLng>, Error> {
    let converter = converter_for(handle, input.view)?;
    let points = input.points.into_iter().map(|p| Point::new(p.x, p.y)).collect::<Vec<_>>();
    Ok(converter.lat_lngs_for_world_points(&points, wrap_mode(input.wrapped))?.into_iter().map(coordinate).collect())
}

pub(crate) fn true_north(value: NorthDirection) -> wire::TrueNorth {
    match value {
        NorthDirection::Unavailable => wire::TrueNorth::Unavailable,
        NorthDirection::Angle(angle) => wire::TrueNorth::Angle(angle),
        NorthDirection::AtPole(Pole::North) => wire::TrueNorth::NorthPole,
        NorthDirection::AtPole(Pole::South) => wire::TrueNorth::SouthPole,
    }
}

pub(crate) fn location_info(handle: u64, input: wire::LocationQuery) -> Result<wire::LocationInfo, Error> {
    let converter = converter_for(handle, input.view)?;
    let coord = input.coordinate.map(geo::wire_lat_lng).transpose()?.unwrap_or_else(|| converter.camera().center);
    Ok(wire::LocationInfo {
        is_geographic: converter.is_geographic(),
        occluded: input.occluded.then(|| converter.is_location_occluded(&coord)),
        elevation_meters: input.terrain_elevation.then(|| converter.elevation(&coord)).flatten(),
        meters_per_pixel: input.meters_per_pixel.then(|| converter.meters_per_pixel_at(&coord)),
        north_direction: input.north_direction.then(|| true_north(converter.north_direction_at(&coord))),
    })
}

pub(crate) fn bearing_for_heading(handle: u64, input: wire::HeadingQuery) -> Result<Option<f64>, Error> {
    if !input.heading_degrees.is_finite() {
        return Err(Error::invalid_argument("heading_degrees must be finite"));
    }
    let converter = converter_for(handle, input.view)?;
    let coord = input.coordinate.map(geo::wire_lat_lng).transpose()?.unwrap_or_else(|| converter.camera().center);
    Ok(converter.bearing_for_heading_at(&coord, input.heading_degrees))
}

#[cfg(test)]
mod tests {
    use approx::assert_relative_eq;

    use super::*;
    use crate::host::map::tests::{create_map, load_style, options, release_map};
    use crate::host::runtime::tests::{create, release};

    fn project(map: u64, view: Option<&wire::MapView>, latitude: f64, longitude: f64) -> wire::ProjectedPoint {
        pixels_for_lat_lngs(
            map,
            wire::ProjectCoordinates { view: view.cloned(), coordinates: vec![WireLatLng { latitude, longitude }] },
        )
        .unwrap()[0]
    }
    fn pixel(map: u64, view: Option<&wire::MapView>, latitude: f64, longitude: f64) -> WireScreenPoint {
        project(map, view, latitude, longitude).point
    }

    /// A saved view keeps its own projection even after the map switches to
    /// another projection: a globe view stays on the globe after the map
    /// switches to `identity`, and an `identity` view stays flat in `identity`
    /// after the map switches back to `globe`.
    #[test]
    fn saved_views_keep_their_own_projection_after_style_switches() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let set_style = |projection: &str| {
            let style = format!(
                r#"{{"version":8,"projection":{{"type":"{projection}"}},"center":[10,20],"zoom":2,"sources":{{}},"layers":[]}}"#
            );
            load_style(map, &style);
        };
        let degree_of_latitude = |view| pixel(map, view, 21.0, 10.0).y - pixel(map, view, 20.0, 10.0).y;

        set_style("globe");
        let globe_snapshot = map_view(map).unwrap();
        assert_eq!(globe_snapshot.projection.to, "vertical-perspective");
        let globe_deg = degree_of_latitude(Some(&globe_snapshot)).abs();
        assert!(globe_deg < 7.0);

        set_style("identity");
        let identity_snapshot = map_view(map).unwrap();
        assert_eq!(identity_snapshot.projection.from, "identity");
        assert_eq!(identity_snapshot.projection.to, "identity");

        // Passing the saved globe view still converts on the globe even though
        // the map is now in `identity`.
        assert_relative_eq!(degree_of_latitude(Some(&globe_snapshot)).abs(), globe_deg, max_relative = 1e-9);

        // Switching back to globe and passing the saved `identity` view still
        // converts flat in `identity`.
        set_style("globe");
        assert_relative_eq!(degree_of_latitude(Some(&identity_snapshot)).abs(), 2048.0 / 180.0, max_relative = 1e-6);

        release_map(map);
        release(runtime);
    }

    /// A projected point says whether its coordinate draws: on a pitched map,
    /// by its distance in front of the camera, and on a globe, by whether the
    /// globe hides it.
    #[test]
    fn a_projected_point_tells_a_coordinate_that_draws_from_one_that_does_not() {
        let runtime = create();
        let styled_map = |projection: &str, zoom: f64, pitch: f64| {
            let map = create_map(runtime, &options(1.0));
            let style = format!(
                r#"{{"version":8,"projection":{{"type":"{projection}"}},"center":[-77,38],"zoom":{zoom},"pitch":{pitch},"sources":{{}},"layers":[]}}"#
            );
            load_style(map, &style);
            map
        };

        let pitched = styled_map("mercator", 18.0, 60.0);
        let center = project(pitched, None, 38.0, -77.0);
        assert_relative_eq!(center.camera_distance, 1.0, max_relative = 1e-9);
        assert!(!center.occluded);
        let behind = project(pitched, None, 37.9, -77.0);
        assert!(behind.camera_distance < 0.0);
        assert!(!behind.occluded);
        release_map(pitched);

        let globe = styled_map("globe", 2.0, 0.0);
        let near_side = project(globe, None, 38.0, -77.0);
        assert_relative_eq!(near_side.camera_distance, 1.0, max_relative = 1e-9);
        assert!(!near_side.occluded);
        let far_side = project(globe, None, -38.0, 103.0);
        assert!(far_side.camera_distance > 1.0);
        assert!(far_side.occluded);
        release_map(globe);

        release(runtime);
    }

    /// Null-view conversions follow the map's camera, work at the globe's
    /// minimum zoom, and keep the camera's world copy on a globe, while a
    /// saved view keeps the view it was captured for.
    #[test]
    fn the_maps_conversions_follow_its_camera() {
        use mln_engine::camera::{CameraOptions, CameraUpdate};

        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let before_snapshot = map_view(map).unwrap();
        let xy = |point: WireScreenPoint| (point.x, point.y);
        let before = xy(pixel(map, None, 10.0, 20.0));
        assert_eq!(before, xy(pixel(map, Some(&before_snapshot), 10.0, 20.0)));

        let move_to = |latitude, longitude, zoom| {
            let (tx, rx) = std::sync::mpsc::channel();
            let reply = crate::Reply::callback(move |result| {
                let _ = tx.send(result);
            });
            let camera =
                CameraOptions { center: Some(LatLng::new(latitude, longitude).unwrap()), zoom, ..Default::default() };
            map::resolve(map).unwrap().map.update_camera(CameraUpdate { camera, ..Default::default() }, reply).unwrap();
            rx.recv().unwrap().unwrap();
        };
        move_to(10.0, 20.0, None);

        assert_ne!(before, xy(pixel(map, None, 10.0, 20.0)));
        assert_eq!(before, xy(pixel(map, Some(&before_snapshot), 10.0, 20.0)));
        // Repeating the same explicit view hits the map's cached converter and
        // returns the same point.
        assert_eq!(before, xy(pixel(map, Some(&before_snapshot), 10.0, 20.0)));

        // On a globe at minimum zoom near 60°N (where `scale_zoom` snaps the
        // latitude-dependent floor down to -1) and in copy +1 (190°), both live
        // conversions and the saved snapshot view succeed, before and after the
        // camera moves away.
        let globe_style = r#"{"version":8,"projection":{"type":"globe"},"sources":{},"layers":[]}"#;
        load_style(map, globe_style);
        move_to(59.999_999_99, 190.0, Some(-2.0));

        let globe_snapshot = map_view(map).unwrap();
        let globe_center = pixel(map, None, 59.999_999_99, 190.0);
        let saved_before_move = pixel(map, Some(&globe_snapshot), 59.999_999_99, 190.0);
        assert_eq!(xy(globe_center), xy(saved_before_move));
        let globe_back =
            lat_lngs_for_pixels(map, wire::UnprojectPixels { points: vec![globe_center], ..Default::default() })
                .unwrap()[0];
        assert_relative_eq!(globe_back.longitude, 190.0, epsilon = 1e-5);

        // Move away so `globe_snapshot` no longer matches the current
        // snapshot and must go through `MapView::to_state` validation.
        move_to(0.0, 0.0, Some(2.0));
        let saved_after_move = pixel(map, Some(&globe_snapshot), 59.999_999_99, 190.0);
        assert_relative_eq!(saved_after_move.x, saved_before_move.x, epsilon = 1e-6);
        assert_relative_eq!(saved_after_move.y, saved_before_move.y, epsilon = 1e-6);

        release_map(map);
        release(runtime);
    }

    #[test]
    fn location_queries_distinguish_missing_terrain_poles_and_planar_views() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let saved = map_view(map).unwrap();
        let request = wire::LocationQuery {
            occluded: true,
            terrain_elevation: true,
            meters_per_pixel: true,
            north_direction: true,
            ..Default::default()
        };
        let info = location_info(map, request.clone()).unwrap();
        assert!(info.is_geographic);
        assert_eq!(info.occluded, Some(false));
        assert_eq!(info.elevation_meters, None);
        assert!(info.meters_per_pixel.unwrap() > 0.0);
        let pole = WireLatLng { latitude: 90.0, longitude: 0.0 };
        let at_pole = location_info(map, wire::LocationQuery { coordinate: Some(pole), ..request.clone() }).unwrap();
        assert_eq!(at_pole.north_direction, Some(wire::TrueNorth::NorthPole));
        load_style(map, r#"{"version":8,"projection":{"type":"identity"},"sources":{},"layers":[]}"#);
        let planar = location_info(map, request).unwrap();
        assert!(!planar.is_geographic);
        assert_eq!(planar.north_direction, Some(wire::TrueNorth::Unavailable));
        let heading = |coordinate, heading_degrees| {
            bearing_for_heading(map, wire::HeadingQuery { coordinate, heading_degrees, view: Some(saved.clone()) })
        };
        assert_eq!(heading(Some(pole), 0.0).unwrap(), None);
        assert_relative_eq!(heading(None, 90.0).unwrap().unwrap(), 90.0, epsilon = 1e-6);
        assert!(heading(None, f64::NAN).is_err());
        release_map(map);
        release(runtime);
    }

    #[test]
    fn world_points_keep_the_world_copy_and_use_the_registered_projection() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let project =
            |coordinates| world_points_for_lat_lngs(map, wire::ProjectCoordinates { coordinates, view: None }).unwrap();
        let inverse =
            |points, wrapped| lat_lngs_for_world_points(map, wire::UnprojectWorld { points, wrapped, view: None });
        let world = project(vec![WireLatLng::default(), WireLatLng { latitude: 0.0, longitude: 360.0 }]);
        assert_relative_eq!(world[0].x, 0.5, epsilon = 1e-12);
        assert_relative_eq!(world[1].x, 1.5, epsilon = 1e-12);
        assert_relative_eq!(inverse(world.clone(), true).unwrap()[1].longitude, 0.0, epsilon = 1e-12);
        assert_relative_eq!(inverse(world, false).unwrap()[1].longitude, 360.0, epsilon = 1e-12);
        assert!(inverse(vec![wire::WorldPoint { x: f64::NAN, y: 0.5 }], true).is_err());
        load_style(map, r#"{"version":8,"projection":{"type":"identity"},"sources":{},"layers":[]}"#);
        let world = project(vec![WireLatLng { latitude: 45.0, longitude: 45.0 }]);
        assert_relative_eq!(world[0].x, 0.75, epsilon = 1e-12);
        assert_relative_eq!(world[0].y, 0.25, epsilon = 1e-12);
        let back = inverse(world, true).unwrap()[0];
        assert_relative_eq!(back.latitude, 45.0, epsilon = 1e-12);
        assert_relative_eq!(back.longitude, 45.0, epsilon = 1e-12);
        release_map(map);
        release(runtime);
    }
}
