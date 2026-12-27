//! The style loader, through the map: style documents from JSON and URLs,
//! and sprites.

use std::sync::Arc;

use mln_style::expression::CubicBezierInterpolator;
use mln_style::{HostTransitionSettings, StyleLoadError};

use crate::exec::pool::Pool;
use crate::exec::queue::Queue;
use crate::map::{Map, MapEvent, MapOptions};
use crate::storage::response::{Reason, ResourceError};
use crate::storage::stub_file_source::{ResponseType, StubFileSource};
use crate::storage::{Kind, Resource, Response};

/// A path of this crate's test data.
fn testdata(relative: &str) -> String {
    std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("testdata")
        .join(relative)
        .to_string_lossy()
        .into_owned()
}

fn map_over(file_source: Arc<StubFileSource>, options: MapOptions) -> Map {
    super::test_map(file_source, options)
}

/// A map whose style requests `respond` answers.
fn map_with_style_response(
    responder: impl Fn(&Resource) -> Option<Response> + Send + Sync + 'static,
) -> (Map, Queue<()>) {
    let run_loop = Queue::<()>::new();
    let file_source = StubFileSource::on_queue(&run_loop, ResponseType::Asynchronous);
    file_source.set_response(Kind::Style, responder);
    (map_over(file_source, MapOptions::default()), run_loop)
}

fn style_response(json: &str) -> Response {
    Response::ok(Arc::new(json.as_bytes().to_vec()))
}

/// Processes queued replies, waits for the loader's background jobs, and
/// processes the replies they posted.
fn finish_style_jobs(map: &mut Map) {
    map.process_events();
    map.style_loader().wait_jobs();
    map.process_events();
}

/// A map on a local pool whose background jobs run only when the test runs
/// the pool, with a manual file source.
fn map_on_local_pool() -> (Map, Pool) {
    let pool = Pool::local();
    let file_source = Arc::new(StubFileSource::new(ResponseType::Manual));
    let map = Map::with_file_source(file_source, MapOptions::default(), crate::tests::registry(), &pool).expect("map");
    super::hold_clock(&map);
    (map, pool)
}

fn load_failures(events: &[MapEvent]) -> Vec<StyleLoadError> {
    events
        .iter()
        .filter_map(|event| match event {
            MapEvent::LoadingFailed(error) => Some(error.clone()),
            _ => None,
        })
        .collect()
}

const REMOTE: &str = r#"{"version": 8, "name": "Remote", "sources": {}, "layers": []}"#;

#[test]
fn a_url_loads_the_style_it_answers_with() {
    let (mut map, run_loop) = map_with_style_response(|resource| {
        assert_eq!(resource.url, "http://some-url");
        Some(style_response(REMOTE))
    });
    map.load_style_url("http://some-url");
    assert!(!map.style_document_loaded());
    assert_eq!(Some("http://some-url"), map.style_url());
    run_loop.run_once(&mut ());
    assert!(map.has_reports());
    finish_style_jobs(&mut map);
    assert!(map.style_document_loaded());
    assert_eq!("Remote", map.style().name());
    assert_eq!(Some("http://some-url"), map.style_url());
}

/// A style request that fails, or that is answered without a style, fails
/// the load with the reason.
#[test]
fn a_url_answered_without_a_style_fails_the_load() {
    let error: fn() -> Response = || Response::not_found("HTTP status code 404");
    let no_content: fn() -> Response = Response::no_content;
    let not_modified: fn() -> Response = Response::not_modified;
    let cases = [
        (error, "HTTP status code 404"),
        (no_content, "the style request returned no content"),
        (not_modified, "the style request returned not modified, but no earlier response delivered the style"),
    ];
    for (response, message) in cases {
        let (mut map, run_loop) = map_with_style_response(move |_| Some(response()));
        map.load_style_url("http://some-url");
        run_loop.run_once(&mut ());
        let events = map.drain_events();
        assert_eq!(vec![StyleLoadError::Load(format!("loading style failed: {message}"))], load_failures(&events));
        assert!(!map.style_document_loaded());
    }
}

#[test]
fn load_url_ignores_no_content_and_not_modified_after_a_style() {
    let (mut map, run_loop) = map_with_style_response(|_| Some(style_response(REMOTE)));
    map.load_style_url("http://some-url");
    run_loop.run_once(&mut ());
    finish_style_jobs(&mut map);
    map.drain_events();
    assert!(map.style_document_loaded());
    // A revalidation that confirms the style the first response brought.
    for response in [Response::no_content(), Response::not_modified()] {
        map.style_loader().push_style_response(response);
        let events = map.drain_events();
        assert!(load_failures(&events).is_empty(), "{events:?}");
    }
    assert!(map.style_document_loaded());
    assert_eq!("Remote", map.style().name());
}

fn connection_error() -> Response {
    Response::error(ResourceError::new(Reason::Connection, "offline"))
}

/// The file source answers the style's request again as it retries an error
/// and revalidates: a streak of errors fails the load once.
#[test]
fn a_streak_of_errors_fails_the_load_once() {
    let (mut map, run_loop) = map_with_style_response(|_| Some(connection_error()));
    map.load_style_url("http://some-url");
    run_loop.run_once(&mut ());
    let mut events = map.drain_events();
    for _ in 0..2 {
        map.style_loader().push_style_response(connection_error());
        events.extend(map.drain_events());
    }
    assert_eq!(1, load_failures(&events).len());
    // A success ends the streak.
    map.style_loader().push_style_response(style_response(REMOTE));
    finish_style_jobs(&mut map);
    map.drain_events();
    assert!(map.style_document_loaded());
}

/// Revalidations that fail keep the style, and don't fail its load.
#[test]
fn failed_revalidations_keep_the_style() {
    let (mut map, run_loop) = map_with_style_response(|_| Some(style_response(REMOTE)));
    map.load_style_url("http://some-url");
    run_loop.run_once(&mut ());
    finish_style_jobs(&mut map);
    map.drain_events();
    for _ in 0..3 {
        map.style_loader().push_style_response(connection_error());
        let events = map.drain_events();
        assert!(load_failures(&events).is_empty(), "{events:?}");
    }
    assert!(map.style_document_loaded());
    assert_eq!("Remote", map.style().name());
}

#[test]
fn json_that_is_no_style_fails_the_load() {
    let (mut map, _run_loop) = map_with_style_response(|_| None);
    map.load_style_json("[]");
    let events = map.drain_events();
    assert_eq!(
        vec![StyleLoadError::Parse("Failed to parse style: style must be an object".to_owned())],
        load_failures(&events)
    );
    assert!(!map.style_document_loaded());
}

/// A static map whose style requests `respond` answers.
fn static_map_with_style_response(
    responder: impl Fn(&Resource) -> Option<Response> + Send + Sync + 'static,
) -> (Map, Queue<()>) {
    let run_loop = Queue::<()>::new();
    let file_source = StubFileSource::on_queue(&run_loop, ResponseType::Asynchronous);
    file_source.set_response(Kind::Style, responder);
    (map_over(file_source, MapOptions { map_mode: crate::map::MapMode::Static, ..Default::default() }), run_loop)
}

/// A still image completes with a frame of a loaded style, so a map that
/// was given none refuses the request.
#[test]
fn a_still_image_does_not_start_without_a_style() {
    let (mut map, _run_loop) = static_map_with_style_response(|_| None);
    let error = map.request_still_image().expect_err("the image started");
    assert_eq!(mln_style::error::ErrorKind::InvalidState, error.kind);
}

/// A still image asked for after the style's document failed to load fails
/// with the document's error.
#[rstest::rstest]
#[case::a_request_that_fails(|| Response::not_found("HTTP status code 404"), "HTTP status code 404")]
#[case::an_answer_without_content(Response::no_content, "the style request returned no content")]
#[case::an_answer_that_is_no_style(|| style_response("[]"), "style must be an object")]
fn a_still_image_fails_with_the_error_of_the_url_load(#[case] response: fn() -> Response, #[case] message: &str) {
    let (mut map, run_loop) = static_map_with_style_response(move |_| Some(response()));
    map.load_style_url("http://some-url");
    run_loop.run_once(&mut ());
    finish_style_jobs(&mut map);
    let error = map.request_still_image().expect_err("the image started");
    assert_eq!(message, error.message);
}

#[test]
fn a_still_image_fails_with_the_error_of_json_that_is_no_style() {
    let (mut map, _run_loop) = static_map_with_style_response(|_| None);
    map.load_style_json("[]");
    let error = map.request_still_image().expect_err("the image started");
    assert_eq!("style must be an object", error.message);
}

/// JSON that is no style leaves the loaded style as it is, so a still image
/// of it starts as before.
#[test]
fn a_still_image_starts_after_json_that_is_no_style_leaves_the_loaded_style() {
    let (mut map, _run_loop) = static_map_with_style_response(|_| None);
    map.load_style_json(REMOTE);
    map.load_style_json("[]");
    assert!(map.style_document_loaded());
    map.request_still_image().expect("an image of the style that stays");
}

/// A still image waits for a style that is on its way, and starts again
/// once a load that failed brings its style after all.
#[test]
fn a_still_image_starts_while_a_style_loads_and_once_a_failed_load_recovers() {
    let (mut map, run_loop) = static_map_with_style_response(|_| Some(connection_error()));
    map.load_style_url("http://some-url");
    map.request_still_image().expect("an image of the style on its way");
    run_loop.run_once(&mut ());
    map.process_events();
    assert!(map.take_still_image().expect("the image ended").is_err());
    assert!(map.request_still_image().is_err());

    // The file source's retry brings the style.
    map.style_loader().push_style_response(style_response(REMOTE));
    finish_style_jobs(&mut map);
    map.request_still_image().expect("an image of the loaded style");
}

/// JSON loaded while a URL's style is on its way replaces it, and the URL's
/// answer changes nothing.
#[test]
fn json_loaded_during_a_url_load_wins_over_the_url() {
    let run_loop = Queue::<()>::new();
    let file_source = Arc::new(StubFileSource::new(ResponseType::Manual));
    file_source.set_response(Kind::Style, |_| Some(style_response(r#"{"version": 8, "name": "Streets"}"#)));
    let mut map = super::test_map(Arc::<StubFileSource>::clone(&file_source), MapOptions::default());

    map.load_style_url("http://some-url");
    map.load_style_json(r#"{"version": 8, "name": "Test Style", "sources": {}, "layers": []}"#);
    assert_eq!("Test Style", map.style().name());
    assert_eq!(None, map.style_url());
    assert!(map.style().json().contains("Test Style"));

    file_source.respond_to_all();
    run_loop.run_once(&mut ());
    map.process_events();
    assert_eq!("Test Style", map.style().name());
}

/// The style document counts as loaded once it parses, though its sources
/// still load, and no longer once another load starts.
#[test]
fn the_document_is_loaded_before_its_sources() {
    let mut map = map_over(Arc::new(StubFileSource::new(ResponseType::Manual)), MapOptions::default());
    assert!(!map.style_document_loaded());

    map.load_style_json(
        r#"{
        "version": 8,
        "sources": {
            "pending": {
                "type": "geojson",
                "data": { "type": "FeatureCollection", "features": [] }
            }
        },
        "layers": []
    }"#,
    );
    assert!(map.style_document_loaded());

    map.load_style_url("http://some-url");
    assert!(!map.style_document_loaded());
}

/// The host's transition settings are the map's, so styles that load from
/// JSON or a URL keep them.
#[test]
fn a_style_that_loads_keeps_the_host_transition_settings() {
    let (mut map, run_loop) = map_with_style_response(|_| Some(style_response(REMOTE)));
    let host = HostTransitionSettings {
        easing: CubicBezierInterpolator::try_new(0.0, 0.0, 0.25, 1.0),
        placement_transitions: false,
    };
    map.set_host_transition_settings(host);
    assert_eq!(map.snapshot().host_transition, host);

    map.load_style_json(r#"{"version": 8, "sources": {}, "layers": []}"#);
    assert_eq!(map.snapshot().host_transition, host);

    map.load_style_url("http://some-url");
    run_loop.run_once(&mut ());
    finish_style_jobs(&mut map);
    assert_eq!("Remote", map.style().name());
    assert_eq!(map.snapshot().host_transition, host);
}

// Sprites.

fn default_sprite_path() -> String {
    testdata("test/fixtures/resources/sprite")
}

fn sprite_style(sprite_path: &str) -> String {
    serde_json::json!({"version": 8, "sprite": sprite_path, "sources": {}, "layers": []}).to_string()
}

fn successful_response(
    extension: &'static str,
    sprite_path: String,
    pixel_ratio: f32,
) -> impl Fn(&Resource) -> Option<Response> {
    move |resource: &Resource| {
        assert_eq!(format!("{sprite_path}{}{extension}", if pixel_ratio == 2.0 { "@2x" } else { "" }), resource.url);
        Some(Response::ok(Arc::new(std::fs::read(&resource.url).unwrap())))
    }
}

fn failed_sprite_response() -> Response {
    Response::error(ResourceError::new(Reason::Other, "Failed by the test case"))
}

fn corrupt_sprite_response() -> Response {
    Response::ok(Arc::new(b"CORRUPT".to_vec()))
}

/// Loads a style whose sprite is at `sprite_path`, and runs the loop until
/// the sprite loads or fails. Returns the map and that event.
fn load_sprite(
    file_source: Arc<StubFileSource>,
    sprite_path: &str,
    pixel_ratio: f32,
    run_loop: &Queue<()>,
) -> (Map, MapEvent) {
    let options = MapOptions { scale_factor: f64::from(pixel_ratio), ..Default::default() };
    let mut map = map_over(file_source, options);
    let handle = run_loop.clone();
    map.set_reports_waker(Some(Arc::new(move || handle.stop())));
    map.load_style_json(&sprite_style(sprite_path));
    loop {
        for event in map.drain_events() {
            if matches!(event, MapEvent::SpriteLoaded(_) | MapEvent::SpriteError(..)) {
                return (map, event);
            }
        }
        run_loop.run(&mut ());
    }
}

/// A sprite loads its images, at the map's pixel ratio, and the style
/// loads with it.
#[test]
fn a_sprite_loads_its_images() {
    let versatiles = testdata("test/fixtures/resources/versatiles-sprite/sprite");
    for (sprite_path, pixel_ratio, images) in
        [(default_sprite_path(), 1.0, 418), (versatiles.clone(), 1.0, 112), (versatiles, 2.0, 112)]
    {
        let run_loop = Queue::<()>::new();
        let file_source = StubFileSource::on_queue(&run_loop, ResponseType::Asynchronous);
        file_source.set_response(Kind::SpriteImage, successful_response(".png", sprite_path.clone(), pixel_ratio));
        file_source.set_response(Kind::SpriteJSON, successful_response(".json", sprite_path.clone(), pixel_ratio));

        let (map, event) = load_sprite(file_source, &sprite_path, pixel_ratio, &run_loop);
        assert!(matches!(event, MapEvent::SpriteLoaded(Some(_))), "{event:?}");
        assert_eq!(images, map.style().images().len(), "{sprite_path} at {pixel_ratio}");
        assert!(map.style_loaded());
    }
}

/// The message of the sprite error that loading the default sprite with
/// these responses ends in.
fn sprite_error(
    image: impl Fn(&Resource) -> Option<Response> + Send + Sync + 'static,
    json: impl Fn(&Resource) -> Option<Response> + Send + Sync + 'static,
) -> String {
    let run_loop = Queue::<()>::new();
    let file_source = StubFileSource::on_queue(&run_loop, ResponseType::Asynchronous);
    file_source.set_response(Kind::SpriteImage, image);
    file_source.set_response(Kind::SpriteJSON, json);
    let (mut map, event) = load_sprite(file_source, &default_sprite_path(), 1.0, &run_loop);
    let MapEvent::SpriteError(Some(_), error) = event else { panic!("{event:?}") };
    // A failed sprite stops failing still images only with the next style
    // that loads: JSON that is none leaves the style, and its error.
    assert_eq!(Some(&error), map.last_style_error());
    map.load_style_json("[]");
    assert_eq!(Some(&error), map.last_style_error());
    error.to_string()
}

/// A sprite whose image or JSON fails to load or to parse fails with the
/// reason.
#[test]
fn a_sprite_that_fails_to_load_or_parse_reports_why() {
    let image = || successful_response(".png", default_sprite_path(), 1.0);
    let json = || successful_response(".json", default_sprite_path(), 1.0);
    let failed = |_: &Resource| Some(failed_sprite_response());
    let corrupt = |_: &Resource| Some(corrupt_sprite_response());
    assert_eq!("Failed by the test case", sprite_error(image(), failed));
    assert_eq!("Failed by the test case", sprite_error(failed, json()));
    // serde_json's message, after the parser's prefix.
    let error = sprite_error(image(), corrupt);
    assert!(error.starts_with("Failed to parse JSON: "), "{error}");
    // The image decoder's message depends on the platform.
    sprite_error(corrupt, json());
}

/// A sprite whose requests get no answer stays requested, and the style
/// doesn't load.
#[test]
fn a_sprite_without_answers_keeps_the_style_loading() {
    let run_loop = Queue::<()>::new();
    let file_source = StubFileSource::on_queue(&run_loop, ResponseType::Asynchronous);
    let stop = run_loop.clone();
    let end = move |_: &Resource| -> Option<Response> {
        stop.stop();
        None
    };
    file_source.set_response(Kind::SpriteImage, end.clone());
    file_source.set_response(Kind::SpriteJSON, end);

    let mut map = map_over(file_source, MapOptions::default());
    map.load_style_json(&sprite_style(&default_sprite_path()));
    run_loop.run(&mut ());
    let events = map.drain_events();
    assert!(events.iter().any(|event| matches!(event, MapEvent::SpriteRequested(Some(_)))), "{events:?}");
    assert!(!events.iter().any(|event| matches!(event, MapEvent::SpriteLoaded(_))), "Should never be called");
    assert!(!map.style_loaded());
}

#[test]
fn a_style_without_a_sprite_loads_an_empty_one() {
    let (mut map, _run_loop) = map_with_style_response(|_| None);
    map.load_style_json(REMOTE);
    let events = map.drain_events();
    assert!(events.iter().any(|event| matches!(event, MapEvent::SpriteLoaded(None))), "{events:?}");
    assert!(map.style_loaded());
}

// Edits of the loaded document.

const DOTS: &str = r#"{"id":"dots","type":"circle","source":"points"}"#;

#[test]
fn edits_fail_while_the_style_is_not_loaded() {
    let (mut map, _run_loop) = map_with_style_response(|_| None);
    assert!(!map.style_document_loaded());
    let not_loaded = |result: Result<(), mln_style::error::Error>| {
        let error = result.expect_err("the edit should fail");
        assert_eq!(
            (mln_style::error::ErrorKind::InvalidState, "style is not loaded"),
            (error.kind, error.message.as_str())
        );
    };
    not_loaded(map.edit_loaded_style(|style| style.add_layer_json(DOTS, None)));
    not_loaded(map.edit_loaded_style(|style| style.set_layer_property_json("dots", "circle-radius", "4")));
    not_loaded(map.edit_loaded_style(|style| style.set_root_property_json("light", r#"{"intensity":0.5}"#)));
    not_loaded(map.edit_loaded_style(|style| style.set_global_state_property_json("theme", "true")));
    assert!(map.style().sources().is_empty() && map.style().layers().len() == 0);
}

#[test]
fn edits_fail_during_a_url_load_and_the_old_version_stays_published() {
    let run_loop = Queue::<()>::new();
    let file_source = Arc::new(StubFileSource::new(ResponseType::Manual));
    file_source.set_response(Kind::Style, |_| Some(style_response(REMOTE)));
    let options = MapOptions { map_mode: crate::map::MapMode::Continuous, ..MapOptions::default() };
    let mut map = super::test_map(Arc::<StubFileSource>::clone(&file_source), options);
    let reader = map.update_reader();
    map.load_style_json(r#"{"version": 8, "name": "Local", "sources": {}, "layers": []}"#);
    let published = Arc::clone(&reader.latest().expect("an update").parameters.style);
    let local = Arc::clone(map.style());

    map.load_style_url("http://some-url");
    assert!(!map.style_document_loaded());
    let error = map.edit_loaded_style(|style| style.add_layer_json(r#"{"id":"paper","type":"background"}"#, None));
    assert_eq!(mln_style::error::ErrorKind::InvalidState, error.unwrap_err().kind);
    // The version from before the load stays, and stays published.
    assert!(Arc::ptr_eq(&local, map.style()));
    assert!(Arc::ptr_eq(&local, &published));
    assert!(Arc::ptr_eq(&published, &reader.latest().expect("an update").parameters.style));

    file_source.respond_to_all();
    run_loop.run_once(&mut ());
    finish_style_jobs(&mut map);
    assert!(map.style_document_loaded());
    assert_eq!("Remote", map.style().name());
    map.edit_loaded_style(|style| style.add_layer_json(r#"{"id":"paper","type":"background"}"#, None)).unwrap();
}

const FIRST: &str = r#"{"version": 8, "name": "First", "sources": {}, "layers": []}"#;
const SECOND: &str = r#"{"version": 8, "name": "Second", "sources": {}, "layers": []}"#;

/// An older response whose background parse finishes after a newer response
/// does not overwrite or preempt the newer response.
#[test]
fn a_late_parse_of_an_older_response_does_not_overwrite_a_newer_one() {
    // Response #1 finishes parsing after response #2 has already applied.
    let (mut map, pool) = map_on_local_pool();
    map.load_style_url("http://some-url");
    map.style_loader().push_style_response(style_response(FIRST));
    map.process_events();
    pool.run_all();
    let late_first = map.style_loader().take_replies();
    assert_eq!(late_first.len(), 1);

    map.style_loader().push_style_response(style_response(SECOND));
    map.process_events();
    pool.run_all();
    map.drain_events();
    assert!(map.style_document_loaded());
    assert_eq!("Second", map.style().name());

    for reply in late_first {
        map.style_loader().push_reply(reply);
    }
    let events = map.drain_events();
    assert!(events.is_empty(), "{events:?}");
    assert_eq!("Second", map.style().name());

    // Response #2 arrives while response #1 is still queued; response #1's
    // parse finishes first and is discarded rather than applying before #2.
    let (mut map, pool) = map_on_local_pool();
    map.load_style_url("http://some-url");
    map.style_loader().push_style_response(style_response(FIRST));
    map.process_events();
    map.style_loader().push_style_response(style_response(SECOND));
    map.drain_events();

    let _ = pool.run_until(|| true);
    let events = map.drain_events();
    assert!(events.is_empty(), "{events:?}");
    assert!(!map.style_document_loaded());

    pool.run_all();
    map.process_events();
    assert!(map.style_document_loaded());
    assert_eq!("Second", map.style().name());
}

/// Starting a JSON load or another URL load while a URL style is parsing
/// discards the in-flight parse.
#[test]
fn a_new_load_discards_an_in_flight_url_parse() {
    // A JSON load discards an in-flight URL parse.
    let (mut map, pool) = map_on_local_pool();
    map.load_style_url("http://first");
    map.style_loader().push_style_response(style_response(FIRST));
    map.process_events();
    assert!(!map.style_document_loaded());

    map.load_style_json(SECOND);
    map.drain_events();
    assert!(map.style_document_loaded());
    assert_eq!("Second", map.style().name());
    assert_eq!(None, map.style_url());

    pool.run_all();
    let events = map.drain_events();
    assert!(events.is_empty(), "{events:?}");
    assert_eq!("Second", map.style().name());
    assert_eq!(None, map.style_url());

    // A newer URL load discards the earlier URL's in-flight parse.
    let (mut map, pool) = map_on_local_pool();
    map.load_style_url("http://first");
    map.style_loader().push_style_response(style_response(FIRST));
    map.process_events();

    map.load_style_url("http://second");
    map.drain_events();

    pool.run_all();
    let events = map.drain_events();
    assert!(events.is_empty(), "{events:?}");
    assert!(!map.style_document_loaded());
    assert_ne!("First", map.style().name());

    map.style_loader().push_style_response(style_response(SECOND));
    map.process_events();
    pool.run_all();
    map.process_events();
    assert!(map.style_document_loaded());
    assert_eq!("Second", map.style().name());
    assert_eq!(Some("http://second"), map.style_url());
}

/// Editing an already-loaded style while a revalidation response is parsing
/// prevents the stale revalidation from replacing the edited style.
#[test]
fn editing_a_loaded_style_discards_an_in_flight_revalidation_parse() {
    let (mut map, pool) = map_on_local_pool();
    map.load_style_url("http://some-url");
    map.style_loader().push_style_response(style_response(FIRST));
    map.process_events();
    pool.run_all();
    map.drain_events();
    assert!(map.style_document_loaded());
    assert_eq!("First", map.style().name());

    // Revalidation arrives before the edit and queues its parse on the pool.
    map.style_loader().push_style_response(style_response(SECOND));
    map.drain_events();

    // The style is edited while the revalidation is still parsing.
    map.edit_loaded_style(|style| style.add_layer_json(r#"{"id":"paper","type":"background"}"#, None)).unwrap();
    map.drain_events();

    pool.run_all();
    let events = map.drain_events();
    assert!(events.is_empty(), "{events:?}");
    assert_eq!("First", map.style().name());
    assert!(map.style().layer("paper").is_some());
}

fn experimental_map(file_source: Arc<StubFileSource>, options: MapOptions) -> Map {
    let mut builder = crate::RegistryBuilder::new();
    builder.enable_experimental_style();
    let registry = builder.build();
    let pool = Pool::new(2);
    let map = Map::with_file_source(file_source, options, registry, &pool).expect("map");
    super::hold_clock(&map);
    map
}

#[test]
fn svg_sprite_loads_data_url_and_remote_assets() {
    let run_loop = Queue::<()>::new();
    let file_source = StubFileSource::on_queue(&run_loop, ResponseType::Asynchronous);
    let remote_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="#00aa55"/></svg>"##;
    file_source.set_response(Kind::Image, move |resource| {
        if resource.url == "https://example.com/remote.svg" {
            Some(Response::ok(Arc::new(remote_svg.to_vec())))
        } else {
            None
        }
    });

    let mut map = experimental_map(file_source, MapOptions::default());
    // base64 for `<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect x="2" y="2" width="16" height="16" fill="#ff3300"/></svg>`
    let style = r#"{
        "version": 8,
        "sprite": [
            {
                "id": "svg",
                "org.maplibre.mlnrs:type": "svg",
                "org.maplibre.mlnrs:assets": {
                    "base64": "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIyMCIgaGVpZ2h0PSIyMCI+PHJlY3QgeD0iMiIgeT0iMiIgd2lkdGg9IjE2IiBoZWlnaHQ9IjE2IiBmaWxsPSIjZmYzMzAwIi8+PC9zdmc+",
                    "data": "data:image/svg+xml;charset=utf-8,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20width%3D%2212%22%20height%3D%2212%22%3E%3Crect%20width%3D%2212%22%20height%3D%2212%22%20fill%3D%22%232266ee%22%2F%3E%3C%2Fsvg%3E",
                    "remote": "https://example.com/remote.svg",
                    "mono": {
                        "url": "data:image/svg+xml;utf8,<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\"><polygon points=\"10,2 18,18 2,18\" fill=\"%23000\"/></svg>",
                        "sdf": true
                    }
                }
            }
        ],
        "sources": {},
        "layers": []
    }"#;

    map.load_style_json(style);
    run_loop.run_once(&mut ());
    finish_style_jobs(&mut map);

    assert!(map.style_loader().sprites_loaded());
    let base64 = map.style().image("svg:base64").expect("base64 data url svg loaded");
    assert!(!base64.sdf);
    assert_eq!(base64.size(), mln_style::size::Size::new(20, 20));

    let data = map.style().image("svg:data").expect("percent-encoded data url svg loaded");
    assert_eq!(data.size(), mln_style::size::Size::new(12, 12));

    let remote = map.style().image("svg:remote").expect("remote svg loaded");
    assert_eq!(remote.size(), mln_style::size::Size::new(16, 16));

    let mono = map.style().image("svg:mono").expect("sdf svg loaded");
    assert!(mono.sdf);
    assert_eq!(mono.pixel_ratio, 2.0);
    assert_eq!(mono.size(), mln_style::size::Size::new(56, 56));
}

#[test]
fn svg_sprite_demand_scales_multicolor_but_not_sdf() {
    let file_source = Arc::new(StubFileSource::new(ResponseType::Synchronous));
    let mut map = experimental_map(file_source, MapOptions::default());
    let style = r#"{
        "version": 8,
        "sprite": [
            {
                "id": "icons",
                "org.maplibre.mlnrs:type": "svg",
                "org.maplibre.mlnrs:assets": {
                    "pin": "data:image/svg+xml;utf8,<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\"><circle cx=\"12\" cy=\"12\" r=\"10\" fill=\"%23e11d48\"/></svg>",
                    "arrow": {
                        "url": "data:image/svg+xml;utf8,<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\"><polygon points=\"12,2 22,22 2,22\" fill=\"%23000\"/></svg>",
                        "sdf": true
                    }
                }
            }
        ],
        "sources": {},
        "layers": []
    }"#;

    map.load_style_json(style);
    finish_style_jobs(&mut map);

    assert_eq!(map.style().image("icons:pin").unwrap().size(), mln_style::size::Size::new(24, 24));
    assert_eq!(map.style().image("icons:pin").unwrap().pixel_ratio, 1.0);

    // Asking for 4x scale upgrades the multicolor SVG in place without re-fetching.
    map.handle_renderer_event(crate::render::events::RendererEvent::StyleImageScale {
        id: "icons:pin".to_owned(),
        scale: 4,
    });
    assert!(!map.style_loader().sprites_loaded());
    finish_style_jobs(&mut map);
    assert!(map.style_loader().sprites_loaded());

    let upgraded = map.style().image("icons:pin").unwrap();
    assert_eq!(upgraded.size(), mln_style::size::Size::new(96, 96));
    assert_eq!(upgraded.pixel_ratio, 4.0);

    // Asking for a smaller or equal scale is a no-op; SDF SVGs never re-rasterize.
    map.handle_renderer_event(crate::render::events::RendererEvent::StyleImageScale {
        id: "icons:pin".to_owned(),
        scale: 2,
    });
    map.handle_renderer_event(crate::render::events::RendererEvent::StyleImageScale {
        id: "icons:arrow".to_owned(),
        scale: 8,
    });
    assert!(map.style_loader().sprites_loaded());
    assert_eq!(map.style().image("icons:pin").unwrap().pixel_ratio, 4.0);
    assert_eq!(map.style().image("icons:arrow").unwrap().pixel_ratio, 2.0);
}

#[test]
fn svg_sprite_lazily_fetches_template_url_icons() {
    let run_loop = Queue::<()>::new();
    let file_source = StubFileSource::on_queue(&run_loop, ResponseType::Asynchronous);
    let airport_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="18" height="18"><rect width="18" height="18" fill="#0ea5e9"/></svg>"##;
    file_source.set_response(Kind::Image, move |resource| {
        if resource.url == "https://example.com/icons/airport.svg" {
            Some(Response::ok(Arc::new(airport_svg.to_vec())))
        } else {
            None
        }
    });

    let mut map = experimental_map(file_source, MapOptions::default());
    let style = r#"{
        "version": 8,
        "sprite": [
            {
                "id": "poi",
                "org.maplibre.mlnrs:type": "svg",
                "url": "https://example.com/icons/{name}.svg"
            }
        ],
        "sources": {},
        "layers": []
    }"#;

    map.load_style_json(style);
    finish_style_jobs(&mut map);
    assert!(map.style_loader().sprites_loaded());
    assert!(map.style().image("poi:airport").is_none());

    // Pre-recording scale 2 before missing triggers one-shot fetch + 2x rasterize.
    map.handle_renderer_event(crate::render::events::RendererEvent::StyleImageScale {
        id: "poi:airport".to_owned(),
        scale: 2,
    });
    map.handle_renderer_event(crate::render::events::RendererEvent::StyleImageMissing("poi:airport".to_owned()));
    assert!(!map.style_loader().sprites_loaded());

    run_loop.run_once(&mut ());
    finish_style_jobs(&mut map);
    assert!(map.style_loader().sprites_loaded());

    let icon = map.style().image("poi:airport").expect("lazy template SVG loaded");
    assert_eq!(icon.size(), mln_style::size::Size::new(36, 36));
    assert_eq!(icon.pixel_ratio, 2.0);
}
