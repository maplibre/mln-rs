//! The map handle's style commands: what the runtime reports of the style's
//! sources, layers and images, the checks it makes of GeoJSON sources and
//! their data, and the render updates its commands name.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use mln_engine::camera::ViewProjection;
use mln_engine::storage::response::Reason;
use mln_engine::storage::{ResourceError, Response};
use mln_runtime::{ErrorKind, ImageSourceContent, Map, ResourceRequest, SourceOptions};
use mln_style::bitmap::PremultipliedImage;
use mln_style::geo::LatLng;
use mln_style::size::Size;
use serde_json::{Value, json};

use crate::support::{EMPTY_STYLE, TestRuntime, map, runtime, wait, wait_err};

const EMPTY_GEOJSON_SOURCE: &str = r#"{"type":"geojson","data":{"type":"FeatureCollection","features":[]}}"#;

fn point_collection(name: &str) -> String {
    format!(
        r#"{{"type":"FeatureCollection","features":[{{"type":"Feature","geometry":{{"type":"Point","coordinates":[0,0]}},"properties":{{"name":"{name}"}}}}]}}"#
    )
}

/// A runtime whose provider fails every request, so that URL sources never
/// reach the network, and one of its maps with an empty style.
fn styled_map() -> (TestRuntime, Map) {
    let runtime = runtime();
    wait(runtime.set_resource_provider(|request: ResourceRequest| {
        let error = ResourceError::new(Reason::NotFound, "the style tests serve nothing");
        drop(request.respond(Response { error: Some(Box::new(error)), ..Response::default() }));
    }));
    let map = map(&runtime);
    wait(map.set_style_json(EMPTY_STYLE));
    (runtime, map)
}

/// A source of the style as the style JSON that the runtime reports.
fn source_json(map: &Map, id: &str) -> Option<Value> {
    wait(map.style_source_json(id)).map(|json| serde_json::from_str(&json).unwrap())
}

/// The runtime reports each source as its style JSON with the attribution
/// its type reports, alone and in the list of every source in style order.
#[test]
fn the_style_reports_each_source_as_its_json() {
    let (_runtime, map) = styled_map();
    wait(map.add_style_source_json("remote", r#"{"type":"raster","url":"fixture://tiles.json"}"#));
    let inline = r#"{"type":"raster-dem","attribution":"Fixture tiles","tiles":["fixture://a/{z}/{x}/{y}.png"]}"#;
    wait(map.add_style_source_json("inline", inline));
    wait(map.add_style_source_json("geojson", r#"{"type":"geojson","data":"fixture://first.geojson"}"#));
    wait(map.set_geojson_source_url("geojson", "fixture://second.geojson"));

    assert_eq!(source_json(&map, "remote").unwrap()["url"], "fixture://tiles.json");
    assert_eq!(source_json(&map, "inline").unwrap()["attribution"], "Fixture tiles");
    assert_eq!(source_json(&map, "geojson").unwrap()["data"], "fixture://second.geojson");
    assert_eq!(source_json(&map, "missing"), None);

    let listed: Value = serde_json::from_str(&wait(map.style_sources_json())).unwrap();
    let ids: Vec<_> = listed.as_object().unwrap().keys().cloned().collect();
    assert_eq!(ids, ["remote", "inline", "geojson"]);
    for id in ids {
        assert_eq!(Some(&listed[&id]), source_json(&map, &id).as_ref(), "{id}");
    }
}

#[test]
fn source_options_change_together_or_not_at_all() {
    let (_runtime, map) = styled_map();
    wait(map.add_style_source_json("points", EMPTY_GEOJSON_SOURCE));
    wait(map.add_style_source_json("raster", r#"{"type":"raster","tiles":["fixture://{z}/{x}/{y}.png"]}"#));
    let both = SourceOptions { volatile: Some(true), synchronous_tiling: Some(true) };

    wait(map.set_style_source_options("points", both));
    let points = source_json(&map, "points").unwrap();
    assert_eq!((&points["volatile"], &points["synchronousUpdate"]), (&json!(true), &json!(true)));

    let refused = wait_err(map.set_style_source_options("raster", both));
    assert_eq!(
        (refused.kind, refused.message.as_str()),
        (ErrorKind::InvalidArgument, "source \"raster\" is not a GeoJSON source")
    );
    assert_eq!(source_json(&map, "raster").unwrap().get("volatile"), None);
    wait(map.set_style_source_options("raster", SourceOptions { volatile: Some(true), ..SourceOptions::default() }));
    assert_eq!(source_json(&map, "raster").unwrap()["volatile"], true);
    let missing = wait_err(map.set_style_source_options("missing", both));
    assert_eq!(missing.kind, ErrorKind::NotFound);
}

/// GeoJSON data goes to an existing GeoJSON source, and a clustered one
/// checks that it can cluster it ([`mln_builtins::check_clusterable`]).
#[test]
fn geojson_data_checks_its_source_and_its_options() {
    let (_runtime, map) = styled_map();
    wait(map.add_style_source_json("plain", EMPTY_GEOJSON_SOURCE));
    let clustered = r#"{"type":"geojson","data":{"type":"FeatureCollection","features":[]},"cluster":true}"#;
    wait(map.add_style_source_json("clustered", clustered));
    let line = r#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"LineString","coordinates":[[0,0],[1,1]]},"properties":{}}]}"#;

    wait(map.set_geojson_source_data("plain", line));
    assert_eq!(wait_err(map.set_geojson_source_data("clustered", line)).kind, ErrorKind::InvalidArgument);
    let garbage = wait_err(map.set_geojson_source_data("plain", "garbage"));
    assert_eq!(garbage.kind, ErrorKind::InvalidArgument);
    let missing = wait_err(map.set_geojson_source_data("missing", point_collection("lost")));
    assert_eq!((missing.kind, missing.message.as_str()), (ErrorKind::NotFound, "source \"missing\" does not exist"));
    wait(map.add_style_source_json("raster", r#"{"type":"raster","tiles":["fixture://{z}/{x}/{y}.png"]}"#));
    let raster = wait_err(map.set_geojson_source_data("raster", point_collection("lost")));
    assert_eq!(raster.message, "source \"raster\" is not a GeoJSON source");
}

#[test]
fn only_the_newest_waiting_geojson_data_follows_the_data_being_built() {
    let (_runtime, map) = styled_map();
    wait(map.add_style_source_json("points", EMPTY_GEOJSON_SOURCE));
    let first = map.set_geojson_source_data("points", point_collection("first")).unwrap();
    let middle = map.set_geojson_source_data("points", point_collection("middle")).unwrap();
    let last = map.set_geojson_source_data("points", point_collection("last")).unwrap();
    assert!(first.wait().is_ok());
    let middle = middle.wait();
    assert!(middle.as_ref().map_or_else(|error| error.kind == ErrorKind::Cancelled, |_| true), "{middle:?}");
    assert!(last.wait().is_ok());

    // A URL replaces what still waits, and the removal of the source what is
    // being built.
    let building = map.set_geojson_source_data("points", point_collection("building")).unwrap();
    let waiting = map.set_geojson_source_data("points", point_collection("waiting")).unwrap();
    wait(map.set_geojson_source_url("points", "fixture://points.geojson"));
    let removed = map.remove_style_source("points").unwrap();
    for result in [building.wait(), waiting.wait()] {
        assert!(result.as_ref().map_or_else(|error| error.kind == ErrorKind::Cancelled, |_| true), "{result:?}");
    }
    removed.wait().unwrap();
}

#[test]
fn synchronous_tiling_installs_data_before_the_next_command() {
    let (_runtime, map) = styled_map();
    wait(map.add_style_source_json("points", EMPTY_GEOJSON_SOURCE));
    wait(map.set_style_source_options(
        "points",
        SourceOptions { synchronous_tiling: Some(true), ..SourceOptions::default() },
    ));
    let installed = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&installed);
    map.set_geojson_source_data("points", point_collection("now")).unwrap().on_complete(move |result| {
        result.unwrap();
        seen.fetch_add(1, Ordering::SeqCst);
    });
    // A query after the data sees it completed, since nothing waited.
    wait(map.style_sources_json());
    assert_eq!(installed.load(Ordering::SeqCst), 1);
}

fn image(width: u32, height: u32) -> PremultipliedImage {
    PremultipliedImage::new(Size::new(width, height))
}

fn corners(offset: f64) -> [LatLng; 4] {
    let corner = |latitude, longitude| LatLng::new(latitude, longitude + offset).unwrap();
    [corner(1.0, 2.0), corner(1.0, 3.0), corner(0.0, 3.0), corner(0.0, 2.0)]
}

#[test]
fn image_sources_take_corners_images_and_urls() {
    let (_runtime, map) = styled_map();
    let coordinates =
        |offset: f64| json!([[2.0 + offset, 1.0], [3.0 + offset, 1.0], [3.0 + offset, 0.0], [2.0 + offset, 0.0]]);
    let source = json!({"type": "image", "coordinates": coordinates(0.0)});
    wait(map.add_style_source_json("image", source.to_string()));
    assert_eq!(source_json(&map, "image").unwrap(), source);

    let url = || Some(ImageSourceContent::Url("fixture://image.png".to_owned()));
    wait(map.update_image_source("image", Some(corners(4.0)), url()));
    let moved = json!({"type": "image", "url": "fixture://image.png", "coordinates": coordinates(4.0)});
    assert_eq!(source_json(&map, "image").unwrap(), moved);
    // An image replaces the URL, and the corners stay.
    wait(map.update_image_source("image", None, Some(ImageSourceContent::Image(image(1, 1)))));
    assert_eq!(source_json(&map, "image").unwrap(), json!({"type": "image", "coordinates": coordinates(4.0)}));

    wait(map.add_style_source_json("geojson", EMPTY_GEOJSON_SOURCE));
    let wrong = wait_err(map.update_image_source("geojson", Some(corners(0.0)), url()));
    assert_eq!(
        (wrong.kind, wrong.message.as_str()),
        (ErrorKind::InvalidArgument, "source \"geojson\" is not an image source")
    );
    assert_eq!(wait_err(map.update_image_source("missing", None, None)).kind, ErrorKind::NotFound);
}

#[test]
fn layers_move_below_their_before_layer() {
    let (_runtime, map) = styled_map();
    wait(map.add_style_source_json("points", EMPTY_GEOJSON_SOURCE));
    wait(map.add_style_layer_json(r#"{"id":"paper","type":"background"}"#, None));
    wait(map.add_style_layer_json(r#"{"id":"dots","type":"circle","source":"points"}"#, None));
    wait(map.move_style_layer("dots", Some("paper".to_owned())));
    wait(map.move_style_layer("paper", Some("paper".to_owned())));
    let ids: Vec<_> = wait(map.style_layers()).into_iter().map(|layer| layer.id).collect();
    assert_eq!(ids, ["dots", "paper"]);
    let [dots, paper] = <[_; 2]>::try_from(wait(map.style_layers())).unwrap();
    assert_eq!((dots.layer_type, dots.source_id.as_deref(), dots.visible), ("circle", Some("points"), true));
    assert_eq!((dots.source_layer, dots.min_zoom, dots.max_zoom), (None, None, None));
    assert_eq!(paper.source_id, None);
    let missing = wait_err(map.move_style_layer("dots", Some("absent".to_owned())));
    assert_eq!(missing.message, "before_layer_id \"absent\" does not exist");
}

#[test]
fn style_images_keep_what_they_were_set_with() {
    let (_runtime, map) = styled_map();
    let mut marker = mln_style::image::StyleImage::new(
        "marker".to_owned(),
        image(2, 1),
        2.0,
        true,
        vec![(0.0, 1.0)],
        Vec::new(),
        None,
        None,
        None,
    )
    .unwrap();
    marker.keep_unused = true;
    wait(map.set_style_image(marker));
    let read = wait(map.style_image("marker")).unwrap();
    assert_eq!((read.pixel_ratio, read.sdf, read.keep_unused), (2.0, true, true));
    assert_eq!(read.stretch_x, [(0.0, 1.0)]);
    wait(map.remove_style_image("marker"));
    assert!(wait(map.style_image("marker")).is_none());
    let missing = wait_err(map.remove_style_image("marker"));
    assert_eq!(
        (missing.kind, missing.message.as_str()),
        (ErrorKind::NotFound, "style image \"marker\" does not exist")
    );
}

#[test]
fn a_layer_move_publishes_one_render_update() {
    let (_runtime, map) = styled_map();
    wait(map.add_style_layer_json(r#"{"id":"a","type":"background"}"#, None));
    wait(map.add_style_layer_json(r#"{"id":"b","type":"background"}"#, None));
    let before = map.snapshot().unwrap().update_generation;
    let moved = wait(map.move_style_layer("a", None));
    assert_eq!((moved.render_update_generation, map.snapshot().unwrap().update_generation), (before + 1, before + 1));
}

#[test]
fn a_command_inside_a_group_names_the_update_that_its_end_shows() {
    let (_runtime, map) = styled_map();
    let before = map.snapshot().unwrap().update_generation;
    wait(map.begin_command_group());
    wait(map.begin_command_group());
    let added = wait(map.add_style_layer_json(r#"{"id":"a","type":"background"}"#, None));
    assert_eq!(added.render_update_generation, before + 1);
    assert_eq!(wait(map.end_command_group()).render_update_generation, before + 1);
    assert_eq!(map.snapshot().unwrap().update_generation, before);
    wait(map.add_style_layer_json(r#"{"id":"b","type":"background"}"#, None));
    assert_eq!(wait(map.end_command_group()).render_update_generation, before + 1);
    assert_eq!(map.snapshot().unwrap().update_generation, before + 1);
}

/// A root property command changes the style that the map's snapshot shows
/// once it completes.
#[test]
fn a_root_property_changes_the_view_that_the_snapshot_shows() {
    let (_runtime, map) = styled_map();
    let snapshot = map.snapshot().unwrap();
    assert!(!snapshot.globe_rendering);
    assert_eq!(snapshot.view.projection, ViewProjection::mercator());

    wait(map.set_style_root_property("projection", r#"{"type":"globe"}"#));
    let snapshot = map.snapshot().unwrap();
    assert!(snapshot.globe_rendering);
    assert_eq!(snapshot.view.projection, ViewProjection::vertical_perspective());
    assert_eq!(wait(map.style_root_property("projection")).as_deref(), Some(r#"{"type":"globe"}"#));

    wait(map.set_bounds(&mln_engine::camera::BoundOptions {
        globe_pan_mode: Some(mln_engine::camera::GlobePanMode::Trackball),
        ..Default::default()
    }));
    assert_eq!(map.snapshot().unwrap().bounds.globe_pan_mode, mln_engine::camera::GlobePanMode::Trackball);

    wait(map.set_style_root_property("projection", "null"));
    assert!(!map.snapshot().unwrap().globe_rendering);
    assert_eq!(ErrorKind::InvalidArgument, wait_err(map.set_style_root_property("layers", "[]")).kind);
}
