use mln_engine::gestures::PanOptions;
use mln_style::error::ErrorKind;

use super::*;
use crate::api::gesture::{
    GestureAxes, GestureConfirmTap, GestureDelta, GestureDeltaEnd, GestureDragDecision, GestureNotch, GesturePointer,
    GesturePointerDown, GestureRecognizer,
};
use crate::api::map::{LogicalExtent, Map, MapOptions};
use crate::api::runtime::{Runtime, RuntimeOptions};

/// Runs `test` with a recognizer of `options` on a new map.
fn with_recognizer(options: GestureOptions, test: impl FnOnce(&Map, &GestureRecognizer)) {
    let runtime = Runtime::create(RuntimeOptions::default()).unwrap();
    let extent = LogicalExtent { width: 256, height: 256, scale_factor: 1.0 };
    let created = runtime.create_map(MapOptions { initial_extent: extent, ..Default::default() }).unwrap();
    created.ready.wait().unwrap();
    let map = created.object;
    let recognizer = map.create_gesture_recognizer(options).unwrap();
    test(&map, &recognizer);
    drop(recognizer);
    map.release().unwrap().wait().unwrap();
    runtime.release().unwrap().wait().unwrap();
}

fn camera(map: &Map) -> mln_engine::camera::Camera {
    map.inner().camera().unwrap().wait().unwrap().camera
}

fn at(x: f64, y: f64) -> ScreenPoint {
    ScreenPoint { x, y }
}

fn down(id: u32, x: f64, y: f64, drag_action: GestureDragAction) -> GestureInput {
    GestureInput::PointerDown(GesturePointerDown {
        id,
        kind: PointerKind::Mouse,
        position: at(x, y),
        drag_action,
        flags: GesturePointerFlags::NONE,
    })
}

fn moved(id: u32, x: f64, y: f64) -> GestureInput {
    GestureInput::PointerMove(GesturePointer { id, position: at(x, y) })
}

fn up(id: u32, x: f64, y: f64) -> GestureInput {
    GestureInput::PointerUp(GesturePointer { id, position: at(x, y) })
}

fn decision(id: u32, drag_action: GestureDragAction) -> GestureInput {
    GestureInput::DragDecision(GestureDragDecision { id, drag_action })
}

fn delta() -> GestureDelta {
    GestureDelta { anchor: None, discrete: false, pan: at(0.0, 0.0), zoom: 0.0, bearing: 0.0, pitch: 0.0 }
}

fn fling(pan: ScreenPoint) -> GestureFling {
    GestureFling { anchor: None, pan, zoom: 0.0, bearing: 0.0, pitch: 0.0 }
}

#[test]
fn a_drag_moves_the_recognizers_map() {
    with_recognizer(GestureOptions::default(), |map, recognizer| {
        // A drag to the right moves the content right: the center goes west.
        recognizer.handle_input(down(1, 10.0, 16.0, GestureDragAction::Pan), 0.0).unwrap();
        for step in 1..=5 {
            let x = 10.0 + 6.0 * f64::from(step);
            assert!(recognizer.handle_input(moved(1, x, 16.0), 16.0 * f64::from(step)).unwrap().handled);
        }
        // Held still past the release window, so no glide follows.
        recognizer.handle_input(up(1, 40.0, 16.0), 1000.0).unwrap();
        let center = camera(map).center;
        assert!(center.longitude() < 0.0, "{center:?}");
    });
}

/// A result asks for a tick every frame while something moves, at a time on
/// the inputs' clock while a press waits to become a long press, and for
/// none once the recognizer idles; ticks report the events that come due.
#[test]
fn a_result_says_when_the_recognizer_next_needs_a_tick() {
    with_recognizer(GestureOptions::default(), |map, recognizer| {
        let zoom = GestureDelta { anchor: Some(at(32.0, 16.0)), discrete: true, zoom: 1.0, ..delta() };
        let result = recognizer.handle_input(GestureInput::Delta(zoom), 0.0).unwrap();
        assert_eq!((result.handled, result.next_tick), (true, GestureNextTick::Frame));
        let mut time = 0.0;
        while recognizer.tick(time).unwrap().next_tick != GestureNextTick::None {
            time += 16.0;
            assert!(time < 2000.0, "the delta idles");
        }
        assert!((camera(map).zoom - 1.0).abs() < 1e-6);

        let time = time + 1000.0;
        let pressed = recognizer.handle_input(down(2, 30.0, 16.0, GestureDragAction::Pan), time).unwrap();
        assert_eq!((pressed.next_tick, pressed.next_tick_ms), (GestureNextTick::At, time + 500.0));
        let ticked = recognizer.tick(pressed.next_tick_ms).unwrap();
        assert_eq!(ticked.events, [GestureEvent::LongPress(GestureTap { id: 2, position: at(30.0, 16.0) })]);
        recognizer.handle_input(up(2, 30.0, 16.0), pressed.next_tick_ms + 10.0).unwrap();

        // A tap reports a tap on lift, and a single tap once the double-tap
        // interval elapses.
        let time = pressed.next_tick_ms + 100.0;
        recognizer.handle_input(down(3, 24.0, 20.0, GestureDragAction::Pan), time).unwrap();
        let lifted = recognizer.handle_input(up(3, 24.0, 20.0), time + 50.0).unwrap();
        let tap = GestureTap { id: 3, position: at(24.0, 20.0) };
        assert_eq!(lifted.events, [GestureEvent::Tap(tap)]);
        assert_eq!(recognizer.tick(time + 350.0).unwrap().events, [GestureEvent::SingleTap(tap)]);
    });
}

#[test]
fn deltas_end_with_the_platforms_fling_or_cancel() {
    with_recognizer(GestureOptions::default(), |_, recognizer| {
        let end = |fling| GestureInput::DeltaEnd(GestureDeltaEnd { fling });
        // Nothing under way: only a fling has something to do.
        assert!(!recognizer.handle_input(end(None), 0.0).unwrap().handled);
        assert!(!recognizer.handle_input(GestureInput::DeltaCancel, 0.0).unwrap().handled);
        assert!(recognizer.handle_input(end(Some(fling(at(1000.0, 0.0)))), 0.0).unwrap().handled);

        let pan = GestureDelta { pan: at(10.0, 0.0), ..delta() };
        assert!(recognizer.handle_input(GestureInput::Delta(pan), 100.0).unwrap().handled);
        assert!(recognizer.handle_input(GestureInput::DeltaCancel, 116.0).unwrap().handled);
    });
}

#[test]
fn a_box_zoom_reports_its_box_until_it_ends() {
    with_recognizer(GestureOptions::default(), |_, recognizer| {
        recognizer.handle_input(down(1, 10.0, 10.0, GestureDragAction::BoxZoom), 0.0).unwrap();
        let drawing = recognizer.handle_input(moved(1, 40.0, 30.0), 16.0).unwrap();
        assert_eq!(drawing.box_zoom, Some(ScreenBox { min: at(10.0, 10.0), max: at(40.0, 30.0) }));
        let cancelled = recognizer
            .handle_input(GestureInput::PointerCancel(GesturePointer { id: 1, position: at(0.0, 0.0) }), 32.0);
        assert_eq!(cancelled.unwrap().box_zoom, None);
    });
}

#[test]
fn each_mode_and_pointer_flag_sets_only_its_own_setting() {
    let none = Modes::default();
    for (modes, expected) in [
        (GestureModes::NONE, none),
        (GestureModes::ROTATE, Modes { rotate: true, ..none }),
        (GestureModes::BOX_ZOOM, Modes { box_zoom: true, ..none }),
        (GestureModes::ZOOM_OUT, Modes { zoom_out: true, ..none }),
    ] {
        assert_eq!(Modes::from(modes), expected, "{modes:?}");
    }

    let none = PointerFlags::default();
    for (flags, expected) in [
        (GesturePointerFlags::NONE, none),
        (GesturePointerFlags::ALLOW_PINCH, PointerFlags { allow_pinch: true, ..none }),
        (GesturePointerFlags::ALLOW_TAP_DRAG, PointerFlags { allow_tap_drag: true, ..none }),
        (GesturePointerFlags::ZOOM_OUT, PointerFlags { zoom_out: true, ..none }),
    ] {
        assert_eq!(PointerFlags::from(flags), expected, "{flags:?}");
    }
}

#[test]
fn options_change_only_the_settings_they_give() {
    let defaults = EngineOptions::default();
    assert_eq!(merged(GestureOptions::default(), &defaults).unwrap(), defaults);

    let mut options = GestureOptions::default();
    // A new model starts from its defaults: a curve from Android's fling.
    options.axes.pan.momentum =
        Some(MomentumDecay { model: Some(MomentumDecayModel::Curve), min_speed: Some(40.0), ..Default::default() });
    options.axes.zoom.snaps = Some(true);
    options.axes.bearing.notches = Some(vec![GestureNotch { spacing: 90.0, offset: 0.0, kind: 3 }]);
    options.axes.bearing.glides = Some(false);
    options.gestures.drag = GestureDragOptions {
        rotate_bearing_per_px: Some(0.8),
        rotate_pitch_per_px: Some(-0.3),
        rotate_anchor: Some(GestureAnchor::FocalPoint),
        ..Default::default()
    };
    options.gestures.pinch = GesturePinchOptions {
        pan: Some(false),
        rotate_during_zoom: Some(false),
        zoom_anchor: Some(GestureAnchor::CameraCenter),
        pitch_per_px: Some(-0.3),
        ..Default::default()
    };
    options.gestures.tap_drag = GestureTapDragOptions {
        enabled: Some(false),
        zoom_per_px: Some(-0.01),
        anchor: Some(GestureAnchor::FocalPoint),
    };
    options.gestures.double_tap.zoom_levels = Some(2.0);
    options.gestures.box_zoom.duration_ms = Some(0.0);
    options.gestures.deltas.step_duration_ms = Some(300.0);
    options.gestures.deltas.idle_ms = Some(150.0);
    options.metrics.touch_slop = Some(12.0);
    options.metrics.long_press_ms = Some(400.0);

    let next = merged(options, &defaults).unwrap();
    assert_eq!(
        next.axes.pan,
        PanOptions { momentum: Some(Decay { min_speed: 40.0, ..Decay::ANDROID_FLING }), ..defaults.axes.pan }
    );
    assert_eq!(next.axes.zoom.snap, Some(Snap::ZOOM));
    assert_eq!(next.axes.bearing.notches, [Notch { spacing: 90.0, offset: 0.0, kind: 3 }]);
    assert_eq!(next.axes.bearing.momentum, None);
    assert_eq!(next.axes.bearing.snap, defaults.axes.bearing.snap);
    assert_eq!(next.axes.pitch, defaults.axes.pitch);
    let drag = DragOptions {
        rotate_bearing_per_px: 0.8,
        rotate_pitch_per_px: -0.3,
        rotate_anchor: Anchor::FocalPoint,
        ..defaults.gestures.drag
    };
    assert_eq!(next.gestures.drag, drag);
    let pinch = PinchOptions {
        pan: false,
        rotate_during_zoom: false,
        zoom_anchor: Anchor::CameraCenter,
        pitch_per_px: -0.3,
        ..defaults.gestures.pinch
    };
    assert_eq!(next.gestures.pinch, pinch);
    assert_eq!(
        next.gestures.tap_drag,
        TapDragOptions { enabled: false, zoom_per_px: -0.01, anchor: Anchor::FocalPoint }
    );
    assert_eq!(next.gestures.double_tap, TapZoomOptions { zoom_levels: 2.0, ..defaults.gestures.double_tap });
    assert_eq!(next.gestures.box_zoom.duration, Duration::ZERO);
    assert_eq!(next.gestures.deltas.step_duration, Duration::from_millis(300));
    assert_eq!(next.gestures.deltas.idle, Duration::from_millis(150));
    assert_eq!(next.metrics.touch_slop, 12.0);
    assert_eq!(next.metrics.long_press, Duration::from_millis(400));
    // Merged again, the options keep what they hold.
    assert_eq!(merged(GestureOptions::default(), &next).unwrap(), next);
}

#[test]
fn options_out_of_range_fail_and_change_nothing() {
    let friction_on_a_curve = GestureOptions {
        axes: GestureAxes {
            pan: GesturePanOptions {
                momentum: Some(MomentumDecay {
                    model: Some(MomentumDecayModel::Curve),
                    half_life_ms: Some(100.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    };
    let mut infinite_rate = GestureOptions::default();
    infinite_rate.gestures.tap_drag.zoom_per_px = Some(f64::INFINITY);
    let mut instant_long_press = GestureOptions::default();
    instant_long_press.metrics.long_press_ms = Some(0.0);
    let mut negative_duration = GestureOptions::default();
    negative_duration.gestures.box_zoom.duration_ms = Some(-1.0);
    let mut no_spacing = GestureOptions::default();
    no_spacing.axes.zoom.notches = Some(vec![GestureNotch { spacing: 0.0, offset: 0.0, kind: 0 }]);
    let cases = [
        ("friction on a curve", friction_on_a_curve, "the momentum of pan sets a setting of friction on a curve"),
        ("an infinite rate", infinite_rate, "gesture rates and tap zoom levels must be finite"),
        ("an instant long press", instant_long_press, "long-press"),
        ("a negative duration", negative_duration, "box zoom"),
        ("a notch without spacing", no_spacing, "a notch of zoom"),
    ];

    with_recognizer(GestureOptions::default(), |map, recognizer| {
        let held = recognizer.engine_options();
        for (name, options, message) in cases {
            let error = map.create_gesture_recognizer(options.clone()).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidArgument, "{name}: {error}");
            assert!(error.message.contains(message), "{name}: {error}");
            assert_eq!(recognizer.set_options(options).unwrap_err().kind, ErrorKind::InvalidArgument, "{name}");
            assert_eq!(recognizer.engine_options(), held, "{name}");
        }
    });
}

#[test]
fn a_deferred_drag_waits_for_the_hosts_decision() {
    with_recognizer(GestureOptions::default(), |map, recognizer| {
        // A deferred drag reports that it's pending, then pans once decided.
        let pressed = recognizer.handle_input(down(1, 10.0, 16.0, GestureDragAction::Defer), 0.0).unwrap();
        assert!(!pressed.pointer_gesture_active);
        let pending = recognizer.handle_input(moved(1, 30.0, 16.0), 16.0).unwrap();
        assert_eq!((pending.handled, pending.pointer_gesture_active), (true, false));
        let event = GestureDragPending { id: 1, origin: at(10.0, 16.0), position: at(30.0, 16.0) };
        assert_eq!(pending.events, [GestureEvent::DragPending(event)]);
        let decided = recognizer.handle_input(decision(1, GestureDragAction::Pan), 24.0).unwrap();
        assert_eq!((decided.handled, decided.pointer_gesture_active), (true, true));
        assert!(!recognizer.handle_input(up(1, 30.0, 16.0), 1000.0).unwrap().pointer_gesture_active);
        let before = camera(map).center;
        assert!(before.longitude() < 0.0, "{before:?}");

        // A decision to do nothing leaves the camera where it was.
        recognizer.handle_input(down(2, 10.0, 16.0, GestureDragAction::Defer), 1100.0).unwrap();
        recognizer.handle_input(moved(2, 40.0, 16.0), 1116.0).unwrap();
        let declined = recognizer.handle_input(decision(2, GestureDragAction::None), 1124.0).unwrap();
        assert_eq!((declined.handled, declined.pointer_gesture_active), (true, false));
        let ignored = recognizer.handle_input(moved(2, 70.0, 16.0), 1140.0).unwrap();
        assert_eq!((ignored.handled, ignored.pointer_gesture_active), (false, false));
        recognizer.handle_input(up(2, 70.0, 16.0), 2000.0).unwrap();
        let after = camera(map).center;
        assert!((after.longitude() - before.longitude()).abs() < 1e-9, "{before:?} {after:?}");
    });
}

#[test]
fn a_confirmed_tap_is_a_single_tap_at_once_that_no_later_tap_pairs_with() {
    let mut options = GestureOptions::default();
    options.axes.bearing.notches = Some(Vec::new());
    with_recognizer(options, |_, recognizer| {
        let confirm = |id| GestureInput::ConfirmTap(GestureConfirmTap { id });
        recognizer.handle_input(down(1, 20.0, 24.0, GestureDragAction::Pan), 0.0).unwrap();
        let lifted = recognizer.handle_input(up(1, 20.0, 24.0), 50.0).unwrap();
        assert_eq!(lifted.next_tick, GestureNextTick::At);
        assert_eq!(lifted.events, [GestureEvent::Tap(GestureTap { id: 1, position: at(20.0, 24.0) })]);

        let confirmed = recognizer.handle_input(confirm(1), 60.0).unwrap();
        assert_eq!((confirmed.handled, confirmed.next_tick), (true, GestureNextTick::None));
        assert_eq!(confirmed.events, [GestureEvent::SingleTap(GestureTap { id: 1, position: at(20.0, 24.0) })]);

        // A quick second tap at the same point isn't a double tap.
        recognizer.handle_input(down(2, 20.0, 24.0, GestureDragAction::Pan), 100.0).unwrap();
        let second = recognizer.handle_input(up(2, 20.0, 24.0), 150.0).unwrap();
        assert_eq!(second.events, [GestureEvent::Tap(GestureTap { id: 2, position: at(20.0, 24.0) })]);

        // A confirmation of a tap that is no longer pending does nothing.
        let ignored = recognizer.handle_input(confirm(1), 160.0).unwrap();
        assert!(!ignored.handled && ignored.events.is_empty());
    });
}

#[test]
fn a_pinch_waits_for_the_touch_slop_before_it_claims_the_pointers() {
    let mut options = GestureOptions::default();
    options.metrics.touch_slop = Some(18.0);
    with_recognizer(options, |_, recognizer| {
        let touch = |id, x| {
            GestureInput::PointerDown(GesturePointerDown {
                id,
                kind: PointerKind::Touch,
                position: at(x, 150.0),
                drag_action: GestureDragAction::Pan,
                flags: GesturePointerFlags::ALLOW_PINCH.union(GesturePointerFlags::ALLOW_TAP_DRAG),
            })
        };
        let active = |input, time| recognizer.handle_input(input, time).unwrap().pointer_gesture_active;
        assert!(!active(touch(1, 90.0), 0.0));
        assert!(!active(touch(2, 210.0), 0.0));
        // A 10 px spread passes the pinch's zoom threshold but not the slop.
        assert!(!active(moved(1, 80.0, 150.0), 16.0));
        assert!(!active(moved(2, 220.0, 150.0), 16.0));
        // Past the slop, the pinch claims the pointers.
        active(moved(1, 60.0, 150.0), 32.0);
        assert!(active(moved(2, 240.0, 150.0), 32.0));
        let cancel = |id| GestureInput::PointerCancel(GesturePointer { id, position: at(0.0, 0.0) });
        active(cancel(1), 48.0);
        assert!(!active(cancel(2), 48.0));
    });
}

#[test]
fn inputs_that_arent_finite_or_that_defer_a_decision_fail() {
    with_recognizer(GestureOptions::default(), |_, recognizer| {
        let nan_fling = GestureFling { zoom: f64::NAN, ..fling(at(0.0, 0.0)) };
        for (name, input) in [
            ("a delta's zoom", GestureInput::Delta(GestureDelta { zoom: f64::NAN, ..delta() })),
            ("a delta's anchor", GestureInput::Delta(GestureDelta { anchor: Some(at(f64::NAN, 0.0)), ..delta() })),
            ("a pointer's position", down(1, f64::INFINITY, 0.0, GestureDragAction::Pan)),
            ("a fling's zoom", GestureInput::DeltaEnd(GestureDeltaEnd { fling: Some(nan_fling) })),
            ("a decision that defers", decision(1, GestureDragAction::Defer)),
        ] {
            let error = recognizer.handle_input(input, 0.0).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidArgument, "{name}: {error}");
        }
        assert_eq!(recognizer.handle_input(moved(1, 0.0, 0.0), f64::NAN).unwrap_err().kind, ErrorKind::InvalidArgument);
        assert_eq!(recognizer.tick(f64::INFINITY).unwrap_err().kind, ErrorKind::InvalidArgument);
    });
}
