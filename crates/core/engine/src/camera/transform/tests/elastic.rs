use approx::assert_abs_diff_eq;

use super::*;
use crate::camera::{AnchoredMomentum, BearingLimit, CameraDelta, CameraElasticity, GesturePhase, PitchLimit};

#[test]
fn zoom_rubber_band_is_invertible_preserves_anchor_and_springs_back() {
    let mut transform = sized(512, 512);
    limit(&mut transform, |limits| {
        limits.min_zoom = 4.0;
        limits.max_zoom = 10.0;
    })
    .unwrap();
    transform.jump_to(&CameraOptions { center: Some(ll(0.0, 0.0)), zoom: Some(10.0), ..Default::default() });
    let start = start_clock(&mut transform);
    let anchor = sc(160.0, 140.0);
    let anchor_y_up = sc(anchor.x, 512.0 - anchor.y);
    let anchor_ll = transform.view().screen_coordinate_to_lat_lng(&anchor_y_up, WrapMode::Unwrapped).unwrap();

    // Pinch past max_zoom around anchor: rubber-bands inside (10.0, 10.75) and
    // holds anchor_ll under anchor.
    transform
        .apply_camera_delta(&CameraDelta {
            scale: Some(2.0), // +1.0 zoom raw pull
            anchor: Some(anchor),
            phase: GesturePhase::Begin,
            ..Default::default()
        })
        .unwrap();
    let overscrolled = transform.view().zoom();
    assert!(overscrolled > 10.2 && overscrolled < 10.75, "expected rubber-banded zoom, got {overscrolled}");
    assert!(transform.view().map_view(1.0).to_state().is_ok());
    let under_during = transform.view().screen_coordinate_to_lat_lng(&anchor_y_up, WrapMode::Unwrapped).unwrap();
    assert_abs_diff_eq!(under_during.latitude(), anchor_ll.latitude(), epsilon = 1e-4);
    assert_abs_diff_eq!(under_during.longitude(), anchor_ll.longitude(), epsilon = 1e-4);

    // Pull back by -0.5 raw zoom -> moves smoothly back toward 10.0 without dead zone.
    transform
        .apply_camera_delta(&CameraDelta {
            scale: Some(2.0f64.powf(-0.5)),
            anchor: Some(anchor),
            phase: GesturePhase::Update,
            ..Default::default()
        })
        .unwrap();
    let pulled_back = transform.view().zoom();
    assert!(pulled_back > 10.0 && pulled_back < overscrolled, "got {pulled_back} vs {overscrolled}");

    // Release -> springs smoothly back to 10.0 while keeping anchor pinned and
    // gesture in progress until settled.
    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();
    assert!(transform.is_gesture_in_progress());
    assert!(transform.in_transition());

    run_to(&mut transform, start, 0.08);
    let mid = transform.view().zoom();
    assert!(mid > 10.0 && mid < pulled_back, "expected mid-spring decay, got {mid}");
    let under_mid = transform.view().screen_coordinate_to_lat_lng(&anchor_y_up, WrapMode::Unwrapped).unwrap();
    assert_abs_diff_eq!(under_mid.latitude(), anchor_ll.latitude(), epsilon = 1e-4);
    assert_abs_diff_eq!(under_mid.longitude(), anchor_ll.longitude(), epsilon = 1e-4);

    run_to_end(&mut transform, start);
    assert_abs_diff_eq!(transform.view().zoom(), 10.0, epsilon = 1e-6);
    assert!(!transform.in_transition());
    assert!(!transform.is_gesture_in_progress());
    let under_end = transform.view().screen_coordinate_to_lat_lng(&anchor_y_up, WrapMode::Unwrapped).unwrap();
    assert_abs_diff_eq!(under_end.latitude(), anchor_ll.latitude(), epsilon = 1e-4);
    assert_abs_diff_eq!(under_end.longitude(), anchor_ll.longitude(), epsilon = 1e-4);

    // Lower bound: rubber-band below min_zoom = 4.0 and spring back on Cancel.
    transform.jump_to(&CameraOptions { zoom: Some(4.0), ..Default::default() });
    let cancel_start = start_clock(&mut transform);
    transform
        .apply_camera_delta(&CameraDelta {
            scale: Some(0.5), // -1.0 zoom raw pull
            phase: GesturePhase::Begin,
            ..Default::default()
        })
        .unwrap();
    let under_min = transform.view().zoom();
    assert!(under_min < 3.8 && under_min > 3.25, "expected rubber-band below min_zoom, got {under_min}");
    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::Cancel, ..Default::default() }).unwrap();
    assert!(transform.in_transition());
    run_to_end(&mut transform, cancel_start);
    assert_abs_diff_eq!(transform.view().zoom(), 4.0, epsilon = 1e-6);
}

#[test]
fn mid_bounce_catch_resumes_with_zero_jump() {
    let mut transform = sized(512, 512);
    limit(&mut transform, |limits| limits.max_zoom = 10.0).unwrap();
    transform.jump_to(&CameraOptions { center: Some(ll(37.77, -122.42)), zoom: Some(10.0), ..Default::default() });
    let start = start_clock(&mut transform);
    let anchor = sc(384.0, 160.0);
    let anchored_ground = transform.screen_coordinate_to_lat_lng(&anchor, WrapMode::Unwrapped).unwrap();

    transform
        .apply_camera_delta(&CameraDelta {
            scale: Some(4.0),
            anchor: Some(anchor),
            phase: GesturePhase::Begin,
            ..Default::default()
        })
        .unwrap();
    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();

    // Advance partway through the spring-back, then catch with an empty Begin
    // and lift without moving: the carried anchor must hold the ground steady.
    run_to(&mut transform, start, 0.06);
    let caught = transform.view().zoom();
    assert!(caught > 10.05 && caught < 10.75, "expected mid-bounce zoom, got {caught}");

    transform.frame_clock().hold(Some(start + Duration::from_millis(60)));
    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::Begin, ..Default::default() }).unwrap();
    assert_abs_diff_eq!(transform.view().zoom(), caught, epsilon = 1e-6);
    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();
    run_to(&mut transform, start + Duration::from_millis(60), 0.04);
    let after_re_release = transform.lat_lng_to_screen_coordinate(&anchored_ground);
    assert!(
        (after_re_release.x - anchor.x).hypot(after_re_release.y - anchor.y) < 1.0,
        "caught spring lost anchor on lift: expected {anchor:?}, got {after_re_release:?}"
    );

    // Catch again mid-bounce, pull further smoothly, and release to settle at 10.0.
    let caught_again = transform.view().zoom();
    let t_second = start + Duration::from_millis(100);
    transform.frame_clock().hold(Some(t_second));
    transform
        .apply_camera_delta(&CameraDelta {
            scale: Some(1.0),
            anchor: Some(anchor),
            phase: GesturePhase::Begin,
            ..Default::default()
        })
        .unwrap();
    assert_abs_diff_eq!(transform.view().zoom(), caught_again, epsilon = 1e-6);

    transform
        .apply_camera_delta(&CameraDelta {
            scale: Some(2.0f64.powf(0.5)),
            anchor: Some(anchor),
            phase: GesturePhase::Update,
            ..Default::default()
        })
        .unwrap();
    let pulled = transform.view().zoom();
    assert!(pulled > caught_again && pulled < 10.75, "expected smooth continuation above {caught_again}, got {pulled}");

    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();
    run_to_end(&mut transform, t_second);
    assert_abs_diff_eq!(transform.view().zoom(), 10.0, epsilon = 1e-6);
    let landed = transform.lat_lng_to_screen_coordinate(&anchored_ground);
    assert!(
        (landed.x - anchor.x).hypot(landed.y - anchor.y) < 1.0,
        "resumed spring drifted from anchor: expected {anchor:?}, got {landed:?}"
    );
}

#[test]
fn pitch_rubber_band_respects_physical_cap_and_springs_back() {
    let mut transform = sized(512, 512);
    limit(&mut transform, |limits| {
        limits.min_pitch = 10.0_f64.to_radians();
        limits.max_pitch = PitchLimit::Fixed(82.0_f64.to_radians());
    })
    .unwrap();
    transform.jump_to(&CameraOptions { zoom: Some(16.0), pitch: Some(82.0), ..Default::default() });
    let start = start_clock(&mut transform);

    // Extreme tilt past 82° must stay strictly below the 88° Envelope 1 cap.
    transform
        .apply_camera_delta(&CameraDelta { pitch: Some(50.0), phase: GesturePhase::Begin, ..Default::default() })
        .unwrap();
    let pitched = pitch_degrees(&transform);
    assert!(pitched > 82.0 && pitched < 88.0, "expected elastic pitch in (82, 88), got {pitched}");
    assert!(transform.view().map_view(1.0).to_state().is_ok());

    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();
    run_to_end(&mut transform, start);
    assert_abs_diff_eq!(pitch_degrees(&transform), 82.0, epsilon = 1e-5);

    // Lower pitch limit: tilt below min_pitch = 10° stays >= 0° and springs back.
    transform.jump_to(&CameraOptions { zoom: Some(16.0), pitch: Some(10.0), ..Default::default() });
    let low_start = start_clock(&mut transform);
    transform
        .apply_camera_delta(&CameraDelta { pitch: Some(-30.0), phase: GesturePhase::Begin, ..Default::default() })
        .unwrap();
    let low_pitch = pitch_degrees(&transform);
    assert!((0.0..10.0).contains(&low_pitch), "expected elastic pitch in [0, 10), got {low_pitch}");
    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();
    run_to_end(&mut transform, low_start);
    assert_abs_diff_eq!(pitch_degrees(&transform), 10.0, epsilon = 1e-5);
}

#[test]
fn locked_bearing_rubber_bands_and_springs_back_to_lock() {
    let mut transform = sized(512, 512);
    limit(&mut transform, |limits| limits.bearing = BearingLimit::NORTH_UP).unwrap();
    transform.jump_to(&CameraOptions { zoom: Some(4.0), bearing: Some(0.0), ..Default::default() });
    let start = start_clock(&mut transform);

    // Twisting against north-up resists inside (0°, 15°).
    transform
        .apply_camera_delta(&CameraDelta { bearing: Some(25.0), phase: GesturePhase::Begin, ..Default::default() })
        .unwrap();
    let twisted = bearing_degrees(&transform);
    assert!(twisted > 3.0 && twisted < 15.0, "expected rubber-banded bearing, got {twisted}");

    // Twisting back across zero enters negative overscroll smoothly.
    transform
        .apply_camera_delta(&CameraDelta { bearing: Some(-40.0), phase: GesturePhase::Update, ..Default::default() })
        .unwrap();
    let reversed = bearing_degrees(&transform);
    assert!(reversed < -2.0 && reversed > -15.0, "expected negative rubber-band, got {reversed}");

    // Release springs cleanly back to 0°.
    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();
    assert!(transform.in_transition());
    run_to_end(&mut transform, start);
    assert_abs_diff_eq!(bearing_degrees(&transform), 0.0, epsilon = 1e-5);
    assert!(!transform.in_transition());
}

#[test]
fn momentum_wall_hit_cushions_zoom_and_pitch_and_settles_at_limit() {
    let mut transform = sized(512, 512);
    limit(&mut transform, |limits| {
        limits.max_zoom = 10.0;
        limits.max_pitch = PitchLimit::Fixed(60.0_f64.to_radians());
    })
    .unwrap();
    transform.jump_to(&CameraOptions { zoom: Some(9.8), pitch: Some(58.0), ..Default::default() });
    let start = start_clock(&mut transform);

    let anchor = sc(380.0, 320.0);
    let momentum = CameraMomentum {
        zoom: AnchoredMomentum {
            glide: Some(MomentumGlide {
                velocity: 6.0,
                decay: MomentumDecay {
                    model: MomentumDecayModel::Friction { half_life: Duration::from_millis(200), stop_speed: 0.05 },
                    max_distance: 4.0,
                    ..MomentumDecay::DEFAULT
                },
            }),
            anchor: Some(anchor),
            ..Default::default()
        },
        pitch: AnchoredMomentum {
            glide: Some(MomentumGlide {
                velocity: 90.0,
                decay: MomentumDecay {
                    model: MomentumDecayModel::Friction { half_life: Duration::from_millis(200), stop_speed: 1.0 },
                    max_distance: 40.0,
                    ..MomentumDecay::DEFAULT
                },
            }),
            anchor: Some(anchor),
            ..Default::default()
        },
        ..Default::default()
    };

    transform
        .apply_camera_delta(&CameraDelta { phase: GesturePhase::End, momentum: Some(momentum), ..Default::default() })
        .unwrap();

    let mut max_seen_zoom = 0.0_f64;
    let mut max_seen_pitch = 0.0_f64;
    for step in 1..=40 {
        run_to(&mut transform, start, f64::from(step) * 0.02);
        max_seen_zoom = max_seen_zoom.max(transform.view().zoom());
        max_seen_pitch = max_seen_pitch.max(pitch_degrees(&transform));
        assert!(transform.view().map_view(1.0).to_state().is_ok());
    }
    assert!(max_seen_zoom > 10.01 && max_seen_zoom < 10.75, "expected zoom wall cushion, got peak {max_seen_zoom}");
    assert!(max_seen_pitch > 60.2 && max_seen_pitch < 72.0, "expected pitch wall cushion, got peak {max_seen_pitch}");

    run_to_end(&mut transform, start);
    assert_abs_diff_eq!(transform.view().zoom(), 10.0, epsilon = 1e-5);
    assert_abs_diff_eq!(pitch_degrees(&transform), 60.0, epsilon = 1e-5);
    assert!(!transform.in_transition());
    assert!(!transform.is_gesture_in_progress());
}

#[test]
fn programmatic_commands_cancel_elastic_spring_and_enforce_strict_limits() {
    let mut transform = sized(512, 512);
    limit(&mut transform, |limits| limits.max_zoom = 10.0).unwrap();
    transform.jump_to(&CameraOptions { zoom: Some(10.0), ..Default::default() });
    let start = start_clock(&mut transform);

    transform
        .apply_camera_delta(&CameraDelta { scale: Some(4.0), phase: GesturePhase::Begin, ..Default::default() })
        .unwrap();
    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();
    run_to(&mut transform, start, 0.03);
    assert!(transform.view().zoom() > 10.0);

    // Programmatic jump_to cancels the elastic spring and clamps strictly.
    transform.jump_to(&CameraOptions { zoom: Some(12.0), ..Default::default() });
    assert_abs_diff_eq!(transform.view().zoom(), 10.0, epsilon = 1e-9);
    assert!(!transform.in_transition());
}

#[test]
fn disabling_elasticity_restores_hard_walls() {
    let mut transform = sized(512, 512);
    limit(&mut transform, |limits| {
        limits.max_zoom = 10.0;
        limits.max_pitch = PitchLimit::Fixed(60.0_f64.to_radians());
        limits.bearing = BearingLimit::NORTH_UP;
        limits.elasticity = CameraElasticity::NONE;
    })
    .unwrap();
    transform.jump_to(&CameraOptions { zoom: Some(10.0), pitch: Some(60.0), bearing: Some(0.0), ..Default::default() });

    transform
        .apply_camera_delta(&CameraDelta {
            scale: Some(4.0),
            pitch: Some(20.0),
            bearing: Some(30.0),
            phase: GesturePhase::Begin,
            ..Default::default()
        })
        .unwrap();
    assert_abs_diff_eq!(transform.view().zoom(), 10.0, epsilon = 1e-9);
    assert_abs_diff_eq!(pitch_degrees(&transform), 60.0, epsilon = 1e-9);
    assert_abs_diff_eq!(bearing_degrees(&transform), 0.0, epsilon = 1e-9);
}

#[test]
fn elastic_pitch_spring_survives_concurrent_bearing_spin_and_north_snap() {
    use crate::camera::MomentumSnap;

    for (name, bearing_momentum) in [
        (
            "spinning bearing glide",
            AnchoredMomentum {
                glide: Some(MomentumGlide {
                    velocity: 60.0,
                    decay: MomentumDecay {
                        model: MomentumDecayModel::Friction { half_life: Duration::from_millis(200), stop_speed: 1.0 },
                        max_distance: 90.0,
                        ..MomentumDecay::DEFAULT
                    },
                }),
                anchor: Some(sc(256.0, 256.0)),
                snap: Some(MomentumSnap::BEARING),
            },
        ),
        (
            "timed north snap near zero bearing",
            AnchoredMomentum { glide: None, anchor: Some(sc(256.0, 256.0)), snap: Some(MomentumSnap::BEARING) },
        ),
        (
            "instant north snap near zero bearing",
            AnchoredMomentum {
                glide: None,
                anchor: None,
                snap: Some(MomentumSnap { spacing: 360.0, offset: 0.0, tolerance: 7.0, duration: Duration::ZERO }),
            },
        ),
    ] {
        let mut transform = sized(512, 512);
        limit(&mut transform, |limits| {
            limits.max_pitch = PitchLimit::Fixed(60.0_f64.to_radians());
        })
        .unwrap();
        transform.jump_to(&CameraOptions {
            zoom: Some(16.0),
            pitch: Some(60.0),
            bearing: Some(3.0),
            ..Default::default()
        });
        let start = start_clock(&mut transform);

        // Tilt past 60° while slightly rotating near 0° bearing so bearing is
        // eligible to glide/snap on release.
        transform
            .apply_camera_delta(&CameraDelta {
                pitch: Some(20.0),
                bearing: Some(1.0),
                anchor: Some(sc(256.0, 256.0)),
                phase: GesturePhase::Begin,
                ..Default::default()
            })
            .unwrap();
        let overscrolled = pitch_degrees(&transform);
        assert!(overscrolled > 64.0, "{name}: expected elastic pitch > 64°, got {overscrolled}");

        let momentum = CameraMomentum { bearing: bearing_momentum, ..Default::default() };
        transform
            .apply_camera_delta(&CameraDelta {
                phase: GesturePhase::End,
                momentum: Some(momentum),
                ..Default::default()
            })
            .unwrap();

        // Early frame (30 ms): pitch must still be springing back smoothly, NOT
        // snapped instantly to 60°.
        run_to(&mut transform, start, 0.03);
        let mid_pitch = pitch_degrees(&transform);
        assert!(
            mid_pitch > 61.5 && mid_pitch < overscrolled,
            "{name}: expected smooth spring-back at 30ms, got {mid_pitch} (from {overscrolled})"
        );

        run_to_end(&mut transform, start);
        assert_abs_diff_eq!(pitch_degrees(&transform), 60.0, epsilon = 1e-5);
        assert!(!transform.in_transition());
        assert!(!transform.is_gesture_in_progress());
    }
}

#[test]
fn elastic_zoom_spring_survives_concurrent_pan_momentum() {
    let mut transform = sized(512, 512);
    limit(&mut transform, |limits| limits.max_zoom = 10.0).unwrap();
    transform.jump_to(&CameraOptions { center: Some(ll(0.0, 0.0)), zoom: Some(10.0), ..Default::default() });
    let start = start_clock(&mut transform);

    transform
        .apply_camera_delta(&CameraDelta { scale: Some(4.0), phase: GesturePhase::Begin, ..Default::default() })
        .unwrap();
    let overscrolled = transform.view().zoom();
    assert!(overscrolled > 10.3);

    let momentum = CameraMomentum {
        pan: Some(MomentumGlide {
            velocity: sc(400.0, 0.0),
            decay: MomentumDecay {
                model: MomentumDecayModel::Friction { half_life: Duration::from_millis(200), stop_speed: 5.0 },
                max_distance: 400.0,
                ..MomentumDecay::DEFAULT
            },
        }),
        ..Default::default()
    };
    transform
        .apply_camera_delta(&CameraDelta { phase: GesturePhase::End, momentum: Some(momentum), ..Default::default() })
        .unwrap();

    // At 30ms, pan has moved center AND zoom is still smoothly springing back
    // (not snapped to 10.0 by step_pan).
    run_to(&mut transform, start, 0.03);
    assert!(transform.view().zoom() > 10.1, "expected smooth zoom spring, got {}", transform.view().zoom());
    assert!(
        center(&transform).longitude().abs() > 0.002,
        "expected pan momentum to keep gliding, got lon={}",
        center(&transform).longitude()
    );

    run_to_end(&mut transform, start);
    assert_abs_diff_eq!(transform.view().zoom(), 10.0, epsilon = 1e-5);
}

#[test]
fn mid_bounce_pitch_catch_survives_bearing_only_drag() {
    let mut transform = sized(512, 512);
    limit(&mut transform, |limits| limits.max_pitch = PitchLimit::Fixed(60.0_f64.to_radians())).unwrap();
    transform.jump_to(&CameraOptions {
        zoom: Some(16.0),
        pitch: Some(60.0),
        bearing: Some(20.0),
        ..Default::default()
    });
    let start = start_clock(&mut transform);

    transform
        .apply_camera_delta(&CameraDelta { pitch: Some(20.0), phase: GesturePhase::Begin, ..Default::default() })
        .unwrap();
    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();

    run_to(&mut transform, start, 0.04);
    let caught_pitch = pitch_degrees(&transform);
    assert!(caught_pitch > 62.0);

    // Grab mid-bounce and rotate ONLY bearing (no pitch delta): must not snap
    // pitch back to 60°.
    transform.frame_clock().hold(Some(start + Duration::from_millis(40)));
    transform
        .apply_camera_delta(&CameraDelta { bearing: Some(10.0), phase: GesturePhase::Begin, ..Default::default() })
        .unwrap();
    assert_abs_diff_eq!(pitch_degrees(&transform), caught_pitch, epsilon = 1e-4);
    assert_abs_diff_eq!(bearing_degrees(&transform), 30.0, epsilon = 1e-4);

    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();
    run_to_end(&mut transform, start + Duration::from_millis(40));
    assert_abs_diff_eq!(pitch_degrees(&transform), 60.0, epsilon = 1e-5);
}

#[test]
fn screen_bounds_tighter_than_max_zoom_do_not_panic_on_zoom_delta() {
    let mut transform = sized(512, 512);
    limit(&mut transform, |limits| {
        limits.constrain_mode = ConstrainMode::Screen;
        limits.max_zoom = 4.0;
        limits.bounds = Some(mln_style::geo::LatLngBounds::hull(ll(37.7, -122.5), ll(37.8, -122.4)));
    })
    .unwrap();
    transform.jump_to(&CameraOptions { center: Some(ll(37.75, -122.45)), zoom: Some(4.0), ..Default::default() });
    let _start = start_clock(&mut transform);

    transform
        .apply_camera_delta(&CameraDelta { scale: Some(0.5), phase: GesturePhase::Begin, ..Default::default() })
        .unwrap();
    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();
    assert!(transform.view().zoom() <= 4.0 + 1e-6);
}

#[test]
fn sub_epsilon_elastic_release_ends_gesture_synchronously() {
    let mut transform = sized(512, 512);
    limit(&mut transform, |limits| limits.max_zoom = 10.0).unwrap();
    transform.jump_to(&CameraOptions { zoom: Some(10.0), ..Default::default() });
    let _start = start_clock(&mut transform);

    transform
        .apply_camera_delta(&CameraDelta {
            scale: Some(2.0f64.powf(0.001)),
            phase: GesturePhase::Begin,
            ..Default::default()
        })
        .unwrap();
    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();

    assert!(!transform.in_transition());
    assert!(!transform.is_gesture_in_progress());
    assert_abs_diff_eq!(transform.view().zoom(), 10.0, epsilon = 1e-6);
}

#[test]
fn globe_pan_toward_equator_respects_max_zoom() {
    let mut transform = sized(512, 512);
    transform.set_projection(ViewProjection::vertical_perspective());
    limit(&mut transform, |limits| {
        limits.max_zoom = 4.0;
        limits.elasticity.zoom = crate::camera::AxisElasticity::NONE;
    })
    .unwrap();
    transform.jump_to(&CameraOptions { center: Some(ll(60.0, 0.0)), zoom: Some(3.8), ..Default::default() });
    let _start = start_clock(&mut transform);

    transform
        .apply_camera_delta(&CameraDelta {
            offset: Some(sc(0.0, -120.0)),
            phase: GesturePhase::Begin,
            ..Default::default()
        })
        .unwrap();
    assert!(
        transform.view().zoom() <= 4.0 + 1e-6,
        "ordinary globe pan pushed zoom past max_zoom: {}",
        transform.view().zoom()
    );
}

#[test]
fn cancel_after_off_center_pull_springs_back_around_pull_anchor() {
    let mut transform = sized(512, 512);
    limit(&mut transform, |limits| limits.max_zoom = 10.0).unwrap();
    transform.jump_to(&CameraOptions { center: Some(ll(37.77, -122.42)), zoom: Some(10.0), ..Default::default() });
    let start = start_clock(&mut transform);
    let anchor = sc(384.0, 160.0);
    let anchored_ground = transform.screen_coordinate_to_lat_lng(&anchor, WrapMode::Unwrapped).unwrap();

    transform
        .apply_camera_delta(&CameraDelta {
            scale: Some(4.0),
            anchor: Some(anchor),
            phase: GesturePhase::Begin,
            ..Default::default()
        })
        .unwrap();
    transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::Cancel, ..Default::default() }).unwrap();
    run_to_end(&mut transform, start);

    assert_abs_diff_eq!(transform.view().zoom(), 10.0, epsilon = 1e-6);
    let landed = transform.lat_lng_to_screen_coordinate(&anchored_ground);
    assert!(
        (landed.x - anchor.x).hypot(landed.y - anchor.y) < 1.0,
        "cancel lost pull anchor: expected {anchor:?}, got {landed:?}"
    );
}

#[test]
fn pitched_near_horizon_catch_and_lift_preserves_conditioned_pivot() {
    let near_horizon = sc(256.0, 140.0);
    let setup = || {
        let mut transform = sized(512, 512);
        limit(&mut transform, |limits| {
            limits.max_zoom = 10.0;
            limits.max_pitch = PitchLimit::Fixed(75.0_f64.to_radians());
            limits.bearing = BearingLimit::NORTH_UP;
            limits.elasticity.bearing = crate::camera::AxisElasticity::NONE;
        })
        .unwrap();
        transform.jump_to(&CameraOptions {
            center: Some(ll(37.77, -122.42)),
            zoom: Some(10.0),
            pitch: Some(75.0),
            ..Default::default()
        });
        let start = start_clock(&mut transform);
        transform
            .apply_camera_delta(&CameraDelta {
                scale: Some(4.0),
                anchor: Some(near_horizon),
                phase: GesturePhase::Begin,
                ..Default::default()
            })
            .unwrap();
        let pulled_center = center(&transform);
        transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();
        (transform, start, pulled_center)
    };

    let (mut uninterrupted, u_start, _) = setup();
    run_to_end(&mut uninterrupted, u_start);
    let expected_center = center(&uninterrupted);

    for catch_delta in [
        CameraDelta { phase: GesturePhase::Begin, ..Default::default() },
        CameraDelta { scale: Some(1.0), anchor: Some(near_horizon), phase: GesturePhase::Begin, ..Default::default() },
        CameraDelta { scale: Some(1.0), phase: GesturePhase::Begin, ..Default::default() },
        CameraDelta { bearing: Some(15.0), phase: GesturePhase::Begin, ..Default::default() },
        CameraDelta {
            pitch: Some(0.0),
            animation: AnimationOptions { duration: Some(Duration::from_millis(200)), ..Default::default() },
            phase: GesturePhase::Begin,
            ..Default::default()
        },
    ] {
        let (mut transform, start, pulled_center) = setup();
        run_to(&mut transform, start, 0.06);
        transform.frame_clock().hold(Some(start + Duration::from_millis(60)));
        transform.apply_camera_delta(&catch_delta).unwrap();
        transform.apply_camera_delta(&CameraDelta { phase: GesturePhase::End, ..Default::default() }).unwrap();
        run_to_end(&mut transform, start + Duration::from_millis(60));

        assert_ne!(pulled_center, expected_center);
        assert_abs_diff_eq!(center(&transform).latitude(), expected_center.latitude(), epsilon = 1e-4);
        assert_abs_diff_eq!(center(&transform).longitude(), expected_center.longitude(), epsilon = 1e-4);
    }
}
