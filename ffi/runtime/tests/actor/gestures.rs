//! A runtime map as the camera that `mln_engine::gestures`' recognizer moves
//! without drawing: its reads come from the published snapshot, and its
//! commands go out without waiting.

use std::sync::mpsc::channel;
use std::time::Duration;

use approx::assert_abs_diff_eq;
use mln_engine::camera::{CameraOptions, CameraUpdate};
use mln_engine::geo::ScreenCoordinate;
use mln_engine::gestures::{
    Axis, DragAction, GestureCamera, GestureEvent, GestureOptions, GestureRecognizer, Input, NextTick, Notch,
    NotchSource, PointerFlags, PointerKind,
};
use mln_runtime::Reply;
use mln_style::geo::LatLng;
use mln_style::size::Size;
use mln_style::time::Instant;

use crate::support::{map, runtime, wait};

fn at(x: f64, y: f64) -> ScreenCoordinate {
    ScreenCoordinate::new(x, y)
}

#[test]
fn the_recognizer_reads_and_moves_a_runtime_map() {
    let runtime = runtime();
    let map = map(&runtime);
    let center = LatLng::new(10.0, 20.0).unwrap();
    let update = CameraUpdate {
        camera: CameraOptions { center: Some(center), zoom: Some(4.0), ..Default::default() },
        ..Default::default()
    };
    wait(|r| map.update_camera(update, r));

    // The reads are the snapshot's: the map is 256 pixels square.
    assert_eq!(GestureCamera::viewport(&map), Size::new(256, 256));
    assert_eq!(map.snapshot().unwrap().view.camera.zoom, 4.0);
    let under = GestureCamera::lat_lng_for_pixel(&map, at(128.0, 128.0)).unwrap();
    assert_abs_diff_eq!(under.latitude(), 10.0, epsilon = 1e-6);
    assert_abs_diff_eq!(under.longitude(), 20.0, epsilon = 1e-6);

    // A drag to the right moves the map's content right: the center goes west.
    let mut gestures = GestureRecognizer::new(map.clone());
    let down = Input::PointerDown {
        id: 1,
        kind: PointerKind::Mouse,
        position: at(100.0, 128.0),
        drag_action: DragAction::Pan,
        flags: PointerFlags::default(),
    };
    gestures.handle(down, 0.0);
    for step in 1..=10 {
        let position = at(100.0 + 10.0 * f64::from(step), 128.0);
        gestures.handle(Input::PointerMove { id: 1, position }, 16.0 * f64::from(step));
    }
    // Held still past the release window, so no glide follows.
    gestures.handle(Input::PointerUp { id: 1, position: at(200.0, 128.0) }, 1000.0);
    let moved = wait(|r| map.camera(r)).camera;
    assert!(moved.center.longitude() < 20.0, "{:?}", moved.center);
    assert_abs_diff_eq!(moved.zoom, 4.0, epsilon = 1e-9);

    wait(|r| map.release(r));
    wait(|r| runtime.release(r));
}

/// A map of [`map`]'s, in the identity projection, whose square spans lng
/// -90 to 90 and lat -90 to 90, centered on `[lng, lat]` at `zoom`.
fn identity_map(runtime: &mln_runtime::Runtime, [lng, lat]: [f64; 2], zoom: f64) -> mln_runtime::Map {
    let map = map(runtime);
    wait(|r| {
        map.set_style_json(
            format!(
                r#"{{"version":8,"projection":{{"type":"identity"}},"center":[{lng},{lat}],"zoom":{zoom},"sources":{{}},"layers":[]}}"#
            ),
            r,
        )
    });
    map
}

/// The recognizer reads a runtime map's points in the projection it draws
/// in: at zoom 1 the identity's 180 degrees are 1024 pixels, so 64 pixels
/// right of and above the center are 11.25 degrees east and north of it.
#[test]
fn the_recognizer_reads_a_runtime_map_in_its_registered_projection() {
    let runtime = runtime();
    let map = identity_map(&runtime, [45.0, 45.0], 1.0);

    let under = GestureCamera::lat_lng_for_pixel(&map, at(192.0, 64.0)).unwrap();
    assert_abs_diff_eq!(56.25, under.latitude(), epsilon = 1e-6);
    assert_abs_diff_eq!(56.25, under.longitude(), epsilon = 1e-6);
    let projected = map.view_converter(None).unwrap().pixel_for_lat_lng(&LatLng::new(56.25, 56.25).unwrap());
    assert_abs_diff_eq!(192.0, projected.x, epsilon = 1e-6);
    assert_abs_diff_eq!(64.0, projected.y, epsilon = 1e-6);

    wait(|r| map.release(r));
}

fn rotate(gestures: &mut GestureRecognizer<mln_runtime::Map>) {
    gestures.handle(
        Input::PointerDown {
            id: 1,
            kind: PointerKind::Mouse,
            position: at(100.0, 128.0),
            drag_action: DragAction::Rotate,
            flags: PointerFlags::default(),
        },
        0.0,
    );
    gestures.handle(Input::PointerMove { id: 1, position: at(120.0, 128.0) }, 32.0);
}

#[test]
fn a_queued_move_crosses_a_notch_before_lift_and_the_glide_crosses_the_next_one() {
    let runtime = runtime();
    let map = map(&runtime);
    let mut options = GestureOptions::default();
    options.axes.bearing.detent = None;
    options.axes.bearing.snap = None;
    options.axes.bearing.notches = vec![Notch { spacing: 15.0, offset: 0.0, kind: 7 }];
    let mut gestures = GestureRecognizer::with_options(map.clone(), options).unwrap();

    // Hold the queue through lift. Even the starting bearing is still queued.
    let start = Instant::now();
    let (open, gate) = channel::<()>();
    map.with_core(
        move |core| {
            core.frame_clock().hold(Some(start));
            gate.recv()
        },
        Reply::ignore(),
    )
    .unwrap();
    map.update_camera(
        CameraUpdate {
            camera: CameraOptions { bearing: Some(-5.0), zoom: Some(8.0), ..Default::default() },
            ..Default::default()
        },
        Reply::ignore(),
    )
    .unwrap();
    rotate(&mut gestures);
    gestures.handle(Input::PointerUp { id: 1, position: at(120.0, 128.0) }, 32.0);
    open.send(()).unwrap();

    wait(|r| {
        map.with_core(
            move |core| {
                core.frame_clock().hold(Some(start + Duration::from_millis(100)));
                core.sample_frame();
            },
            r,
        )
    });
    gestures.tick(132.0);
    assert_eq!(
        gestures.take_events(),
        [
            GestureEvent::Notch { axis: Axis::Bearing, value: 0.0, kind: 7, source: NotchSource::Active },
            GestureEvent::Notch { axis: Axis::Bearing, value: 15.0, kind: 7, source: NotchSource::Momentum },
        ]
    );
    wait(|r| map.release(r));
}

fn turn(bearing: f64) -> Input {
    Input::Delta { anchor: None, discrete: false, pan: at(0.0, 0.0), zoom: 0.0, bearing, pitch: 0.0 }
}

fn north_notches(map: &mln_runtime::Map) -> GestureRecognizer<mln_runtime::Map> {
    let update = CameraUpdate {
        camera: CameraOptions { bearing: Some(-20.0), zoom: Some(8.0), ..Default::default() },
        ..Default::default()
    };
    wait(|r| map.update_camera(update, r));
    let mut options = GestureOptions::default();
    options.axes.bearing.detent = None;
    options.axes.bearing.momentum = None;
    options.axes.bearing.snap = None;
    GestureRecognizer::with_options(map.clone(), options).unwrap()
}

#[test]
fn one_recognizers_late_move_and_release_leave_the_new_gesture_alone() {
    let runtime = runtime();
    let map = map(&runtime);
    let mut first = north_notches(&map);
    let mut second = GestureRecognizer::with_options(map.clone(), first.options().clone()).unwrap();
    first.handle(turn(4.0), 0.0);
    second.handle(turn(4.0), 10.0);
    first.handle(turn(24.0), 20.0);
    first.handle(Input::DeltaEnd { fling: None }, 30.0);
    assert_abs_diff_eq!(wait(|r| map.camera(r)).camera.bearing, -12.0, epsilon = 1e-9);
    assert!(map.snapshot().unwrap().gesture_in_progress);
    second.tick(30.0);
    assert_eq!(second.take_events(), []);

    second.handle(turn(24.0), 40.0);
    wait(|r| map.camera(r));
    second.tick(40.0);
    assert_eq!(
        second.take_events(),
        [GestureEvent::Notch { axis: Axis::Bearing, value: 0.0, kind: 0, source: NotchSource::Active }]
    );
    wait(|r| map.release(r));
}

#[test]
fn notch_options_change_between_queued_turns() {
    let runtime = runtime();
    let map = map(&runtime);
    let mut gestures = north_notches(&map);
    let original = gestures.options().clone();
    let mut silent = original.clone();
    silent.axes.bearing.notches.clear();
    let (open, gate) = channel::<()>();
    map.with_core(move |_| gate.recv(), Reply::ignore()).unwrap();
    gestures.handle(turn(5.0), 0.0);
    gestures.set_options(silent).unwrap();
    gestures.handle(turn(30.0), 10.0);
    open.send(()).unwrap();
    assert_abs_diff_eq!(wait(|r| map.camera(r)).camera.bearing, 15.0, epsilon = 1e-9);
    gestures.tick(10.0);
    assert_eq!(gestures.take_events(), []);

    gestures.set_options(original).unwrap();
    gestures.handle(turn(-30.0), 20.0);
    wait(|r| map.camera(r));
    gestures.tick(20.0);
    assert_eq!(
        gestures.take_events(),
        [GestureEvent::Notch { axis: Axis::Bearing, value: 0.0, kind: 0, source: NotchSource::Active }]
    );
    wait(|r| map.release(r));
}

fn press() -> Input {
    Input::PointerDown {
        id: 1,
        kind: PointerKind::Mouse,
        position: at(100.0, 128.0),
        drag_action: DragAction::Pan,
        flags: PointerFlags::default(),
    }
}

fn step(bearing: f64) -> Input {
    Input::Delta { anchor: None, discrete: true, pan: at(0.0, 0.0), zoom: 0.0, bearing, pitch: 0.0 }
}

#[test]
fn a_held_press_requests_frames_until_a_delayed_step_reports_its_last_notch() {
    let runtime = runtime();
    let map = map(&runtime);
    let mut gestures = north_notches(&map);
    let start = Instant::now();
    let (open, gate) = channel::<()>();
    map.with_core(
        move |core| {
            core.frame_clock().hold(Some(start));
            gate.recv()
        },
        Reply::ignore(),
    )
    .unwrap();
    gestures.handle(press(), 0.0);
    gestures.handle(step(30.0), 1.0);
    // The host passes the idle deadline while the map has yet to see the step.
    assert_eq!(gestures.tick(450.0), Some(NextTick::Frame));
    open.send(()).unwrap();
    wait(|r| map.camera(r));
    assert_eq!(gestures.tick(460.0), Some(NextTick::Frame));
    wait(|r| {
        map.with_core(
            move |core| {
                core.frame_clock().hold(Some(start + Duration::from_millis(200)));
                core.sample_frame();
            },
            r,
        )
    });
    assert_eq!(gestures.tick(470.0), Some(NextTick::At(500.0)));
    assert_eq!(
        gestures.take_events(),
        [GestureEvent::Notch { axis: Axis::Bearing, value: 0.0, kind: 0, source: NotchSource::Active }]
    );
    wait(|r| map.release(r));
}

#[test]
fn a_live_notch_edit_keeps_crossings_in_camera_command_order() {
    let runtime = runtime();
    let map = map(&runtime);
    let mut gestures = north_notches(&map);
    let mut changed = gestures.options().clone();
    changed.axes.bearing.notches = vec![Notch { spacing: 360.0, offset: 25.0, kind: 2 }];
    let (open, gate) = channel::<()>();
    map.with_core(move |_| gate.recv(), Reply::ignore()).unwrap();
    gestures.handle(turn(30.0), 0.0);
    gestures.set_options(changed).unwrap();
    gestures.handle(turn(20.0), 10.0);
    open.send(()).unwrap();
    wait(|r| map.camera(r));
    gestures.tick(20.0);
    assert_eq!(
        gestures.take_events(),
        [
            GestureEvent::Notch { axis: Axis::Bearing, value: 0.0, kind: 0, source: NotchSource::Active },
            GestureEvent::Notch { axis: Axis::Bearing, value: 25.0, kind: 2, source: NotchSource::Active },
        ]
    );
    wait(|r| map.release(r));
}

#[test]
fn a_press_after_another_recognizers_step_starts_a_drag_without_stopping_the_step() {
    let runtime = runtime();
    let map = map(&runtime);
    let mut first = north_notches(&map);
    let mut second = GestureRecognizer::with_options(map.clone(), first.options().clone()).unwrap();
    let start = Instant::now();
    wait(|r| map.with_core(move |core| core.frame_clock().hold(Some(start)), r));
    first.handle(step(-10.0), 0.0);
    second.handle(step(30.0), 10.0);
    first.handle(press(), 20.0);
    wait(|r| {
        map.with_core(
            move |core| {
                core.frame_clock().hold(Some(start + Duration::from_millis(200)));
                core.sample_frame();
            },
            r,
        )
    });
    let after_step = wait(|r| map.camera(r)).camera;
    assert_abs_diff_eq!(after_step.bearing, 10.0, epsilon = 1e-9);
    first.handle(Input::PointerMove { id: 1, position: at(130.0, 128.0) }, 40.0);
    assert_ne!(wait(|r| map.camera(r)).camera.center, after_step.center);

    // Transfer ownership with an empty Update while `second`'s step is still
    // live, then verify `second` pressing still cancels its own step by ID.
    let mut second = GestureRecognizer::with_options(map.clone(), second.options().clone()).unwrap();
    let t2 = start + Duration::from_secs(1);
    wait(|r| map.with_core(move |core| core.frame_clock().hold(Some(t2)), r));
    let before = wait(|r| map.camera(r)).camera.bearing;
    second.handle(step(30.0), 1000.0);
    wait(|r| {
        map.apply_camera_delta(
            mln_engine::camera::CameraDelta { phase: mln_engine::camera::GesturePhase::End, ..Default::default() },
            r,
        )
    });
    wait(|r| {
        map.apply_camera_delta(
            mln_engine::camera::CameraDelta { phase: mln_engine::camera::GesturePhase::Update, ..Default::default() },
            r,
        )
    });
    wait(|r| {
        map.with_core(
            move |core| {
                core.frame_clock().hold(Some(t2 + Duration::from_millis(100)));
                core.sample_frame();
            },
            r,
        )
    });
    let mid = wait(|r| map.camera(r)).camera.bearing;
    assert!(mid > before + 5.0 && mid < before + 29.0, "expected step still in flight: before={before}, mid={mid}");
    second.handle(press(), 1020.0);
    wait(|r| {
        map.with_core(
            move |core| {
                core.frame_clock().hold(Some(t2 + Duration::from_millis(200)));
                core.sample_frame();
            },
            r,
        )
    });
    assert_abs_diff_eq!(wait(|r| map.camera(r)).camera.bearing, mid, epsilon = 1e-9);
    wait(|r| map.release(r));
}

#[test]
fn releasing_the_map_ends_notch_ticks_during_a_drag() {
    let runtime = runtime();
    let map = map(&runtime);
    let mut gestures = GestureRecognizer::new(map.clone());
    rotate(&mut gestures);
    assert_eq!(gestures.next_tick(), Some(NextTick::Frame));
    wait(|r| map.release(r));
    assert_eq!(gestures.tick(48.0), None);
}
