use std::sync::mpsc;
use std::time::Duration;

use approx::assert_abs_diff_eq;
use mln_rpc::api::gestures::{
    DragAction, DragDecision, GestureAnchor, GestureAxesOptions, GestureDelta, GestureEvent, GestureInput,
    GestureMetricsOptions, GestureMotion, GestureOptions, GestureResult, HandleGesture, NextTick, PendingDrag, Pointer,
    PointerDown, PointerKind, TapZoomOptions,
};
use mln_rpc::types::WireScreenPoint;

use super::{RECOGNIZERS, create, handle, resolve_options, set_options};
use crate::Reply;
use crate::host::base::tests::dispose;
use crate::host::map::tests::{create_map, options as map_options, release_map};
use crate::host::runtime::tests::{create as create_runtime, release};

fn with_recognizer(options: &GestureOptions, test: impl FnOnce(u64, u64)) {
    let runtime = create_runtime();
    let map = create_map(runtime, &map_options(1.0));
    let recognizer = create(map, options).unwrap();
    test(map, recognizer);
    dispose(recognizer);
    assert!(handle(recognizer, HandleGesture { input: GestureInput::Tick, time_ms: 0.0 }).is_err());
    release_map(map);
    release(runtime);
}

fn point(x: f64, y: f64) -> WireScreenPoint {
    WireScreenPoint { x, y }
}

fn down(id: u32, x: f64, kind: PointerKind, drag_action: DragAction) -> GestureInput {
    GestureInput::PointerDown(PointerDown {
        id,
        kind,
        position: point(x, 16.0),
        drag_action,
        allow_pinch: true,
        allow_tap_drag: true,
        zoom_out: false,
    })
}

fn pointer(id: u32, x: f64) -> Pointer {
    Pointer { id, position: point(x, 16.0) }
}

fn send(recognizer: u64, input: GestureInput, time_ms: f64) -> GestureResult {
    handle(recognizer, HandleGesture { input, time_ms }).unwrap()
}

fn camera_of(map: u64) -> mln_engine::camera::Camera {
    let (tx, rx) = mpsc::sync_channel(1);
    crate::host::map::resolve(map)
        .unwrap()
        .map
        .camera(Reply::callback(move |result| {
            let _ = tx.send(result);
        }))
        .unwrap();
    rx.recv().unwrap().unwrap().camera
}

#[test]
fn tick_requests_drive_discrete_zoom_and_long_press() {
    with_recognizer(&GestureOptions::default(), |map, recognizer| {
        let delta = GestureInput::Delta(GestureDelta {
            motion: GestureMotion { anchor: Some(point(32.0, 16.0)), zoom: 1.0, ..Default::default() },
            discrete: true,
        });
        let result = send(recognizer, delta, 0.0);
        assert!(result.handled);
        assert_eq!(result.next_tick, NextTick::Frame);
        let mut time = 0.0;
        while send(recognizer, GestureInput::Tick, time).next_tick != NextTick::None {
            time += 16.0;
            assert!(time < 2000.0, "the delta idles");
        }
        assert_abs_diff_eq!(camera_of(map).zoom, 1.0, epsilon = 1e-6);
        let pressed = send(recognizer, down(2, 30.0, PointerKind::Mouse, DragAction::Pan), time);
        assert_eq!(pressed.next_tick, NextTick::At(time + 500.0));
        let result = send(recognizer, GestureInput::Tick, time + 500.0);
        assert_eq!(result.events, [GestureEvent::LongPress(pointer(2, 30.0))]);
        send(recognizer, GestureInput::PointerUp(pointer(2, 30.0)), time + 510.0);
    });
}

#[test]
fn confirming_a_tap_prevents_pairing_it_with_a_second_tap() {
    with_recognizer(&GestureOptions::default(), |_, recognizer| {
        let tap = |id, time| {
            send(recognizer, down(id, 20.0, PointerKind::Mouse, DragAction::Pan), time);
            let up = send(recognizer, GestureInput::PointerUp(pointer(id, 20.0)), time + 50.0);
            assert_eq!(up.events, [GestureEvent::Tap(pointer(id, 20.0))]);
            assert_eq!(up.next_tick, NextTick::At(time + 350.0));
        };
        tap(1, 0.0);
        let confirmed = send(recognizer, GestureInput::ConfirmTap(1), 60.0);
        assert!(confirmed.handled);
        assert_eq!(confirmed.events, [GestureEvent::SingleTap(pointer(1, 20.0))]);
        assert_eq!(confirmed.next_tick, NextTick::None);
        tap(2, 100.0);
        let stale = send(recognizer, GestureInput::ConfirmTap(1), 160.0);
        assert!(!stale.handled && stale.events.is_empty());
        assert_eq!(send(recognizer, GestureInput::Tick, 450.0).events, [GestureEvent::SingleTap(pointer(2, 20.0))]);
    });
}

#[test]
fn deferred_drag_only_moves_the_map_when_accepted() {
    with_recognizer(&GestureOptions::default(), |map, recognizer| {
        for (id, action, time) in [(1, DragAction::Pan, 0.0), (2, DragAction::None, 1100.0)] {
            let before = camera_of(map).center;
            let pressed = send(recognizer, down(id, 10.0, PointerKind::Mouse, DragAction::Defer), time);
            assert!(!pressed.pointer_gesture_active);
            let pending = send(recognizer, GestureInput::PointerMove(pointer(id, 30.0)), time + 16.0);
            assert!(pending.handled && !pending.pointer_gesture_active);
            assert_eq!(
                pending.events,
                [GestureEvent::DragPending(PendingDrag { id, origin: point(10.0, 16.0), position: point(30.0, 16.0) })]
            );
            let decision = GestureInput::DragDecision(DragDecision { id, drag_action: action });
            let decided = send(recognizer, decision, time + 24.0);
            assert!(decided.handled);
            assert_eq!(decided.pointer_gesture_active, action == DragAction::Pan);
            let moved = send(recognizer, GestureInput::PointerMove(pointer(id, 50.0)), time + 40.0);
            assert_eq!(moved.handled, action == DragAction::Pan);
            let lifted = send(recognizer, GestureInput::PointerUp(pointer(id, 50.0)), time + 1000.0);
            assert!(!lifted.pointer_gesture_active);
            let after = camera_of(map).center;
            if action == DragAction::Pan {
                assert!(after.longitude() < before.longitude());
            } else {
                assert_eq!(after, before);
            }
        }
    });
}

#[test]
fn pinch_waits_for_touch_slop_and_ends_on_cancel() {
    let options = GestureOptions {
        metrics: Some(GestureMetricsOptions { touch_slop: Some(18.0), ..Default::default() }),
        ..Default::default()
    };
    with_recognizer(&options, |_, recognizer| {
        for (id, x) in [(1, 90.0), (2, 210.0)] {
            assert!(!send(recognizer, down(id, x, PointerKind::Touch, DragAction::Pan), 0.0).pointer_gesture_active);
        }
        for (id, x) in [(1, 80.0), (2, 220.0)] {
            assert!(!send(recognizer, GestureInput::PointerMove(pointer(id, x)), 16.0).pointer_gesture_active);
        }
        send(recognizer, GestureInput::PointerMove(pointer(1, 60.0)), 32.0);
        let active = send(recognizer, GestureInput::PointerMove(pointer(2, 240.0)), 32.0);
        assert!(active.handled && active.pointer_gesture_active);
        send(recognizer, GestureInput::PointerCancel(1), 48.0);
        assert!(!send(recognizer, GestureInput::PointerCancel(2), 48.0).pointer_gesture_active);
    });
}

#[test]
fn partial_updates_preserve_omitted_settings_and_reject_invalid_changes_atomically() {
    let options = GestureOptions {
        double_tap: Some(TapZoomOptions {
            zoom_levels: Some(2.0),
            anchor: Some(GestureAnchor::CameraCenter),
            enabled: None,
        }),
        ..Default::default()
    };
    let resolved = resolve_options(&options).unwrap();
    assert!(resolved.axes.pan && resolved.axes.zoom && resolved.axes.bearing && resolved.axes.pitch);
    assert_abs_diff_eq!(resolved.double_tap.zoom_levels, 2.0);
    assert_eq!(resolved.double_tap.anchor, GestureAnchor::CameraCenter);
    assert_abs_diff_eq!(resolved.metrics.long_press_ms, 500.0);
    with_recognizer(&options, |map, recognizer| {
        let mut update = GestureOptions {
            axes: Some(GestureAxesOptions { zoom: Some(false), ..Default::default() }),
            metrics: Some(GestureMetricsOptions { long_press_ms: Some(400.0), ..Default::default() }),
            ..Default::default()
        };
        set_options(recognizer, &update).unwrap();
        let held = || RECOGNIZERS.get(recognizer).unwrap().lock().options().clone();
        let current = held();
        assert!(!current.axes.zoom && current.axes.pan);
        assert_eq!(current.metrics.long_press, Duration::from_millis(400));
        assert_abs_diff_eq!(current.gestures.double_tap.zoom_levels, 2.0);
        update.axes = Some(GestureAxesOptions { zoom: Some(true), ..Default::default() });
        update.metrics = Some(GestureMetricsOptions { long_press_ms: Some(0.0), ..Default::default() });
        assert!(create(map, &update).is_err());
        assert!(set_options(recognizer, &update).is_err());
        assert_eq!(held(), current);
    });
}

#[test]
fn non_finite_input_and_repeated_deferral_are_rejected() {
    with_recognizer(&GestureOptions::default(), |_, recognizer| {
        for input in [
            GestureInput::Delta(GestureDelta {
                motion: GestureMotion { anchor: Some(point(f64::NAN, 0.0)), ..Default::default() },
                discrete: false,
            }),
            GestureInput::DeltaEnd(Some(GestureMotion { zoom: f64::NAN, ..Default::default() })),
            down(1, f64::INFINITY, PointerKind::Mouse, DragAction::Pan),
            GestureInput::DragDecision(DragDecision { id: 1, drag_action: DragAction::Defer }),
        ] {
            assert!(handle(recognizer, HandleGesture { input, time_ms: 0.0 }).is_err());
        }
        assert!(handle(recognizer, HandleGesture { input: GestureInput::Tick, time_ms: f64::NAN }).is_err());
    });
}
