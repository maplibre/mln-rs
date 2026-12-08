// The public API of mln-rs's TypeScript binding: the declarations of the `@maplibre/native` package, which
// tools/binding-gen generates from ffi/runtime/api.json and the package's handwritten entries
// (`mise run generate:bindings`). Do not edit.

// ---- errors ----

/**
 * What kind of error a call, its promise or a stream failed with, which a
 * {@link MapLibreError} names:
 *
 * - `"invalid-argument"`: An argument is invalid, such as malformed JSON or a
 *   value out of range.
 * - `"invalid-state"`: The call doesn't fit the current state, such as adding a
 *   layer to a style that hasn't loaded.
 * - `"wrong-thread"`: A thread-bound method was called from another thread than
 *   the one that its object belongs to.
 * - `"unsupported"`: The platform, the build or the render target lacks the
 *   feature.
 * - `"failed"`: The library or the platform hit an error, such as a malformed
 *   tile or a failed graphics driver call.
 * - `"cancelled"`: The work stopped before it finished, such as when its owner
 *   went away.
 * - `"busy"`: Another call is still using the same object.
 * - `"target-lost"`: The render target can't be drawn to anymore.
 * - `"not-found"`: Nothing has the given ID.
 * - `"already-exists"`: Something already has the given ID.
 * - `"stream-overflow"`: A stream that can't drop items held as many as it can,
 *   because its consumer fell behind, which ended the stream.
 */
export type ErrorKind =
  | "invalid-argument"
  | "invalid-state"
  | "wrong-thread"
  | "unsupported"
  | "failed"
  | "cancelled"
  | "busy"
  | "target-lost"
  | "not-found"
  | "already-exists"
  | "stream-overflow";

/**
 * An error of the library, or of a value that it can't take, with its
 * {@link ErrorKind}.
 */
export declare class MapLibreError extends Error {
  /** What kind of error it is. */
  readonly kind: ErrorKind;
  constructor(message: string, kind: ErrorKind, options?: ErrorOptions);
}

// ---- camera ----

// Move the camera, and set how the map shows and limits its view.

/** How a camera change animates. */
export interface AnimationOptions {
  /** How long the change takes, in milliseconds. */
  readonly durationMs?: number;
  /**
   * The average speed of a {@link CameraUpdateMode | fly}, in screens per
   * second. A {@link AnimationOptions.durationMs | duration} overrides it.
   */
  readonly velocity?: number;
  /** The zoom level at the peak of a {@link CameraUpdateMode | fly}. */
  readonly minZoom?: number;
  /**
   * The longest a {@link CameraUpdateMode | fly} may take, in milliseconds. A
   * fly whose duration, set or derived from the {@link
   * AnimationOptions.velocity | velocity}, is longer moves the camera at once
   * instead, and so does one too slow for the library to time, without it.
   * Other changes ignore it.
   */
  readonly maxDurationMs?: number;
  /** The timing curve of the change. */
  readonly easing?: UnitBezier;
  /**
   * An ID that {@link Map.cancelCameraTransitionsWithId} cancels the change by.
   * Several changes can share one.
   */
  readonly transitionId?: bigint;
}

/**
 * How a camera command moves the camera.
 *
 * - `"jump"`: Moves the camera at once, whatever the animation's duration.
 * - `"ease"`: Animates the camera straight to the target.
 * - `"fly"`: Zooms out, travels to the target, and zooms back in.
 */
export type CameraUpdateMode = "jump" | "ease" | "fly";

/**
 * How a camera change ended.
 *
 * A change that ends in more than one way reports `"cancelled"` if any of it
 * was cancelled, and otherwise `"replaced"` if any of it was replaced.
 *
 * - `"completed"`: The camera finished the change.
 * - `"cancelled"`: {@link Map.cancelCameraTransitions}, {@link
 *   Map.cancelCameraTransitionsWithId}, a gesture that a gesture recognizer
 *   begins or cancels, {@link Map.setFreeCameraOptions}, or a resize that moved
 *   the camera back inside its bounds stopped the change.
 * - `"closed"`: The map was released before the change ended.
 * - `"replaced"`: A later camera change set every field that a part of the
 *   change was still animating, so that part stopped. Its other parts keep
 *   animating, and the change reports this outcome when they end, unless one
 *   was cancelled.
 */
export type CameraTransitionOutcome =
  | "completed"
  | "cancelled"
  | "closed"
  | "replaced";

/** The end of a camera change, which the change's command completes with. */
export interface CameraTransitionEnd {
  readonly outcome: CameraTransitionOutcome;
  /**
   * The generation of the first map snapshot that shows where the change left
   * the camera, or 0 when the map was released first.
   */
  readonly generation: bigint;
}

/** A change to the camera from where it is now. */
export interface CameraDelta {
  /** Moves the map's content this far on the screen, as a drag does. */
  readonly offset?: ScreenPoint;
  /** Multiplies the map's scale. 2 zooms in by one level. */
  readonly scale?: number;
  /** Degrees to add to the bearing. */
  readonly bearing?: number;
  /** Degrees to add to the pitch. */
  readonly pitch?: number;
  /**
   * The screen point that the {@link CameraDelta.scale | scale}, {@link
   * CameraDelta.bearing | bearing}, and {@link CameraDelta.pitch | pitch} keep
   * in place. It needs one of them, and it combines with an {@link
   * CameraDelta.offset | offset} only in a change without a duration.
   */
  readonly anchor?: ScreenPoint;
}

/**
 * Options for finding the camera that fits an area.
 *
 * The area fits inside the view inset by the camera's padding and by the {@link
 * CameraFitOptions.margin | margin}. Together, the left and right insets must
 * add up to less than the map's width, and the top and bottom to less than its
 * height.
 */
export interface CameraFitOptions {
  /**
   * Space to leave between the area and each edge of the padded view. Without
   * it, none. An uneven margin moves the area off the camera's center.
   */
  readonly margin?: EdgeInsets;
  /**
   * The camera's padding. Without it, the camera keeps the padding that the
   * map's camera animations head for, or else the map's padding.
   */
  readonly padding?: EdgeInsets;
  /** The rotation from north, in degrees. Without it, the map's. */
  readonly bearing?: number;
  /** The tilt toward the horizon, in degrees. Without it, the map's. */
  readonly pitch?: number;
  /**
   * The highest zoom that the fit may choose, as for an area too small to fill
   * the view. Without it, the map's maximum zoom.
   */
  readonly maxZoom?: number;
}

/** Limits on the camera, for {@link Map.setBounds}. */
export interface BoundOptions {
  /** The area that the camera's center stays within. */
  readonly bounds?: LatLngBounds;
  readonly minZoom?: number;
  readonly maxZoom?: number;
  /** The lowest pitch, in degrees. */
  readonly minPitch?: number;
  /** The highest pitch, in degrees. */
  readonly maxPitch?: number;
  /**
   * Whether to remove the area that limits the camera's center, which can't be
   * combined with {@link BoundOptions.bounds | bounds}. False changes nothing.
   */
  readonly unbounded?: boolean;
}

/** The camera's position and orientation in three dimensions. */
export interface FreeCameraOptions {
  /**
   * The camera's position in the map's world, which is 1 wide: (0, 0) is its
   * northwest corner and (1, 1) its southeast corner. `z` is the altitude in
   * the same units.
   *
   * On a Mercator map these are Web Mercator units. When the map's style
   * projection is a registered one, such as `identity`, they are that
   * projection's, as a frame's world coordinates are: (0, 0) is the top-left
   * corner of its tile 0/0/0, (1, 1) is its bottom-right corner, and `z` counts
   * the projection's units as meters.
   */
  readonly position?: Vec3;
  /**
   * The camera's rotation from looking straight down with north at the top of
   * the screen.
   */
  readonly orientation?: Quaternion;
}

/** Settings that skew the map or draw it without perspective. */
export interface ProjectionModeOptions {
  /** Whether the map draws without perspective. */
  readonly axonometric?: boolean;
  readonly xSkew?: number;
  readonly ySkew?: number;
}

/** How the map orients and constrains its view. */
export interface MapViewportOptions {
  readonly northOrientation?: NorthOrientation;
  readonly constrainMode?: ConstrainMode;
  readonly frustumOffset?: EdgeInsets;
  /**
   * Whether the camera's center stands on the terrain, in place of the center
   * altitude it's given, the style's included. On at first.
   */
  readonly centerClampedToGround?: boolean;
  /**
   * Whether drags and zooms on a globe turn the bearing to keep the planet's
   * orientation, which lets a drag carry the camera over a pole. Off at first.
   */
  readonly globeFreeBearing?: boolean;
}

/**
 * How the map picks the tiles to load.
 *
 * The level of detail lowers away from the camera, so the map loads fewer tiles
 * when the pitch is high.
 */
export interface MapTileOptions {
  /**
   * How many zoom levels lower the map also loads tiles for, so it can show a
   * coarse map while the current tiles load, up to 255. 0 loads only the
   * current tiles.
   */
  readonly prefetchZoomDelta?: number;
  /** The radius around the view point, in tiles, that keeps full detail. */
  readonly lodMinRadius?: number;
  /** Scales the distance to the view point. Above 1 lowers the detail. */
  readonly lodScale?: number;
  /** The pitch, in degrees, above which the map lowers the detail. */
  readonly lodPitchThreshold?: number;
  /** Zoom levels to add for picking the detail. Below 0 loads fewer tiles. */
  readonly lodZoomShift?: number;
  /**
   * `"distance"` ignores the {@link MapTileOptions.lodMinRadius | minimum
   * radius}.
   */
  readonly lodMode?: TileLodMode;
}

/** A map's camera, with the snapshot generation that it matches. */
export interface CameraQueryResult {
  readonly generation: bigint;
  readonly camera: Camera;
}

/** The functions of the camera module. */
export declare const camera: {
  /**
   * Computes the camera that shows exactly one tile on a square map.
   *
   * Jump a map in `"tile"` to the camera to render the tile, where
   * `logicalSize` is the map's size. The camera centers the tile, zooms until
   * the tile fills the map, and looks straight down with north up and no
   * padding. The map keeps its camera within its zoom limits, so for a deep
   * tile, raise the maximum zoom past the camera's with {@link Map.setBounds}.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when
   *   `logicalSize` isn't square, or is wider than 512 pixels. For denser
   *   tiles, raise the map's scale factor instead.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the tile's
   *   column or row isn't less than 2 to the power of its zoom level, or when
   *   the tile can't fill the map at a zoom from 0 to 25.5, as for tile 0/0/0
   *   on a 256-pixel map.
   */
  forTile(tile: CanonicalTileId, logicalSize: LogicalSize): CameraOptions;
};

// ---- gesture ----

// Recognize gestures from a host's input, and move a map's camera with them.

/** The most events that one input or tick reports. */
export declare const GESTURE_RESULT_EVENT_CAPACITY = 4;

/**
 * How a part's glide unfolds from its release speed.
 *
 * - `"friction"`: The speed halves every {@link MomentumDecay.halfLifeMs |
 *   half-life}, until it drops to the {@link MomentumDecay.stopSpeed | stop
 *   speed}. `UIScrollView`'s normal deceleration is a half-life of 346 ms, and
 *   its fast deceleration 69 ms.
 * - `"curve"`: The glide lasts the {@link MomentumDecay.durationMs | duration}
 *   × (speed / {@link MomentumDecay.referenceSpeed | reference speed}) to the
 *   power of the {@link MomentumDecay.durationExponent | exponent}, and follows
 *   the {@link MomentumDecay.easing | easing}, starting at the release speed.
 *   Its defaults are Android's `OverScroller` fling, in its density-independent
 *   pixels: a reference speed of 1000, 555.182 ms, an exponent of 0.7362676,
 *   the curve (0.175, 0.5, 0.35, 1), a minimum speed of 50 and a maximum of
 *   8000.
 */
export type MomentumDecayModel = "friction" | "curve";

/**
 * How one part of a gesture glides after release.
 *
 * Speeds and distances are in the part's unit: logical pixels for pan, zoom
 * levels for zoom, and degrees for bearing and pitch, with speeds per second. A
 * setting that isn't given keeps its current value. A new {@link
 * MomentumDecay.model | model} starts from its defaults: friction from the
 * part's, which {@link GestureOptions} lists, and a curve from Android's fling.
 * Settings of the other model are an error. The minimum speed is finite and not
 * negative, the duration exponent finite and above -1, and every other number
 * positive; the maximums may be infinite.
 */
export interface MomentumDecay {
  readonly model?: MomentumDecayModel;
  /** For `"friction"`, in milliseconds. */
  readonly halfLifeMs?: number;
  /** For `"friction"`, the speed at which it ends. */
  readonly stopSpeed?: number;
  /** For `"curve"`, the speed that lasts the duration. */
  readonly referenceSpeed?: number;
  /** For `"curve"`, in milliseconds. */
  readonly durationMs?: number;
  /** For `"curve"`, how the duration grows with the speed. */
  readonly durationExponent?: number;
  /**
   * For `"curve"`, the share of the glide covered over the share of its
   * duration. Its control points are between 0 and 1, and `x1` and `y1` above
   * 0, so the glide starts moving and never passes its end.
   */
  readonly easing?: UnitBezier;
  /** A slower release doesn't glide. */
  readonly minSpeed?: number;
  /** A faster release counts as this. */
  readonly maxSpeed?: number;
  /**
   * The farthest the part glides. A release that would glide farther counts as
   * the speed that glides this far.
   */
  readonly maxDistance?: number;
}

/**
 * Where a part settles after a gesture that changed it.
 *
 * The targets are every {@link MomentumSnap.spacing | spacing} from the {@link
 * MomentumSnap.offset | offset}, in the part's unit. Bearing targets lie within
 * one turn from the offset, and the bearing takes the shorter way around to the
 * nearest. Once the part's glide ends, or right away when it has none, the part
 * eases to the nearest target if it is within the {@link MomentumSnap.tolerance
 * | tolerance} of it, and otherwise stays where it is. A setting that isn't
 * given keeps its current value.
 */
export interface MomentumSnap {
  /** Positive. */
  readonly spacing?: number;
  /** Finite. */
  readonly offset?: number;
  /** Not negative. */
  readonly tolerance?: number;
  /** In milliseconds. Zero settles without easing. */
  readonly durationMs?: number;
}

/**
 * Values every {@link GestureNotch.spacing | spacing} from the {@link
 * GestureNotch.offset | offset}, in the part's unit, that report a {@link
 * GestureEvent | notch} as a gesture moves the part to or across one, for the
 * host to play as haptic feedback. Bearing notches lie within one turn from the
 * offset.
 */
export interface GestureNotch {
  /** Positive. */
  readonly spacing: number;
  /** Finite. */
  readonly offset: number;
  /** The host's name for the feedback, which the notch's events carry. */
  readonly kind: number;
}

/**
 * The point that a gesture's zoom or rotation holds in place.
 *
 * - `"focal-point"`: The gesture's focal point: pointer position, pinch
 *   midpoint, or press.
 * - `"camera-center"`: The camera's center, which the viewport's padding
 *   offsets.
 */
export type GestureAnchor = "focal-point" | "camera-center";

/** How gestures move the map's content. */
export interface GesturePanOptions {
  /** Whether gestures pan: drags, two fingers moving together, and deltas. */
  readonly enabled?: boolean;
  /** Whether a release glides on. */
  readonly glides?: boolean;
  /** How a release glides, which turns gliding on. */
  readonly momentum?: MomentumDecay;
}

/** How gestures move the zoom, the bearing, or the pitch. */
export interface GestureAxisOptions {
  /** Whether gestures move the part. */
  readonly enabled?: boolean;
  /** Whether a release glides on. */
  readonly glides?: boolean;
  /** How a release glides, which turns gliding on. */
  readonly momentum?: MomentumDecay;
  /** Whether the part settles once its glide ends. */
  readonly snaps?: boolean;
  /**
   * Where the part settles, which turns settling on unless the option of
   * whether it snaps turns it off.
   */
  readonly snap?: MomentumSnap;
  /**
   * Where the part reports notches while gestures, their glides, and their
   * snaps move it, replacing the ones it had. Several notches at one value
   * report one event, with the kind of the first in the list.
   */
  readonly notches?: readonly GestureNotch[];
}

/** Camera-level rules for each part of the camera. */
export interface GestureAxes {
  readonly pan?: GesturePanOptions;
  readonly zoom?: GestureAxisOptions;
  readonly bearing?: GestureAxisOptions;
  readonly pitch?: GestureAxisOptions;
}

/** How single-pointer drags move the camera. */
export interface GestureDragOptions {
  /** Whether single-pointer pan drags pan the map. */
  readonly pan?: boolean;
  /** Degrees of bearing per logical pixel of rightward rotate drag. Finite. */
  readonly rotateBearingPerPx?: number;
  /**
   * Degrees of pitch per logical pixel of downward rotate drag; negative tilts
   * up as the pointer drags up. Finite.
   */
  readonly rotatePitchPerPx?: number;
  /** The point held fixed while a rotate drag turns or tilts the map. */
  readonly rotateAnchor?: GestureAnchor;
}

/** How two-pointer pinch, twist, and tilt gestures move the camera. */
export interface GesturePinchOptions {
  /** Whether two fingers moving together pan the map. */
  readonly pan?: boolean;
  /** Whether spreading or closing two fingers zooms the map. */
  readonly zoom?: boolean;
  /** Whether twisting two fingers rotates the map. */
  readonly rotate?: boolean;
  /** Whether dragging two fingers vertically tilts the map. */
  readonly pitch?: boolean;
  /** Whether a pinch still rotates once it starts zooming. */
  readonly rotateDuringZoom?: boolean;
  /** The point held fixed while a pinch zooms. */
  readonly zoomAnchor?: GestureAnchor;
  /** The point held fixed while a pinch rotates. */
  readonly rotateAnchor?: GestureAnchor;
  /**
   * Degrees of pitch per logical pixel of downward two-finger drag; negative
   * tilts up as fingers move up. Finite.
   */
  readonly pitchPerPx?: number;
}

/** How a double-tap drag (quick zoom) zooms the camera. */
export interface GestureTapDragOptions {
  /** Whether a held second press after a tap zooms instead of panning. */
  readonly enabled?: boolean;
  /**
   * Zoom levels per logical pixel downward; negative zooms in as the pointer
   * moves up. Finite.
   */
  readonly zoomPerPx?: number;
  /** The point held fixed while zooming. */
  readonly anchor?: GestureAnchor;
}

/** How a double tap or two-finger tap zooms the camera. */
export interface GestureTapZoomOptions {
  /**
   * Whether the tap zooms the camera. A tap that doesn't still reports its
   * event for the host to handle.
   */
  readonly enabled?: boolean;
  /** Zoom levels added on tap; negative zooms out. Finite. */
  readonly zoomLevels?: number;
  /** The point held fixed while zooming. */
  readonly anchor?: GestureAnchor;
}

/** How a box-zoom drag zooms the camera. */
export interface GestureBoxZoomOptions {
  /** Whether box-zoom drags draw a box and zoom to it on release. */
  readonly enabled?: boolean;
  /**
   * How long the zoom eases, in milliseconds; zero jumps immediately. Not
   * negative.
   */
  readonly durationMs?: number;
}

/** How discrete and continuous deltas ease and idle. */
export interface GestureDeltaOptions {
  /**
   * How long a discrete delta eases, in milliseconds; zero applies the full
   * delta immediately within the zoom range without stepping across frames.
   */
  readonly stepDurationMs?: number;
  /**
   * The most zoom levels applied in one step for continuous deltas and eased
   * discrete steps; not applied to immediate discrete deltas, when the step
   * duration is zero. Finite and at least 1e-6.
   */
  readonly maxStepZoom?: number;
  /**
   * Milliseconds after the last delta input and ease before the delta gesture
   * ends. Not negative.
   */
  readonly idleMs?: number;
}

/** Per-gesture recognition and mapping rules. */
export interface GestureBehaviorOptions {
  readonly drag?: GestureDragOptions;
  readonly pinch?: GesturePinchOptions;
  readonly tapDrag?: GestureTapDragOptions;
  readonly doubleTap?: GestureTapZoomOptions;
  readonly twoFingerTap?: GestureTapZoomOptions;
  readonly boxZoom?: GestureBoxZoomOptions;
  readonly deltas?: GestureDeltaOptions;
}

/**
 * Platform and accessibility metrics: slops, timeouts, and multi-touch
 * recognition thresholds. Distances are in logical pixels and times in
 * milliseconds.
 */
export interface GestureMetrics {
  /**
   * How far a touch or pen gesture may move before a drag, tap-drag, or
   * two-finger transform starts. Not negative.
   */
  readonly touchSlop?: number;
  /** How far a mouse press may move before a drag starts. Not negative. */
  readonly pointerSlop?: number;
  /**
   * The farthest apart the taps of a double tap are, or the farthest the
   * fingers of a two-finger tap travel.
   */
  readonly doubleTapSlop?: number;
  /**
   * The longest time between the two taps of a double tap, or the fingers of a
   * two-finger tap.
   */
  readonly doubleTapIntervalMs?: number;
  /** How long a press stays still to become a long press. Positive. */
  readonly longPressMs?: number;
  /**
   * Zoom levels a pinch spreads or closes before zooming starts. Not negative.
   */
  readonly pinchZoomThreshold?: number;
  /** Arc pixels a twist travels before rotating starts. Not negative. */
  readonly pinchRotateThreshold?: number;
  /**
   * Pixels both fingers move before a two-finger pitch is told from a pinch.
   * Not negative.
   */
  readonly pinchPitchSlop?: number;
}

/**
 * How a gesture recognizer moves each part of the camera, interprets gestures,
 * and applies platform metrics.
 *
 * Settings that aren't given keep their values. A new recognizer moves every
 * axis and glides each by friction with a half-life of 140 ms, a minimum speed
 * of 0, and no maximum speed or distance, with these exceptions:
 *
 * - Pan stops at 10 logical pixels per second, needs a release of at least 200,
 *   and counts a release faster than 10000 as 10000.
 * - Zoom stops at 0.01 levels per second and glides at most 2.5 levels. Its
 *   snap, when on, settles on the nearest whole level within half a level.
 * - Bearing stops at 1 degree per second and needs a release of at least 60. It
 *   snaps to north within 7 degrees, and has a notch of kind 0 at north.
 * - Pitch stops at 1 degree per second and needs a release of at least 5. Its
 *   snap, when on, settles flat within 7 degrees.
 *
 * Snaps take 300 ms. Single-pointer drags pan, rotate at 0.5 degrees per pixel
 * right and tilt at -0.5 degrees per pixel down around the camera center, and
 * box-zoom over 500 ms. Two-finger pinches pan, zoom, rotate (including during
 * zoom), and tilt at -0.5 degrees per pixel down, anchoring zoom and rotation
 * at the midpoint. A double tap zooms in 1 level and a two-finger tap out 1
 * level around the focal point; a double-tap drag zooms in 1/128 level per
 * logical pixel down around the camera center. Discrete deltas ease over 200 ms
 * (at most 1 level per step) and idle after 200 ms. Default metrics are 8 px
 * touch slop, 3 px pointer slop, 40 px double-tap slop, 300 ms double-tap
 * interval, 500 ms long press, 0.1 level pinch zoom threshold, 25 px pinch
 * rotate threshold, and 2 px pinch pitch slop.
 */
export interface GestureOptions {
  readonly axes?: GestureAxes;
  readonly gestures?: GestureBehaviorOptions;
  readonly metrics?: GestureMetrics;
}

/**
 * What kind of device a pointer is.
 *
 * - `"mouse"`
 * - `"touch"`: Touches use the touch slop, and may track several pointers at
 *   once.
 * - `"pen"`
 */
export type PointerKind = "mouse" | "touch" | "pen";

/**
 * What a single-pointer drag does once the pointer crosses its slop.
 *
 * - `"pan"`: Pans the map, unless held modes override it.
 * - `"none"`: Never starts a single-pointer drag; taps, long presses, and any
 *   gestures that the pointer's flags opt into (pinch, double-tap drag) still
 *   run.
 * - `"rotate"`: Sideways turns the map and up and down tilts it.
 * - `"box-zoom"`: Draws a box that the map zooms to when the pointer lifts.
 * - `"defer"`: Holds the drag when the pointer crosses its slop and reports
 *   `{ kind: "drag-pending" }` until the host sends a
 *   `{ kind: "drag-decision" }`, which may also arrive before the pointer
 *   crosses its slop. A pointer's flag that allows a double-tap drag still
 *   takes precedence over the drag action. Give each deferred press a fresh
 *   pointer ID while an earlier press's decision may still arrive.
 */
export type GestureDragAction =
  | "pan"
  | "none"
  | "rotate"
  | "box-zoom"
  | "defer";

/**
 * What a pointer can do, from the moment it goes down.
 *
 * {@link GesturePointerFlags}'s bits name each bit.
 */
export type GesturePointerFlags = number;

/** The named bits of {@link GesturePointerFlags}, and named sets of them. */
export declare const GesturePointerFlags: {
  /** May join a two-pointer pinch, twist, or tilt, whatever its drag action. */
  readonly ALLOW_PINCH: 0x1;
  /**
   * May start a double-tap drag (quick zoom) when pressed right after a tap,
   * which takes precedence over its drag action, even one that starts no drag.
   */
  readonly ALLOW_TAP_DRAG: 0x2;
  /** A double tap by this pointer zooms out instead of in. */
  readonly ZOOM_OUT: 0x4;
};

/**
 * What held keys select for panning drags and double taps. A drag reads the
 * modes when it crosses its slop, or when a {@link GestureInput | drag
 * decision} resolves a pending drag to a pan, and keeps them until it ends, and
 * a double tap when it lifts; rotating wins over a box zoom.
 *
 * {@link GestureModes}'s bits name each bit.
 */
export type GestureModes = number;

/** The named bits of {@link GestureModes}, and named sets of them. */
export declare const GestureModes: {
  /** Sideways turns the map and up and down tilts it. */
  readonly ROTATE: 0x1;
  /** Draws a box that the map zooms to when the pointer lifts. */
  readonly BOX_ZOOM: 0x2;
  /** A double tap zooms out instead of in. */
  readonly ZOOM_OUT: 0x4;
};

/**
 * A pointer went down. The host sends no pointer whose buttons mean nothing,
 * such as a mouse's middle button.
 */
export interface GesturePointerDown {
  readonly id: number;
  readonly kind: PointerKind;
  readonly position: ScreenPoint;
  readonly dragAction: GestureDragAction;
  readonly flags: GesturePointerFlags;
}

/** A pointer moved, went up, or was taken away. */
export interface GesturePointer {
  readonly id: number;
  /** Unused for `{ kind: "pointer-cancel" }`. */
  readonly position: ScreenPoint;
}

/**
 * Camera movement from anything but a pointer, such as a wheel, a trackpad
 * scroll, a dial, a crown, keys, buttons, or a pinch or a pan that the platform
 * recognized, which the host converts into camera units. Zooms and turns hold
 * the {@link GestureDelta.anchor | anchor} in place, or without one the padded
 * camera center. A platform pinch that scales by `s` and turns its fingers `r`
 * degrees clockwise is a zoom of log2(`s`) and a bearing of -`r` around its
 * center.
 *
 * A continuous delta, such as a trackpad scroll or a platform pinch, applies at
 * once. A discrete one, such as a wheel detent or a key press, eases, and a
 * quick run of them merges into one ease that speeds up. Deltas are one gesture
 * until they idle, or until a {@link GestureInput | delta end} or a {@link
 * GestureInput | delta cancel} ends them. During a pointer gesture they join
 * it, and a pointer that goes down takes over from them. The recommended
 * amounts are a third of a level per wheel detent, 1/300 of a level per pixel
 * of trackpad scrolling, and, for keys, 100 logical pixels of pan, a level of
 * zoom, 15 degrees of bearing, and 10 of pitch.
 */
export interface GestureDelta {
  /**
   * The screen point that zooms and turns hold in place, or none for the padded
   * camera center.
   */
  readonly anchor?: ScreenPoint;
  readonly discrete: boolean;
  /** How far the map's content moves on the screen, in logical pixels. */
  readonly pan: ScreenPoint;
  /** Zoom levels to add. */
  readonly zoom: number;
  /** Degrees to turn clockwise. */
  readonly bearing: number;
  /** Degrees to tilt. */
  readonly pitch: number;
}

/**
 * The speeds of a release that the platform measured, per second in a {@link
 * GestureDelta | delta}'s units. Zooms and turns hold the {@link
 * GestureFling.anchor | anchor} in place, or without one the padded camera
 * center.
 */
export interface GestureFling {
  /**
   * The screen point that zooms and turns hold in place, or none for the padded
   * camera center.
   */
  readonly anchor?: ScreenPoint;
  /** Logical pixels per second that the map's content moves on the screen. */
  readonly pan: ScreenPoint;
  /** Zoom levels per second. */
  readonly zoom: number;
  /** Degrees per second of bearing, clockwise. */
  readonly bearing: number;
  /** Degrees per second of pitch. */
  readonly pitch: number;
}

/**
 * The platform ended the deltas under way, as when the fingers of a pinch or a
 * pan it recognized lift. They glide on at the {@link GestureDeltaEnd.fling |
 * fling}, or without one at the speed their continuous deltas had over their
 * last 100 ms, by the options' momentum. With no deltas under way, a fling
 * starts and releases a gesture of its own, such as an Android Auto fling.
 * Discrete deltas still easing finish their ease. During a pointer gesture it
 * does nothing.
 */
export interface GestureDeltaEnd {
  /** The platform's speeds, if it measured them. */
  readonly fling?: GestureFling;
}

/**
 * The host's decision for a pointer pressed with `"defer"`.
 *
 * The drag action isn't `"defer"`. Decisions match by pointer ID, so don't
 * reuse an ID across deferred presses while an earlier decision may still
 * arrive. When it resolves a pending drag to pan or rotate, the map catches up
 * from where the pointer went down and keeps the pointer's recent velocity for
 * momentum.
 */
export interface GestureDragDecision {
  readonly id: number;
  readonly dragAction: GestureDragAction;
}

/**
 * Confirms the pending tap of pointer `id` as a `{ kind: "single-tap" }` now,
 * so that later presses don't pair with it into a double tap or a double-tap
 * drag. Confirmations match by pointer ID, so don't reuse an ID across taps
 * while an earlier tap's confirmation may still arrive.
 */
export interface GestureConfirmTap {
  readonly id: number;
}

/**
 * One input, in logical pixels from the map's top-left corner.
 *
 * When the view loses focus, the host cancels the pointers it sent and sends
 * empty modes.
 *
 * Its `kind` is one of:
 *
 * - `"pointer-down"`: A pointer went down.
 * - `"pointer-move"`: A pointer that is down moved.
 * - `"pointer-up"`: A pointer went up.
 * - `"pointer-cancel"`: The platform or the host took the pointer away, as on a
 *   system gesture, lost capture, or Escape during a box zoom: no tap and no
 *   glide.
 * - `"modes"`: The modes that held keys select, for every pointer.
 * - `"delta"`: A delta that moves the camera without a pointer.
 * - `"delta-end"`: The platform ended the deltas under way.
 * - `"delta-cancel"`: The platform took the deltas under way away: nothing
 *   continues, and the camera's animations stop. During a pointer gesture it
 *   does nothing.
 * - `"drag-decision"`: Resolves a pointer's `"defer"` with a concrete drag
 *   action, before its slop is crossed or in response to a
 *   `{ kind: "drag-pending" }`. Ignored when the pointer is no longer waiting
 *   on a decision.
 * - `"confirm-tap"`: Confirms a pending tap at once, reporting
 *   `{ kind: "single-tap" }` now instead of waiting for the double-tap
 *   interval, and keeping a later press from pairing with it. Ignored when that
 *   tap is no longer pending.
 */
export type GestureInput =
  | { readonly kind: "pointer-down"; readonly value: GesturePointerDown }
  | ({ readonly kind: "pointer-move" } & GesturePointer)
  | ({ readonly kind: "pointer-up" } & GesturePointer)
  | ({ readonly kind: "pointer-cancel" } & GesturePointer)
  | { readonly kind: "modes"; readonly value: GestureModes }
  | ({ readonly kind: "delta" } & GestureDelta)
  | ({ readonly kind: "delta-end" } & GestureDeltaEnd)
  | { readonly kind: "delta-cancel" }
  | ({ readonly kind: "drag-decision" } & GestureDragDecision)
  | ({ readonly kind: "confirm-tap" } & GestureConfirmTap);

/** A tap, at a position, by a pointer. */
export interface GestureTap {
  /** Unused for `{ kind: "two-finger-tap" }`. */
  readonly id: number;
  readonly position: ScreenPoint;
}

/**
 * The part of the camera that a notch is on.
 *
 * - `"zoom"`
 * - `"bearing"`
 * - `"pitch"`
 */
export type GestureAxis = "zoom" | "bearing" | "pitch";

/** A notch that a part reached. */
export interface GestureNotchEvent {
  readonly axis: GestureAxis;
  /** The notch's kind, from the options. */
  readonly kind: number;
  /** In the part's unit; a bearing from 0 up to 360 degrees. */
  readonly value: number;
}

/**
 * A deferred drag that crossed its slop, waiting for a {@link GestureInput |
 * drag decision}.
 */
export interface GestureDragPending {
  readonly id: number;
  /** Where the pointer went down. */
  readonly origin: ScreenPoint;
  /** Where the pointer was when it crossed its slop. */
  readonly position: ScreenPoint;
}

/**
 * What a gesture means beyond moving the camera. Double taps and two-finger
 * taps also zoom, as the options say.
 *
 * Its `kind` is one of:
 *
 * - `"tap"`: A pointer pressed and lifted without moving the map, before a long
 *   press. Reported immediately on lift, including for each tap of a double
 *   tap.
 * - `"double-tap"`: The second tap of a double tap.
 * - `"two-finger-tap"`: Two fingers tapped together.
 * - `"notch"`: A gesture, its glide, or its snap moved a part to or across a
 *   notch. A gesture that starts at a notch reports it only once it leaves and
 *   comes back, a part reports at most one notch every 50 ms, and box zooms
 *   report none.
 * - `"long-press"`: A pointer stayed pressed and still for the long-press
 *   timeout. Its lift makes no tap. The recognizer reports it from a {@link
 *   GestureRecognizer.tick | tick} while the pointer is down, or on its lift
 *   without a tick in time.
 * - `"single-tap"`: A tap confirmed not to be the first tap of a double tap or
 *   double-tap drag, once the double-tap interval elapses, or immediately on
 *   lift when that interval is zero, when the host sends
 *   `{ kind: "confirm-tap" }`, or when a later press can't pair with it.
 * - `"drag-pending"`: A pointer pressed with `"defer"` crossed its slop and
 *   waits for a {@link GestureInput | drag decision}, even when panning is off.
 */
export type GestureEvent =
  | ({ readonly kind: "tap" } & GestureTap)
  | ({ readonly kind: "double-tap" } & GestureTap)
  | ({ readonly kind: "two-finger-tap" } & GestureTap)
  | { readonly kind: "notch"; readonly value: GestureNotchEvent }
  | ({ readonly kind: "long-press" } & GestureTap)
  | ({ readonly kind: "single-tap" } & GestureTap)
  | ({ readonly kind: "drag-pending" } & GestureDragPending);

/**
 * When a gesture recognizer next needs a {@link GestureRecognizer.tick | tick}.
 *
 * - `"none"`: Not until the next input.
 * - `"frame"`: Every display frame, while a delta eases or a gesture, its
 *   glide, or its snap may reach a notch.
 * - `"at"`: At the {@link GestureResult.nextTickMs | time}, on the inputs'
 *   clock: when a press becomes a long press, a pending tap confirms as a
 *   single tap, or idle deltas end.
 */
export type GestureNextTick = "none" | "frame" | "at";

/** What an input or a tick did. */
export interface GestureResult {
  /**
   * Whether the recognizer used the input, so the host stops the platform's
   * default for it. Ticks report false.
   */
  readonly handled: boolean;
  readonly nextTick: GestureNextTick;
  /** For `"at"`. */
  readonly nextTickMs: number;
  /**
   * The box that a box-zoom drag is drawing, which the host shows, in logical
   * pixels corner to corner, or none.
   */
  readonly boxZoom?: ScreenBox;
  /**
   * The events that this input or tick reported, in order. An input or tick
   * that reports more holds the rest for the next one.
   */
  readonly events: readonly GestureEvent[];
  /**
   * Whether a pointer gesture has crossed its thresholds and is actively
   * driving the camera or a box zoom. False while pointers remain within their
   * slop, wait on a {@link GestureInput | drag decision}, or have no enabled
   * gesture, so hosts can wait until the map claims the gesture before
   * consuming pointer moves or taking focus.
   */
  readonly pointerGestureActive: boolean;
}

/**
 * A recognizer of gestures that moves a map's camera.
 *
 * Its moves go to the map as camera commands, which apply asynchronously, and
 * the map's snapshot and camera events report them as gestures. After the map
 * is released, its moves do nothing. Calls run on the caller's thread.
 * Releasing the recognizer leaves a glide that it started going.
 */
export declare class GestureRecognizer {
  /** A gesture recognizer comes only from the library. */
  private constructor();

  /**
   * Changes the settings that the options give, from the next input on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when an option
   *   is out of range, which leaves every setting as it was.
   */
  setOptions(options?: GestureOptions): void;

  /**
   * Handles one input at `timeMs`, in milliseconds on any clock that only goes
   * forward, the same for every input and frame.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the input
   *   or the time isn't finite, or a drag decision defers.
   */
  handleInput(gestureInput: GestureInput, timeMs: number): GestureResult;

  /**
   * Times long presses and single-tap confirmations, steps the eases of
   * discrete deltas, ends deltas once they idle, and samples the camera for
   * notches, at `timeMs` on the inputs' clock. Call it when the last result's
   * {@link GestureResult.nextTick | next tick} says: on the next display frame,
   * or at its time with a frame or a timer. A tick at any other time does no
   * harm.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the time
   *   isn't finite.
   */
  tick(timeMs: number): GestureResult;
}

// ---- gpu_device ----

// The GPU devices that render sessions render on.

/**
 * A GPU, and the backend that render sessions render on it with.
 *
 * Render sessions on the device keep using it until they detach, or their
 * release finishes. The library destroys a device of its own once every handle
 * of it is released and no session uses it, so destroy the objects that you
 * created with its context, such as Vulkan images, before then. A device that
 * wraps yours lets go of its queue lock then.
 */
export declare class GpuDevice {
  /** A GPU device comes only from the library. */
  private constructor();

  /**
   * Creates a GPU device that the library owns, for render sessions to share.
   *
   * The sessions on a device share its GPU and queue: one `VkDevice` and queue,
   * one `MTLDevice` and command queue, or one OpenGL share group. A map's
   * attach creates a device of its own when it gets none. Create one to share
   * it among the sessions of many maps, or to pick the backend or the GPU. A
   * Vulkan device enables the presentation, timeline semaphore, external
   * memory, and external semaphore extensions that its GPU offers.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the options
   *   name the GPU more than once, or an adapter UUID or LUID of the wrong
   *   length, or `"unspecified"`.
   * @throws {@link MapLibreError} with kind "unsupported" when this build or
   *   platform lacks the backend, when the device can't render with the OpenGL
   *   client API, when the options name a GPU that the backend can't select (an
   *   OpenGL device takes no adapter index, UUID, or LUID, only a Vulkan device
   *   takes an adapter UUID, and only a Vulkan or D3D12 device an adapter
   *   LUID), when a device that doesn't render with OpenGL gets OpenGL options,
   *   when a device that doesn't render with Vulkan gets a queue lock, or in a
   *   browser for every backend: WebGPU makes devices asynchronously, and a
   *   WebGL2 context needs a canvas. Attach without a device, which the session
   *   makes itself, or wrap your WebGL2 context.
   * @throws {@link MapLibreError} with kind "not-found" when no GPU matches the
   *   adapter index, UUID, or LUID.
   * @throws {@link MapLibreError} with kind "failed" when the platform can't
   *   create the device.
   */
  static create(options?: GpuDeviceOptions): GpuDevice;

  /**
   * Wraps your GPU device or graphics context, so that sessions render on it.
   *
   * For Vulkan, sessions render into your images, present to your surfaces, and
   * submit to your queue, under your queue lock when you give one; sessions of
   * several devices that wrap one queue never submit to it at once. For Metal
   * and D3D12, sessions render into your textures and submit to your queue. For
   * WGL and EGL, each session makes a context of its own that shares objects
   * with yours, so that it can render into your textures and present to your
   * surfaces. WebGL has no share groups: its sessions render in your context
   * into a borrowed ring of your `WebGLTexture`s, or present to a web canvas
   * target whose canvas is the context's own, and take turns in the context;
   * the library resets the context's state that it tracks at the start of each
   * frame, and leaves it undefined after.
   *
   * A Metal or D3D12 device retains or references the objects that the
   * descriptor names until every session on it ends and the device is released.
   * For Vulkan, WGL, EGL, and WebGL, keep the objects that the descriptor names
   * alive until every session on the device detaches or is released, or is
   * abandoned, and the device is released.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when an
   *   extension's name holds a NUL, a D3D12 device or command queue isn't of
   *   its interface, or a WebGL context names no `WebGL2RenderingContext`.
   * @throws {@link MapLibreError} with kind "unsupported" when this build or
   *   platform lacks the descriptor's backend or OpenGL context provider
   *   ({@link renderTarget.supportedRenderBackends},
   *   {@link renderTarget.openGlSupportedContextProviders}), when a D3D12
   *   device runs no shader model 6.0, when its command queue isn't a direct
   *   queue of the device, when the library can't load DXC (`dxcompiler.dll`)
   *   to compile D3D12 shaders, or for `{ kind: "web-gpu" }` in every build:
   *   the library's WebGPU can't wrap a `GPUDevice` yet
   *   (<https://github.com/maplibre/mln-rs/issues/263>). Attach a web canvas
   *   target without a device, and the session asks the browser for one; or
   *   when the options give a device other than a Vulkan device a queue lock.
   * @throws {@link MapLibreError} with kind "failed" when the library can't
   *   load a Vulkan device's functions, or the platform rejects an OpenGL
   *   context.
   */
  static wrap(
    descriptor: GpuDeviceDescriptor,
    options?: GpuDeviceWrapOptions,
  ): GpuDevice;

  /**
   * Reads what the device can do.
   *
   * Check {@link GpuDeviceCapabilities.exportKinds} before you attach an
   * exported ring, to choose between the ring and a way of your own to show the
   * map.
   */
  getCapabilities(): GpuDeviceCapabilities;

  /**
   * Gets the Vulkan instance, device, and graphics queue of a Vulkan device.
   *
   * Use them to make the images of a borrowed ring, or a surface, that sessions
   * on the device render to. The sessions on the device share its graphics
   * queue. To submit to the queue yourself, create the device with a {@link
   * GpuDeviceOptions.queueLock | queue lock}. The objects stay valid until the
   * device is released.
   *
   * Only on Android, FreeBSD, Linux, macOS, OpenHarmony and Windows. Elsewhere,
   * it throws a {@link MapLibreError} with kind "unsupported".
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the device
   *   doesn't render with Vulkan.
   */
  getVulkanContext(): VulkanDeviceContext;

  /**
   * Gets the D3D12 device and direct command queue of a D3D12 device.
   *
   * Use them to make the textures of a borrowed ring that sessions on the
   * device render into, and to submit your reads of them, which the queue
   * orders after the frames submitted before them. The objects stay valid until
   * the device is released: add a reference of your own to keep one longer.
   *
   * Only on Windows. Elsewhere, it throws a {@link MapLibreError} with kind
   * "unsupported".
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the device
   *   doesn't render with D3D12.
   */
  getD3d12Context(): D3d12DeviceContext;
}

/**
 * Options for {@link GpuDevice.create}.
 *
 * Name the GPU by at most one of {@link GpuDeviceOptions.adapterIndex}, {@link
 * GpuDeviceOptions.adapterUuid}, and {@link GpuDeviceOptions.adapterLuid}.
 * Without one, the device prefers a discrete GPU. An OpenGL device takes none
 * of them: it renders on the GPU that the platform picks.
 */
export interface GpuDeviceOptions {
  /**
   * The backend that the device renders with. By default, the platform's own:
   * Metal on Apple platforms, Vulkan elsewhere, then D3D12 on Windows, or
   * OpenGL where the system has neither, and in a browser the build's one
   * backend: WebGPU or OpenGL (WebGL2).
   */
  readonly backend?: RenderBackend;
  /**
   * The GPU to use, as an index into the backend's list of GPUs. OpenGL's list
   * holds one GPU: the one that its display renders on.
   */
  readonly adapterIndex?: number;
  /**
   * The 16-byte UUID of the GPU to use, or empty for none: Vulkan's
   * `VkPhysicalDeviceIDProperties.deviceUUID`. Only a Vulkan device takes one.
   */
  readonly adapterUuid?: Uint8Array;
  /**
   * The 8-byte LUID of the GPU to use, or empty for none: on Windows, its DXGI
   * adapter LUID, which Vulkan reports as
   * `VkPhysicalDeviceIDProperties.deviceLUID` and D3D12 as
   * `ID3D12Device::GetAdapterLuid`. Only a Vulkan or D3D12 device takes one.
   */
  readonly adapterLuid?: Uint8Array;
  /**
   * The OpenGL API that an OpenGL device renders with. An EGL device defaults
   * to `"gles"`, and takes `"gl"` too on Linux and FreeBSD. A WGL device takes
   * only `"gl"`, its default, and a WebGL device only `"gles"`, its default.
   */
  readonly openGlClientApi?: OpenGlClientApi;
  /**
   * Whether the sessions of an EGL device take turns in one OpenGL context
   * instead of having one each.
   */
  readonly openGlSingleContext?: boolean;
}

/**
 * Your Vulkan instance, device, and graphics queue, as a {@link
 * VulkanDeviceDescriptor | Vulkan device descriptor} takes them and {@link
 * GpuDevice.getVulkanContext} reports them.
 */
export interface VulkanContextDescriptor {
  /** A `VkInstance`. */
  readonly instance: bigint;
  /** A `VkPhysicalDevice`. */
  readonly physicalDevice: bigint;
  /** A `VkDevice`. */
  readonly device: bigint;
  /**
   * A `VkQueue` from {@link VulkanContextDescriptor.graphicsQueueFamilyIndex}
   * that supports graphics. If you submit to it too, give the device your
   * `queue lock`.
   */
  readonly graphicsQueue: bigint;
  readonly graphicsQueueFamilyIndex: number;
  /** Your `vkGetInstanceProcAddr`, or none to use the Vulkan loader's. */
  readonly getInstanceProcAddr?: bigint;
  /** Your `vkGetDeviceProcAddr`, or none to look it up from the instance. */
  readonly getDeviceProcAddr?: bigint;
}

/**
 * Your Vulkan device and queue, for {@link GpuDevice.wrap}.
 *
 * The device must have the extensions that its sessions use enabled:
 * `VK_KHR_swapchain` for windows and Vulkan surfaces,
 * `VK_KHR_external_semaphore_fd` for `"sync-fd"`, `VK_KHR_external_memory_fd`
 * for `"opaque-fd"`, and that with `VK_EXT_external_memory_dma_buf` and
 * `VK_EXT_image_drm_format_modifier` for `"dma-buf"`. List the ones you enabled
 * in {@link VulkanDeviceDescriptor.enabledExtensions}. When the GPU supports
 * timeline semaphores, also enable the `timelineSemaphore` feature, of Vulkan
 * 1.2 or `VK_KHR_timeline_semaphore`: the device offers
 * `"vulkan-timeline-semaphore"` wherever the GPU supports it.
 */
export interface VulkanDeviceDescriptor {
  readonly context: VulkanContextDescriptor;
  /**
   * The names of the device extensions that you enabled on the context's
   * device, such as `VK_KHR_external_semaphore_fd`. Vulkan offers no way to ask
   * a device which extensions it has, so the device offers the export kinds and
   * `"sync-fd"` only when the extensions that they need are listed here, and
   * none of them when the list is empty.
   */
  readonly enabledExtensions: readonly string[];
}

/** Your Metal device and command queue, for {@link GpuDevice.wrap}. */
export interface MetalDeviceDescriptor {
  /** Your `MTLDevice`. */
  readonly device: bigint;
  /**
   * Your `MTLCommandQueue` on `device`, or none for a queue of the library's.
   * With your queue, borrowed and exported rings can use `"queue-order"`.
   */
  readonly commandQueue?: bigint;
}

/** Your D3D12 device and direct command queue, for {@link GpuDevice.wrap}. */
export interface D3d12DeviceDescriptor {
  /** Your `ID3D12Device`. */
  readonly device: bigint;
  /**
   * Your `ID3D12CommandQueue` of `D3D12_COMMAND_LIST_TYPE_DIRECT` on `device`,
   * which sessions on the device submit to. Submit your reads of a borrowed or
   * exported ring's textures to it for `"queue-order"`.
   */
  readonly commandQueue: bigint;
}

/** Your WebGPU device, for {@link GpuDevice.wrap}. */
export interface WebGpuContextDescriptor {
  /** Your `GPUDevice`. Sessions submit to its `queue`. */
  readonly device: object;
}

/**
 * Your GPU device or graphics context, for {@link GpuDevice.wrap}: one kind of
 * device, and its descriptor.
 *
 * Its `kind` is one of:
 *
 * - `"vulkan"`: Your Vulkan device and graphics queue. Only on Android,
 *   FreeBSD, Linux, macOS, OpenHarmony and Windows.
 * - `"metal"`: Your Metal device and optional command queue. Only on iOS,
 *   macOS, tvOS and visionOS.
 * - `"d3d12"`: Your D3D12 device and direct command queue. Only on Windows.
 * - `"wgl"`: Your WGL context, which each session's context shares objects
 *   with. Only on Windows.
 * - `"egl"`: Your EGL context, which each session's context shares objects
 *   with. Only on Android, FreeBSD, Linux, macOS and OpenHarmony.
 * - `"web-gl"`: Your WebGL2 context. Only on the web.
 * - `"web-gpu"`: Your WebGPU device. Only on the web.
 */
export type GpuDeviceDescriptor =
  | ({ readonly kind: "vulkan" } & VulkanDeviceDescriptor)
  | ({ readonly kind: "metal" } & MetalDeviceDescriptor)
  | ({ readonly kind: "d3d12" } & D3d12DeviceDescriptor)
  | ({ readonly kind: "wgl" } & WglContextDescriptor)
  | ({ readonly kind: "egl" } & EglContextDescriptor)
  | ({ readonly kind: "web-gl" } & WebGlContextDescriptor)
  | ({ readonly kind: "web-gpu" } & WebGpuContextDescriptor);

/** Options for {@link GpuDevice.wrap}. */
export interface GpuDeviceWrapOptions {}

/**
 * The Vulkan objects of a device, as {@link GpuDevice.getVulkanContext} reports
 * them.
 */
export interface VulkanDeviceContext {
  readonly context: VulkanContextDescriptor;
}

/**
 * The D3D12 objects of a device, as {@link GpuDevice.getD3d12Context} reports
 * them.
 */
export interface D3d12DeviceContext {
  /** The `ID3D12Device`. */
  readonly device: bigint;
  /**
   * The `ID3D12CommandQueue` of `D3D12_COMMAND_LIST_TYPE_DIRECT`, which
   * sessions on the device submit to.
   */
  readonly commandQueue: bigint;
}

/** What a GPU device can do. */
export interface GpuDeviceCapabilities {
  readonly backend: RenderBackend;
  /** The kinds of render target that sessions on the device render to. */
  readonly targetKinds: RenderTargetKinds;
  /**
   * The ways that the device can share the textures of an exported ring. A kind
   * is here only once the device has exported a texture of it, so a driver that
   * offers an extension but can't allocate the memory reports no kind of it.
   */
  readonly exportKinds: GpuExportKinds;
  /** The kinds of GPU sync that the device can signal and wait on. */
  readonly syncKinds: GpuSyncKinds;
  /** The formats of the depth textures that a borrowed ring takes. */
  readonly depthStencilFormats: DepthStencilFormats;
  /**
   * The kinds of {@link GpuDeviceCapabilities.exportKinds} whose rings also
   * share each frame's depth texture, when the session keeps it. An IOSurface
   * or a dmabuf holds no depth format, so only `"opaque-fd"` can be here.
   */
  readonly depthExportKinds: GpuExportKinds;
}

// ---- logging ----

// Log messages from the library.

/**
 * The severity of a log message.
 *
 * - `"info"`
 * - `"warning"`
 * - `"error"`
 */
export type LogSeverity = "info" | "warning" | "error";

/**
 * A set of log severities.
 *
 * {@link LogSeverities}'s values name each bit.
 */
export type LogSeverities = number;

/** The named bits of {@link LogSeverities}, and named sets of them. */
export declare const LogSeverities: {
  readonly INFO: 0x2;
  readonly WARNING: 0x4;
  readonly ERROR: 0x8;
  /**
   * The severities logged on a background thread until {@link
   * log.setAsyncSeverityMask} changes them.
   */
  readonly DEFAULT: 0x6;
  readonly ALL: 0xe;
};

/**
 * The part of the library that logged a message.
 *
 * - `"general"`
 * - `"setup"`
 * - `"parse-style"`
 * - `"parse-tile"`
 * - `"render"`
 * - `"style"`
 * - `"database"`
 * - `"http-request"`
 * - `"sprite"`
 * - `"image"`
 * - `"graphics-backend"`
 * - `"crash"`
 * - `"glyph"`
 * - `"timing"`
 */
export type LogEvent =
  | "general"
  | "setup"
  | "parse-style"
  | "parse-tile"
  | "render"
  | "style"
  | "database"
  | "http-request"
  | "sprite"
  | "image"
  | "graphics-backend"
  | "crash"
  | "glyph"
  | "timing";

/** A log message, as a {@link log.messages | log}'s stream yields it. */
export interface LogMessage {
  /** How severe the message is. */
  readonly severity: LogSeverity;
  /** The event that the message reports. */
  readonly event: LogEvent;
  /** The event's code, or none when the event has none. */
  readonly code?: bigint;
  /** The message's text. */
  readonly message: string;
}

/** A log handler, for {@link log.messages}. */
export interface LogHandler {
  /**
   * The severities whose messages also go to the platform's log, as every
   * message does while no handler is set. They reach the platform's log even
   * when the handler never receives them. An empty set sends the handler's
   * messages nowhere else.
   */
  readonly platformSeverities: LogSeverities;
}

/** The functions of the logging module. */
export declare const log: {
  /**
   * Sends the log messages of every runtime in the process to a handler.
   *
   * The handler replaces the one set before.
   *
   * Returns a {@link Stream} of {@link LogMessage} items, which ends when the
   * library stops sending them, as when another call takes its place.
   *
   * Ending the stream, as a `break` out of its loop or its disposal does, calls
   * {@link log.clearCallback} unless the stream ended already.
   *
   * At most 1024 items wait: a full stream drops the oldest, and counts it in
   * {@link Stream.dropped}.
   */
  messages(handler: LogHandler): Stream<LogMessage>;

  /**
   * Sends log messages to the platform's log again, instead of to a handler.
   */
  clearCallback(): void;

  /**
   * Selects the severities that the library logs on a background thread.
   *
   * The library logs other severities on the thread that logged them. `mask`
   * applies to every runtime in the process.
   */
  setAsyncSeverityMask(mask: LogSeverities): void;
};

// ---- map ----

// Maps, the types that describe their camera and view, and offline regions.

/** An offline region that covers a rectangle of the map. */
export interface OfflineTilePyramidRegionDefinition {
  /**
   * The style whose resources the region holds. Maps use the region when they
   * load the same style URL.
   */
  readonly styleUrl: string;
  readonly bounds: LatLngBounds;
  readonly minZoom: number;
  /** Infinity covers every zoom level that the style's sources have. */
  readonly maxZoom: number;
  /** The pixel ratio of the images to download, such as 2 for dense screens. */
  readonly pixelRatio: number;
  /** Whether the region holds the glyphs of CJK ideographs. */
  readonly includeIdeographs: boolean;
}

/**
 * An offline region that covers a GeoJSON geometry.
 *
 * The fields other than {@link OfflineGeometryRegionDefinition.geometry} mean
 * the same as those of {@link OfflineTilePyramidRegionDefinition}.
 */
export interface OfflineGeometryRegionDefinition {
  readonly styleUrl: string;
  /** A GeoJSON geometry with at least one coordinate. */
  readonly geometry: unknown;
  readonly minZoom: number;
  readonly maxZoom: number;
  readonly pixelRatio: number;
  readonly includeIdeographs: boolean;
}

/**
 * The area, zoom range, and style that an offline region covers.
 *
 * Its `kind` is one of:
 *
 * - `"tile-pyramid"`
 * - `"geometry"`
 */
export type OfflineRegionDefinition =
  | ({ readonly kind: "tile-pyramid" } & OfflineTilePyramidRegionDefinition)
  | ({ readonly kind: "geometry" } & OfflineGeometryRegionDefinition);

/** An offline region in the runtime's cache database. */
export interface OfflineRegionInfo {
  readonly id: OfflineRegionId;
  readonly definition: OfflineRegionDefinition;
  /** The bytes stored with the region, such as its name. */
  readonly metadata: Uint8Array;
}

/** How long the resources that an offline region holds stay usable. */
export interface OfflineRegionExpiry {
  /**
   * When the first of the region's resources goes stale, which may have passed.
   * Maps show a stale resource while they check it with the server, unless it
   * must be checked first, and the region's download refreshes it. Without it,
   * no resource ever goes stale.
   */
  readonly staleAfterUnixMs?: bigint;
  /**
   * When the first of the region's resources that the server requires checking
   * once stale stops being usable without the server, which may have passed.
   * Refresh the region before then to keep all of it usable offline. Without
   * it, every resource stays usable offline.
   */
  readonly usableOfflineUntilUnixMs?: bigint;
  /** The resources that are stale now, tiles included. */
  readonly staleResourceCount: bigint;
  /** The stale resources that maps can't use now without the server. */
  readonly unusableResourceCount: bigint;
}

/** A size in logical pixels, which the map's scale factor turns into pixels. */
export interface LogicalSize {
  readonly width: number;
  readonly height: number;
}

/** A geographic coordinate, in degrees. */
export interface LatLng {
  readonly latitude: number;
  readonly longitude: number;
}

/** A size in logical pixels, and the physical pixels in each logical pixel. */
export interface LogicalExtent {
  readonly width: number;
  readonly height: number;
  readonly scaleFactor: number;
}

/** A point on the screen, in logical pixels from the map's top-left corner. */
export interface ScreenPoint {
  readonly x: number;
  readonly y: number;
}

/** A rectangle of the screen, from its `min` corner to its `max` corner. */
export interface ScreenBox {
  readonly min: ScreenPoint;
  readonly max: ScreenPoint;
}

/** Distances in logical pixels from each edge of the map. */
export interface EdgeInsets {
  readonly top: number;
  readonly left: number;
  readonly bottom: number;
  readonly right: number;
}

/** A rectangle of coordinates, from its southwest to its northeast corner. */
export interface LatLngBounds {
  readonly southwest: LatLng;
  readonly northeast: LatLng;
}

/** A vector in three dimensions. */
export interface Vec3 {
  readonly x: number;
  readonly y: number;
  readonly z: number;
}

/** A vector in four dimensions, such as a point in homogeneous coordinates. */
export interface Vec4 {
  readonly x: number;
  readonly y: number;
  readonly z: number;
  readonly w: number;
}

/**
 * A 4×4 matrix, by its columns: it takes a vector to `x` times the vector's x,
 * plus `y` times its y, `z` times its z, and `w` times its w. In memory it is
 * 16 doubles in column-major order, as OpenGL, Metal, Vulkan, and WebGPU
 * shaders take a matrix.
 */
export interface Mat4 {
  readonly x: Vec4;
  readonly y: Vec4;
  readonly z: Vec4;
  readonly w: Vec4;
}

/** A rotation, as a quaternion. */
export interface Quaternion {
  readonly x: number;
  readonly y: number;
  readonly z: number;
  readonly w: number;
}

/**
 * A timing curve from (0, 0) to (1, 1), with the control points (`x1`, `y1`)
 * and (`x2`, `y2`).
 *
 * `x1` and `x2` are between 0 and 1.
 */
export interface UnitBezier {
  readonly x1: number;
  readonly y1: number;
  readonly x2: number;
  readonly y2: number;
}

/** A map's whole camera. */
export interface Camera {
  readonly center: LatLng;
  /** The altitude of the center, in meters above sea level. */
  readonly centerAltitude: number;
  /** Insets from the map's edges. The camera centers within the rest. */
  readonly padding: EdgeInsets;
  readonly zoom: number;
  /** The rotation from north, in degrees. */
  readonly bearing: number;
  /** The tilt toward the horizon, in degrees. 0 looks straight down. */
  readonly pitch: number;
  /** The roll, in degrees. */
  readonly roll: number;
  /** The vertical field of view, in degrees. */
  readonly fieldOfView: number;
}

/** A camera, with only the parts that it sets. */
export interface CameraOptions {
  readonly center?: LatLng;
  /** The altitude of the center, in meters above sea level. */
  readonly centerAltitude?: number;
  /** Insets from the map's edges. The camera centers within the rest. */
  readonly padding?: EdgeInsets;
  /**
   * The screen point that a change to the zoom, bearing, or pitch keeps in
   * place. A {@link CameraOptions.center | center} overrides it.
   */
  readonly anchor?: ScreenPoint;
  readonly zoom?: number;
  /** The rotation from north, in degrees. */
  readonly bearing?: number;
  /** The tilt toward the horizon, in degrees. 0 looks straight down. */
  readonly pitch?: number;
  /** The roll, in degrees. */
  readonly roll?: number;
  /** The vertical field of view, in degrees. */
  readonly fieldOfView?: number;
}

/**
 * Which edge of the screen north points to.
 *
 * - `"up"`
 * - `"right"`
 * - `"down"`
 * - `"left"`
 */
export type NorthOrientation = "up" | "right" | "down" | "left";

/**
 * How the map keeps the camera within the world or within its bounds.
 *
 * - `"none"`
 * - `"height-only"`: Keeps the world filling the view from top to bottom.
 * - `"width-and-height"`: Keeps the world filling the view in both directions.
 * - `"screen"`: Keeps the whole view inside the map's bounds.
 */
export type ConstrainMode =
  | "none"
  | "height-only"
  | "width-and-height"
  | "screen";

/** A map's whole viewport: how it orients and constrains its view. */
export interface MapViewport {
  readonly northOrientation: NorthOrientation;
  readonly constrainMode: ConstrainMode;
  readonly frustumOffset: EdgeInsets;
  /**
   * Whether the camera's center stands on the terrain, in place of the center
   * altitude it's given, the style's included.
   */
  readonly centerClampedToGround: boolean;
  /**
   * Whether drags and zooms on a globe turn the bearing to keep the planet's
   * orientation, which lets a drag carry the camera over a pole.
   */
  readonly globeFreeBearing: boolean;
}

/**
 * A map's whole projection mode: whether it skews the map or draws it without
 * perspective.
 */
export interface ProjectionMode {
  /** Whether the map draws without perspective. */
  readonly axonometric: boolean;
  readonly xSkew: number;
  readonly ySkew: number;
}

/**
 * A projection that a style's
 * [projection](https://maplibre.org/maplibre-style-spec/projection/) names.
 *
 * - `"mercator"`
 * - `"vertical-perspective"`: Draws the map as a globe.
 * - `"globe"`: Draws the map as a globe at low zooms, and hands over to
 *   Mercator between zoom 11 and 12.
 */
export type ProjectionType = "mercator" | "vertical-perspective" | "globe";

/** A style's projection at one zoom: `from` turning into `to`. */
export interface ProjectionDefinition {
  readonly from: ProjectionType;
  readonly to: ProjectionType;
  /**
   * How far `from` has turned into `to`, from 0 to 1. Ignored when `from`
   * equals `to`. A value outside that range holds at the nearer end.
   */
  readonly transition: number;
}

/** One view of a map: its camera, size, and projection. */
export interface MapView {
  readonly camera: Camera;
  readonly extent: LogicalExtent;
  readonly projectionMode: ProjectionMode;
  readonly viewport: MapViewport;
  /** The style's projection at the camera's zoom. */
  readonly projection: ProjectionDefinition;
}

/**
 * How a graphics API's clip space holds depth.
 *
 * - `"zero-to-one"`: Clip z runs from 0 to w, as in Metal, Vulkan, WebGPU,
 *   Direct3D, and OpenGL with `glClipControl(GL_LOWER_LEFT, GL_ZERO_TO_ONE)`.
 * - `"negative-one-to-one"`: Clip z runs from -w to w, as in OpenGL by default.
 */
export type ClipDepthRange = "zero-to-one" | "negative-one-to-one";

/**
 * Where a frame drew the map, and the depth that it wrote there.
 *
 * World coordinates are Web Mercator's. x runs from 0 at 180° west to 1 at
 * 180° east, and on past both into the copies of the world beside the first. y
 * runs from 0 at the north edge of the Mercator world, about 85.05° north, to
 * 1 at its south edge. z is the altitude in meters above sea level, at the
 * scale of the heights of the map's 3D layers, and the map draws its ground at
 * 0.
 *
 * When the frame drew the map in a registered projection, such as `identity`, x
 * and y are that projection's instead, and the world has no copies: (0, 0) is
 * the top-left corner of the projection's tile 0/0/0, and (1, 1) its
 * bottom-right corner. For `identity`, the tile spans -90° to 90° of
 * longitude and of latitude.
 *
 * `matrix` takes a world point to the clip coordinates where the frame drew it,
 * with the camera's padding, roll, field of view, and center altitude, and the
 * map's viewport and projection mode. Clip y points up, as the map draws with
 * OpenGL, Metal, and WebGPU. The map negates clip y with Vulkan, so negate it
 * there too. At high zooms, single precision can't tell nearby world points
 * apart: subtract an origin near your geometry from its coordinates in double
 * precision, and fold the origin into the matrix, before you convert to float.
 *
 * Clip z follows {@link FrameProjection.clipDepthRange}, the convention of the
 * device's graphics API. With the API's default depth range of 0 to 1, a
 * fragment that you draw through `matrix` gets the depth that the map's 3D
 * layers, such as fill extrusions, wrote at the same place: 0 at {@link
 * FrameProjection.nearDistance} from the camera, up to {@link
 * FrameProjection.farDepth} at {@link FrameProjection.farDistance}.
 * Depth-tested against the frame's depth, your fragments hide behind the map's
 * 3D layers where those stand in front of them.
 *
 * The frame's depth starts at 1. The map's 3D layers write the depth of each of
 * their fragments. A 2D layer below every 3D layer of the style that draws
 * opaque fragments, such as an opaque fill, writes one depth over all of them,
 * wherever they are: the higher the layer, the lower its depth, and every one
 * between {@link FrameProjection.farDepth} and 1. Backgrounds, translucent
 * fragments, and the 2D layers above a 3D layer, such as labels, write no
 * depth. So what you draw through `matrix`, even on the ground, lies in front
 * of every 2D layer.
 *
 * While `globe` is true, the frame drew the map onto a globe, and its 2D layers
 * wrote no depth. `matrix` then is the map's Mercator one, which doesn't place
 * points on the globe.
 */
export interface FrameProjection {
  readonly matrix: Mat4;
  readonly clipDepthRange: ClipDepthRange;
  /**
   * The distance from the camera to the plane where the depth that you get
   * through `matrix` is 0, along the camera's view. Like {@link
   * FrameProjection.farDistance}, it is in pixels of the map at the camera's
   * zoom, where the world is 512 × 2^zoom pixels wide.
   */
  readonly nearDistance: number;
  /**
   * The distance to the plane where the depth is {@link
   * FrameProjection.farDepth}.
   */
  readonly farDistance: number;
  /** The depth at {@link FrameProjection.farDistance}, below 1. */
  readonly farDepth: number;
  /**
   * Whether the frame drew the map as a globe, alone or blending into Mercator.
   */
  readonly globe: boolean;
}

/**
 * How a map renders.
 *
 * - `"continuous"`: Renders continually as the map changes.
 * - `"static"`: Renders still images of a view.
 * - `"tile"`: Renders still images of single tiles.
 */
export type MapMode = "continuous" | "static" | "tile";

/**
 * How far the terrain's skirts reach down from the edges of its tiles, which
 * hide the gaps between tiles of different zooms.
 *
 * - `"auto"`: A fifth of a tile's width at the map's zoom.
 * - `"none"`: No skirts.
 */
export type TerrainSkirtLength = "auto" | "none";

/** Options for {@link Runtime.createMap}. */
export interface MapOptions {
  /**
   * The map's first size, and its scale factor. The map's render sessions
   * render at its scale factor.
   */
  readonly initialExtent: LogicalExtent;
  readonly mapMode: MapMode;
  /** The events that the map reports. Without it, the map reports them all. */
  readonly eventMask?: RuntimeEvents;
  /**
   * Whether the map keeps tiles in memory after they leave the view, so they
   * show again without loading. Without it, the map keeps them.
   */
  readonly tileCacheEnabled?: boolean;
  /**
   * Fonts for the text that a style's own fonts don't draw. A JSON array of
   * font files, each an object with a `url` and an optional `unicode-range`, as
   * in a font face of a style's `font-faces`. They shape, in order, the text
   * that glyph PBFs can't shape, such as Myanmar or Devanagari, or all the text
   * of a style without glyph PBFs, and draw the glyphs that come from local
   * fonts: those a style's PBFs lack, and CJK with {@link
   * MapOptions.localIdeographsEnabled | local ideographs}. Without them, the
   * system's fonts alone.
   */
  readonly fallbackFontFaces?: unknown;
  /**
   * Whether the map draws from the system's fonts what the style's fonts and
   * the {@link MapOptions.fallbackFontFaces | fallback font faces} don't: fonts
   * that the platform's font matcher picks for the font stack's names, or for
   * the character and the user's preferred languages. It shapes with them the
   * text that glyph PBFs can't shape, and all the text of a style without glyph
   * PBFs. Without it, the map does. The first map that uses them waits for the
   * matcher to load. In the browser, the browser draws those glyphs in the font
   * stack's families, then its sans-serif font, one at a time.
   */
  readonly systemFontsEnabled?: boolean;
  /**
   * Whether CJK ideographs, kana and hangul come from local fonts (the {@link
   * MapOptions.fallbackFontFaces | fallback font faces}, then the system's)
   * before glyph PBFs, rather than from a glyph PBF downloaded for every few
   * characters. Without it, they do.
   */
  readonly localIdeographsEnabled?: boolean;
  /** The terrain's skirts. Without it, `"auto"`. */
  readonly terrainSkirtLength?: TerrainSkirtLength;
  /**
   * The most GPU memory, in bytes, for the layers drawn over the terrain. Past
   * it, the terrain farthest from the center of the view looks blurrier.
   * Without it, there's no limit.
   */
  readonly terrainDrapeMemoryLimit?: bigint;
  /**
   * The language of the map's text, a BCP 47 tag such as `sr` or `zh-Hant`.
   * Fonts that draw some letters in forms of their own for a language, such as
   * Serbian Cyrillic's or Traditional Chinese's, draw the text in that
   * language's forms. It applies to the text that the map shapes with font
   * files: a style's `font-faces`, the {@link MapOptions.fallbackFontFaces |
   * fallback font faces} and the system's fonts. Without it, each font's
   * default forms.
   */
  readonly textLanguage?: string;
}

/**
 * What a command of a map or its render session changed, which its completion
 * resolves with.
 */
export interface MapUpdate {
  /** The first generation of the map's snapshots that includes the change. */
  readonly generation: bigint;
  /**
   * The first generation of the map's render updates, as its frames report
   * them, that includes the change.
   */
  readonly renderUpdateGeneration: bigint;
}

/** A map: a style, a camera, and the state that its render session draws. */
export declare class Map implements AsyncDisposable {
  /** A map comes only from the library. */
  private constructor();

  /**
   * Releases a map.
   *
   * Detach the map's render session first.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" while a render
   *   session that wasn't released is attached to the map, or when the map was
   *   released.
   */
  release(): Promise<void>;

  /**
   * Releases a map in any state, and finishes in the background.
   *
   * Use it from destructors and finalizers, and {@link Map.release} elsewhere.
   * A map that was released or disposed already is left as it is.
   */
  dispose(): void;

  /**
   * Copies the map's state.
   *
   * The copy doesn't wait for pending commands. To read the camera after they
   * apply, use {@link Map.getCamera}.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" until the map is
   *   ready, or when it was released.
   */
  getSnapshot(): MapSnapshot;

  /**
   * Sets the map's size and scale factor.
   *
   * The map keeps its loaded tiles. A map with a render session takes its size
   * and scale factor from the session, so resize the session instead.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the extent
   *   has no area, or a scale factor that isn't finite and positive.
   * @throws {@link MapLibreError} with kind "invalid-state" when the map has a
   *   render session, or was released.
   * @throws {@link MapLibreError} with kind "invalid-state" when a render
   *   session attached to the map before the resize applied.
   */
  resize(extent: LogicalExtent): Promise<MapUpdate>;

  /**
   * Renders a new frame of a continuous map, even when nothing changed.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  requestRepaint(): Promise<MapUpdate>;

  /**
   * Holds back the map's changes from rendering until {@link
   * Map.endCommandGroup}, so they show in the same frame.
   *
   * Groups nest, and the changes render when the outermost group ends.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  beginCommandGroup(): Promise<MapUpdate>;

  /**
   * Ends the group that {@link Map.beginCommandGroup} began.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  endCommandGroup(): Promise<MapUpdate>;

  /**
   * Merges `state` into the state of a feature.
   *
   * The state is a JSON object. Its keys replace the same keys in the feature's
   * state, and the other keys stay.
   *
   * The map keeps the state until it is removed, its source leaves the style,
   * or a style loads. Removing a source from the style removes the state of its
   * features, and a style that loads removes the state of every source, so a
   * later source with the same ID starts with no state. To set state for a new
   * style's sources, wait until {@link Map.setStyleUrl} or {@link
   * Map.setStyleJson} completes. The style load removes state set before then.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   selector has no source ID or feature ID, or the state isn't a JSON
   *   object.
   */
  setFeatureState(
    selector: FeatureStateSelector,
    state: unknown,
  ): Promise<MapUpdate>;

  /**
   * Reads the state of a feature, as a JSON object.
   *
   * The object is empty when the feature has no state, including after its
   * source leaves the style or a style loads, as {@link Map.setFeatureState}
   * describes.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   selector has no source ID or feature ID.
   */
  getFeatureState(
    selector: FeatureStateSelector,
    { signal }?: Abortable,
  ): Promise<unknown>;

  /**
   * Removes the feature state that a selector selects.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   selector has no source ID, or a
   *   {@link FeatureStateSelector.stateKey | state key} without a feature ID.
   */
  removeFeatureState(selector: FeatureStateSelector): Promise<MapUpdate>;

  /**
   * Renders a still image of a static or tile map.
   *
   * The map's render session draws the image once every resource that the image
   * needs has loaded. While the image waits, the session holds a frame demand
   * of its own for it, whose frame result names the still image:
   *
   * - It waits for the map to load what the image needs, and while every
   *   texture of a borrowed ring holds a frame.
   * - It finishes with the image's frame, and the image completes once that
   *   frame's result is queued. Frames of your own demands complete no image.
   * - Your demands never replace it, nor it them.
   * - A barrier ends it with no update, and a detach or a release of the
   *   session's target ends it as the target not being ready. The image gets a
   *   new demand once the barrier runs, the session has a target again, or the
   *   next session attaches.
   * - An image that fails ends its demand with no update.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" when the map is
   *   {@link MapMode | continuous}, or was released.
   * @throws {@link MapLibreError} with kind "invalid-state" while another still
   *   image is on its way or a command group is open.
   * @throws {@link MapLibreError} with kind "cancelled" when the map is
   *   released before the image is done.
   * @throws {@link MapLibreError} with kind "failed" when the style or a
   *   resource that the image needs fails to load, or rendering the image fails
   *   on the GPU.
   */
  requestStillImage({ signal }?: Abortable): Promise<void>;

  /**
   * Loads the map's style from `url`.
   *
   * The command completes once the style document has loaded and parsed. The
   * style's sources, sprites, and glyphs then load in the background.
   *
   * The map's style is loaded from the time a style document parses until the
   * next style load. While the style isn't loaded, the commands that change it
   * fail as invalid state. To change a new map's style without a style
   * document, first load an empty style, such as
   * `{"version":8,"sources":{},"layers":[]}`.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the URL is
   *   empty.
   * @throws {@link MapLibreError} with kind "failed" when the style document
   *   fails to load or isn't a valid style.
   * @throws {@link MapLibreError} with kind "cancelled" when the map is
   *   released, or another style load begins, before the style document parses.
   */
  setStyleUrl(url: string): Promise<MapUpdate>;

  /**
   * Loads the map's style from `json`.
   *
   * The command completes once the style has parsed, and the map's style is
   * then loaded, as {@link Map.setStyleUrl} describes. The style's sources,
   * sprites, and glyphs load in the background.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the JSON
   *   isn't a valid style. The map keeps its current style.
   */
  setStyleJson(json: unknown): Promise<MapUpdate>;

  /**
   * Reads the JSON of the style that the map loaded.
   *
   * The JSON doesn't include the changes made to the style since it loaded.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   */
  getLoadedStyleJson({ signal }?: Abortable): Promise<unknown>;

  /**
   * Reads the URL of the map's style, which is empty when the style came from
   * {@link Map.setStyleJson}.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   */
  getStyleUrl({ signal }?: Abortable): Promise<string>;

  /**
   * Selects the events that the map reports.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  setEvents(events: RuntimeEvents): Promise<MapUpdate>;

  /**
   * Logs debugging information about the map's style and sources.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  dumpDebugLogs(): Promise<MapUpdate>;

  /**
   * Sets how the map orients and constrains its view.
   *
   * Settings that the options leave out keep their values.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   {@link MapViewportOptions.frustumOffset | frustum offset} isn't finite
   *   and at least 0.
   */
  setViewportOptions(options?: MapViewportOptions): Promise<MapUpdate>;

  /**
   * Sets how the map picks the tiles to load, and at what detail.
   *
   * Settings that the options leave out keep their values.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   {@link MapTileOptions.prefetchZoomDelta | prefetch zoom delta} is above
   *   255, or a number isn't finite.
   */
  setTileOptions(options?: MapTileOptions): Promise<MapUpdate>;

  /**
   * Moves the camera, at once or with an animation, and completes once the
   * change ends.
   *
   * Camera fields that the camera options leave out keep their values, and the
   * change stops any running animation of the fields that it sets. A {@link
   * CameraUpdateMode | jump} ends as soon as the camera moves.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when a part of
   *   the camera or the animation is out of range, such as a number that isn't
   *   finite.
   */
  updateCamera(
    mode: CameraUpdateMode,
    options?: CameraOptions,
    animation?: AnimationOptions,
  ): Promise<CameraTransitionEnd>;

  /**
   * Moves the camera relative to where it is, and completes once the change
   * ends.
   *
   * The delta can pan the map's content by an offset on the screen, scale the
   * zoom, and add to the bearing and pitch. An anchor keeps one screen point in
   * place while the scale, bearing, or pitch changes.
   *
   * A delta that replaces an animated one starts from where that animation left
   * the camera, so the rest of the replaced change never happens. To reach an
   * exact camera, use {@link Map.updateCamera}.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when a part of
   *   the delta or the animation is out of range, or an anchor has no
   *   {@link CameraDelta.scale | scale}, {@link CameraDelta.bearing | bearing},
   *   or {@link CameraDelta.pitch | pitch} to hold in place.
   */
  applyCameraDelta(
    delta?: CameraDelta,
    animation?: AnimationOptions,
  ): Promise<CameraTransitionEnd>;

  /**
   * Stops every running camera animation where it is.
   *
   * Each stopped change ends as {@link CameraTransitionOutcome | cancelled}.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  cancelCameraTransitions(): Promise<MapUpdate>;

  /**
   * Stops the running camera animations whose {@link
   * AnimationOptions.transitionId | transition ID} is `transitionId`.
   *
   * Other animations keep running. Each stopped change ends as {@link
   * CameraTransitionOutcome | cancelled}.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  cancelCameraTransitionsWithId(transitionId: bigint): Promise<MapUpdate>;

  /**
   * Reads the map's camera, after the map applies the commands sent before.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   */
  getCamera({ signal }?: Abortable): Promise<CameraQueryResult>;

  /**
   * Computes a camera that fits `bounds` in the map's view.
   *
   * The camera sets the center, zoom, padding, bearing, and pitch, so moving to
   * it shows the view that it fits. Its zoom stays within the map's zoom
   * limits.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the bounds
   *   aren't on the globe or their southwest isn't south and west of their
   *   northeast, or a part of the fit is out of range.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the padding
   *   and margin leave no room for the area.
   */
  cameraForLatLngBounds(
    bounds: LatLngBounds,
    fitOptions?: CameraFitOptions,
    { signal }?: Abortable,
  ): Promise<CameraOptions>;

  /**
   * Computes a camera that fits `coordinates` in the map's view, as {@link
   * Map.cameraForLatLngBounds} does.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when there are
   *   no coordinates, one isn't on the globe, or a part of the fit is out of
   *   range.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the padding
   *   and margin leave no room for the area.
   */
  cameraForLatLngs(
    coordinates: readonly LatLng[],
    fitOptions?: CameraFitOptions,
    { signal }?: Abortable,
  ): Promise<CameraOptions>;

  /**
   * Computes a camera that fits a GeoJSON geometry in the map's view, as {@link
   * Map.cameraForLatLngBounds} does.
   *
   * The geometry is a GeoJSON geometry object with at least one coordinate, not
   * a feature.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   geometry isn't a GeoJSON geometry with a coordinate, or a part of the fit
   *   is out of range.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the padding
   *   and margin leave no room for the area.
   */
  cameraForGeometry(
    geometry: unknown,
    fitOptions?: CameraFitOptions,
    { signal }?: Abortable,
  ): Promise<CameraOptions>;

  /**
   * Moves the camera to fit `bounds` in the map's view, at once or with an
   * animation, and completes once the change ends.
   *
   * The camera is the one that {@link Map.cameraForLatLngBounds} computes after
   * the commands sent before this one apply. Animations of the padding,
   * bearing, and pitch that the fit leaves out keep running, unless the
   * change's center stops them, as `"replaced"` describes.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the bounds
   *   aren't on the globe or their southwest isn't south and west of their
   *   northeast, or a part of the fit or the animation is out of range.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the padding
   *   and margin leave no room for the area. The camera doesn't move.
   */
  fitCameraToLatLngBounds(
    bounds: LatLngBounds,
    mode: CameraUpdateMode,
    fitOptions?: CameraFitOptions,
    animation?: AnimationOptions,
  ): Promise<CameraTransitionEnd>;

  /**
   * Moves the camera to fit `coordinates` in the map's view, as {@link
   * Map.fitCameraToLatLngBounds} does.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when there are
   *   no coordinates, one isn't on the globe, or a part of the fit or the
   *   animation is out of range.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the padding
   *   and margin leave no room for the area. The camera doesn't move.
   */
  fitCameraToLatLngs(
    coordinates: readonly LatLng[],
    mode: CameraUpdateMode,
    fitOptions?: CameraFitOptions,
    animation?: AnimationOptions,
  ): Promise<CameraTransitionEnd>;

  /**
   * Moves the camera to fit a GeoJSON geometry in the map's view, as {@link
   * Map.fitCameraToLatLngBounds} does.
   *
   * The geometry is a GeoJSON geometry object with at least one coordinate, not
   * a feature.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   geometry isn't a GeoJSON geometry with a coordinate, or a part of the fit
   *   or the animation is out of range.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the padding
   *   and margin leave no room for the area. The camera doesn't move.
   */
  fitCameraToGeometry(
    geometry: unknown,
    mode: CameraUpdateMode,
    fitOptions?: CameraFitOptions,
    animation?: AnimationOptions,
  ): Promise<CameraTransitionEnd>;

  /**
   * Computes the area that the map would show with a camera.
   *
   * Camera fields that the options leave out come from the map's camera. The
   * longitudes can fall outside -180 to 180, so a view across the antimeridian
   * gives one continuous range.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when a part of
   *   the camera is out of range.
   */
  latLngBoundsForCamera(
    options?: CameraOptions,
    { signal }?: Abortable,
  ): Promise<LatLngBounds>;

  /**
   * Limits the camera's center to an area, and its zoom and pitch to ranges.
   *
   * Limits that the options leave out keep their values. When the camera is
   * outside the new limits, it moves inside them.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the options
   *   both set and remove the bounds, a number isn't finite, or a minimum is
   *   above its maximum.
   * @throws {@link MapLibreError} with kind "invalid-argument" , changing
   *   nothing, when the minimum zoom would be above the maximum zoom, the
   *   minimum pitch above the maximum pitch, or the maximum zoom below the
   *   lowest zoom that the map can show at its size.
   */
  setBounds(options?: BoundOptions): Promise<MapUpdate>;

  /**
   * Places the camera at a position and orientation in space.
   *
   * The map adjusts them to a camera that it can show. It stops the running
   * camera animations first, which end as {@link CameraTransitionOutcome |
   * cancelled}.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   position isn't finite, or the orientation isn't finite or has no length.
   */
  setFreeCameraOptions(options?: FreeCameraOptions): Promise<MapUpdate>;

  /**
   * Sets whether the map draws in perspective or axonometric projection, and
   * how much it skews the view.
   *
   * Settings that the options leave out keep their values.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when a skew
   *   isn't finite.
   */
  setProjectionMode(options?: ProjectionModeOptions): Promise<MapUpdate>;

  /**
   * Creates a gesture recognizer that moves the map's camera.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when an option
   *   is out of range.
   */
  createGestureRecognizer(options?: GestureOptions): GestureRecognizer;

  /**
   * Makes a plugin source ask for a tile again when the map needs it.
   *
   * `tileId` uses the source's configured `scheme`.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when `tileId` is
   *   out of range or the source named `sourceId` isn't a plugin source.
   */
  invalidateSourceTile(
    sourceId: string,
    tileId: CanonicalTileId,
  ): Promise<MapUpdate>;

  /**
   * Makes a plugin source ask again for the tiles intersecting `bounds` that
   * the map still needs.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when `bounds` is
   *   invalid or the source named `sourceId` isn't a plugin source.
   */
  invalidateSourceRegion(
    sourceId: string,
    bounds: LatLngBounds,
  ): Promise<MapUpdate>;

  /**
   * Clears all live and cached tiles of a plugin source so they load anew.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the source
   *   named `sourceId` isn't a plugin source.
   */
  clearSourceTiles(sourceId: string): Promise<MapUpdate>;

  /**
   * Attaches a render session that renders the map into `target`.
   *
   * The session renders on `device`. Without a device, the session creates a
   * device with the default options, and releases it when the session ends.
   *
   * Resolves with the render session once it's ready.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the target
   *   breaks a rule of its kind, such as a borrowed ring with depth textures,
   *   but not one for each of its textures, or when its size at the map's scale
   *   factor is too large.
   * @throws {@link MapLibreError} with kind "invalid-state" when the map
   *   already has a render session, or a window is minimized or has no client
   *   area.
   * @throws {@link MapLibreError} with kind "unsupported" when the device's
   *   {@link GpuDeviceCapabilities.targetKinds} lacks the target's kind, or,
   *   without a device, when no backend of this build renders to it, when
   *   {@link RenderSessionAttachOptions.driver} doesn't run sessions of the
   *   target's kind, when {@link RenderSessionAttachOptions.keepDepth} is set
   *   for a target other than an exported ring, or when a borrowed ring's depth
   *   format isn't one of the device's
   *   {@link GpuDeviceCapabilities.depthStencilFormats}.
   * @throws {@link MapLibreError} with kind "invalid-state" when a window was
   *   minimized or had no client area when the attach ran.
   * @throws {@link MapLibreError} with kind "unsupported" when the GPU or the
   *   graphics driver can't present to the window.
   * @throws {@link MapLibreError} with kind "failed" when the session has no
   *   device and the platform can't create one, or when the library can't
   *   create its graphics context or present to the window.
   */
  attach(
    target: RenderTarget,
    options: RenderSessionAttachOptions,
    device?: GpuDevice,
  ): Promise<RenderSession>;

  /**
   * Sets a value that the style's `global-state`
   * [expressions](https://maplibre.org/maplibre-style-spec/expressions/) read.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  setGlobalStateProperty(
    propertyName: string,
    propertyValue: unknown,
  ): Promise<MapUpdate>;

  /**
   * Reads the global state of the map's style as a JSON object.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   */
  getGlobalState({ signal }?: Abortable): Promise<unknown>;

  /**
   * Adds a source to the map's style.
   *
   * `sourceJson` is a
   * [source](https://maplibre.org/maplibre-style-spec/sources/) object.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "already-exists" when the style
   *   already has a source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when
   *   `sourceJson` isn't a valid source.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  addStyleSourceJson(sourceId: string, sourceJson: unknown): Promise<MapUpdate>;

  /**
   * Removes a source from the map's style.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-state" when a layer still
   *   uses the source, or while the map's style isn't loaded.
   */
  removeStyleSource(sourceId: string): Promise<MapUpdate>;

  /**
   * Reads a source of the map's style, or none when the style has no source
   * named `sourceId`.
   *
   * A tile source with a URL has no attribution until its TileJSON loads, which
   * raises a `"map-source-changed"` event.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty.
   */
  getStyleSource(
    sourceId: string,
    { signal }?: Abortable,
  ): Promise<StyleSourceInfo | undefined>;

  /**
   * Sets whether a source is volatile.
   *
   * The map doesn't store the tiles of a volatile source in the persistent
   * cache.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  setStyleSourceVolatile(
    sourceId: string,
    isVolatile: boolean,
  ): Promise<MapUpdate>;

  /**
   * Lists the sources of the map's style.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   */
  listStyleSources({ signal }?: Abortable): Promise<readonly StyleSourceInfo[]>;

  /**
   * Adds a GeoJSON source with no data.
   *
   * Give it data with {@link Map.setGeoJsonSourceData} or {@link
   * Map.setGeoJsonSourceUrl}. Its options stay fixed for as long as the style
   * holds it.
   *
   * `attribution` is the source's
   * [attribution](https://maplibre.org/maplibre-style-spec/sources/#attribution),
   * or none.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty, or a {@link GeoJsonSourceOptions | GeoJSON source option} is
   *   out of range.
   * @throws {@link MapLibreError} with kind "already-exists" when the style
   *   already has a source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when an option
   *   is out of range.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  addGeoJsonSource(
    sourceId: string,
    options?: GeoJsonSourceOptions,
    attribution?: string,
  ): Promise<MapUpdate>;

  /**
   * Makes a GeoJSON source load its data from `url`.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   or `url` is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the source
   *   named `sourceId` isn't a GeoJSON source.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  setGeoJsonSourceUrl(sourceId: string, url: string): Promise<MapUpdate>;

  /**
   * Replaces the data of a GeoJSON source.
   *
   * `data` is a GeoJSON feature collection, feature, or geometry. The library
   * prepares it for the source with the source's options, off the threads that
   * the caller and the runtime use, and the command completes once the source
   * holds it. Later commands don't wait for it. While the source is still
   * preparing earlier data, only the newest data waits to follow it.
   *
   * With {@link Map.setGeoJsonSourceSynchronousTiling | synchronous tiling} on,
   * the command prepares `data` before later commands run, so the data shows in
   * the next frame.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   or `data` is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the source
   *   named `sourceId` isn't a GeoJSON source, when `data` isn't valid GeoJSON,
   *   or when the source clusters and `data` isn't a feature collection of
   *   points. The source keeps its data.
   * @throws {@link MapLibreError} with kind "cancelled" when newer data for the
   *   source replaces `data` while it waits, or when the source's URL, its
   *   removal, a style load, or the map's release replaces the source's data
   *   before `data` is ready.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  setGeoJsonSourceData(sourceId: string, data: unknown): Promise<MapUpdate>;

  /**
   * Sets whether a GeoJSON source builds its tiles while the map renders.
   *
   * Building tiles while the map renders, instead of in the background, makes
   * new data show in the next frame. The setting replaces the
   * `synchronousUpdate` member of the source's JSON, which defaults to false.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the source
   *   named `sourceId` isn't a GeoJSON source.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  setGeoJsonSourceSynchronousTiling(
    sourceId: string,
    enabled: boolean,
  ): Promise<MapUpdate>;

  /**
   * Adds an image to the map's style, or replaces the image named `imageId`.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `imageId`
   *   is empty, the image has no pixels, a stride shorter than its rows or
   *   fewer pixels than its rows need, or an {@link StyleImageOptions | option}
   *   is invalid: a pixel ratio that isn't finite and positive, stretches that
   *   aren't finite, increasing and apart, or content insets that aren't finite
   *   or run backwards.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  setStyleImage(
    imageId: string,
    image: PremultipliedRgba8Image,
    options?: StyleImageOptions,
  ): Promise<MapUpdate>;

  /**
   * Removes an image from the map's style.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `imageId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   image named `imageId`.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  removeStyleImage(imageId: string): Promise<MapUpdate>;

  /**
   * Reads an image of the map's style, or none when the style has no image
   * named `imageId`.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `imageId`
   *   is empty.
   */
  getStyleImage(
    imageId: string,
    { signal }?: Abortable,
  ): Promise<StyleImageInfo | undefined>;

  /**
   * Adds an image source that shows `image`.
   *
   * `coordinates` are the image's four corners, clockwise from the top left.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty, there aren't four coordinates, a coordinate is off the globe,
   *   they all match, or the image has no pixels, a stride shorter than its
   *   rows or fewer pixels than its rows need.
   * @throws {@link MapLibreError} with kind "already-exists" when the style
   *   already has a source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  addImageSourceImage(
    sourceId: string,
    coordinates: readonly LatLng[],
    image: PremultipliedRgba8Image,
  ): Promise<MapUpdate>;

  /**
   * Makes an image source load its image from `url`.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   or `url` is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the source
   *   named `sourceId` isn't an image source.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  setImageSourceUrl(sourceId: string, url: string): Promise<MapUpdate>;

  /**
   * Replaces the image of an image source.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty, or the image has no pixels, a stride shorter than its rows or
   *   fewer pixels than its rows need.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the source
   *   named `sourceId` isn't an image source.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  setImageSourceImage(
    sourceId: string,
    image: PremultipliedRgba8Image,
  ): Promise<MapUpdate>;

  /**
   * Moves the image of an image source.
   *
   * `coordinates` are the image's four corners, clockwise from the top left.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty, there aren't four coordinates, a coordinate is off the globe,
   *   or they all match.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the source
   *   named `sourceId` isn't an image source.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  setImageSourceCoordinates(
    sourceId: string,
    coordinates: readonly LatLng[],
  ): Promise<MapUpdate>;

  /**
   * Reads the corners of an image source's image, clockwise from the top left.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   source named `sourceId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the source
   *   named `sourceId` isn't an image source.
   */
  getImageSourceCoordinates(
    sourceId: string,
    { signal }?: Abortable,
  ): Promise<readonly LatLng[]>;

  /**
   * Adds a layer to the map's style.
   *
   * `layerJson` is a [layer](https://maplibre.org/maplibre-style-spec/layers/)
   * object. The layer goes below the layer named `beforeLayerId`, or above
   * every layer without one.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   layer named `beforeLayerId`, or no source with the ID that the layer
   *   uses.
   * @throws {@link MapLibreError} with kind "already-exists" when the style
   *   already has a layer with the new layer's ID.
   * @throws {@link MapLibreError} with kind "invalid-argument" when `layerJson`
   *   isn't a valid layer.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  addStyleLayerJson(
    layerJson: unknown,
    beforeLayerId?: string,
  ): Promise<MapUpdate>;

  /**
   * Removes a layer from the map's style.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `layerId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   layer named `layerId`.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  removeStyleLayer(layerId: string): Promise<MapUpdate>;

  /**
   * Reads a layer of the map's style, or none when the style has no layer named
   * `layerId`.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `layerId`
   *   is empty.
   */
  getStyleLayer(
    layerId: string,
    { signal }?: Abortable,
  ): Promise<StyleLayerInfo | undefined>;

  /**
   * Lists the layers of the map's style, from bottom to top.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   */
  listStyleLayers({ signal }?: Abortable): Promise<readonly StyleLayerInfo[]>;

  /**
   * Moves a layer of the map's style below the layer named `beforeLayerId`, or
   * above every layer without one.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `layerId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   layer named `layerId` or `beforeLayerId`.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  moveStyleLayer(layerId: string, beforeLayerId?: string): Promise<MapUpdate>;

  /**
   * Reads a layer of the map's style as a
   * [layer](https://maplibre.org/maplibre-style-spec/layers/) object, or none
   * when the style has no layer named `layerId`.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `layerId`
   *   is empty.
   */
  getStyleLayerJson(
    layerId: string,
    { signal }?: Abortable,
  ): Promise<unknown | undefined>;

  /**
   * Sets a [root property](https://maplibre.org/maplibre-style-spec/root/) of
   * the map's style, such as `light`, `sky`, `projection`, or `terrain`,
   * without reloading the style.
   *
   * `propertyName` is a root property other than `sources` and `layers`, which
   * the source and layer methods change, or an extension's member, named
   * `<namespace>:<name>`. A `null` `propertyValue` resets the property to its
   * default, as if the style didn't set it.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when
   *   `propertyName` is empty.
   * @throws {@link MapLibreError} with kind "invalid-argument" when
   *   `propertyName` isn't a root property, is `sources` or `layers`, or when
   *   `propertyValue` isn't a valid value for it.
   * @throws {@link MapLibreError} with kind "unsupported" when the library
   *   can't change the property while the style is loaded. Load a style that
   *   sets it instead.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  setStyleRootProperty(
    propertyName: string,
    propertyValue: unknown,
  ): Promise<MapUpdate>;

  /**
   * Reads a [root property](https://maplibre.org/maplibre-style-spec/root/) of
   * the map's style, or none when neither the style nor the library sets it.
   * The library can give a property a value of its own, such as a default
   * `transition`.
   *
   * The value can differ in form from the value that was set: a color set as
   * `"#ff0000"` reads back as `"rgba(255,0,0,1)"`.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when
   *   `propertyName` is empty.
   * @throws {@link MapLibreError} with kind "invalid-argument" when
   *   `propertyName` isn't a root property, or is `sources` or `layers`.
   */
  getStyleRootProperty(
    propertyName: string,
    { signal }?: Abortable,
  ): Promise<unknown | undefined>;

  /**
   * Sets the default transition of the map's style.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   {@link StyleTransitionOptions.durationMs | duration} or
   *   {@link StyleTransitionOptions.delayMs | delay} is negative or not finite,
   *   or the {@link StyleTransitionOptions.easing | easing} has a value that
   *   isn't finite or an x outside [0, 1].
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  setStyleTransitionOptions(
    options?: StyleTransitionOptions,
  ): Promise<MapUpdate>;

  /**
   * Reads the default transition of the map's style.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   */
  getStyleTransitionOptions({
    signal,
  }?: Abortable): Promise<StyleTransitionOptions>;

  /**
   * Sets a property of a layer in the map's style.
   *
   * `propertyName` is one of the layer's layout or paint
   * [properties](https://maplibre.org/maplibre-style-spec/layers/), `filter`,
   * `minzoom`, `maxzoom`, `source`, or `source-layer`, or an extension's
   * member, named `<namespace>:<name>`. A `null` `propertyValue` resets any of
   * these but `source` and `source-layer` to its default.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `layerId`
   *   or `propertyName` is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   layer named `layerId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when
   *   `propertyValue` isn't a valid value of the property.
   * @throws {@link MapLibreError} with kind "invalid-state" while the map's
   *   style isn't loaded.
   */
  setStyleLayerProperty(
    layerId: string,
    propertyName: string,
    propertyValue: unknown,
  ): Promise<MapUpdate>;

  /**
   * Reads a property of a layer in the map's style, or none when the layer
   * doesn't set it.
   *
   * The value can differ in form from the value that was set: a color set as
   * `"#ff0000"` reads back as `"rgba(255,0,0,1)"`.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `layerId`
   *   or `propertyName` is empty.
   * @throws {@link MapLibreError} with kind "not-found" when the style has no
   *   layer named `layerId`.
   */
  getStyleLayerProperty(
    layerId: string,
    propertyName: string,
    { signal }?: Abortable,
  ): Promise<unknown | undefined>;

  /**
   * Makes the style re-evaluate what reads host-dependent expression functions,
   * those that a plugin registers as reading the host's state, in the next
   * frame: the style properties, color ramps, and tiled layouts that use one of
   * `functionNames`, or any of them when `functionNames` is empty.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when a name is
   *   empty.
   */
  invalidateExpressionFunctions(
    functionNames: readonly string[],
  ): Promise<MapUpdate>;

  /**
   * Releases the map, as {@link Map.release} does, unless it was released or
   * disposed already, as an `await using` declaration's scope ends. When the
   * release fails, it disposes of the map, as {@link Map.dispose} does, and
   * throws the release's error.
   */
  [Symbol.asyncDispose](): Promise<void>;
}

/**
 * How the map picks the level of detail of its tiles.
 *
 * - `"default"`: Uses the most detail at the center of the screen.
 * - `"distance"`: Uses the most detail closest to the camera.
 */
export type TileLodMode = "default" | "distance";

/**
 * All the settings for how a map picks the tiles to load, as {@link
 * MapTileOptions} sets them.
 */
export interface MapTileSettings {
  /** How many zoom levels lower the map also loads tiles for. */
  readonly prefetchZoomDelta: number;
  /** The radius around the view point, in tiles, that keeps full detail. */
  readonly lodMinRadius: number;
  /** Scales the distance to the view point. */
  readonly lodScale: number;
  /** The pitch, in degrees, above which the map lowers the detail. */
  readonly lodPitchThreshold: number;
  /** Zoom levels to add for picking the detail. */
  readonly lodZoomShift: number;
  readonly lodMode: TileLodMode;
}

/** All the limits on a map's camera, as {@link BoundOptions} sets them. */
export interface CameraBounds {
  /**
   * The area that the camera's center stays within, which covers the whole
   * world when the camera is {@link CameraBounds.unbounded | unbounded}.
   */
  readonly bounds: LatLngBounds;
  /** Whether no area limits the camera's center. */
  readonly unbounded: boolean;
  readonly minZoom: number;
  readonly maxZoom: number;
  /** The lowest pitch, in degrees. */
  readonly minPitch: number;
  /** The highest pitch, in degrees. */
  readonly maxPitch: number;
}

/**
 * A map camera's whole position and orientation in three dimensions, as {@link
 * FreeCameraOptions} sets them.
 */
export interface FreeCamera {
  readonly position: Vec3;
  readonly orientation: Quaternion;
}

/** A map's state, as {@link Map.getSnapshot} reads it. */
export interface MapSnapshot {
  /** Grows with each change to the map's state. */
  readonly generation: bigint;
  /** Whether the style and every resource that the view needs have loaded. */
  readonly fullyLoaded: boolean;
  /**
   * Whether a gesture recognizer's gesture, or the glide and snap after it,
   * moves the camera.
   */
  readonly gestureInProgress: boolean;
  /** Whether a camera change is still animating. */
  readonly transitionInProgress: boolean;
  /** The events that the map reports. */
  readonly eventMask: RuntimeEvents;
  /** Counts the render updates that the map has made for its render session. */
  readonly latestRenderUpdateGeneration: bigint;
  readonly tile: MapTileSettings;
  readonly bounds: CameraBounds;
  readonly freeCamera: FreeCamera;
  readonly view: MapView;
  /** Whether the map draws as a globe, alone or blending into Mercator. */
  readonly globeRendering: boolean;
}

/**
 * The ID of a feature in a source, as the source's data gives it.
 *
 * The map compares feature IDs as text. A number names the same feature as the
 * string of its shortest decimal form, so 7, 7.0, and "7" name one feature.
 *
 * Its `kind` is one of:
 *
 * - `"string"`
 * - `"unsigned-integer"`
 * - `"signed-integer"`
 * - `"number"`: A finite number.
 */
export type FeatureId =
  | { readonly kind: "string"; readonly value: string }
  | { readonly kind: "unsigned-integer"; readonly value: bigint }
  | { readonly kind: "signed-integer"; readonly value: bigint }
  | { readonly kind: "number"; readonly value: number };

/** The features whose state to set, read, or remove. */
export interface FeatureStateSelector {
  readonly sourceId: string;
  /** The source layer, for a vector source. Other sources have none. */
  readonly sourceLayerId?: string;
  /**
   * The feature's ID. Setting or reading state needs it. Without it, {@link
   * Map.removeFeatureState} removes the state of every feature in the source
   * layer.
   */
  readonly featureId?: FeatureId;
  /**
   * The one key that {@link Map.removeFeatureState} removes, which needs a
   * {@link FeatureStateSelector.featureId | feature ID}. Without it, it removes
   * every key.
   */
  readonly stateKey?: string;
}

// ---- plugin_source ----

// Register asynchronous tile source types, answer their tile requests from any
// thread, and reload the tiles of sources whose tiles a host's plugin supplies.

/**
 * Whether a plugin source counts tile rows from the north (XYZ) or the south
 * (TMS).
 *
 * - `"xyz"`
 * - `"tms"`
 */
export type PluginTileScheme = "xyz" | "tms";

/**
 * How urgently the map needs a tile.
 *
 * - `"required"`
 * - `"optional"`: A tile that the map prefetches, or shows in place of a tile
 *   that hasn't loaded.
 */
export type PluginTileNecessity = "required" | "optional";

/** The default GeoJSON tiling options of a geometry plugin source type. */
export interface PluginGeometrySourceOptions {
  /**
   * The tile buffer's width in pixels, 128 by default. `buffer` * 8192 / the
   * tile size must be at most 65535.
   */
  readonly buffer?: number;
  /** The simplification tolerance in pixels, 0.375 by default. */
  readonly tolerance?: number;
  /**
   * Whether to cut geometry at the outer edge of a tile's buffer, false by
   * default.
   */
  readonly clip?: boolean;
  /** Whether to wrap geometry across the antimeridian, false by default. */
  readonly wrap?: boolean;
}

/** The default elevation options of a raster DEM plugin source type. */
export interface PluginRasterDemSourceOptions {
  /** How the tiles encode elevation, `"mapbox"` by default. */
  readonly encoding?: StyleRasterDemEncoding;
}

/**
 * The kind of tiles that a plugin source type supplies, with the kind's
 * defaults.
 *
 * Its `kind` is one of:
 *
 * - `"geometry"`: GeoJSON, Mapbox Vector Tiles or MapLibre Tiles.
 * - `"raster"`: Encoded images.
 * - `"raster-dem"`: Encoded images of elevation.
 */
export type PluginSourceKindOptions =
  | ({ readonly kind: "geometry" } & PluginGeometrySourceOptions)
  | { readonly kind: "raster" }
  | ({ readonly kind: "raster-dem" } & PluginRasterDemSourceOptions);

/**
 * A plugin source type and its sources' defaults, for {@link
 * RegistryBuilder.tileRequests}.
 *
 * A source of the type in style JSON overrides these defaults with its standard
 * members, `minzoom`, `maxzoom`, `tileSize`, `scheme`, `bounds` and
 * `attribution`, and the kind's, `encoding`, `buffer`, `tolerance`, `clip` and
 * `wrap`. Each fetch passes the source's JSON object as it is.
 */
export interface PluginSourceTypeOptions {
  /** The type's name, the sources' `"type"` in style JSON. */
  readonly name: string;
  /** The kind of tiles that the type's sources supply. */
  readonly kind: PluginSourceKindOptions;
  /** The lowest zoom level, a whole number from 0 to 32, 0 by default. */
  readonly minZoom?: number;
  /** The highest zoom level, a whole number from 0 to 32, 22 by default. */
  readonly maxZoom?: number;
  /**
   * The width of a tile in pixels, a power of two from 1 to 8192, 512 by
   * default.
   */
  readonly tileSize?: number;
  /** How the type counts tile rows, `"xyz"` by default. */
  readonly scheme?: PluginTileScheme;
  /** The area that the type's tiles cover, or none for the whole world. */
  readonly bounds?: LatLngBounds;
  /** The attribution of the type's sources, or none. */
  readonly attribution?: string;
  /**
   * Whether the sources also fetch the tiles that the map needs only {@link
   * PluginTileNecessity | optionally}, false by default.
   */
  readonly fetchesOptional?: boolean;
}

/** A tile fetch that the map asks a plugin source for. */
export interface PluginTileFetchInfo {
  /** The source's ID in the map's style. */
  readonly sourceId: string;
  /** The source's object in the style, as it is. */
  readonly optionsJson: unknown;
  /**
   * The tile, whose rows count as the source's {@link
   * PluginSourceTypeOptions.scheme | scheme} says.
   */
  readonly tileId: CanonicalTileId;
  readonly necessity: PluginTileNecessity;
  /**
   * The name of the map's projection, `"mercator"` or a registered
   * projection's.
   */
  readonly projectionName: string;
  /** The tile's bounds in the projection's coordinates. */
  readonly tileBounds: CrsBounds;
}

/**
 * When a delivered tile was modified and when it expires, which the map's cache
 * keeps to the second.
 */
export interface PluginTileTimes {
  readonly modifiedUnixMs?: bigint;
  readonly expiresUnixMs?: bigint;
}

/**
 * A geometry tile as GeoJSON: a `FeatureCollection`, a `Feature` or a geometry.
 */
export interface PluginTileJson {
  readonly json: unknown;
  readonly times: PluginTileTimes;
}

/** A tile's encoded bytes. */
export interface PluginTileBytes {
  readonly bytes: Uint8Array;
  readonly times: PluginTileTimes;
}

/** Why a tile failed to load. */
export interface PluginTileError {
  readonly message: string;
  /**
   * Whether the map may ask for the tile again, such as before it renders a
   * still image.
   */
  readonly retrying: boolean;
}

/**
 * The answer to a plugin source's tile request, for {@link
 * TileRequest.deliver}.
 *
 * Its `kind` is one of:
 *
 * - `"geo-json"`: GeoJSON, for a geometry source.
 * - `"mvt"`: Mapbox Vector Tile bytes, for a geometry source. Empty bytes are
 *   an empty tile.
 * - `"mlt"`: MapLibre Tile bytes, for a geometry source. Empty bytes are an
 *   empty tile.
 * - `"encoded-image"`: A PNG, JPEG or WebP image, for a raster or raster DEM
 *   source.
 * - `"empty"`: An empty tile, for a source of any kind.
 * - `"missing"`: No tile, so the map shows the tiles of lower zoom levels in
 *   its place.
 * - `"error"`: A failure to load the tile.
 */
export type PluginTileResponse =
  | ({ readonly kind: "geo-json" } & PluginTileJson)
  | ({ readonly kind: "mvt" } & PluginTileBytes)
  | ({ readonly kind: "mlt" } & PluginTileBytes)
  | ({ readonly kind: "encoded-image" } & PluginTileBytes)
  | ({ readonly kind: "empty" } & PluginTileTimes)
  | { readonly kind: "missing" }
  | ({ readonly kind: "error" } & PluginTileError);

/**
 * A plugin source's tile fetch, which its host answers.
 *
 * Answer it once with {@link TileRequest.deliver | deliver}, now or later.
 * Dropping it without an answer fails the tile load.
 */
export declare class TileRequest {
  /** A tile request comes only from the library. */
  private constructor();

  /**
   * Answers the request.
   *
   * The map ignores the answer to a request that it {@link
   * TileRequest.waitForCancellation | cancelled}. A failed answer fails the
   * tile load, as dropping the request does.
   *
   * The call consumes the tile request: a later call on it throws a {@link
   * MapLibreError} with kind "invalid-state".
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   response doesn't suit the source's kind, such as GeoJSON, MVT or MLT for
   *   a raster source or an encoded image for a geometry source, when the
   *   GeoJSON fails to parse, or when an encoded image's bytes are empty.
   * @throws {@link MapLibreError} with kind "invalid-state" when the request
   *   was answered.
   */
  deliver(response: PluginTileResponse): void;

  /**
   * Waits for the map to cancel the request, as it does once it no longer needs
   * the tile or reloads it, so that the source can stop working on it.
   *
   * Completes with true once the map cancels the request, at once if it has,
   * and with false once the request is answered or dropped first.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" when the request
   *   was answered, or an earlier cancellation of it is pending.
   */
  waitForCancellation({ signal }?: Abortable): Promise<boolean>;
}

/**
 * A tile fetch that the map asks a plugin source for, with the request that
 * answers it.
 */
export interface TileRequested {
  /** The tile that the map asks for. */
  readonly info: PluginTileFetchInfo;
  /** The request, which its answer takes and dropping fails. */
  readonly request: TileRequest;
}

// ---- projection ----

// Convert between coordinates, screen points, and projected meters.

/** A point in the Web Mercator projection, in meters. */
export interface ProjectedMeters {
  readonly northing: number;
  readonly easting: number;
}

/** A point in a coordinate reference system's planar coordinates. */
export interface CrsPoint {
  readonly x: number;
  readonly y: number;
}

/**
 * An axis-aligned rectangle in a coordinate reference system's planar
 * coordinates, from its least `x` and `y` to its greatest, with `y` growing
 * north.
 */
export interface CrsBounds {
  readonly min: CrsPoint;
  readonly max: CrsPoint;
}

/**
 * Converts coordinates as a map does, for one view of it.
 *
 * Over terrain, coordinates convert on the ground that the map drew. The
 * projection doesn't follow the map, so create a new one after the map's view
 * or terrain changes.
 */
export declare class MapProjection {
  /**
   * Creates a projection for a view of a map, such as a frame's, or for the
   * map's current view without one.
   *
   * A view doesn't record a registered projection, so a projection of a view
   * converts in the view's {@link MapView.projection | projection}, Mercator or
   * a globe, unless the map draws in a registered projection now, which it
   * converts in instead.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when a part of
   *   the view is out of range.
   * @throws {@link MapLibreError} with kind "invalid-state" until the map is
   *   ready, or when it was released.
   */
  constructor(forMap: Map, view?: MapView);

  /** Reads the projection's camera. */
  getCamera(): Camera;

  /**
   * Moves the projection's camera, without changing the map.
   *
   * Camera fields that the options leave out keep their values. The style's
   * projection stays as the view had it, even at another zoom.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when a part of
   *   the camera is out of range.
   */
  setCamera(options?: CameraOptions): void;

  /**
   * Finds the screen point of a coordinate.
   *
   * The point is in the copy of the world nearest the camera's center. On a
   * globe, a coordinate on the far side also gets a point; {@link
   * MapProjection.isLocationOccluded} says whether the globe hides it.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   coordinate isn't on the globe.
   */
  pixelForLatLng(coordinate: LatLng): ScreenPoint;

  /**
   * Reports whether the globe hides a coordinate from the camera.
   *
   * Mercator hides nothing, so this reports false unless the view's style
   * projection draws a globe.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   coordinate isn't on the globe.
   */
  isLocationOccluded(coordinate: LatLng): boolean;

  /**
   * Finds the coordinate at a screen point.
   *
   * The longitude stays between -180 and 180.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the point
   *   isn't finite.
   */
  latLngForPixel(point: ScreenPoint): LatLng;

  /**
   * Finds the coordinate at a screen point, without wrapping its longitude.
   *
   * The longitude can fall outside -180 to 180, to show which copy of the world
   * the point is in.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the point
   *   isn't finite.
   */
  latLngForPixelUnwrapped(point: ScreenPoint): LatLng;

  /**
   * Finds the screen points of several coordinates, as {@link
   * MapProjection.pixelForLatLng} does.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when a
   *   coordinate isn't on the globe.
   */
  pixelsForLatLngs(coordinates: readonly LatLng[]): readonly ScreenPoint[];

  /**
   * Finds the coordinates at several screen points, as {@link
   * MapProjection.latLngForPixel} does.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when a point
   *   isn't finite.
   */
  latLngsForPixels(points: readonly ScreenPoint[]): readonly LatLng[];

  /**
   * Finds the coordinates at several screen points, as {@link
   * MapProjection.latLngForPixelUnwrapped} does.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when a point
   *   isn't finite.
   */
  latLngsForPixelsUnwrapped(points: readonly ScreenPoint[]): readonly LatLng[];

  /**
   * Reads the height of the terrain that the map drew at a coordinate, in
   * meters above sea level with the terrain's exaggeration, or none where the
   * map drew no terrain.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   coordinate isn't on the globe.
   */
  getTerrainElevation(coordinate: LatLng): number | undefined;

  /**
   * Computes how many meters one screen pixel covers at `latitude`, at the
   * projection's zoom.
   *
   * The result ignores the camera's pitch.
   *
   * When the map's style projection is a registered one, such as `identity`, a
   * pixel can cover more meters in one direction than in another. The result is
   * then the meters that a pixel covers from left to right on the screen, at
   * `latitude` on the longitude of the camera's center, which a scale bar or an
   * accuracy circle there measures with.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   latitude isn't from -90 to 90.
   */
  metersPerPixelAtLatitude(latitude: number): number;
}

/** The functions of the projection module. */
export declare const projection: {
  /**
   * Converts a coordinate to meters in the Web Mercator projection.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   coordinate isn't on the globe.
   */
  projectLatLng(coordinate: LatLng): ProjectedMeters;

  /**
   * Converts meters in the Web Mercator projection to a coordinate.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the meters
   *   aren't finite.
   */
  unprojectMeters(meters: ProjectedMeters): LatLng;
};

// ---- query ----

// Find the features on the map or in a source.

/** A line through points on the screen. */
export interface ScreenLineString {
  readonly points: readonly ScreenPoint[];
}

/**
 * The screen area that a rendered feature query covers, in logical pixels from
 * the map's top-left corner.
 *
 * Its `kind` is one of:
 *
 * - `"point"`
 * - `"box"`: A box covers only its part inside the map, so a box past every
 *   edge covers the whole map.
 * - `"line-string"`: A line through one or more points.
 */
export type RenderedQueryGeometry =
  | ({ readonly kind: "point" } & ScreenPoint)
  | ({ readonly kind: "box" } & ScreenBox)
  | ({ readonly kind: "line-string" } & ScreenLineString);

/** Options for {@link RenderSession.queryRenderedFeatures}. */
export interface RenderedFeatureQueryOptions {
  /** The layers to query. Without them, the query covers every layer. */
  readonly layerIds?: readonly string[];
  /**
   * A [filter](https://maplibre.org/maplibre-style-spec/expressions/) that each
   * feature must match. Without one, every feature matches.
   */
  readonly filter?: unknown;
}

/** Options for {@link RenderSession.querySourceFeatures}. */
export interface SourceFeatureQueryOptions {
  /**
   * The source layers to query. A vector source finds features only in the
   * source layers named here.
   */
  readonly sourceLayerIds?: readonly string[];
  /**
   * A [filter](https://maplibre.org/maplibre-style-spec/expressions/) that each
   * feature must match. Without one, every feature matches.
   */
  readonly filter?: unknown;
}

/** A feature that a rendered feature query found. */
export interface RenderedFeature {
  /** The feature, as a GeoJSON feature. */
  readonly feature: unknown;
  /** The layer that drew the feature. */
  readonly layerId: string;
  readonly sourceId: string;
  /** The feature's source layer, or none when its source has none. */
  readonly sourceLayerId?: string;
  /** The feature's state, as a JSON object, or none when it has no state. */
  readonly state?: unknown;
}

/** A feature that a source feature query found. */
export interface SourceFeature {
  /** The feature, as a GeoJSON feature. */
  readonly feature: unknown;
  /** The feature's source layer, or none when its source has none. */
  readonly sourceLayerId?: string;
}

// ---- registry ----

// Build registries of layer types, source types, expression functions, and
// projections for runtimes.

/**
 * An immutable set of layer types, source types, expression functions, and
 * projections, which runtimes and style expressions use.
 */
export declare class Registry {
  /** A registry comes only from the library. */
  private constructor();
}

/**
 * Builds a {@link Registry}: a host registers the built-ins and its own layer
 * types, source types, expression functions, and projections on it, and then
 * builds the registry, after which the builder takes no more.
 */
export declare class RegistryBuilder {
  /**
   * Creates an empty registry builder.
   *
   * {@link RegistryBuilder.registerBuiltins | Register the built-ins} and any
   * other layer or source types, and then {@link RegistryBuilder.build | build
   * the registry}.
   */
  constructor();

  /**
   * Registers the MapLibre Style Spec's built-in layer types, source types,
   * expression functions, and projections.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" when the builder
   *   was built, or a plugin's entry function is still running on it.
   * @throws {@link MapLibreError} with kind "already-exists" when the built-ins
   *   were registered already, or one of them has the name of a type or
   *   function that the builder has. The builder is left as it was.
   */
  registerBuiltins(): void;

  /**
   * Builds an immutable registry of the builder's registrations, which move
   * into it. The builder takes no more registrations after.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" when the builder
   *   was built, or a plugin's entry function is still running on it.
   */
  build(): Registry;

  /**
   * Loads a compiled plugin: runs its entry function, which registers the
   * plugin's layer types, expression functions, projections and style members
   * on the builder. The registrations take effect only if the entry function
   * succeeds; otherwise the builder is left as it was.
   *
   * The library keeps its own reference to a WebAssembly module before the load
   * returns, and never frees an entry point's user data, which stays yours.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the library
   *   path is empty, a WebAssembly module is not a `WebAssembly.Module` or
   *   lacks the plugin ABI's exports, or a registration's descriptor is
   *   invalid.
   * @throws {@link MapLibreError} with kind "invalid-state" when the builder
   *   was built, or another plugin's entry function is still running on it.
   * @throws {@link MapLibreError} with kind "unsupported" when this platform
   *   can't load the module's kind: a library path in the browser, a
   *   WebAssembly module anywhere else, or an entry point from a language that
   *   can't link a plugin into the library's module, such as a browser's
   *   JavaScript.
   * @throws {@link MapLibreError} with kind "not-found" when the library or its
   *   entry function is not found.
   * @throws {@link MapLibreError} with kind "already-exists" when a
   *   registration's name is taken. The builder is left as it was.
   * @throws {@link MapLibreError} with kind "failed" when loading or
   *   instantiating the module failed, or the entry function failed.
   * @remarks In a browser, tile workers' Web Workers load a WebAssembly
   *   module's plugin too. An entry point's registrations run only in the
   *   library's own module, so maps of the registry lay out their tiles on
   *   their own thread.
   */
  loadPlugin(plugin: PluginModule): void;

  /**
   * Registers a plugin source type, whose sources' tiles a callback fetches.
   *
   * The builder keeps the callback until it's built or dropped, and then its
   * registry, each runtime, map source and tile request that uses the type,
   * until they are all gone.
   *
   * Returns a {@link Stream} of {@link TileRequested} items, which ends when
   * the library stops sending them, as when another call takes its place.
   *
   * At most 256 items wait: a full stream drops the newest, and counts it in
   * {@link Stream.dropped}.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the name is
   *   empty, a zoom level isn't a whole number from 0 to 32 or the lowest is
   *   greater than the highest, the tile size isn't a power of two from 1 to
   *   8192, the bounds are invalid, the tolerance is negative or not finite, or
   *   the buffer is too wide for the tile size.
   * @throws {@link MapLibreError} with kind "invalid-state" when the builder
   *   was built, or a plugin's entry function is still running on it.
   * @throws {@link MapLibreError} with kind "already-exists" when the builder
   *   has a source type of the name.
   */
  tileRequests(options: PluginSourceTypeOptions): Stream<TileRequested>;
}

/**
 * A compiled plugin, which {@link RegistryBuilder.loadPlugin} loads.
 *
 * Its `kind` is one of:
 *
 * - `"library-path"`: A shared library, which the library opens by its path.
 *   Only on Android, FreeBSD, iOS, Linux, macOS, OpenHarmony, tvOS, visionOS
 *   and Windows.
 * - `"entry-point"`: A plugin's entry function in this process. In the browser,
 *   only a plugin linked into the library's own module, by an app that links
 *   the library itself; its registrations run only there, so that maps lay out
 *   their tiles on their own thread rather than in tile workers.
 * - `"web-module"`: A plugin's own WebAssembly module. Only on the web.
 */
export type PluginModule =
  | ({ readonly kind: "library-path" } & PluginLibraryPathModule)
  | ({ readonly kind: "entry-point" } & PluginEntryPointModule)
  | ({ readonly kind: "web-module" } & PluginWebModule);

/** A plugin in a shared library. */
export interface PluginLibraryPathModule {
  /** The library's path. */
  readonly path: string;
  /**
   * The name of the plugin's entry function in the library; none for the plugin
   * ABI's default name.
   */
  readonly symbol?: string;
  /** The bytes that the entry function gets, as the plugin defines them. */
  readonly config: Uint8Array;
}

/** A plugin's entry function in this process. */
export interface PluginEntryPointModule {
  /** The plugin's entry function, as the plugin ABI declares it. */
  readonly entry: bigint;
  /**
   * The pointer that the entry function gets. It is yours: the library never
   * frees it.
   */
  readonly userData?: bigint;
  /** The bytes that the entry function gets, as the plugin defines them. */
  readonly config: Uint8Array;
}

/** A plugin's own WebAssembly module. */
export interface PluginWebModule {
  /**
   * The plugin's `WebAssembly.Module`, with the plugin ABI's exports. The
   * library keeps its own reference to it before the load returns.
   */
  readonly module: object;
  /**
   * The bytes that the plugin's entry function gets, as the plugin defines
   * them.
   */
  readonly config: Uint8Array;
}

// ---- render_session ----

// The life of a render session, its frame demands and results, and the work it
// runs on its driver.

/**
 * The token of the frame results of the demand that a session holds for a still
 * image of its map, which says how that demand runs. Your own demands can't use
 * it.
 */
export declare const FRAME_DEMAND_TOKEN_STILL_IMAGE = 18446744073709551615n;

/**
 * The token of the frame results of the demands of a session's frame pacing,
 * which {@link RenderSession.setFramePacing} sets. Your own demands can't use
 * it.
 */
export declare const FRAME_DEMAND_TOKEN_PACED = 18446744073709551614n;

/** Options for attaching a render session to a map. */
export interface RenderSessionAttachOptions {
  /**
   * The thread that runs the session's graphics work, which depends on the
   * target.
   *
   * A borrowed ring of WebGPU textures, and a XAML `SwapChainPanel` on the
   * panel's UI thread, take `"caller-graphics-thread"`. An offscreen target, a
   * window, a DirectComposition visual, and an exported ring take
   * `"core-worker"`. A web canvas and a borrowed ring of WebGL2 textures take
   * either one: in a browser both run on the thread that loaded the library,
   * `"core-worker"` in the library's own tasks, and `"caller-graphics-thread"`
   * when you service the session. A Metal layer, a Vulkan surface, an OpenGL
   * surface, and a borrowed ring of Metal, Vulkan, D3D12, or OpenGL textures
   * take either one too, but a build may drive these on `"core-worker"` only,
   * and fails an attach with `"caller-graphics-thread"` then. An attach with
   * another driver fails as unsupported.
   */
  readonly driver: RenderDriverKind;
  /**
   * The kinds of {@link GpuSync} that you can wait on before you read an
   * acquired frame. The session uses one of them that its target supports. With
   * none, the session picks a kind that names no object to wait on.
   */
  readonly producerSyncKinds: GpuSyncKinds;
  /**
   * Called when frame results are waiting for {@link
   * RenderSession.drainFrameResults}. It isn't called again until a drain takes
   * them. If the wake's call waits in a queue of yours, a drain that takes the
   * results before the queue runs the call skips it.
   *
   * The library feeds the {@link Wake} once it has work ready for you. Leave it
   * out to turn it off.
   */
  readonly frameWake?: Wake;
  /**
   * Called when the session has something new to draw. Demand a frame at your
   * next display refresh. It isn't called again until you demand a frame, or
   * while the session has no target. If the wake's call waits in a queue of
   * yours, a demand before the queue runs the call skips it.
   *
   * The library feeds the {@link Wake} once it has work ready for you. Leave it
   * out to turn it off.
   */
  readonly redrawWake?: Wake;
  /**
   * Called when a session driven by `"caller-graphics-thread"` has work for
   * {@link RenderSession.serviceDriverWork}. It isn't called again until a
   * service runs. It's never called on your graphics thread during a service:
   * the service runs the work that comes while it runs, so you can service the
   * session from the wake. If the wake's call waits in a queue of yours, a
   * service before the queue runs the call skips it.
   *
   * The library feeds the {@link Wake} once it has work ready for you. Leave it
   * out to turn it off.
   */
  readonly driverWorkWake?: Wake;
  /**
   * Whether an exported ring keeps the depth and stencil of each frame for you,
   * so that you can draw into the frame depth-tested against the map, as its
   * {@link FrameProjection} says. An acquired frame's getter of the device's
   * API, such as its Vulkan texture's, gets the frame's depth texture on the
   * device, and its opaque file descriptor shares it across APIs when {@link
   * GpuDeviceCapabilities.depthExportKinds} has the ring's kind. Keeping depth
   * costs memory bandwidth, most on tile-based GPUs. A borrowed ring keeps
   * depth in the textures that you give it instead, a DXGI exported ring on
   * OpenGL keeps none, and the other targets keep none, so an attach to them
   * with {@link RenderSessionAttachOptions.keepDepth} fails as unsupported.
   */
  readonly keepDepth: boolean;
}

/**
 * A render session: what draws a map's frames into a target, on a GPU device.
 */
export declare class RenderSession implements AsyncDisposable {
  /** A render session comes only from the library. */
  private constructor();

  /**
   * Detaches the session from its map and frees its graphics objects.
   *
   * Release every acquired frame first. Pending frame demands finish as their
   * target not being ready. Once the detach completes, the library no longer
   * uses your graphics objects, and you can attach another session to the map.
   * Release the session afterward.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the detach runs.
   */
  detach({ signal }?: Abortable): Promise<void>;

  /**
   * Releases the session, detaching it first when it is attached.
   *
   * Pending frame demands finish as their target not being ready. Once the
   * release completes, the library no longer uses your graphics objects, and
   * you can attach another session to the map.
   *
   * A session that your graphics thread drives detaches at your next service of
   * its driver work, so keep servicing it until the release completes. When the
   * session isn't attached, such as while it attaches or after it fails, or
   * when you release or dispose its map before that service, the release
   * abandons it.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" while you hold one
   *   of the session's acquired frames, or when the session was released.
   */
  release(): Promise<void>;

  /**
   * Releases the session in any state, and finishes in the background.
   *
   * Use it from destructors and finalizers, and {@link RenderSession.release}
   * elsewhere. It ends the session as a release does, except that it abandons a
   * session whose frames you hold, which ends those frames. Keep servicing a
   * session that your graphics thread drives until its driver work no longer
   * accepts it. A session that was released or disposed already is left as it
   * is.
   *
   * The methods that take the render session after a release take it until the
   * teardown that this starts ends. A dispose while a release or dispose is
   * pending leaves the render session to that teardown.
   */
  dispose(): void;

  /**
   * Gives the session a window, surface, or ring to render to in place of its
   * target, and resizes the map to it.
   *
   * Use it to give the session a target again after {@link
   * RenderSession.releaseTarget}, to move it to another window or surface, or
   * to give a ring new textures, such as of a new size. The session renders to
   * `target` with the device that it attached with. Once the replacement
   * completes, the session no longer uses the old target. A borrowed ring takes
   * only a ring of the kind it attached with, with as many textures, with depth
   * textures only when it attached with them, and with the same formats, final
   * layouts, and owner. An exported ring takes only an exported ring of the
   * kind it attached with, with as many textures, and allocates new ones of
   * `target`'s size. Release every acquired frame of a ring first.
   *
   * For a borrowed ring, the replacement completes with a {@link GpuSync}: wait
   * for it before you reuse or destroy the textures that the new ring doesn't
   * have, as {@link RenderSession.releaseTarget} says. When it lets go of no
   * textures, such as after a release, the sync is `"cpu-complete"`. The object
   * that the sync names belongs to the session, as {@link
   * RenderSession.releaseTarget} says. For another target, the completion has
   * no value.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the target
   *   breaks a rule of its kind, when its size at the session's scale factor is
   *   too large, when a ring gets more or fewer textures than it attached with,
   *   when a borrowed ring gets depth textures but not one for each texture, or
   *   when an exported ring gets export kinds without its own.
   * @throws {@link MapLibreError} with kind "invalid-state" when a window is
   *   minimized or has no client area, or while you hold one of a ring's
   *   acquired frames.
   * @throws {@link MapLibreError} with kind "unsupported" when the session
   *   renders offscreen, when `target` is offscreen, when a session that
   *   presents gets a ring, a borrowed ring gets anything else, or an exported
   *   ring gets anything else, or when no backend of this build renders to the
   *   target's kind.
   * @throws {@link MapLibreError} with kind "invalid-state" when a window was
   *   minimized or had no client area when the replacement ran.
   * @throws {@link MapLibreError} with kind "unsupported" when the session's
   *   device can't render to `target`, the new target needs a different color
   *   format or pre-rotation support than the old one, or a borrowed ring's new
   *   textures differ from the old ones in their formats, final layouts, or
   *   owner, or in having depth textures. Attach a new session instead.
   * @throws {@link MapLibreError} with kind "failed" when the library can't
   *   render to the new target.
   */
  setTarget(
    target: RenderTarget,
    { signal }?: Abortable,
  ): Promise<GpuSync | undefined>;

  /**
   * Runs the session's ready graphics work on your graphics thread.
   *
   * Use it for a session that `"caller-graphics-thread"` drives. Call it each
   * time {@link RenderSessionAttachOptions.driverWorkWake} is called, even
   * while you demand no frames, until a detach, release, or disposal of the
   * session finishes. It returns once no work is ready.
   *
   * The render session belongs to the first thread that calls one of its
   * thread-bound methods, until it's released: a call from another thread
   * throws a {@link MapLibreError} with kind "wrong-thread".
   *
   * It takes the render session while a release or dispose of it is pending,
   * until the teardown that it started ends.
   *
   * @throws {@link MapLibreError} with kind "busy" when called while a service
   *   of the session already runs on this thread, from a callback that the
   *   service runs.
   * @throws {@link MapLibreError} with kind "invalid-state" when a core worker
   *   drives the session.
   * @throws {@link MapLibreError} with kind "target-lost" once an abandon of
   *   the session took effect.
   */
  serviceDriverWork(): void;

  /**
   * Stops the session right away, without running its pending graphics work.
   *
   * Use it when the target's graphics objects are going away and a detach can't
   * finish first. Pending work fails as the target being lost, and pending
   * frame demands finish as their target not being ready. Once the call
   * returns, the library no longer uses your graphics objects, and you can
   * attach another session to the map. Release the session afterward.
   *
   * Abandon keeps the session's OpenGL and WebGPU objects until the process
   * exits, and reports how many it kept. Detach the session instead to free
   * them.
   *
   * A session lets go of your graphics objects later when you call this on the
   * thread that runs its graphics work: from a callback that the session runs
   * there, once the callback returns, and for a session that your graphics
   * thread drives, at your next service of its driver work.
   *
   * @throws {@link MapLibreError} with kind "busy" while a service of the
   *   session's driver work runs on another thread, or while a view of one of
   *   its acquired frames is open.
   * @throws {@link MapLibreError} with kind "invalid-state" when the session
   *   was detached, abandoned, released, or disposed.
   */
  abandon(): RenderAbandonResult;

  /** Reads what the session supports. */
  getCapabilities(): RenderSessionCapabilities;

  /** Reads the session's current state. */
  getSnapshot(): RenderSessionSnapshot;

  /**
   * Reads the message of the error that made the session fail.
   *
   * {@link RenderSessionSnapshot.failure} reports the error's kind. The message
   * is empty while the session hasn't failed, and doesn't change once it fails.
   */
  getFailure(): string;

  /**
   * Asks the session to render a frame.
   *
   * The frame shows the map commands that you sent before the call, except the
   * changes that an open command group holds back, and the map's camera
   * animations as they are at the time of the call. Demand each frame when the
   * display is ready for it, so that animations move evenly. Frame pacing does
   * that for you.
   *
   * You can call it once the attach call returns. While the attach runs, the
   * demand waits for it to complete. Every demand finishes with one frame
   * result that carries its token, which a drain of the session's frame results
   * takes. A demand that doesn't force a frame replaces each pending demand
   * with the same flags.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the token
   *   is {@link FRAME_DEMAND_TOKEN_STILL_IMAGE} or
   *   {@link FRAME_DEMAND_TOKEN_PACED}, or the flags both force and wait for an
   *   update.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed because it lost its target.
   * @throws {@link MapLibreError} with kind "failed" when the session failed
   *   for another reason.
   * @throws {@link MapLibreError} with kind "invalid-state" when you detached,
   *   abandoned, released, or disposed the session, or discarded a frame from
   *   every texture of its ring.
   */
  demandFrame(demand: FrameDemand): void;

  /**
   * Paces the session's frames to the display.
   *
   * At the first display refresh after the session has something new to draw
   * (or immediately when an update lands just after an active follow-up
   * refresh), the library demands a frame without flags and with {@link
   * FRAME_DEMAND_TOKEN_PACED}, unless you demanded one first. Each call
   * replaces the session's pacing, which {@link RenderSession.stopFramePacing}
   * stops. You can call it once the attach call returns.
   *
   * On iOS, macOS, and tvOS, the library uses a `CADisplayLink` on a thread of
   * its own. With a {@link FramePacingOptions.view | view}, call it on the main
   * thread. The library asks the system for the frame rate limit's refresh
   * rate. On iPhone, a rate above 60 needs
   * `CADisableMinimumFrameDurationOnPhone` in the app's `Info.plist`.
   *
   * On Android, the library uses `AChoreographer` on a thread of its own, from
   * any thread. `AChoreographer` can stop while the phone's display is off,
   * even while a Surface on another display, such as an Android Auto
   * projection, still shows the map. The library then keeps demanding frames
   * from a timer on that thread, within the frame rate limit, until vsyncs
   * arrive again.
   *
   * On OpenHarmony, the library uses `OH_NativeVSync`, from any thread.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   {@link FramePacingOptions.maximumFramesPerSecond | frame rate limit} is
   *   zero.
   * @throws {@link MapLibreError} with kind "unsupported" on the other
   *   platforms, such as visionOS, Linux, and Windows, where the library has no
   *   source of display refreshes, on macOS before 14, and for a
   *   {@link FramePacingOptions.view | view} on a platform other than macOS,
   *   iOS, and tvOS.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed because it lost its target.
   * @throws {@link MapLibreError} with kind "failed" when the session failed
   *   for another reason, on iOS, macOS, and tvOS when the system has no
   *   display to follow, and on Android and OpenHarmony when the system can't
   *   report the display's refreshes to the process.
   * @throws {@link MapLibreError} with kind "invalid-state" when you attached
   *   the session with a redraw wake, or detached, abandoned, released, or
   *   disposed it, and for a {@link FramePacingOptions.view | view} off the
   *   main thread or, on iOS and tvOS, in no window.
   */
  setFramePacing(options?: FramePacingOptions): void;

  /**
   * Stops the session's frame pacing, if it has one.
   *
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed because it lost its target.
   * @throws {@link MapLibreError} with kind "failed" when the session failed
   *   for another reason.
   * @throws {@link MapLibreError} with kind "invalid-state" when you attached
   *   the session with a redraw wake, or detached, abandoned, released, or
   *   disposed it.
   */
  stopFramePacing(): void;

  /**
   * Takes the frame results that the session has queued, which are none when no
   * result is queued.
   */
  drainFrameResults(): readonly RenderFrameResult[];

  /**
   * Resizes the session's target and its map, and sets the map's scale factor.
   *
   * Use it when the window changes size, or moves to a display with another
   * scale factor. The map keeps its loaded tiles, and draws its next frame at
   * the new size and scale factor. You can call it once the attach call
   * returns. While the attach runs, the resize waits for it to complete.
   *
   * An exported ring gets textures of the new size. The frames that you hold
   * keep their textures, of the old size, until you release or discard them.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the extent
   *   has no size, its scale factor isn't finite and positive, or its physical
   *   size is too large.
   * @throws {@link MapLibreError} with kind "unsupported" when the session
   *   renders into a borrowed ring. Give it new textures of the new size
   *   instead.
   * @throws {@link MapLibreError} with kind "invalid-state" when the session
   *   failed, or you detached, abandoned, released, or disposed it.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the resize applies.
   */
  resize(extent: LogicalExtent): Promise<MapUpdate>;

  /**
   * Lets go of the session's surface or textures, and keeps the rest of the
   * session.
   *
   * Use it when the platform takes a surface away, such as when your app goes
   * to the background. Release every acquired frame first. Frame demands that
   * are still pending, and later ones until you give the session a new target,
   * finish as their target not being ready. Once the release of a window or
   * surface completes, you can destroy it. An Android or OpenHarmony window can
   * go away sooner, as its target says.
   *
   * For a borrowed ring, the release completes with a {@link GpuSync} of the
   * session's producer sync kind, or `"cpu-complete"` when the session has no
   * textures since an earlier release. Wait for it before you reuse or destroy
   * the textures, as you wait for an acquired frame's producer sync: for
   * `"queue-order"`, destroy them once work that you submit to the queue after
   * the completion has finished. The session's GPU work on the textures, and
   * its waits for the consumer syncs that you released its frames with, end
   * there, so keep those syncs until then too. The session keeps nothing of the
   * released textures: a texture that a later target gives it again is a new
   * one, even one that you discarded a frame of. For another target, the
   * completion has no value.
   *
   * The object that the sync names belongs to the session. It stays valid until
   * the session's next release or replacement of its target completes, until a
   * detach or release of the session completes, or until an abandon of it
   * returns.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the session
   *   renders offscreen.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the release runs.
   * @throws {@link MapLibreError} with kind "failed" when the session can't
   *   submit its work on a borrowed ring's textures. It keeps them then.
   */
  releaseTarget({ signal }?: Abortable): Promise<GpuSync | undefined>;

  /**
   * Ends the session's pending frame demands and waits for its earlier work.
   *
   * Frame demands that haven't started, including those that wait for a map
   * update, finish as having no update.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the barrier runs.
   */
  barrier({ signal }?: Abortable): Promise<void>;

  /**
   * Frees memory that the session's renderer can rebuild, such as caches.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the work runs.
   */
  reduceMemoryUse({ signal }?: Abortable): Promise<void>;

  /**
   * Clears the data that the session's renderer holds, such as loaded tiles,
   * and draws the map again.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the work runs.
   */
  clearData({ signal }?: Abortable): Promise<void>;

  /**
   * Logs debugging information about the session's renderer.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the work runs.
   */
  dumpDebugLogs({ signal }?: Abortable): Promise<void>;

  /**
   * Takes the newest rendered frame from the session's texture ring, if one is
   * ready.
   *
   * Older frames that you haven't acquired are dropped, and the session can
   * render over a frame before you acquire it. While you hold a frame in every
   * texture of the ring, new frames wait until you release one. When no frame
   * is ready, it succeeds with none.
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the session's
   *   capabilities lack {@link RenderSessionCapabilityFlags.FRAME_ACQUISITION}.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed because it lost its target.
   * @throws {@link MapLibreError} with kind "failed" when the session failed
   *   for another reason.
   * @throws {@link MapLibreError} with kind "invalid-state" when you detached,
   *   abandoned, released, or disposed the session.
   */
  acquireFrame(): AcquiredFrame | undefined;

  /**
   * Finds the features that the session drew in an area of the screen.
   *
   * The query reads the last frame that the session rendered. A feature that
   * several layers draw appears once for each layer. The topmost layer's
   * features come first, and the bottom layer's last.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when a point
   *   isn't finite, the line string has no points, or the filter isn't a valid
   *   filter.
   * @throws {@link MapLibreError} with kind "invalid-state" when the session
   *   was detached, abandoned, released or disposed.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the query runs.
   */
  queryRenderedFeatures(
    geometry: RenderedQueryGeometry,
    options?: RenderedFeatureQueryOptions,
    { signal }?: Abortable,
  ): Promise<readonly RenderedFeature[]>;

  /**
   * Finds the features of the source named `sourceId`.
   *
   * The query covers only the tiles that the source has loaded for the current
   * view. A source loads tiles only while a visible layer uses it.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty, or the filter isn't a valid filter.
   * @throws {@link MapLibreError} with kind "invalid-state" when the session
   *   was detached, abandoned, released or disposed.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the query runs.
   */
  querySourceFeatures(
    sourceId: string,
    options?: SourceFeatureQueryOptions,
    { signal }?: Abortable,
  ): Promise<readonly SourceFeature[]>;

  /**
   * Reads the children of a cluster in a clustered GeoJSON source.
   *
   * `clusterId` is the `clusterId` property of a cluster feature. The result is
   * a GeoJSON feature collection of the clusters and points that the cluster
   * splits into at the next zoom level.
   *
   * The query reads the source's data from the session's most recent render
   * attempt, so a change to the data shows once the session tries to render
   * again.
   *
   * A cluster ID belongs to one version of the source's data. After the data
   * changes, feature queries can return IDs from the earlier version until the
   * source's tiles reload, and such an ID fails as not found or names a
   * different cluster. Query the features again for current IDs.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "invalid-state" when the session
   *   was detached, abandoned, released or disposed.
   * @throws {@link MapLibreError} with kind "not-found" when the session's most
   *   recent render attempt had no source named `sourceId`, or the source has
   *   no cluster `clusterId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the source
   *   isn't a GeoJSON source with clustering turned on.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the query runs.
   */
  getClusterChildren(
    sourceId: string,
    clusterId: number,
    { signal }?: Abortable,
  ): Promise<unknown>;

  /**
   * Reads the points in a cluster of a clustered GeoJSON source.
   *
   * `clusterId` is the `clusterId` property of a cluster feature. The result is
   * a GeoJSON feature collection of the original point features. It skips the
   * first `offset` points and then holds up to `limit` of them, so a `limit` of
   * 0 gives an empty collection.
   *
   * A cluster ID can go out of date as {@link RenderSession.getClusterChildren}
   * describes.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "invalid-state" when the session
   *   was detached, abandoned, released or disposed.
   * @throws {@link MapLibreError} with kind "not-found" when the session's most
   *   recent render attempt had no source named `sourceId`, or the source has
   *   no cluster `clusterId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the source
   *   isn't a GeoJSON source with clustering turned on.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the query runs.
   */
  getClusterLeaves(
    sourceId: string,
    clusterId: number,
    limit: number,
    offset: number,
    { signal }?: Abortable,
  ): Promise<unknown>;

  /**
   * Reads the zoom level at which a cluster of a clustered GeoJSON source
   * splits.
   *
   * `clusterId` is the `clusterId` property of a cluster feature. At the
   * result's zoom level, the cluster splits into two or more clusters or
   * points.
   *
   * A cluster ID can go out of date as {@link RenderSession.getClusterChildren}
   * describes.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `sourceId`
   *   is empty.
   * @throws {@link MapLibreError} with kind "invalid-state" when the session
   *   was detached, abandoned, released or disposed.
   * @throws {@link MapLibreError} with kind "not-found" when the session's most
   *   recent render attempt had no source named `sourceId`, or the source has
   *   no cluster `clusterId`.
   * @throws {@link MapLibreError} with kind "invalid-argument" when the source
   *   isn't a GeoJSON source with clustering turned on.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the query runs.
   */
  getClusterExpansionZoom(
    sourceId: string,
    clusterId: number,
    { signal }?: Abortable,
  ): Promise<number>;

  /**
   * Reads the pixels of the last frame that the session rendered, with their
   * rows packed.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the session's
   *   capabilities lack readback.
   * @throws {@link MapLibreError} with kind "invalid-state" when the session
   *   was detached, abandoned, released or disposed.
   * @throws {@link MapLibreError} with kind "invalid-state" when the session
   *   hasn't rendered a frame since it attached, resized, or changed its
   *   target.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   loses its target before the readback runs.
   */
  readTexture({ signal }?: Abortable): Promise<PremultipliedRgba8Image>;

  /**
   * Releases the render session, as {@link RenderSession.release} does, unless
   * it was released or disposed already, as an `await using` declaration's
   * scope ends. When the release fails, it disposes of the render session, as
   * {@link RenderSession.dispose} does, and throws the release's error.
   */
  [Symbol.asyncDispose](): Promise<void>;
}

/**
 * What an abandon of a render session did with its graphics objects.
 *
 * - `"clean"`
 * - `"quarantined"`: It kept some objects that it couldn't destroy safely. They
 *   stay allocated until the process exits.
 */
export type RenderAbandonDisposition = "clean" | "quarantined";

/** The outcome of an abandon of a render session. */
export interface RenderAbandonResult {
  readonly disposition: RenderAbandonDisposition;
  readonly quarantinedResourceCount: number;
}

/**
 * Where a render session is in its life.
 *
 * - `"attaching"`
 * - `"attached"`
 * - `"detaching"`
 * - `"detached"`
 * - `"failed"`
 * - `"abandoned"`
 */
export type RenderSessionState =
  | "attaching"
  | "attached"
  | "detaching"
  | "detached"
  | "failed"
  | "abandoned";

/**
 * How a frame demand behaves.
 *
 * Without flags, a demand draws a frame when the map changed since the last
 * one, and otherwise finishes as having no update. A session with a surface
 * target shows each frame that it draws.
 *
 * {@link FrameDemandFlags}'s bits name each bit.
 */
export type FrameDemandFlags = number;

/** The named bits of {@link FrameDemandFlags}, and named sets of them. */
export declare const FrameDemandFlags: {
  /**
   * Draws a frame even when nothing changed since the last one. It can't be
   * combined with {@link FrameDemandFlags.WAIT_FOR_UPDATE}.
   */
  readonly FORCE: 0x1;
  /**
   * When the map has nothing new to draw, waits for its next update instead of
   * finishing as having no update.
   */
  readonly WAIT_FOR_UPDATE: 0x2;
};

/** A demand for one frame. */
export interface FrameDemand {
  readonly flags: FrameDemandFlags;
  /**
   * A value of your choice that the demand's frame result carries, other than
   * {@link FRAME_DEMAND_TOKEN_STILL_IMAGE} and {@link
   * FRAME_DEMAND_TOKEN_PACED}.
   */
  readonly token: bigint;
}

/** Options for a render session's frame pacing. */
export interface FramePacingOptions {
  /**
   * The most frames per second that the library demands, greater than zero. It
   * skips display refreshes to stay within it. By default, it can demand a
   * frame at every refresh.
   */
  readonly maximumFramesPerSecond?: number;
  /**
   * The `NSView*` on macOS, or the `UIView*` on iOS and tvOS, that shows the
   * session's frames, to pace them to its window's display rather than the main
   * one. On iOS and tvOS, set the pacing again when the scene moves to another
   * screen, as `windowScene:didUpdateEffectiveGeometry:` reports.
   */
  readonly view?: bigint;
}

/**
 * How a frame demand finished.
 *
 * - `"rendered"`
 * - `"no-update"`: The map had nothing new to draw.
 * - `"target-not-ready"`: The target couldn't take a frame, such as while a
 *   window is hidden or destroyed, or after a release of the session's target.
 *   Demand a frame again later.
 * - `"superseded"`: A later demand with the same flags replaced this one.
 * - `"failed"`: The session failed, and its failure says why. Once a release of
 *   the session completes, you can attach a new session.
 */
export type RenderResult =
  | "rendered"
  | "no-update"
  | "target-not-ready"
  | "superseded"
  | "failed";

/** How one frame demand finished. */
export interface RenderFrameResult {
  readonly disposition: RenderResult;
  /**
   * The token of your demand, {@link FRAME_DEMAND_TOKEN_PACED} for a demand of
   * the session's frame pacing, or {@link FRAME_DEMAND_TOKEN_STILL_IMAGE} for
   * the session's demand of a still image.
   */
  readonly token: bigint;
  /**
   * The map update that a rendered frame shows. The frame includes a command's
   * change when this is at least the command's {@link
   * MapUpdate.renderUpdateGeneration}.
   */
  readonly mapUpdateGeneration: bigint;
  readonly generation: bigint;
  readonly frameGeneration: bigint;
  readonly needsRepaint: boolean;
  /**
   * The camera and extent that a rendered frame shows. None for a demand that
   * rendered nothing.
   */
  readonly view?: MapView;
  /**
   * Where a rendered frame drew the map, for drawing into its frame with depth.
   * None for a demand that rendered nothing.
   */
  readonly frameProjection?: FrameProjection;
  readonly mode: RenderMode;
}

/** The state of a render session at one moment. */
export interface RenderSessionSnapshot {
  readonly state: RenderSessionState;
  /** The target's logical size, and the map's scale factor. */
  readonly extent: LogicalExtent;
  readonly generation: bigint;
  readonly frameGeneration: bigint;
  readonly acquiredFrameCount: number;
  /**
   * Why the session failed: a lost target, or a failure for another reason.
   * None until it fails.
   */
  readonly failure?: ErrorKind;
  /**
   * Whether the session is attached and has a target to render to. It's false
   * from when {@link RenderSession.releaseTarget} completes until you give the
   * session a new target.
   */
  readonly hasTarget: boolean;
}

/**
 * A rendered frame that you hold to read or show.
 *
 * The frame's texture stays the session's: the session renders into it again
 * once you give the frame back with {@link AcquiredFrame.release}, or never
 * again until the ring's release with {@link AcquiredFrame.discard}. Dropping a
 * frame that you neither released nor discarded discards it.
 */
export declare class AcquiredFrame {
  /** An acquired frame comes only from the library. */
  private constructor();

  /**
   * Reads the frame result of the frame.
   *
   * It succeeds whatever the session's state.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" when you released
   *   or discarded the frame.
   */
  getResult(): RenderFrameResult;

  /**
   * Reads what to wait for before you read the frame's texture.
   *
   * The object that the sync names belongs to the session. It stays valid until
   * you release or discard the frame, or the session is abandoned or disposed.
   * A view from {@link AcquiredFrame.viewBegin} keeps it valid until the view
   * ends.
   *
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   */
  getProducerSync(): GpuSync;

  /**
   * Gives the frame back to the session once you're done reading it.
   *
   * `consumerCompletion` says when your GPU work on the texture, and on its
   * depth texture, finishes. Pass `"cpu-complete"` when that work has already
   * finished, or a `"sync-fd"` of -1, which Vulkan exports for a semaphore that
   * is already signaled. The session waits for that point before it renders
   * into the textures again. If that wait fails, such as for an OpenGL fence
   * outside the session's share group, the session fails.
   *
   * Once the release succeeds, the session owns the sync file descriptor or the
   * OpenGL fence that `consumerCompletion` names. After a failure, they stay
   * yours.
   *
   * A call that succeeds ends the acquired frame: a later call on it throws a
   * {@link MapLibreError} with kind "invalid-state". After a failure, you can
   * call it again.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when
   *   `consumerCompletion` names no object of a kind that names one, or a sync
   *   file that is neither a file descriptor nor -1.
   * @throws {@link MapLibreError} with kind "busy" while a view of the frame is
   *   open.
   * @throws {@link MapLibreError} with kind "unsupported" when
   *   {@link RenderSessionCapabilities.consumerSyncKinds} lacks the kind of
   *   `consumerCompletion`.
   */
  release(consumerCompletion: GpuSync): void;

  /**
   * Gives up the frame without saying when your GPU stops reading it.
   *
   * Because your GPU may still read the frame's texture, the session never
   * renders into that texture again, even when {@link RenderSession.setTarget}
   * gives it the texture again, until {@link RenderSession.releaseTarget}
   * releases the ring. A view that is open on the frame keeps the frame's sync
   * objects in place until it ends.
   *
   * A call that succeeds ends the acquired frame: a later call on it throws a
   * {@link MapLibreError} with kind "invalid-state". After a failure, you can
   * call it again.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" when you released
   *   or discarded the frame.
   */
  discard(): void;

  /**
   * Keeps the frame's texture and sync objects in place while you use them.
   *
   * Until the view ends, {@link AcquiredFrame.release} and {@link
   * RenderSession.abandon} fail as busy, and a disposal of the session keeps
   * the frame's objects.
   *
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   * @throws {@link MapLibreError} with kind "invalid-state" when you released
   *   or discarded the frame.
   */
  viewBegin(): AcquiredFrameView;

  /**
   * Reads the size, scale factor, and ring slot of the frame's texture.
   *
   * It succeeds until you release or discard the frame, whatever the session's
   * state.
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the frame has no
   *   texture.
   */
  getInfo(): AcquiredFrameInfo;

  /**
   * Gets the Metal texture of the frame.
   *
   * It gets a borrowed ring's texture, or an exported ring's on a Metal device:
   * the texture of the IOSurface that {@link AcquiredFrame.getIoSurface} gets,
   * and the frame's depth texture with {@link
   * RenderSessionAttachOptions.keepDepth}. Wait for {@link
   * AcquiredFrame.getProducerSync} before you use them.
   *
   * The texture and device stay valid until you release or discard the frame,
   * or the session is abandoned or disposed. A view from {@link
   * AcquiredFrame.viewBegin} keeps them valid until it ends.
   *
   * Only on iOS, macOS, tvOS and visionOS. Elsewhere, it throws a {@link
   * MapLibreError} with kind "unsupported".
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the frame's
   *   texture is of a different render backend.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   */
  getMetalTexture(): MetalTextureFrame;

  /**
   * Gets the Vulkan image of the frame.
   *
   * It gets a borrowed ring's image, or an exported ring's on a Vulkan device:
   * the image whose memory the ring shares, and the frame's depth image with
   * {@link RenderSessionAttachOptions.keepDepth}. A borrowed ring's frame
   * leaves them with the queue family that its {@link VulkanImageOwner} names.
   * An exported ring's frame releases them to `VK_QUEUE_FAMILY_FOREIGN_EXT` for
   * Android hardware buffers, and for dmabufs on a device with
   * `VK_EXT_queue_family_foreign`, and to `VK_QUEUE_FAMILY_EXTERNAL` otherwise.
   * Acquire them from that queue family. Wait for {@link
   * AcquiredFrame.getProducerSync} before you use them.
   *
   * The image, view, and device stay valid until you release or discard the
   * frame, or the session is abandoned or disposed. A view from {@link
   * AcquiredFrame.viewBegin} keeps them valid until it ends.
   *
   * Only on Android, FreeBSD, Linux, macOS, OpenHarmony and Windows. Elsewhere,
   * it throws a {@link MapLibreError} with kind "unsupported".
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the frame's
   *   texture is of a different render backend.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   */
  getVulkanTexture(): VulkanTextureFrame;

  /**
   * Gets the OpenGL texture of the frame.
   *
   * It gets a borrowed ring's texture, or an exported ring's on an OpenGL
   * device whose shared memory stays bound as an OpenGL texture while acquired
   * (a dmabuf or an Android hardware buffer), and the frame's depth texture
   * with {@link RenderSessionAttachOptions.keepDepth}, in the device's share
   * group. An exported ring's textures hold the frame upside down from OpenGL's
   * rows, top row first, as the exported buffer's readers take it, so negate
   * clip y to draw into them. Wait for {@link AcquiredFrame.getProducerSync}
   * before you use them.
   *
   * The textures stay valid until you release or discard the frame, or the
   * session is abandoned or disposed. A view from {@link
   * AcquiredFrame.viewBegin} keeps them valid until it ends.
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the frame's
   *   texture is of a different render backend, or for a DXGI exported ring on
   *   Windows: read it with {@link AcquiredFrame.getDxgiSharedTexture} instead.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   */
  getOpenGlTexture(): OpenGlTextureFrame;

  /**
   * Gets the WebGL2 texture of the frame.
   *
   * The web objects stay valid until you release or discard the frame, or the
   * session is abandoned or disposed. Don't release them. A view from {@link
   * AcquiredFrame.viewBegin} keeps them valid until it ends.
   *
   * Only on the web. Elsewhere, it throws a {@link MapLibreError} with kind
   * "unsupported".
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the frame isn't
   *   of a WebGL2 device.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   */
  getWebGlTexture(): WebGlTextureFrame;

  /**
   * Gets the WebGPU texture of the frame.
   *
   * Only on the web. Elsewhere, it throws a {@link MapLibreError} with kind
   * "unsupported".
   *
   * @throws {@link MapLibreError} with kind "unsupported" in every build: the
   *   library can't lend a WebGPU frame's texture yet.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   */
  getWebGpuTexture(): WebGpuTextureFrame;

  /**
   * Gets the IOSurface of an exported ring's frame.
   *
   * Wait for {@link AcquiredFrame.getProducerSync} before you read the surface.
   * Once you release or discard the frame, the session may render into the
   * surface again. For an API that takes a `CVPixelBuffer`, wrap the surface
   * with `CVPixelBufferCreateWithIOSurface`. A reference that you take with
   * `CFRetain`, or a pixel buffer that wraps the surface, keeps the surface's
   * memory, but not its contents.
   *
   * The surface stays valid until you release or discard the frame, or the
   * session is abandoned or disposed. A view from {@link
   * AcquiredFrame.viewBegin} keeps it valid until it ends.
   *
   * Only on iOS, macOS, tvOS and visionOS. Elsewhere, it throws a {@link
   * MapLibreError} with kind "unsupported".
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the session's
   *   ring shares its textures in another way.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   */
  getIoSurface(): IoSurfaceFrame;

  /**
   * Gets the dmabuf of an exported ring's frame.
   *
   * Wait for {@link AcquiredFrame.getProducerSync} before you read the buffer.
   * Once you release or discard the frame, the session may render into the
   * buffer again. You can map a buffer with `DRM_FORMAT_MOD_LINEAR`, which has
   * one plane, with `mmap`, and bracket your reads with `DMA_BUF_IOCTL_SYNC`.
   *
   * The session owns the planes' file descriptors, so don't close them. They
   * stay valid until you release or discard the frame, or the session is
   * abandoned or disposed, and a view from {@link AcquiredFrame.viewBegin}
   * keeps them valid until it ends. To keep the buffer after you release the
   * frame, duplicate each file descriptor with `dup`. A duplicate keeps the
   * buffer's memory, but not its contents.
   *
   * Only on FreeBSD and Linux. Elsewhere, it throws a {@link MapLibreError}
   * with kind "unsupported".
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the session's
   *   ring shares its textures in another way.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   */
  getDmaBuf(): DmaBufFrame;

  /**
   * Gets the Android hardware buffer of an exported ring's frame.
   *
   * Wait for {@link AcquiredFrame.getProducerSync} before you read the buffer.
   * Once you release or discard the frame, the session may render into the
   * buffer again. A reference that you take with `AHardwareBuffer_acquire`
   * keeps the buffer's memory, but not its contents.
   *
   * The buffer stays valid until you release or discard the frame, or the
   * session is abandoned or disposed. A view from {@link
   * AcquiredFrame.viewBegin} keeps it valid until it ends.
   *
   * Only on Android. Elsewhere, it throws a {@link MapLibreError} with kind
   * "unsupported".
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the session's
   *   ring shares its textures in another way.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   */
  getAndroidHardwareBuffer(): AndroidHardwareBufferFrame;

  /**
   * Gets the D3D12 texture of the frame.
   *
   * It gets a borrowed ring's texture, or an exported ring's on a D3D12 device:
   * the resource whose memory the ring shares, and the frame's depth resource
   * with {@link RenderSessionAttachOptions.keepDepth}. Wait for {@link
   * AcquiredFrame.getProducerSync} before you use them.
   *
   * The resources and device stay valid until you release or discard the frame,
   * or the session is abandoned or disposed. A view from {@link
   * AcquiredFrame.viewBegin} keeps them valid until it ends.
   *
   * Only on Windows. Elsewhere, it throws a {@link MapLibreError} with kind
   * "unsupported".
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the frame isn't
   *   of a D3D12 device.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   */
  getD3d12Texture(): D3d12TextureFrame;

  /**
   * Gets the DXGI shared texture of an exported ring's frame.
   *
   * Wait for {@link AcquiredFrame.getProducerSync} before you read the texture.
   * Once you release or discard the frame, the session may render into the
   * texture again. Open the handle with `ID3D11Device1::OpenSharedResource1` or
   * `ID3D12Device::OpenSharedHandle`. A texture that you open keeps its memory,
   * but not its contents.
   *
   * The session owns the handle, so don't close it. It stays valid until you
   * release or discard the frame, or the session is abandoned or disposed, and
   * a view from {@link AcquiredFrame.viewBegin} keeps it valid until it ends.
   * To keep the handle after you release the frame, duplicate it with
   * `DuplicateHandle`.
   *
   * Only on Windows. Elsewhere, it throws a {@link MapLibreError} with kind
   * "unsupported".
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the session's
   *   ring shares its textures in another way.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   */
  getDxgiSharedTexture(): DxgiSharedTextureFrame;

  /**
   * Gets the memory of an exported ring's frame, as an opaque file descriptor.
   *
   * Wait for {@link AcquiredFrame.getProducerSync} before you read the image.
   * Once you release or discard the frame, the session may render into the
   * image again.
   *
   * The session owns the file descriptors, so don't close them. They stay valid
   * until you release or discard the frame, or the session is abandoned or
   * disposed, and a view from {@link AcquiredFrame.viewBegin} keeps them valid
   * until it ends. An import takes the descriptor, so import a duplicate from
   * `dup`. Memory that you import keeps the image's memory, but not its
   * contents.
   *
   * Only on Android, FreeBSD, Linux and OpenHarmony. Elsewhere, it throws a
   * {@link MapLibreError} with kind "unsupported".
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the session's
   *   ring shares its textures in another way.
   * @throws {@link MapLibreError} with kind "target-lost" when the session
   *   failed, or you detached, abandoned, or disposed it.
   */
  getOpaqueFd(): OpaqueFdFrame;
}

/**
 * A view that keeps an acquired frame's texture and sync objects in place until
 * it ends.
 */
export declare class AcquiredFrameView implements Disposable {
  /** An acquired frame view comes only from the library. */
  private constructor();

  /**
   * Ends the acquired frame view now, rather than once it's collected. A later
   * call on it throws a {@link MapLibreError} with kind "invalid-state", and
   * closing it again does nothing.
   */
  close(): void;

  /** Ends the acquired frame view, as {@link AcquiredFrameView.close} does. */
  [Symbol.dispose](): void;
}

// ---- render_target ----

// The targets that render sessions render into, and the options, capabilities,
// graphics contexts, and GPU synchronization that they share.

/** The most textures that a borrowed or exported ring holds. */
export declare const TEXTURE_RING_MAX_DEPTH = 8;

/**
 * A Vulkan non-dispatchable handle, such as a `VkImage`, as an integer. It is
 * never `VK_NULL_HANDLE` (0), which names none where a handle is optional.
 */
export type VulkanNonDispatchableHandle = bigint;

/** A size in physical pixels. */
export interface PhysicalSize {
  readonly width: number;
  readonly height: number;
}

/**
 * A render backend.
 *
 * - `"metal"`
 * - `"vulkan"`
 * - `"open-gl"`
 * - `"web-gpu"`
 * - `"d3d12"`: D3D12, on Windows. It compiles its shaders at run time with DXC,
 *   which your app ships: `dxcompiler.dll`, 1.8.2502 or later, beside your
 *   app's executable or in another directory of the DLL search path, which
 *   doesn't take the library's own directory. Without it, the library renders
 *   on another backend.
 */
export type RenderBackend =
  | "metal"
  | "vulkan"
  | "open-gl"
  | "web-gpu"
  | "d3d12";

/**
 * A set of render backends.
 *
 * {@link RenderBackends}'s values name each bit.
 */
export type RenderBackends = number;

/** The named bits of {@link RenderBackends}, and named sets of them. */
export declare const RenderBackends: {
  readonly METAL: 0x1;
  readonly VULKAN: 0x2;
  readonly OPEN_GL: 0x4;
  readonly WEB_GPU: 0x8;
  /**
   * D3D12, on Windows. It compiles its shaders at run time with DXC, which your
   * app ships: `dxcompiler.dll`, 1.8.2502 or later, beside your app's
   * executable or in another directory of the DLL search path, which doesn't
   * take the library's own directory. Without it, the library renders on
   * another backend.
   */
  readonly D3D12: 0x10;
};

/**
 * The thread that runs a render session's graphics work.
 *
 * - `"core-worker"`: A library thread.
 * - `"caller-graphics-thread"`: Your thread, when it services the session's
 *   driver work.
 */
export type RenderDriverKind = "core-worker" | "caller-graphics-thread";

/**
 * What a render session can do.
 *
 * {@link RenderSessionCapabilityFlags}'s bits name each bit.
 */
export type RenderSessionCapabilityFlags = number;

/**
 * The named bits of {@link RenderSessionCapabilityFlags}, and named sets of them.
 */
export declare const RenderSessionCapabilityFlags: {
  /** Acquiring the frames that it renders. */
  readonly FRAME_ACQUISITION: 0x1;
  /** Copying its texture to memory. */
  readonly READBACK: 0x2;
  /** Showing frames on a surface. */
  readonly PRESENTATION: 0x4;
};

/**
 * How one side waits for the other's GPU work on a shared texture.
 *
 * A sync file descriptor or an OpenGL fence signals once, so a release of an
 * acquired frame that succeeds takes the one you pass. A Vulkan timeline
 * semaphore, Metal shared event, or D3D12 fence counts up with each frame, so
 * the one you pass stays yours. Keep it valid until a detach or release of the
 * session completes.
 *
 * - `"cpu-complete"`: The work has already finished, so there is nothing to
 *   wait for.
 * - `"open-gl-fence"`: The {@link GpuSync.handle | handle} is a `GLsync` in the
 *   session's share group.
 * - `"queue-order"`: The work was submitted to the queue that both sides share,
 *   so work submitted to that queue later runs after it.
 * - `"vulkan-timeline-semaphore"`: The {@link GpuSync.handle | handle} is a
 *   `VkSemaphore`. Wait until it reaches the {@link GpuSync.value | value}.
 * - `"sync-fd"`: The {@link GpuSync.handle | handle} is a sync file descriptor.
 *   A descriptor of -1, as Vulkan exports for a semaphore that has already
 *   signaled, counts as `"cpu-complete"`.
 * - `"metal-shared-event"`: The {@link GpuSync.handle | handle} is an
 *   `MTLSharedEvent`. Wait until it reaches the {@link GpuSync.value | value}.
 * - `"d3d12-fence"`: The {@link GpuSync.handle | handle} is a shared Windows
 *   handle to an `ID3D12Fence`. Wait until it reaches the {@link GpuSync.value
 *   | value}.
 */
export type GpuSyncKind =
  | "cpu-complete"
  | "open-gl-fence"
  | "queue-order"
  | "vulkan-timeline-semaphore"
  | "sync-fd"
  | "metal-shared-event"
  | "d3d12-fence";

/**
 * A set of GPU sync kinds.
 *
 * {@link GpuSyncKinds}'s values name each bit.
 */
export type GpuSyncKinds = number;

/** The named bits of {@link GpuSyncKinds}, and named sets of them. */
export declare const GpuSyncKinds: {
  /** The work has already finished, so there is nothing to wait for. */
  readonly CPU_COMPLETE: 0x1;
  /**
   * The {@link GpuSync.handle | handle} is a `GLsync` in the session's share
   * group.
   */
  readonly OPEN_GL_FENCE: 0x2;
  /**
   * The work was submitted to the queue that both sides share, so work
   * submitted to that queue later runs after it.
   */
  readonly QUEUE_ORDER: 0x4;
  /**
   * The {@link GpuSync.handle | handle} is a `VkSemaphore`. Wait until it
   * reaches the {@link GpuSync.value | value}.
   */
  readonly VULKAN_TIMELINE_SEMAPHORE: 0x8;
  /**
   * The {@link GpuSync.handle | handle} is a sync file descriptor. A descriptor
   * of -1, as Vulkan exports for a semaphore that has already signaled, counts
   * as `"cpu-complete"`.
   */
  readonly SYNC_FD: 0x10;
  /**
   * The {@link GpuSync.handle | handle} is an `MTLSharedEvent`. Wait until it
   * reaches the {@link GpuSync.value | value}.
   */
  readonly METAL_SHARED_EVENT: 0x20;
  /**
   * The {@link GpuSync.handle | handle} is a shared Windows handle to an
   * `ID3D12Fence`. Wait until it reaches the {@link GpuSync.value | value}.
   */
  readonly D3D12_FENCE: 0x40;
};

/** What an attached render session supports. */
export interface RenderSessionCapabilities {
  readonly driver: RenderDriverKind;
  /** How many textures the session's texture ring has. */
  readonly textureRingDepth: number;
  readonly flags: RenderSessionCapabilityFlags;
  /**
   * The kind of {@link GpuSync} that an acquired frame's producer sync reports.
   */
  readonly producerSyncKind: GpuSyncKind;
  /**
   * The kinds of {@link GpuSync} that a release of an acquired frame accepts.
   * They depend on the target and on what the device supports.
   */
  readonly consumerSyncKinds: GpuSyncKinds;
  /**
   * How an exported ring shares its textures, which says which getter gets an
   * acquired frame's texture, or `"none"` for another target.
   */
  readonly exportKind: GpuExportKind;
}

/** A point in GPU work that the other side waits for before using a texture. */
export interface GpuSync {
  readonly kind: GpuSyncKind;
  /** The object to wait on, for the kinds that name one. */
  readonly handle: bigint;
  readonly value: bigint;
}

/**
 * A set of formats of depth and stencil textures.
 *
 * {@link DepthStencilFormats}'s bits name each bit.
 */
export type DepthStencilFormats = number;

/** The named bits of {@link DepthStencilFormats}, and named sets of them. */
export declare const DepthStencilFormats: {
  /**
   * 24-bit normalized depth and 8-bit stencil: `VK_FORMAT_D24_UNORM_S8_UINT`,
   * `MTLPixelFormatDepth24Unorm_Stencil8`, `GL_DEPTH24_STENCIL8`, or
   * `WGPUTextureFormat_Depth24PlusStencil8` (`depth24plus-stencil8`).
   */
  readonly DEPTH24_STENCIL8: 0x1;
  /**
   * 32-bit float depth and 8-bit stencil: `VK_FORMAT_D32_SFLOAT_S8_UINT`,
   * `MTLPixelFormatDepth32Float_Stencil8`, `GL_DEPTH32F_STENCIL8`, or
   * `WGPUTextureFormat_Depth32FloatStencil8` (`depth32float-stencil8`).
   */
  readonly DEPTH32_FLOAT_STENCIL8: 0x2;
};

/**
 * A set of kinds of {@link RenderTarget | render targets}, each the bit of its
 * kind's value less one.
 *
 * {@link RenderTargetKinds}'s bits name each bit.
 */
export type RenderTargetKinds = number;

/** The named bits of {@link RenderTargetKinds}, and named sets of them. */
export declare const RenderTargetKinds: {
  readonly OFFSCREEN: 0x1;
  readonly METAL_LAYER: 0x2;
  readonly WIN32_WINDOW: 0x4;
  readonly XLIB_WINDOW: 0x8;
  readonly WAYLAND_SURFACE: 0x10;
  readonly ANDROID_WINDOW: 0x20;
  readonly OHOS_WINDOW: 0x40;
  readonly VULKAN_SURFACE: 0x200;
  readonly OPEN_GL_SURFACE: 0x400;
  readonly METAL_BORROWED_TEXTURES: 0x800;
  readonly VULKAN_BORROWED_TEXTURES: 0x1000;
  readonly OPEN_GL_BORROWED_TEXTURES: 0x2000;
  readonly WEB_GPU_BORROWED_TEXTURES: 0x4000;
  readonly EXPORTED_RING: 0x8000;
  readonly WEB_CANVAS: 0x10000;
  readonly D3D12_BORROWED_TEXTURES: 0x20000;
  readonly D3D12_COMPOSITION: 0x40000;
  readonly WEB_GL_BORROWED_TEXTURES: 0x80000;
};

/**
 * The OpenGL API that a context renders with.
 *
 * - `"unspecified"`
 * - `"gl"`
 * - `"gles"`
 */
export type OpenGlClientApi = "unspecified" | "gl" | "gles";

/**
 * A set of platform APIs that provide OpenGL contexts.
 *
 * {@link OpenGlContextProviders}'s bits name each bit.
 */
export type OpenGlContextProviders = number;

/** The named bits of {@link OpenGlContextProviders}, and named sets of them. */
export declare const OpenGlContextProviders: {
  readonly WGL: 0x1;
  readonly EGL: 0x2;
  readonly WEB_GL: 0x4;
};

/** Your WGL context, which each session's context shares objects with. */
export interface WglContextDescriptor {
  /**
   * An `HDC` with the pixel format of {@link
   * WglContextDescriptor.shareContext}.
   */
  readonly deviceContext: bigint;
  /** Your `HGLRC`. */
  readonly shareContext: bigint;
  /** Your `wglGetProcAddress`, or none to use the system's. */
  readonly getProcAddress?: bigint;
}

/**
 * Your EGL context, which each session's context shares objects with.
 *
 * Each session makes its context on `display` with `config` and the client API
 * and version of {@link EglContextDescriptor.shareContext}.
 */
export interface EglContextDescriptor {
  /** An `EGLDisplay`, which you initialized. */
  readonly display: bigint;
  /** The `EGLConfig` of {@link EglContextDescriptor.shareContext}. */
  readonly config: bigint;
  /** Your `EGLContext`. */
  readonly shareContext: bigint;
  /** Your `eglGetProcAddress`, or none to use the system's. */
  readonly getProcAddress?: bigint;
}

/** The WebGL2 context that an OpenGL device wraps. */
export interface WebGlContextDescriptor {
  /** Your `WebGL2RenderingContext`. */
  readonly context: object;
}

/**
 * A way to share a texture's memory with another API or process.
 *
 * - `"none"`: The texture isn't shared.
 * - `"io-surface"`: An `IOSurfaceRef`.
 * - `"dma-buf"`: A Linux dmabuf, as file descriptors with a DRM format and
 *   modifier.
 * - `"android-hardware-buffer"`: An `AHardwareBuffer*`.
 * - `"dxgi-shared-handle"`: A DXGI shared texture's NT handle.
 * - `"opaque-fd"`: A Vulkan or OpenGL opaque memory file descriptor.
 */
export type GpuExportKind =
  | "none"
  | "io-surface"
  | "dma-buf"
  | "android-hardware-buffer"
  | "dxgi-shared-handle"
  | "opaque-fd";

/**
 * A set of ways to share a texture's memory.
 *
 * {@link GpuExportKinds}'s values name each bit.
 */
export type GpuExportKinds = number;

/** The named bits of {@link GpuExportKinds}, and named sets of them. */
export declare const GpuExportKinds: {
  /** An `IOSurfaceRef`. */
  readonly IO_SURFACE: 0x1;
  /** A Linux dmabuf, as file descriptors with a DRM format and modifier. */
  readonly DMA_BUF: 0x2;
  /** An `AHardwareBuffer*`. */
  readonly ANDROID_HARDWARE_BUFFER: 0x4;
  /** A DXGI shared texture's NT handle. */
  readonly DXGI_SHARED_HANDLE: 0x8;
  /** A Vulkan or OpenGL opaque memory file descriptor. */
  readonly OPAQUE_FD: 0x10;
};

/**
 * What a render session renders into: one kind of target, and its descriptor.
 *
 * Every target has a size in logical pixels, which sets the map's size. The
 * session renders it at the map's scale factor. A borrowed or exported ring
 * hands each frame to you: acquire it from the session, and release it with
 * your GPU's synchronization once you have read it.
 *
 * The session uses the objects that the descriptor names until a replacement or
 * release of the target completes, a detach or release of the session
 * completes, or an abandon of it returns, except as a kind's descriptor says. A
 * window target presents without waiting for the display, so demand at most one
 * frame per display refresh.
 *
 * Its `kind` is one of:
 *
 * - `"offscreen"`: An image that the session allocates, and that you read back.
 * - `"metal-layer"`: A `CAMetalLayer`. Only on iOS, macOS, tvOS and visionOS.
 * - `"win32-window"`: A Win32 window. Only on Windows.
 * - `"xlib-window"`: An X11 window, through Xlib. Only on FreeBSD and Linux.
 * - `"wayland-surface"`: A Wayland surface. Only on FreeBSD and Linux.
 * - `"android-window"`: An Android `ANativeWindow`. Only on Android.
 * - `"ohos-window"`: An OpenHarmony `OHNativeWindow`. Only on OpenHarmony.
 * - `"vulkan-surface"`: A `VkSurfaceKHR` on the instance of a Vulkan device.
 *   Only on Android, FreeBSD, Linux, macOS, OpenHarmony and Windows.
 * - `"open-gl-surface"`: An `EGLSurface` or `HDC` for the context that an
 *   OpenGL device wraps.
 * - `"metal-borrowed-textures"`: A ring of your Metal textures. Only on iOS,
 *   macOS, tvOS and visionOS.
 * - `"vulkan-borrowed-textures"`: A ring of your Vulkan images. Only on
 *   Android, FreeBSD, Linux, macOS, OpenHarmony and Windows.
 * - `"open-gl-borrowed-textures"`: A ring of your OpenGL textures.
 * - `"web-gpu-borrowed-textures"`: A ring of your WebGPU textures. Only on the
 *   web.
 * - `"exported-ring"`: A ring of textures that the session allocates and shares
 *   with you.
 * - `"web-canvas"`: A canvas to present to, with the device's backend. Only on
 *   the web.
 * - `"d3d12-borrowed-textures"`: A ring of your D3D12 textures. Only on
 *   Windows.
 * - `"d3d12-composition"`: A DirectComposition visual or XAML `SwapChainPanel`
 *   that shows a D3D12 swap chain. Only on Windows.
 * - `"web-gl-borrowed-textures"`: A ring of your WebGL2 textures. Only on the
 *   web.
 */
export type RenderTarget =
  | ({ readonly kind: "offscreen" } & OffscreenTarget)
  | ({ readonly kind: "metal-layer" } & MetalLayerTarget)
  | ({ readonly kind: "win32-window" } & Win32WindowTarget)
  | ({ readonly kind: "xlib-window" } & XlibWindowTarget)
  | ({ readonly kind: "wayland-surface" } & WaylandSurfaceTarget)
  | ({ readonly kind: "android-window" } & AndroidWindowTarget)
  | ({ readonly kind: "ohos-window" } & OhosWindowTarget)
  | ({ readonly kind: "vulkan-surface" } & VulkanSurfaceTarget)
  | ({ readonly kind: "open-gl-surface" } & OpenGlSurfaceTarget)
  | ({ readonly kind: "metal-borrowed-textures" } & MetalBorrowedTexturesTarget)
  | ({
      readonly kind: "vulkan-borrowed-textures";
    } & VulkanBorrowedTexturesTarget)
  | ({
      readonly kind: "open-gl-borrowed-textures";
    } & OpenGlBorrowedTexturesTarget)
  | ({
      readonly kind: "web-gpu-borrowed-textures";
    } & WebGpuBorrowedTexturesTarget)
  | ({ readonly kind: "exported-ring" } & ExportedRingTarget)
  | ({ readonly kind: "web-canvas" } & WebCanvasTarget)
  | ({ readonly kind: "d3d12-borrowed-textures" } & D3d12BorrowedTexturesTarget)
  | {
      readonly kind: "d3d12-composition";
      readonly value: D3d12CompositionTarget;
    }
  | ({
      readonly kind: "web-gl-borrowed-textures";
    } & WebGlBorrowedTexturesTarget);

/**
 * An image that the session allocates and renders at the map's scale factor,
 * which you read back from the session.
 */
export interface OffscreenTarget {
  readonly logicalSize: LogicalSize;
}

/**
 * A `CAMetalLayer` to present to.
 *
 * The session sets the layer's device, pixel format, and drawable size.
 */
export interface MetalLayerTarget {
  readonly logicalSize: LogicalSize;
  /** Your `CAMetalLayer*`. */
  readonly layer: bigint;
}

/**
 * A Win32 window to present to.
 *
 * On an OpenGL device, the session sets the window's pixel format, so don't set
 * one yourself. While the window is minimized, frame demands finish without a
 * frame, as the target isn't ready.
 */
export interface Win32WindowTarget {
  readonly logicalSize: LogicalSize;
  /** Your `HWND`. */
  readonly window: bigint;
}

/**
 * An X11 window to present to, through Xlib.
 *
 * Keep the display connected until the session's detach completes.
 */
export interface XlibWindowTarget {
  readonly logicalSize: LogicalSize;
  /** Your `Display*`. */
  readonly display: bigint;
  /** Your `Window`, on `display`. */
  readonly window: bigint;
}

/**
 * A Wayland surface to present to.
 *
 * Keep the display connected until the session's detach completes. On an OpenGL
 * device, if you also use EGL on the display, initialize it before you attach.
 */
export interface WaylandSurfaceTarget {
  readonly logicalSize: LogicalSize;
  /** Your `wl_display*`. */
  readonly display: bigint;
  /** Your `wl_surface*`, on `display`. */
  readonly surface: bigint;
}

/**
 * An Android window to present to.
 *
 * The session takes its own reference to the window, so you can release yours
 * once the call returns. When the platform destroys the window, such as in
 * `SurfaceHolder.Callback.surfaceDestroyed`, release the session's target, or
 * give the session another window, without waiting for that to complete. A
 * frame to the destroyed window finishes as not ready, or as rendered if the
 * window went away while the frame was presenting.
 */
export interface AndroidWindowTarget {
  readonly logicalSize: LogicalSize;
  /** Your `ANativeWindow*`. */
  readonly window: bigint;
}

/**
 * An OpenHarmony window to present to.
 *
 * The session takes its own reference to the window, so you can release yours
 * once the call returns. When the platform destroys the window, such as in an
 * `XComponent`'s `onSurfaceDestroyed` callback, release the target or give the
 * session another window without waiting, as for an Android window.
 */
export interface OhosWindowTarget {
  readonly logicalSize: LogicalSize;
  /** Your `OHNativeWindow*`. */
  readonly window: bigint;
}

/**
 * A canvas to present to.
 *
 * The session makes the canvas's "webgpu" or "webgl2" context with the device's
 * backend, and sets the canvas's size to {@link WebCanvasTarget.logicalSize} at
 * the map's scale factor. Attached without a device, it renders with the
 * build's backend: a WebGPU build asks the browser for a device, and attaches
 * once it has one. For an OpenGL device that wraps your WebGL2 context, the
 * canvas must be the context's own.
 *
 * When the browser loses a WebGPU session's device, the session fails as its
 * target is lost, and once you release it, you can attach a new session to the
 * canvas. After Chromium's GPU process restarts, though, an `OffscreenCanvas`
 * in a Web Worker shows no new frames, and the worker gets no more animation
 * frames: the page has to load again.
 */
export interface WebCanvasTarget {
  readonly logicalSize: LogicalSize;
  /**
   * An `OffscreenCanvas`, such as one from
   * `HTMLCanvasElement.transferControlToOffscreen()` that you posted to the
   * library's Web Worker, or an `HTMLCanvasElement` when the library runs on
   * the page's thread.
   */
  readonly canvas: object;
  /**
   * For a WebGPU device, the `GPUTextureFormat` to configure the canvas with,
   * such as `bgra8unorm`. Without one, the canvas takes the format that the
   * device's adapter prefers.
   */
  readonly format?: string;
}

/**
 * Your Vulkan surface to present to.
 *
 * Make it with the instance of the Vulkan device that you attach on. The
 * device's queue family must support presenting to the surface. The session
 * creates the swapchain, and destroys it but not the surface.
 */
export interface VulkanSurfaceTarget {
  readonly logicalSize: LogicalSize;
  /** Your `VkSurfaceKHR`. */
  readonly surface: VulkanNonDispatchableHandle;
}

/**
 * Your OpenGL surface to present to, with the context that the OpenGL device
 * you attach on wraps.
 *
 * The session makes its context current on the surface for each frame, and
 * swaps the surface's buffers to present.
 */
export interface OpenGlSurfaceTarget {
  readonly logicalSize: LogicalSize;
  /**
   * Your `EGLSurface` on the context's display, with its config, or your `HDC`
   * with the context's pixel format.
   */
  readonly surface: bigint;
}

/** A Metal texture of a borrowed ring. */
export interface MetalBorrowedTexture {
  /** Your `MTLTexture`. */
  readonly texture: bigint;
}

/**
 * A ring of your Metal textures to render into, on the Metal device that you
 * attach on.
 *
 * {@link MetalBorrowedTexturesTarget.physicalWidth} and {@link
 * MetalBorrowedTexturesTarget.physicalHeight} give the textures' size in
 * pixels, which is usually {@link MetalBorrowedTexturesTarget.logicalSize}
 * times the map's scale factor. The textures must all have that size, the
 * device's `MTLDevice`, one pixel format, one sample, and
 * `MTLTextureUsageRenderTarget`. The ring holds up to {@link
 * TEXTURE_RING_MAX_DEPTH} distinct textures.
 *
 * Give the ring {@link MetalBorrowedTexturesTarget.depthTextures} to draw into
 * each frame depth-tested against the map, as a frame's projection says: one
 * for each of `textures`, at the same index, or none. Each frame clears the one
 * at its slot, renders the map's depth and stencil into it, and stores them.
 * They must have the size of `textures`, one of the depth and stencil pixel
 * formats that the device's capabilities report, one sample,
 * `MTLTextureUsageRenderTarget`, and a storage mode other than
 * `MTLStorageModeMemoryless`.
 */
export interface MetalBorrowedTexturesTarget {
  readonly logicalSize: LogicalSize;
  readonly physicalWidth: number;
  readonly physicalHeight: number;
  readonly textures: readonly MetalBorrowedTexture[];
  readonly depthTextures: readonly MetalBorrowedTexture[];
}

/** A Vulkan image of a borrowed ring. */
export interface VulkanBorrowedTexture {
  /** Your `VkImage`. */
  readonly image: VulkanNonDispatchableHandle;
  /** A 2D `VkImageView` of `image` with one mip level and one layer. */
  readonly imageView: VulkanNonDispatchableHandle;
}

/**
 * The queue family that a borrowed image goes to after each frame.
 *
 * With `"external"` or `"foreign"`, acquire the image on your side before you
 * read it. You don't need to release it back.
 *
 * - `"graphics-queue"`: The image stays with the queue family of the device's
 *   queue.
 * - `"external"`: Each frame releases the image to `VK_QUEUE_FAMILY_EXTERNAL`.
 * - `"foreign"`: Each frame releases the image to
 *   `VK_QUEUE_FAMILY_FOREIGN_EXT`.
 */
export type VulkanImageOwner = "graphics-queue" | "external" | "foreign";

/**
 * A ring of your Vulkan images to render into, on the Vulkan device that you
 * attach on.
 *
 * {@link VulkanBorrowedTexturesTarget.physicalWidth} and {@link
 * VulkanBorrowedTexturesTarget.physicalHeight} give the images' size in pixels,
 * which is usually {@link VulkanBorrowedTexturesTarget.logicalSize} times the
 * map's scale factor. Each image must have that size, `format`, and
 * `VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT`, and belong to the device's `VkDevice`.
 * The ring holds up to {@link TEXTURE_RING_MAX_DEPTH} distinct images.
 *
 * Give the ring {@link VulkanBorrowedTexturesTarget.depthTextures} to draw into
 * each frame depth-tested against the map, as a frame's projection says: one
 * for each of `textures`, at the same index, or none. Each frame clears the one
 * at its slot, renders the map's depth and stencil into it, stores them, and
 * leaves it in {@link VulkanBorrowedTexturesTarget.depthFinalLayout}, with
 * `owner` as for the color image. They must have the size of `textures`, {@link
 * VulkanBorrowedTexturesTarget.depthFormat}, one sample, and
 * `VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT`, and their views both the depth
 * and the stencil aspect.
 */
export interface VulkanBorrowedTexturesTarget {
  readonly logicalSize: LogicalSize;
  readonly physicalWidth: number;
  readonly physicalHeight: number;
  readonly textures: readonly VulkanBorrowedTexture[];
  /** The images' `VkFormat`. */
  readonly format: number;
  /** The `VkImageLayout` that each frame leaves its image in. */
  readonly finalLayout: number;
  readonly owner: VulkanImageOwner;
  readonly depthTextures: readonly VulkanBorrowedTexture[];
  /**
   * The depth images' `VkFormat`, one of the depth and stencil formats that the
   * device's capabilities report.
   */
  readonly depthFormat: number;
  /** The `VkImageLayout` that each frame leaves its depth image in. */
  readonly depthFinalLayout: number;
}

/** An OpenGL texture of a borrowed ring. */
export interface OpenGlBorrowedTexture {
  /** Your texture name. */
  readonly texture: number;
}

/**
 * A ring of your OpenGL textures to render into, on an OpenGL device that wraps
 * your context.
 *
 * {@link OpenGlBorrowedTexturesTarget.physicalWidth} and {@link
 * OpenGlBorrowedTexturesTarget.physicalHeight} give the textures' size in
 * pixels, which is usually {@link OpenGlBorrowedTexturesTarget.logicalSize}
 * times the map's scale factor. Each texture must be in your context's share
 * group, with RGBA8 storage of that size. The ring holds up to {@link
 * TEXTURE_RING_MAX_DEPTH} distinct textures.
 *
 * Give the ring {@link OpenGlBorrowedTexturesTarget.depthTextures} to draw into
 * each frame depth-tested against the map, as a frame's projection says: one
 * for each of `textures`, at the same index, or none. Each frame clears the one
 * at its slot, and renders the map's depth and stencil into it. They must be
 * `GL_TEXTURE_2D` textures in the share group, with storage of the size of
 * `textures` in one of the depth and stencil formats that the device's
 * capabilities report.
 */
export interface OpenGlBorrowedTexturesTarget {
  readonly logicalSize: LogicalSize;
  readonly physicalWidth: number;
  readonly physicalHeight: number;
  readonly textures: readonly OpenGlBorrowedTexture[];
  /** The textures' target. It must be `GL_TEXTURE_2D`. */
  readonly target: number;
  readonly depthTextures: readonly OpenGlBorrowedTexture[];
}

/** A WebGL2 texture of a borrowed ring. */
export interface WebGlBorrowedTexture {
  /** Your `WebGLTexture`. */
  readonly texture: object;
}

/**
 * A ring of your WebGL2 textures to render into, on an OpenGL device that wraps
 * your `WebGL2RenderingContext`.
 *
 * {@link WebGlBorrowedTexturesTarget.physicalWidth} and {@link
 * WebGlBorrowedTexturesTarget.physicalHeight} give the textures' size in
 * pixels, which is usually {@link WebGlBorrowedTexturesTarget.logicalSize}
 * times the map's scale factor. Each texture must be a `GL_TEXTURE_2D` texture
 * of your context with `RGBA8` storage of that size. The ring holds up to
 * {@link TEXTURE_RING_MAX_DEPTH} distinct textures.
 *
 * Give the ring {@link WebGlBorrowedTexturesTarget.depthTextures} to draw into
 * each frame depth-tested against the map, as a frame's projection says: one
 * for each of `textures`, at the same index, or none. Each frame clears the one
 * at its slot, and renders the map's depth and stencil into it. They must be
 * distinct `GL_TEXTURE_2D` textures of your context, with storage of the size
 * of `textures` in one of the depth and stencil formats that the device's
 * capabilities report.
 */
export interface WebGlBorrowedTexturesTarget {
  readonly logicalSize: LogicalSize;
  readonly physicalWidth: number;
  readonly physicalHeight: number;
  readonly textures: readonly WebGlBorrowedTexture[];
  readonly depthTextures: readonly WebGlBorrowedTexture[];
}

/** A WebGPU texture of a borrowed ring. */
export interface WebGpuBorrowedTexture {
  /** Your `GPUTexture`. */
  readonly texture: object;
}

/**
 * A ring of your WebGPU textures to render into, on a WebGPU device that wraps
 * yours.
 *
 * {@link WebGpuBorrowedTexturesTarget.physicalWidth} and {@link
 * WebGpuBorrowedTexturesTarget.physicalHeight} give the textures' size in
 * pixels, which is usually {@link WebGpuBorrowedTexturesTarget.logicalSize}
 * times the map's scale factor. Each texture must be 2D with that size,
 * `format`, one layer, one mip level, one sample, and
 * `GPUTextureUsage.RENDER_ATTACHMENT`. The ring holds up to {@link
 * TEXTURE_RING_MAX_DEPTH} distinct textures.
 *
 * Give the ring {@link WebGpuBorrowedTexturesTarget.depthTextures} to draw into
 * each frame depth-tested against the map, as a frame's projection says: one
 * for each of `textures`, at the same index, or none. Each frame clears the one
 * at its slot, renders the map's depth and stencil into it, and stores them.
 * They must be 2D with the size of `textures`, {@link
 * WebGpuBorrowedTexturesTarget.depthFormat}, one layer, one mip level, one
 * sample, and `GPUTextureUsage.RENDER_ATTACHMENT`.
 *
 * The ring renders on a device that wraps your `GPUDevice`, which no build
 * makes yet: an attach with the ring fails as unsupported.
 */
export interface WebGpuBorrowedTexturesTarget {
  readonly logicalSize: LogicalSize;
  readonly physicalWidth: number;
  readonly physicalHeight: number;
  readonly textures: readonly WebGpuBorrowedTexture[];
  /** The textures' `GPUTextureFormat`, such as `rgba8unorm`. */
  readonly format: string;
  readonly depthTextures: readonly WebGpuBorrowedTexture[];
  /**
   * The depth textures' `GPUTextureFormat`, one of the depth and stencil
   * formats that the device's capabilities report.
   */
  readonly depthFormat?: string;
}

/** A D3D12 texture of a borrowed ring. */
export interface D3d12BorrowedTexture {
  /** Your `ID3D12Resource`. */
  readonly resource: bigint;
}

/**
 * A ring of your D3D12 textures to render into, on the D3D12 device that you
 * attach on.
 *
 * {@link D3d12BorrowedTexturesTarget.physicalWidth} and {@link
 * D3d12BorrowedTexturesTarget.physicalHeight} give the textures' size in
 * pixels, which is usually {@link D3d12BorrowedTexturesTarget.logicalSize}
 * times the map's scale factor. Each texture must be a 2D resource of the
 * device with that size, one mip level, one array slice, one sample,
 * `D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET`, and one typed color format that
 * the device renders into, such as `DXGI_FORMAT_R8G8B8A8_UNORM` or
 * `DXGI_FORMAT_B8G8R8A8_UNORM`. The ring holds up to {@link
 * TEXTURE_RING_MAX_DEPTH} distinct textures, and references each.
 *
 * Each texture is in `state` when the session has it, and each frame leaves it
 * there.
 *
 * Give the ring {@link D3d12BorrowedTexturesTarget.depthTextures} to draw into
 * each frame depth-tested against the map, as a frame's projection says: one
 * for each of `textures`, at the same index, or none. Each frame clears the one
 * at its slot, renders the map's depth and stencil into it, stores them, and
 * leaves it in {@link D3d12BorrowedTexturesTarget.depthState}. They must have
 * the size of `textures`, one of the depth and stencil formats that the
 * device's capabilities report (`DXGI_FORMAT_D24_UNORM_S8_UINT` or
 * `DXGI_FORMAT_D32_FLOAT_S8X24_UINT`), one sample, and
 * `D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL`.
 */
export interface D3d12BorrowedTexturesTarget {
  readonly logicalSize: LogicalSize;
  readonly physicalWidth: number;
  readonly physicalHeight: number;
  readonly textures: readonly D3d12BorrowedTexture[];
  /** The textures' `D3D12_RESOURCE_STATES`. */
  readonly state: number;
  readonly depthTextures: readonly D3d12BorrowedTexture[];
  /** The depth textures' `D3D12_RESOURCE_STATES`. */
  readonly depthState: number;
}

/**
 * What shows a D3D12 composition swap chain.
 *
 * - `"visual"`: An `IDCompositionVisual`, whose content the session sets to its
 *   swap chain.
 * - `"swap-chain-panel"`: A XAML `SwapChainPanel`'s `ISwapChainPanelNative`, of
 *   WinUI or UWP, whose swap chain the session sets.
 */
export type D3d12CompositionKind = "visual" | "swap-chain-panel";

/**
 * A composition swap chain to present to, which your DirectComposition visual
 * or XAML `SwapChainPanel` shows.
 *
 * The session renders on D3D12: on the D3D12 device that you attach on, or on
 * one that it makes without a device. It makes a flip-model swap chain for
 * composition of {@link D3d12CompositionTarget.logicalSize} at the map's scale
 * factor, with premultiplied alpha, and sets it as the visual's content or the
 * panel's swap chain. Commit your DirectComposition device once the attach
 * completes. A panel takes its swap chain only on its UI thread: attach it
 * there, with the session driven from the caller's graphics thread, and service
 * the session there. Scale the visual or the panel to show the swap chain at
 * the display's scale. The session references `object` until a replacement or
 * release of the target completes, or the session ends.
 */
export interface D3d12CompositionTarget {
  readonly logicalSize: LogicalSize;
  readonly kind: D3d12CompositionKind;
  /** Your `IDCompositionVisual*` or `ISwapChainPanelNative*`. */
  readonly object: bigint;
}

/** A DRM format and modifier that you can import. */
export interface DmaBufFormat {
  /** A DRM fourcc code, such as `DRM_FORMAT_ABGR8888`. */
  readonly fourcc: number;
  /** A DRM format modifier, such as `DRM_FORMAT_MOD_LINEAR`. */
  readonly modifier: bigint;
}

/**
 * A ring of textures that the session allocates on its device and shares with
 * you, in one of the ways that you can import.
 *
 * Each texture has the size in pixels of {@link ExportedRingTarget.logicalSize}
 * at the map's scale factor. A resize of the session gives the ring textures of
 * the new size, and a frame that you hold keeps its texture of the old size
 * until you release or discard it.
 *
 * The ring shares its textures in the first kind of {@link
 * ExportedRingTarget.exportKinds} that the device exports, in this order, and
 * the session's capabilities report it:
 *
 * - `"io-surface"`: IOSurfaces of the pixel format `kCVPixelFormatType_32BGRA`,
 *   which Metal names `MTLPixelFormatBGRA8Unorm`. An acquired frame gives its
 *   surface.
 * - `"android-hardware-buffer"`: hardware buffers of the format
 *   `AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM`, with the usage
 *   `AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT`,
 *   `AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE`, and the bits of {@link
 *   ExportedRingTarget.androidHardwareBufferUsage}. An acquired frame gives its
 *   buffer.
 * - `"dxgi-shared-handle"`: textures of the format `DXGI_FORMAT_B8G8R8A8_UNORM`
 *   on the device's GPU, which bind as shader resources and render targets:
 *   D3D11 textures on a Vulkan or OpenGL device, and committed D3D12 resources
 *   in a shared heap on a D3D12 device, which each frame leaves in
 *   `D3D12_RESOURCE_STATE_COMMON`. Open them on a D3D11 or D3D12 device of the
 *   same adapter, which you pick with the device options' adapter LUID on
 *   Vulkan and D3D12. An acquired frame gives its texture, and on a D3D12
 *   device its resource.
 * - `"dma-buf"`: dmabufs of a format and modifier from {@link
 *   ExportedRingTarget.dmaBufFormats}. An acquired frame gives its buffer.
 * - `"opaque-fd"`: the memory of Vulkan images, which only a Vulkan device or
 *   an OpenGL context with `GL_EXT_memory_object_fd` on the same GPU and driver
 *   imports. To pick the GPU, create the device with the device options'
 *   adapter UUID set to your context's `GL_DEVICE_UUID_EXT`. An acquired frame
 *   gives its memory.
 *
 * A device's capabilities report the kinds that it exports. Attach with the
 * session driven by a core worker. Without a device, the session renders on the
 * first of the platform's backends whose device exports one of {@link
 * ExportedRingTarget.exportKinds}.
 *
 * Each frame hands over finished on the CPU, in queue order on a D3D12 device
 * or a Metal device that wraps your command queue, or with the GPU
 * synchronization that crosses APIs on its platform: a Metal shared event for
 * an IOSurface, a D3D12 fence for a DXGI shared texture, and a sync file
 * descriptor for the others, where the device has them. For a reader that waits
 * on none of them, such as a Wayland compositor without explicit
 * synchronization or Flutter's `copyPixelBuffer`, leave them out of the
 * producer sync kinds of the attach options, so that each frame finishes before
 * you acquire it, and release each frame only once the reader is done with its
 * texture. Give the ring 3 textures, so the session can render while you hold
 * two frames.
 */
export interface ExportedRingTarget {
  readonly logicalSize: LogicalSize;
  /**
   * How many textures the ring has, from 1 to {@link TEXTURE_RING_MAX_DEPTH}.
   */
  readonly textureCount: number;
  /** The ways of sharing a texture that you can import. */
  readonly exportKinds: GpuExportKinds;
  /**
   * The dmabuf formats and modifiers that you import, most preferred first,
   * such as those that `eglQueryDmaBufModifiersEXT()` reports. A ring exports
   * dmabufs only of one of them. The library renders only `DRM_FORMAT_ABGR8888`
   * and `DRM_FORMAT_ARGB8888`. A modifier can give a buffer more planes than
   * its format has, such as a plane of compression metadata, and the library
   * takes any such modifier that its GPU can render into and share. The library
   * takes no implicit modifier: it skips `DRM_FORMAT_MOD_INVALID`, so a list of
   * only that one gets no dmabuf.
   */
  readonly dmaBufFormats: readonly DmaBufFormat[];
  /**
   * More `AHARDWAREBUFFER_USAGE_*` bits that your reads of a hardware buffer
   * need, such as `AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN`, or zero.
   */
  readonly androidHardwareBufferUsage: bigint;
}

/** The functions of the render target module. */
export declare const renderTarget: {
  /**
   * Computes the size in pixels of a target with a logical size and scale
   * factor.
   *
   * This is the size at which the library draws a surface or exported target of
   * `extent`. A dimension is zero for a target too small to cover a pixel,
   * which the library draws no frames into.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   extent's size or scale factor isn't positive, or when the scaled size
   *   doesn't fit in 32 bits.
   */
  computePhysicalSize(extent: LogicalExtent): PhysicalSize;

  /**
   * Returns the render backends that this build of the library draws with, and
   * that a GPU device can render with.
   */
  supportedRenderBackends(): RenderBackends;

  /**
   * Returns the platform APIs whose OpenGL contexts an OpenGL device of this
   * build wraps.
   */
  openGlSupportedContextProviders(): OpenGlContextProviders;
};

// ---- runtime ----

// Create runtimes, control how they load and cache resources, and receive their
// events.

/**
 * Whether a camera change jumps or animates.
 *
 * - `"immediate"`
 * - `"animated"`
 */
export type CameraChangeMode = "immediate" | "animated";

/**
 * What moved the camera.
 *
 * - `"command"`: A camera command outside a gesture, or the map itself, as when
 *   a resize keeps the camera within its bounds.
 * - `"gesture"`: A gesture that a gesture recognizer recognized.
 * - `"momentum"`: The glide and snap after a gesture recognizer's gesture.
 */
export type CameraChangeSource = "command" | "gesture" | "momentum";

/**
 * The parts of the camera that a gesture moves.
 *
 * A part that a limit holds, such as the zoom at its maximum, still reports
 * that the gesture moves it. A zoom, a rotation, or a tilt about a screen point
 * also moves the center to keep the point in place, but reports only its own
 * part.
 *
 * {@link CameraChangeParts}'s bits name each bit.
 */
export type CameraChangeParts = number;

/** The named bits of {@link CameraChangeParts}, and named sets of them. */
export declare const CameraChangeParts: {
  /** The center moves with the map's content, as a drag moves it. */
  readonly PAN: 0x1;
  readonly ZOOM: 0x2;
  readonly BEARING: 0x4;
  readonly PITCH: 0x8;
};

/**
 * Why a map failed to load a style.
 *
 * - `"unknown"`
 * - `"style-parse"`: The style document isn't a valid style.
 * - `"style-load"`: The style's request failed, such as with a 404 or a missing
 *   file.
 */
export type MapLoadError = "unknown" | "style-parse" | "style-load";

/**
 * A step in loading a tile.
 *
 * - `"requested-from-cache"`
 * - `"requested-from-network"`
 * - `"load-from-network"`
 * - `"load-from-cache"`
 * - `"start-parse"`
 * - `"end-parse"`
 * - `"error"`
 * - `"cancelled"`
 * - `"null-op"`
 */
export type TileOperation =
  | "requested-from-cache"
  | "requested-from-network"
  | "load-from-network"
  | "load-from-cache"
  | "start-parse"
  | "end-parse"
  | "error"
  | "cancelled"
  | "null-op";

/** Statistics about the frames that a map renders. */
export interface RenderingStats {
  /** The time that the frame took to encode, in milliseconds. */
  readonly encodingTimeMs: number;
  /** The time that the frame took to render, in milliseconds. */
  readonly renderingTimeMs: number;
  /** The frames rendered so far. */
  readonly frameCount: bigint;
  /** The draw calls in the frame. */
  readonly drawCallCount: bigint;
  /** The draw calls in every frame so far. */
  readonly totalDrawCallCount: bigint;
}

/** The details of `"map-render-frame-finished"`. */
export interface RuntimeEventRenderFrame {
  readonly mode: RenderMode;
  readonly needsRepaint: boolean;
  readonly placementChanged: boolean;
  readonly stats: RenderingStats;
}

/** The details of `"map-camera-will-change"` and `"map-camera-did-change"`. */
export interface RuntimeEventCameraChange {
  readonly mode: CameraChangeMode;
  readonly source: CameraChangeSource;
  /**
   * The parts of the camera that a gesture or its momentum moves. Empty for
   * `"command"`.
   */
  readonly parts: CameraChangeParts;
}

/** The details of `"map-loading-failed"`. */
export interface RuntimeEventLoadingFailed {
  readonly error: MapLoadError;
}

/** The details of `"map-style-image-missing"`. */
export interface RuntimeEventStyleImage {
  readonly imageId: string;
}

/** The details of `"map-source-changed"`. */
export interface RuntimeEventSourceChanged {
  readonly sourceId: string;
}

/**
 * The ID of a tile.
 *
 * {@link TileId.canonicalX} and {@link TileId.canonicalY} place the tile in the
 * source's grid at zoom {@link TileId.canonicalZ}. {@link TileId.overscaledZ}
 * is the zoom that the map draws the tile at, and is greater when the source
 * has no tiles that deep. {@link TileId.wrap} says which copy of the world
 * holds the tile: zero for the main one, negative to the west, and positive to
 * the east.
 */
export interface TileId {
  readonly overscaledZ: number;
  readonly wrap: number;
  readonly canonicalZ: number;
  readonly canonicalX: number;
  readonly canonicalY: number;
}

/** The details of `"map-tile-action"`. */
export interface RuntimeEventTileAction {
  /** The source that the tile belongs to. */
  readonly sourceId: string;
  readonly operation: TileOperation;
  readonly tileId: TileId;
}

/**
 * The details of a glyph event.
 *
 * The event covers the glyphs from {@link RuntimeEventGlyphs.first} to {@link
 * RuntimeEventGlyphs.last}, both included.
 */
export interface RuntimeEventGlyphs {
  /** The fonts that the glyphs come from, in order of preference. */
  readonly fontStack: readonly string[];
  readonly first: number;
  readonly last: number;
  readonly fontFace: boolean;
}

/**
 * The details of a sprite event.
 *
 * {@link RuntimeEventSprite.id} and {@link RuntimeEventSprite.url} are both
 * empty when the style has no sprite.
 */
export interface RuntimeEventSprite {
  readonly id: string;
  readonly url: string;
}

/** The details of `"offline-region-status-changed"`. */
export interface RuntimeEventOfflineRegionStatus {
  readonly regionId: OfflineRegionId;
  readonly status: OfflineRegionStatus;
}

/** The details of `"offline-region-response-error"`. */
export interface RuntimeEventOfflineRegionResponseError {
  readonly regionId: OfflineRegionId;
  readonly reason: ResourceErrorReason;
}

/**
 * The details of an event, which its type selects.
 *
 * Its `kind` is one of:
 *
 * - `"none"`: An event without details.
 * - `"camera-change"`
 * - `"loading-failed"`
 * - `"render-frame"`
 * - `"style-image"`
 * - `"tile-action"`
 * - `"source-changed"`
 * - `"offline-region-status"`
 * - `"offline-region-response-error"`
 * - `"glyphs"`
 * - `"sprite"`
 */
export type RuntimeEventPayload =
  | { readonly kind: "none" }
  | ({ readonly kind: "camera-change" } & RuntimeEventCameraChange)
  | ({ readonly kind: "loading-failed" } & RuntimeEventLoadingFailed)
  | ({ readonly kind: "render-frame" } & RuntimeEventRenderFrame)
  | ({ readonly kind: "style-image" } & RuntimeEventStyleImage)
  | ({ readonly kind: "tile-action" } & RuntimeEventTileAction)
  | ({ readonly kind: "source-changed" } & RuntimeEventSourceChanged)
  | ({
      readonly kind: "offline-region-status";
    } & RuntimeEventOfflineRegionStatus)
  | ({
      readonly kind: "offline-region-response-error";
    } & RuntimeEventOfflineRegionResponseError)
  | ({ readonly kind: "glyphs" } & RuntimeEventGlyphs)
  | ({ readonly kind: "sprite" } & RuntimeEventSprite);

/** An event that a runtime or one of its maps raised. */
export interface RuntimeEvent {
  readonly eventType: RuntimeEventType;
  /**
   * The map that raised the event, or none for an event of the runtime's own,
   * one of {@link RuntimeEvents.ALL_RUNTIME_EVENTS}. A map that nothing holds
   * any more, such as one whose release completed, is none too.
   */
  readonly source?: Map;
  /**
   * For a map event, a snapshot of the map with this generation or a later one
   * includes what the event reports. Zero for a runtime event.
   */
  readonly generation: bigint;
  /** The error's text for an event that reports a failure, or none. */
  readonly message?: string;
  /** The event's details. */
  readonly payload: RuntimeEventPayload;
}

/**
 * Whether the library may use the network.
 *
 * - `"online"`
 * - `"offline"`
 */
export type NetworkStatus = "online" | "offline";

/**
 * How the library decides whether it may use the network.
 *
 * - `"automatic"`: Follows the operating system's network reachability while a
 *   runtime is alive, and assumes online where the platform can't report it.
 * - `"online"`: Permits network requests whatever the operating system's
 *   reachability.
 * - `"offline"`: Disables network requests whatever the operating system's
 *   reachability.
 */
export type NetworkMode = "automatic" | "online" | "offline";

/** The ID of an offline region in a runtime's database. */
export type OfflineRegionId = bigint;

/**
 * Whether an offline region is downloading.
 *
 * - `"inactive"`
 * - `"active"`
 */
export type OfflineRegionDownloadState = "inactive" | "active";

/** The download progress of an offline region. */
export interface OfflineRegionStatus {
  readonly downloadState: OfflineRegionDownloadState;
  /** The resources downloaded so far, tiles included. */
  readonly completedResourceCount: bigint;
  /** The size of the downloaded resources in bytes, tiles included. */
  readonly completedResourceSize: bigint;
  readonly completedTileCount: bigint;
  readonly requiredTileCount: bigint;
  /** The size of the downloaded tiles in bytes. */
  readonly completedTileSize: bigint;
  /**
   * The resources that the region needs, tiles included. Until {@link
   * OfflineRegionStatus.requiredResourceCountIsPrecise} is true, this is only a
   * lower bound.
   */
  readonly requiredResourceCount: bigint;
  readonly requiredResourceCountIsPrecise: boolean;
  /** Whether the region has downloaded every resource it needs. */
  readonly complete: boolean;
}

/**
 * The kind of a resource that the library loads.
 *
 * - `"unknown"`
 * - `"style"`
 * - `"source"`
 * - `"tile"`
 * - `"glyphs"`
 * - `"sprite-image"`
 * - `"sprite-json"`
 * - `"image"`
 * - `"plugin"`: A file that a plugin layer type's resource property names.
 */
export type ResourceKind =
  | "unknown"
  | "style"
  | "source"
  | "tile"
  | "glyphs"
  | "sprite-image"
  | "sprite-json"
  | "image"
  | "plugin";

/**
 * A set of resource kinds.
 *
 * {@link ResourceKinds}'s values name each bit.
 */
export type ResourceKinds = number;

/** The named bits of {@link ResourceKinds}, and named sets of them. */
export declare const ResourceKinds: {
  readonly UNKNOWN: 0x1;
  readonly STYLE: 0x2;
  readonly SOURCE: 0x4;
  readonly TILE: 0x8;
  readonly GLYPHS: 0x10;
  readonly SPRITE_IMAGE: 0x20;
  readonly SPRITE_JSON: 0x40;
  readonly IMAGE: 0x80;
  /** A file that a plugin layer type's resource property names. */
  readonly PLUGIN: 0x100;
  readonly ALL: 0x1ff;
};

/**
 * How a URL pattern matches a request's URL.
 *
 * A pattern matches the whole URL, query included. Without flags, it matches
 * only the URL that equals it exactly.
 *
 * {@link UrlMatchFlags}'s bits name each bit.
 */
export type UrlMatchFlags = number;

/** The named bits of {@link UrlMatchFlags}, and named sets of them. */
export declare const UrlMatchFlags: {
  /**
   * The URL matches the pattern as a glob. `*` matches any characters except
   * `/`, `**` matches any characters, and `?` matches one character except `/`.
   * `\` makes the next character match only itself. For example,
   * `https://*.example.com/tiles/**` matches every URL under `/tiles/` on each
   * subdomain of `example.com`.
   */
  readonly GLOB: 0x1;
};

/**
 * Where a request may load its resource from.
 *
 * - `"all"`: The cache or the network.
 * - `"cache-only"`
 * - `"network-only"`
 */
export type ResourceLoadingMethod = "all" | "cache-only" | "network-only";

/**
 * The priority of a resource request.
 *
 * - `"regular"`
 * - `"low"`
 */
export type ResourcePriority = "regular" | "low";

/**
 * Whether a request loads a resource for a map or an offline region.
 *
 * - `"online"`
 * - `"offline"`
 */
export type ResourceUsage = "online" | "offline";

/**
 * Whether the library keeps a loaded resource in its cache.
 *
 * - `"permanent"`
 * - `"volatile"`
 */
export type ResourceStoragePolicy = "permanent" | "volatile";

/**
 * The outcome of a resource request.
 *
 * - `"ok"`
 * - `"error"`
 * - `"no-content"`: The resource exists and is empty.
 * - `"not-modified"`: The earlier copy that the request's `prior_` fields
 *   describe is current.
 */
export type ResourceResponseStatus =
  | "ok"
  | "error"
  | "no-content"
  | "not-modified";

/**
 * Why a resource request failed.
 *
 * - `"other"`: A reason that no other value names.
 * - `"not-found"`
 * - `"server"`: The server reported an error.
 * - `"connection"`: The server couldn't be reached.
 * - `"rate-limit"`
 */
export type ResourceErrorReason =
  | "other"
  | "not-found"
  | "server"
  | "connection"
  | "rate-limit";

/**
 * The bytes from {@link ResourceRange.start} to {@link ResourceRange.end} of a
 * resource, both included.
 */
export interface ResourceRange {
  readonly start: bigint;
  readonly end: bigint;
}

/**
 * A request that a resource provider serves.
 *
 * When the cache holds an earlier copy of the resource, the `prior_` fields
 * describe it.
 */
export interface ResourceRequestInfo {
  /** The URL as the style names it. */
  readonly requestedUrl: string;
  /**
   * The URL to load, after the library expands any shorthand in {@link
   * ResourceRequestInfo.requestedUrl} and before any resource transform. Routes
   * match this URL.
   */
  readonly resolvedUrl: string;
  readonly kind: ResourceKind;
  readonly loadingMethod: ResourceLoadingMethod;
  readonly priority: ResourcePriority;
  readonly usage: ResourceUsage;
  readonly storagePolicy: ResourceStoragePolicy;
  /**
   * The only bytes of the resource that the request wants, or none for all of
   * it.
   */
  readonly range?: ResourceRange;
  readonly priorModifiedUnixMs?: bigint;
  readonly priorExpiresUnixMs?: bigint;
  /** The earlier copy's entity tag, or none when it has none. */
  readonly priorEtag?: string;
  readonly priorData: Uint8Array;
}

/** The answer to a resource request. */
export interface ResourceResponse {
  readonly status: ResourceResponseStatus;
  /** Why the request failed, for `"error"`. */
  readonly errorReason: ResourceErrorReason;
  /** The resource, for `"ok"`. */
  readonly bytes: Uint8Array;
  /** A description of the error, for `"error"`, or none for a generic one. */
  readonly errorMessage?: string;
  /**
   * Whether the library must not use this copy once it expires until it
   * requests the resource again, not even while the server can't be reached, as
   * `Cache-Control: must-revalidate` or `no-cache` says.
   */
  readonly mustRevalidate: boolean;
  readonly modifiedUnixMs?: bigint;
  /** When this copy stops being fresh. Without it, the copy never expires. */
  readonly expiresUnixMs?: bigint;
  /** The resource's entity tag, or none when it has none. */
  readonly etag?: string;
  /** When to retry, for `"error"`. */
  readonly retryAfterUnixMs?: bigint;
  /**
   * Whether the library must not store this copy, as `Cache-Control: no-store`
   * says.
   */
  readonly noStore: boolean;
}

/**
 * A network request that a resource provider serves.
 *
 * Answer it once, with {@link ResourceRequest.complete} or {@link
 * ResourceRequest.passThrough}, now or later. Dropping it without an answer
 * fails the request with `"other"`.
 */
export declare class ResourceRequest {
  /** A resource request comes only from the library. */
  private constructor();

  /**
   * Answers the request.
   *
   * A failed answer fails the request with `"other"`, as dropping it does.
   *
   * The call consumes the resource request: a later call on it throws a {@link
   * MapLibreError} with kind "invalid-state".
   *
   * @throws {@link MapLibreError} with kind "invalid-state" when the library
   *   cancelled the request, or it was answered.
   */
  complete(response: ResourceResponse): void;

  /**
   * Hands the request back to the library to load as usual.
   *
   * A failed call fails the request with `"other"`, as dropping it does.
   *
   * The call consumes the resource request: a later call on it throws a {@link
   * MapLibreError} with kind "invalid-state".
   *
   * @throws {@link MapLibreError} with kind "invalid-state" when the library
   *   cancelled the request, or it was answered.
   */
  passThrough(): void;

  /**
   * Reads whether the library cancelled the request, which then no longer
   * accepts an answer. An answered request reads as cancelled.
   */
  isCancelled(): boolean;

  /**
   * Waits for the library to cancel the request, so that its provider can stop
   * working on it.
   *
   * Completes with true once the library cancels the request, at once if it
   * has, and with false once the request is answered or dropped first.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" when the request
   *   was answered, or an earlier cancellation of it is pending.
   */
  waitForCancellation({ signal }?: Abortable): Promise<boolean>;
}

/** The requests that a resource provider serves. */
export interface ResourceRoute {
  /** The kinds of resource that the route covers. None covers every kind. */
  readonly kinds: ResourceKinds;
  readonly flags: UrlMatchFlags;
  readonly url: string;
}

/**
 * A request that a {@link Runtime.resourceRequests | resource provider} serves.
 */
export interface ResourceRequested {
  /** What the request asks for. */
  readonly info: ResourceRequestInfo;
  /** The request, which its answer takes and dropping fails. */
  readonly request: ResourceRequest;
}

/** A resource provider, for {@link Runtime.resourceRequests}. */
export interface ResourceProvider {
  /**
   * The requests that the provider serves. Without routes, it serves every
   * network request.
   */
  readonly routes?: readonly ResourceRoute[];
}

/**
 * A query parameter that a {@link ResourceTransformRule} adds to a URL.
 *
 * Give {@link UrlQueryParameter.name} and {@link UrlQueryParameter.value}
 * unencoded. The library percent-encodes every byte of them except the letters,
 * digits, `-`, `.`, `_`, and `~`, and adds them as `name=value`.
 */
export interface UrlQueryParameter {
  readonly name: string;
  readonly value: string;
}

/**
 * Query parameters to add to the URLs of requests that match a pattern.
 *
 * The library adds the parameters, in order, at the end of the URL's query and
 * before any fragment. It keeps the parameters that the URL already has, even
 * one with the same name.
 */
export interface ResourceTransformRule {
  /** The kinds of resource that the rule covers. None covers every kind. */
  readonly kinds: ResourceKinds;
  readonly flags: UrlMatchFlags;
  readonly url: string;
  readonly parameters: readonly UrlQueryParameter[];
}

/**
 * The rules that rewrite request URLs, which decide for a {@link
 * Runtime.setResourceTransform | resource transform} where a host's own code
 * can't.
 *
 * The first rule that matches a request adds its parameters, and no other. A
 * request that no rule matches keeps its URL. A rule whose URL holds a NUL, or
 * is a glob of more than 4096 tokens, matches no request.
 */
export interface ResourceTransformRules {
  readonly rules: readonly ResourceTransformRule[];
}

/**
 * An HTTP header.
 *
 * `Accept` and `User-Agent` replace the defaults the library sends for the
 * request. {@link HttpHeader.name} can't be a header that the library or the
 * platform manages: `Accept-Encoding`, `Connection`, `Content-Length`, `Host`,
 * `If-Modified-Since`, `If-None-Match`, `Keep-Alive`, `Proxy-Authorization`,
 * `Proxy-Connection`, `Range`, `TE`, `Trailer`, `Transfer-Encoding`, or
 * `Upgrade`. Header names ignore letter case, and a later header of a name
 * replaces an earlier one. The library drops a header with a name it manages, a
 * name that isn't an HTTP field name, or a value with control characters other
 * than tabs.
 */
export interface HttpHeader {
  readonly name: string;
  readonly value: string;
}

/** Headers to add to the HTTP requests whose URL matches a pattern. */
export interface HttpHeaderRule {
  /** The kinds of resource that the rule covers. None covers every kind. */
  readonly kinds: ResourceKinds;
  readonly flags: UrlMatchFlags;
  readonly url: string;
  readonly headers: readonly HttpHeader[];
}

/**
 * The rules that add headers to HTTP requests, which decide for an {@link
 * Runtime.setHttpHeaderTransform | HTTP header transform} where a host's own
 * code can't.
 *
 * The first rule that matches a request adds its headers, and no other. A rule
 * whose URL holds a NUL, or is a glob of more than 4096 tokens, matches no
 * request.
 */
export interface HttpHeaderRules {
  readonly rules: readonly HttpHeaderRule[];
}

/**
 * The kind of an event.
 *
 * Only maps in `"continuous"` raise `"map-loading-finished"`, `"map-idle"`, and
 * the render frame and render map events. Offline region events come only for
 * the regions and types that the runtime observes.
 *
 * - `"map-camera-will-change"`
 * - `"map-camera-is-changing"`
 * - `"map-camera-did-change"`
 * - `"map-style-loaded"`
 * - `"map-loading-started"`: The map started to load a style.
 * - `"map-loading-finished"`: The map loaded its style and everything that the
 *   current view needs, and rendered the result.
 * - `"map-loading-failed"`: The map failed to load a style.
 * - `"map-idle"`: The map rendered a complete frame and has nothing left to
 *   load, animate, or redraw.
 * - `"map-render-error"`: Rendering a frame failed on the GPU, as when the
 *   device runs out of memory or the driver rejects a shader. The frame shows
 *   what did render. A map in `"continuous"` raises it once for a run of failed
 *   frames, and renders again shortly in case the failure passes.
 * - `"map-render-frame-started"`
 * - `"map-render-frame-finished"`
 * - `"map-render-map-started"`
 * - `"map-render-map-finished"`
 * - `"map-style-image-missing"`: The style uses an image that it doesn't have.
 * - `"map-tile-action"`: A tile moved to another step of loading.
 * - `"map-source-changed"`: A source in the style changed, such as when its
 *   TileJSON loads.
 * - `"offline-region-status-changed"`
 * - `"offline-region-response-error"`: A resource that the region needs failed
 *   to download.
 * - `"map-glyphs-requested"`
 * - `"map-glyphs-loaded"`
 * - `"map-glyphs-error"`
 * - `"map-sprite-requested"`
 * - `"map-sprite-loaded"`
 * - `"map-sprite-error"`
 */
export type RuntimeEventType =
  | "map-camera-will-change"
  | "map-camera-is-changing"
  | "map-camera-did-change"
  | "map-style-loaded"
  | "map-loading-started"
  | "map-loading-finished"
  | "map-loading-failed"
  | "map-idle"
  | "map-render-error"
  | "map-render-frame-started"
  | "map-render-frame-finished"
  | "map-render-map-started"
  | "map-render-map-finished"
  | "map-style-image-missing"
  | "map-tile-action"
  | "map-source-changed"
  | "offline-region-status-changed"
  | "offline-region-response-error"
  | "map-glyphs-requested"
  | "map-glyphs-loaded"
  | "map-glyphs-error"
  | "map-sprite-requested"
  | "map-sprite-loaded"
  | "map-sprite-error";

/**
 * A set of event types.
 *
 * {@link RuntimeEvents}'s values name each bit.
 */
export type RuntimeEvents = number;

/** The named bits of {@link RuntimeEvents}, and named sets of them. */
export declare const RuntimeEvents: {
  readonly MAP_CAMERA_WILL_CHANGE: 0x2;
  readonly MAP_CAMERA_IS_CHANGING: 0x4;
  readonly MAP_CAMERA_DID_CHANGE: 0x8;
  readonly MAP_STYLE_LOADED: 0x10;
  /** The map started to load a style. */
  readonly MAP_LOADING_STARTED: 0x20;
  /**
   * The map loaded its style and everything that the current view needs, and
   * rendered the result.
   */
  readonly MAP_LOADING_FINISHED: 0x40;
  /** The map failed to load a style. */
  readonly MAP_LOADING_FAILED: 0x80;
  /**
   * The map rendered a complete frame and has nothing left to load, animate, or
   * redraw.
   */
  readonly MAP_IDLE: 0x100;
  /**
   * Rendering a frame failed on the GPU, as when the device runs out of memory
   * or the driver rejects a shader. The frame shows what did render. A map in
   * `"continuous"` raises it once for a run of failed frames, and renders again
   * shortly in case the failure passes.
   */
  readonly MAP_RENDER_ERROR: 0x200;
  readonly MAP_RENDER_FRAME_STARTED: 0x400;
  readonly MAP_RENDER_FRAME_FINISHED: 0x800;
  readonly MAP_RENDER_MAP_STARTED: 0x1000;
  readonly MAP_RENDER_MAP_FINISHED: 0x2000;
  /** The style uses an image that it doesn't have. */
  readonly MAP_STYLE_IMAGE_MISSING: 0x4000;
  /** A tile moved to another step of loading. */
  readonly MAP_TILE_ACTION: 0x8000;
  /** A source in the style changed, such as when its TileJSON loads. */
  readonly MAP_SOURCE_CHANGED: 0x10000;
  readonly OFFLINE_REGION_STATUS_CHANGED: 0x20000;
  /** A resource that the region needs failed to download. */
  readonly OFFLINE_REGION_RESPONSE_ERROR: 0x40000;
  readonly MAP_GLYPHS_REQUESTED: 0x80000;
  readonly MAP_GLYPHS_LOADED: 0x100000;
  readonly MAP_GLYPHS_ERROR: 0x200000;
  readonly MAP_SPRITE_REQUESTED: 0x400000;
  readonly MAP_SPRITE_LOADED: 0x800000;
  readonly MAP_SPRITE_ERROR: 0x1000000;
  /** Every event that a map raises. */
  readonly ALL_MAP_EVENTS: 0x1f9fffe;
  /** Every event that a runtime raises itself. */
  readonly ALL_RUNTIME_EVENTS: 0x60000;
  /** Every event. */
  readonly ALL: 0x1fffffe;
};

/**
 * Whether a frame drew the map complete, or lacked resources that are still
 * loading.
 *
 * - `"partial"`
 * - `"full"`
 */
export type RenderMode = "partial" | "full";

/**
 * A maintenance action on a runtime's cache database.
 *
 * The cache database is the file that {@link RuntimeOptions.cachePath} names.
 * It holds the ambient cache, meaning the resources that maps loaded, and the
 * offline regions.
 *
 * - `"clear"`: Deletes the ambient cache's resources and frees the space they
 *   used. Offline regions keep their resources.
 * - `"invalidate"`: Keeps the ambient cache's resources, but makes them stale:
 *   maps check each one with the server when they next use it, and show it
 *   meanwhile unless the server requires checking it first. Offline regions
 *   keep their resources as they are.
 * - `"pack"`: Compacts the whole database file to free the disk space that it
 *   no longer uses.
 * - `"reset"`: Deletes the whole database, offline regions included, and starts
 *   an empty one.
 */
export type CacheDatabaseOperation = "clear" | "invalidate" | "pack" | "reset";

/** Options for {@link Runtime}. */
export interface RuntimeOptions {
  /**
   * The directory that `asset://` URLs load from. Without one, they load from
   * the working directory, or the app's assets on Android.
   */
  readonly assetPath?: string;
  /**
   * The path of the cache database file, which holds the ambient cache and
   * offline regions. Its directory must be writable. Without one, the cache
   * stays in memory.
   */
  readonly cachePath?: string;
  /**
   * A registry of layer types, source types, and expression functions. Without
   * one, the runtime uses the library's default registry, which holds the
   * MapLibre Style Spec built-ins only.
   */
  readonly registry?: Registry;
  /**
   * The `User-Agent` header of the runtime's HTTP requests outside the browser,
   * when a header transform doesn't set its own. Without one, the library's
   * default.
   */
  readonly userAgent?: string;
}

/**
 * A runtime: maps, and the resource loading, cache, and offline regions that
 * they share.
 */
export declare class Runtime implements AsyncDisposable {
  /**
   * Sends the events of the runtime and its maps to a callback.
   *
   * The callback replaces the one set before.
   *
   * Returns a {@link Stream} of {@link RuntimeEvent} items, which ends when the
   * library stops sending them, as when another call takes its place.
   *
   * Sends the command that registers the stream before it returns: when the
   * command fails, the stream throws its error after the items that wait.
   *
   * Ending the stream, as a `break` out of its loop or its disposal does, calls
   * {@link Runtime.clearEventHandler} unless the stream ended already.
   *
   * At most 1024 items wait: a stream that would hold more throws a {@link
   * MapLibreError} with kind "stream-overflow" once you have the items that
   * wait, which ends it.
   */
  events(): Stream<RuntimeEvent>;

  /**
   * Serves the runtime's network requests through a callback.
   *
   * The provider receives the network requests that its routes match, and the
   * library loads the rest as usual. A provider can serve URL schemes that the
   * library can't load itself. The provider replaces the one set before.
   *
   * Returns a {@link Stream} of {@link ResourceRequested} items, which ends
   * when the library stops sending them, as when another call takes its place.
   *
   * Sends the command that registers the stream before it returns: when the
   * command fails, the stream throws its error after the items that wait.
   *
   * Ending the stream, as a `break` out of its loop or its disposal does, calls
   * {@link Runtime.clearResourceProvider} unless the stream ended already.
   *
   * At most 256 items wait: a full stream drops the newest, and counts it in
   * {@link Stream.dropped}.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when a route's
   *   URL holds a NUL, or is a glob of more than 4096 tokens.
   */
  resourceRequests(provider?: ResourceProvider): Stream<ResourceRequested>;

  /**
   * Removes the runtime's resource provider, so the library loads every request
   * itself.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  clearResourceProvider(): Promise<void>;

  /**
   * Rewrites the URLs of the runtime's network requests.
   *
   * The transform replaces the one set before.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @param rules - The rules that rewrite request URLs, which decide for a
   *   {@link Runtime.setResourceTransform | resource transform} where a host's
   *   own code can't. The first rule that matches a request adds its
   *   parameters, and no other. A request that no rule matches keeps its URL. A
   *   rule whose URL holds a NUL, or is a glob of more than 4096 tokens,
   *   matches no request.
   */
  setResourceTransform(rules: ResourceTransformRules): Promise<void>;

  /**
   * Stops rewriting the URLs of the runtime's network requests.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  clearResourceTransform(): Promise<void>;

  /**
   * Adds headers to the runtime's HTTP requests.
   *
   * The transform replaces the one set before. A redirect to another origin
   * drops its headers.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   *
   * @param rules - The rules that add headers to HTTP requests, which decide
   *   for an {@link Runtime.setHttpHeaderTransform | HTTP header transform}
   *   where a host's own code can't. The first rule that matches a request adds
   *   its headers, and no other. A rule whose URL holds a NUL, or is a glob of
   *   more than 4096 tokens, matches no request.
   * @remarks In a browser, a request with added headers fails if the server
   *   redirects it, and a cross-origin one needs the server's CORS preflight to
   *   allow the headers.
   */
  setHttpHeaderTransform(rules: HttpHeaderRules): Promise<void>;

  /**
   * Stops adding headers to the runtime's HTTP requests.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  clearHttpHeaderTransform(): Promise<void>;

  /**
   * Creates a runtime.
   *
   * A runtime holds maps and the resource loading, cache, and offline regions
   * that they share.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the cache
   *   database file that {@link RuntimeOptions.cachePath} names can't be opened
   *   or created, or when {@link RuntimeOptions.userAgent} isn't a valid HTTP
   *   `User-Agent` header value.
   * @throws {@link MapLibreError} with kind "unsupported" in a browser for a
   *   cache path: the browser caches the runtime's requests.
   * @remarks In a browser, the library runs on the thread that loaded its
   *   module and never blocks it: commands, render sessions, completions, wakes
   *   and callbacks all run on that thread, in tasks of the library's own after
   *   the call that started them returns. Wait for a completion with a
   *   callback, or yield to the event loop; a blocking wait can't end. Load the
   *   module on a dedicated Web Worker, so that the map's work doesn't delay
   *   the page. On the page's thread it works too, but every frame and style
   *   parse runs there.
   */
  constructor(options?: RuntimeOptions);

  /**
   * Runs a maintenance action on the runtime's cache database.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" without a cache
   *   database: in a browser, or in a build without SQLite.
   */
  runCacheDatabaseOperation(
    operation: CacheDatabaseOperation,
    { signal }?: Abortable,
  ): Promise<void>;

  /**
   * Limits the size of the runtime's ambient cache.
   *
   * `size` is in bytes. Offline regions don't count toward it. It defaults to
   * 50 MB, or to 0 in a browser when the runtime has no cache file.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" without an ambient
   *   cache: in a browser, or in a build without one.
   */
  setMaximumAmbientCacheSize(
    size: bigint,
    { signal }?: Abortable,
  ): Promise<void>;

  /**
   * Stops sending the events of the runtime and its maps to a callback.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  clearEventHandler(): Promise<void>;

  /**
   * Releases a runtime.
   *
   * Release the runtime's maps first.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" when the runtime
   *   has maps that aren't released, or was released.
   */
  release(): Promise<void>;

  /**
   * Releases a runtime in any state, without waiting.
   *
   * The runtime finishes its teardown after its maps are released. A runtime
   * that was released or disposed already is left as it is.
   */
  dispose(): void;

  /**
   * Creates an offline region in the runtime's cache database.
   *
   * `metadata` holds any bytes to store with the region, such as its name. The
   * region doesn't download until {@link Runtime.setOfflineRegionDownloadState}
   * makes its download active.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   definition has no style URL, bounds whose corners are off the globe or
   *   out of order, a geometry that isn't a GeoJSON geometry with a coordinate,
   *   a negative or reversed zoom range, or a negative or infinite pixel ratio.
   * @throws {@link MapLibreError} with kind "unsupported" without a cache
   *   database.
   */
  createOfflineRegion(
    definition: OfflineRegionDefinition,
    metadata: Uint8Array,
    { signal }?: Abortable,
  ): Promise<OfflineRegionInfo>;

  /**
   * Reads the offline region `regionId`, or none when the cache database has no
   * region with that ID.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" without a cache
   *   database.
   */
  getOfflineRegion(
    regionId: OfflineRegionId,
    { signal }?: Abortable,
  ): Promise<OfflineRegionInfo | undefined>;

  /**
   * Lists the offline regions in the runtime's cache database.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" without a cache
   *   database.
   */
  listOfflineRegions({
    signal,
  }?: Abortable): Promise<readonly OfflineRegionInfo[]>;

  /**
   * Copies the offline regions of another cache database into the runtime's
   * cache database.
   *
   * A region whose definition and metadata match one that the runtime's
   * database already has isn't copied again. The result lists the runtime's
   * copy of each region in the other database.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when
   *   `sideDatabasePath` isn't a readable database file.
   * @throws {@link MapLibreError} with kind "unsupported" without a cache
   *   database.
   */
  mergeOfflineRegions(
    sideDatabasePath: string,
    { signal }?: Abortable,
  ): Promise<readonly OfflineRegionInfo[]>;

  /**
   * Replaces the metadata of the offline region `regionId`.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" without a cache
   *   database.
   * @throws {@link MapLibreError} with kind "not-found" when the cache database
   *   has no region `regionId`.
   */
  updateOfflineRegionMetadata(
    regionId: OfflineRegionId,
    metadata: Uint8Array,
    { signal }?: Abortable,
  ): Promise<OfflineRegionInfo>;

  /**
   * Reads the download progress of the offline region `regionId`.
   *
   * While the download is active, the counts cover what it has visited. Once
   * it's inactive, they cover every resource the region holds, including those
   * that only earlier versions of its style listed, so the completed counts can
   * exceed the required counts.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" without a cache
   *   database.
   * @throws {@link MapLibreError} with kind "not-found" when the cache database
   *   has no region `regionId`.
   */
  getOfflineRegionStatus(
    regionId: OfflineRegionId,
    { signal }?: Abortable,
  ): Promise<OfflineRegionStatus>;

  /**
   * Reads how long the resources of the offline region `regionId` stay usable.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" without a cache
   *   database.
   * @throws {@link MapLibreError} with kind "not-found" when the cache database
   *   has no region `regionId`.
   */
  getOfflineRegionExpiry(
    regionId: OfflineRegionId,
    { signal }?: Abortable,
  ): Promise<OfflineRegionExpiry>;

  /**
   * Selects the events that the runtime reports about the download of the
   * offline region `regionId`.
   *
   * `events` holds events of {@link RuntimeEvents.ALL_RUNTIME_EVENTS} and
   * replaces the region's previous selection. No events stops the region's
   * events.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `events`
   *   holds a map's event.
   * @throws {@link MapLibreError} with kind "unsupported" without a cache
   *   database.
   * @throws {@link MapLibreError} with kind "not-found" when the cache database
   *   has no region `regionId`.
   */
  setOfflineRegionObserved(
    regionId: OfflineRegionId,
    events: RuntimeEvents,
    { signal }?: Abortable,
  ): Promise<void>;

  /**
   * Starts or pauses the download of the offline region `regionId`.
   *
   * A download fetches the resources that the region lacks, and checks those
   * that are stale with the server, keeping each stored copy until its refresh
   * arrives. Setting the state that the download already has does nothing. A
   * download stops when the runtime closes.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" without a cache
   *   database.
   * @throws {@link MapLibreError} with kind "not-found" when the cache database
   *   has no region `regionId`.
   */
  setOfflineRegionDownloadState(
    regionId: OfflineRegionId,
    state: OfflineRegionDownloadState,
    { signal }?: Abortable,
  ): Promise<void>;

  /**
   * Makes each resource of the offline region `regionId` stale, so maps check
   * it with the server when they next use it.
   *
   * The region keeps its resources, and maps show them while they check them,
   * except those that the server requires checking first. Starting the region's
   * download again checks every resource with the server. If the style or a
   * TileJSON document is then missing or invalid, the download reports an
   * offline region response error and goes on from the stored copy. Resources
   * that the current style no longer lists stay in the region until it's
   * deleted.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" without a cache
   *   database.
   * @throws {@link MapLibreError} with kind "not-found" when the cache database
   *   has no region `regionId`.
   */
  invalidateOfflineRegion(
    regionId: OfflineRegionId,
    { signal }?: Abortable,
  ): Promise<void>;

  /**
   * Deletes the offline region `regionId` from the runtime's cache database.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" without a cache
   *   database.
   * @throws {@link MapLibreError} with kind "not-found" when the cache database
   *   has no region `regionId`.
   */
  deleteOfflineRegion(
    regionId: OfflineRegionId,
    { signal }?: Abortable,
  ): Promise<void>;

  /**
   * Creates a map on the runtime.
   *
   * Calls on the map before it's ready wait for it, and those that complete
   * fail as invalid state when its creation fails.
   *
   * Resolves with the map once it's ready.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   {@link MapOptions.initialExtent | initial extent} has no area or a scale
   *   factor that isn't finite and positive, or the
   *   {@link MapOptions.fallbackFontFaces | fallback font faces} aren't a list
   *   of font files.
   */
  createMap(options: MapOptions): Promise<Map>;

  /**
   * Releases the runtime, as {@link Runtime.release} does, unless it was
   * released or disposed already, as an `await using` declaration's scope ends.
   * When the release fails, it disposes of the runtime, as {@link
   * Runtime.dispose} does, and throws the release's error.
   */
  [Symbol.asyncDispose](): Promise<void>;
}

/** The functions of the runtime module. */
export declare const runtime: {
  /**
   * Reads whether the library may currently use the network.
   *
   * In `"automatic"`, it's the operating system's latest reachability while a
   * runtime is alive, and `"online"` otherwise.
   */
  getNetworkStatus(): NetworkStatus;

  /** Reads how the library decides whether it may use the network. */
  getNetworkMode(): NetworkMode;

  /**
   * Sets how the library decides whether it may use the network.
   *
   * The mode starts as `"automatic"` and applies to every runtime in the
   * process. While the status is `"offline"`, the library starts no network
   * requests. The requests that wait retry when the status returns to
   * `"online"` or the active network path changes.
   */
  setNetworkMode(mode: NetworkMode): void;
};

// ---- style ----

// Read and change the sources, layers, and images of a map's style.

/**
 * A tile's zoom level `z`, column `x`, and row `y`, with row 0 at the north.
 */
export interface CanonicalTileId {
  readonly z: number;
  readonly x: number;
  readonly y: number;
}

/**
 * The type of a style source.
 *
 * - `"unknown"`: A type that a registry adds, such as a plugin source's.
 * - `"vector"`
 * - `"raster"`
 * - `"raster-dem"`
 * - `"geo-json"`
 * - `"image"`
 * - `"video"`
 */
export type StyleSourceType =
  | "unknown"
  | "vector"
  | "raster"
  | "raster-dem"
  | "geo-json"
  | "image"
  | "video";

/**
 * Whether a tileset counts tile rows from the north (XYZ) or the south (TMS).
 *
 * - `"xyz"`
 * - `"tms"`
 */
export type StyleTileScheme = "xyz" | "tms";

/**
 * The format of vector tiles.
 *
 * - `"mvt"`: Mapbox Vector Tiles.
 * - `"mlt"`: MapLibre Tiles.
 */
export type StyleVectorTileEncoding = "mvt" | "mlt";

/**
 * How a raster DEM tile encodes elevation in its colors.
 *
 * - `"mapbox"`
 * - `"terrarium"`
 */
export type StyleRasterDemEncoding = "mapbox" | "terrarium";

/** A range of image pixels, from `from` to `to`, that stretches to fit text. */
export interface ImageStretch {
  readonly from: number;
  readonly to: number;
}

/** The area of an image, in image pixels, that text fits inside. */
export interface ImageContent {
  readonly left: number;
  readonly top: number;
  readonly right: number;
  readonly bottom: number;
}

/**
 * How an image stretches to fit text along one axis.
 *
 * - `"stretch-or-shrink"`
 * - `"stretch-only"`
 * - `"proportional"`
 */
export type StyleImageTextFit =
  | "stretch-or-shrink"
  | "stretch-only"
  | "proportional";

/**
 * Whether a layer shows.
 *
 * - `"visible"`
 * - `"none"`
 */
export type StyleLayerVisibility = "visible" | "none";

/** The tiles of a source, as the style lists them. */
export interface StyleSourceTileInfo {
  readonly tileUrls: readonly string[];
  readonly minZoom: number;
  readonly maxZoom: number;
  readonly scheme: StyleTileScheme;
}

/**
 * Options for a GeoJSON
 * [source](https://maplibre.org/maplibre-style-spec/sources/#geojson).
 *
 * Zoom levels are whole numbers.
 */
export interface GeoJsonSourceOptions {
  readonly minZoom?: number;
  /** The last zoom level that has tiles, at most 24. */
  readonly maxZoom?: number;
  /** How far geometry simplifies, in tile pixels: finite and not negative. */
  readonly tolerance?: number;
  /** The last zoom level that has clusters, at most 30. */
  readonly clusterMaxZoom?: number;
  /** The `clusterProperties` object, or none. */
  readonly clusterProperties?: unknown;
  /** How far each tile reaches past its edges, in tile pixels, at most 512. */
  readonly buffer?: number;
  /** How far apart points cluster, in pixels, at most 4095. */
  readonly clusterRadius?: number;
  /**
   * The fewest points that make a cluster, at most 4294967295 on a 32-bit
   * platform.
   */
  readonly clusterMinPoints?: bigint;
  /** Whether line features carry their length, for `line-progress`. */
  readonly lineMetrics?: boolean;
  /** Whether points gather into clusters. */
  readonly cluster?: boolean;
}

/**
 * The options of a GeoJSON source in the map's style, as {@link
 * GeoJsonSourceOptions} describes them.
 */
export interface GeoJsonSourceInfo {
  readonly minZoom: number;
  readonly maxZoom: number;
  readonly tolerance: number;
  readonly clusterMaxZoom: number;
  /** The `clusterProperties` object, or none. */
  readonly clusterProperties?: unknown;
  readonly buffer: number;
  readonly clusterRadius: number;
  readonly clusterMinPoints: bigint;
  readonly lineMetrics: boolean;
  readonly cluster: boolean;
}

/** A source in the map's style. */
export interface StyleSourceInfo {
  readonly id: string;
  readonly sourceType: StyleSourceType;
  readonly isVolatile: boolean;
  /** The source's attribution, if any. */
  readonly attribution?: string;
  /** The URL of the source's TileJSON or data, if any. */
  readonly url?: string;
  /**
   * The tiles that the style lists in the source itself, instead of at a URL.
   */
  readonly tileJson?: StyleSourceTileInfo;
  readonly bounds?: LatLngBounds;
  readonly tileSize?: number;
  readonly vectorEncoding?: StyleVectorTileEncoding;
  readonly rasterEncoding?: StyleRasterDemEncoding;
  /** A GeoJSON source's options. */
  readonly geoJson?: GeoJsonSourceInfo;
}

/** A layer in the map's style. */
export interface StyleLayerInfo {
  readonly id: string;
  /**
   * The layer's [type](https://maplibre.org/maplibre-style-spec/layers/#type),
   * such as `fill`.
   */
  readonly layerType: string;
  /** The ID of the layer's source, for a layer that has one. */
  readonly sourceId?: string;
  /** The layer of a vector source that the layer draws, if any. */
  readonly sourceLayer?: string;
  /**
   * The zoom level where the layer starts to show, or negative infinity when
   * the layer doesn't set one.
   */
  readonly minZoom: number;
  /**
   * The zoom level where the layer stops showing, or infinity when the layer
   * doesn't set one.
   */
  readonly maxZoom: number;
  readonly visibility: StyleLayerVisibility;
}

/** An image of 8-bit RGBA pixels whose colors are multiplied by their alpha. */
export interface PremultipliedRgba8Image {
  readonly width: number;
  readonly height: number;
  /**
   * The number of bytes from the start of one row to the start of the next, at
   * least `width` * 4.
   */
  readonly stride: number;
  /** The rows of pixels, `stride` bytes apart, from the top row down. */
  readonly pixels: Uint8Array;
}

/**
 * Options for a style image, as the
 * [sprite](https://maplibre.org/maplibre-style-spec/sprite/) spec describes
 * them.
 */
export interface StyleImageOptions {
  /**
   * The ranges of columns that stretch, in increasing order without overlap.
   */
  readonly stretchX?: readonly ImageStretch[];
  /** The ranges of rows that stretch, in increasing order without overlap. */
  readonly stretchY?: readonly ImageStretch[];
  readonly content?: ImageContent;
  readonly textFitWidth?: StyleImageTextFit;
  readonly textFitHeight?: StyleImageTextFit;
  /** The image's pixels in each logical pixel. Without it, 1. */
  readonly pixelRatio?: number;
  /** Whether the image is a signed distance field, which icons can color. */
  readonly sdf?: boolean;
  /**
   * Keeps the image after no layer uses it. Without it, the map can remove an
   * image that it asked for with a `"map-style-image-missing"` event.
   */
  readonly keepUnused?: boolean;
}

/** An image in the map's style. */
export interface StyleImageInfo {
  readonly width: number;
  readonly height: number;
  /**
   * The premultiplied RGBA pixels, in rows of `width` * 4 bytes, from the top
   * row down.
   */
  readonly pixels: Uint8Array;
  readonly stretchX: readonly ImageStretch[];
  readonly stretchY: readonly ImageStretch[];
  readonly content?: ImageContent;
  readonly textFitWidth?: StyleImageTextFit;
  readonly textFitHeight?: StyleImageTextFit;
  readonly pixelRatio: number;
  readonly sdf: boolean;
  readonly keepUnused: boolean;
}

/**
 * The default
 * [transition](https://maplibre.org/maplibre-style-spec/transition/) for
 * changes to a style's paint properties.
 */
export interface StyleTransitionOptions {
  readonly durationMs?: number;
  readonly delayMs?: number;
  /**
   * Whether symbols fade in and out as the map places them. Without it, they
   * do.
   */
  readonly enablePlacementTransitions?: boolean;
  /**
   * The share of the change that a transition shows over the share of its
   * duration. Without it, transitions ease in and out with (0.65, 0, 0.35, 1).
   * A style can't set it, so loading a style clears it.
   */
  readonly easing?: UnitBezier;
}

// ---- style_expression ----

// Parse and evaluate style expressions without a map.

/**
 * The type of a style expression's result, or of the items of an array result.
 *
 * - `"value"`: Any type.
 * - `"number"`
 * - `"string"`
 * - `"boolean"`
 * - `"color"`
 * - `"object"`
 * - `"formatted"`
 * - `"image"`
 * - `"padding"`
 * - `"variable-anchor-offset-collection"`
 * - `"array"`
 */
export type StyleExpressionTypeKind =
  | "value"
  | "number"
  | "string"
  | "boolean"
  | "color"
  | "object"
  | "formatted"
  | "image"
  | "padding"
  | "variable-anchor-offset-collection"
  | "array";

/** The type of a style expression's result. */
export interface StyleExpressionType {
  readonly kind: StyleExpressionTypeKind;
  /**
   * The type of each item when `kind` is `"array"`. It can't be an array
   * itself.
   */
  readonly itemKind: StyleExpressionTypeKind;
  /** The length of an array, or 0 for any length. */
  readonly itemCount: number;
}

/** Options for parsing a style expression. */
export interface StyleExpressionOptions {
  /** The type that the result must have. */
  readonly expectedType?: StyleExpressionType;
  /**
   * The registry whose expression functions are available while parsing.
   * Without one, parsing has the MapLibre Style Spec's built-in functions.
   */
  readonly registry?: Registry;
}

/** Camera state supplied when evaluating a standalone style expression. */
export interface StyleExpressionCamera {
  readonly zoom: number;
  /** Bearing in degrees clockwise from north. */
  readonly bearing: number;
  /** Pitch in degrees from nadir. */
  readonly pitch: number;
  /** Roll in degrees. */
  readonly roll: number;
  /** Vertical field of view in degrees. */
  readonly fieldOfView: number;
  /** Camera center in WGS84 degrees. */
  readonly center: LatLng;
  /** Center altitude in meters above sea level. */
  readonly centerAltitude: number;
  /** Viewport width in logical pixels. */
  readonly viewportWidth: number;
  /** Viewport height in logical pixels. */
  readonly viewportHeight: number;
  /** Ground resolution at the camera center in meters per logical pixel. */
  readonly metersPerPixel: number;
  /** True when evaluating in globe projection. */
  readonly isGlobe: boolean;
}

/** The inputs that a style expression reads while it evaluates. */
export interface StyleExpressionInputs {
  readonly zoom?: number;
  /** The value of `heatmap-density`, `line-progress`, and `elevation`. */
  readonly colorRampParameter?: number;
  /** The feature to evaluate against, as a GeoJSON feature, if any. */
  readonly feature?: unknown;
  /** The feature's state, as a JSON object, if any. */
  readonly featureState?: unknown;
  /** The values that `global-state` reads, as a JSON object, if any. */
  readonly globalState?: unknown;
  /**
   * The tile that holds the feature. `within` and `distance` need it to read
   * the feature's geometry.
   */
  readonly canonicalTileId?: CanonicalTileId;
  /** The IDs of the images that `image` treats as available. */
  readonly availableImages?: readonly string[];
  /** Camera state read by custom `CAMERA` expression functions. */
  readonly camera?: StyleExpressionCamera;
}

/** What a style expression's result depends on. */
export interface StyleExpressionInfo {
  /** True when the result doesn't depend on the feature or its state. */
  readonly isFeatureConstant: boolean;
  /** True when the result doesn't depend on the zoom level. */
  readonly isZoomConstant: boolean;
}

/**
 * A parsed style expression, which any number of threads may evaluate at once.
 */
export declare class StyleExpression {
  /**
   * Parses a style
   * [expression](https://maplibre.org/maplibre-style-spec/expressions/) to
   * evaluate without a map.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when
   *   `expression` isn't a valid expression, or its result can't have the
   *   expected type.
   */
  constructor(expression: unknown, options?: StyleExpressionOptions);

  /** Reads what a style expression's result depends on. */
  getInfo(): StyleExpressionInfo;

  /**
   * Evaluates a style expression, and returns its result as a JSON value.
   *
   * A number in the result that isn't finite has no value. An sRGB color is
   * `["rgba", r, g, b, a]`, with red, green, and blue from 0 to 255 and alpha
   * from 0 to 1, and a wide-gamut color is
   * `["to-color", "color(display-p3 …)"]`, each exact only to single
   * precision. Formatted text is a `["format", …]` expression, an image is
   * `{"name": …, "available": …}`, padding is `[top, right, bottom, left]`,
   * and a variable anchor offset is `[anchor, [x, y], …]`.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when the
   *   expression fails to evaluate, such as when it reads an input that isn't
   *   set.
   */
  evaluate(inputs?: StyleExpressionInputs): unknown;
}

// ---- texture ----

// Read the pixels and textures of the frames that a render session renders.

/** The texture of an acquired frame, whatever its render backend. */
export interface AcquiredFrameInfo {
  /** The texture's width in pixels. */
  readonly width: number;
  /** The texture's height in pixels. */
  readonly height: number;
  /** The map's scale factor in the frame. */
  readonly scaleFactor: number;
  /**
   * The texture's index in its ring: in a borrowed ring's descriptor's
   * `textures`, or among an exported ring's textures.
   */
  readonly slot: number;
}

/**
 * The Metal texture of an acquired frame.
 *
 * The depth members are set when the frame has a depth texture: one of a
 * borrowed ring's {@link MetalBorrowedTexturesTarget.depthTextures}, or an
 * exported ring's with {@link RenderSessionAttachOptions.keepDepth}. Otherwise
 * they are zero.
 */
export interface MetalTextureFrame {
  /** The `MTLTexture`. */
  readonly texture: bigint;
  /** The texture's `MTLDevice`. */
  readonly device: bigint;
  /** The texture's `MTLPixelFormat`. */
  readonly pixelFormat: bigint;
  /** The `MTLTexture` that holds the frame's depth and stencil. */
  readonly depthTexture?: bigint;
  /** The depth texture's `MTLPixelFormat`. */
  readonly depthPixelFormat: bigint;
}

/**
 * The Vulkan image of an acquired frame.
 *
 * The depth members are set when the frame has a depth image, as for {@link
 * MetalTextureFrame}. Otherwise they are zero.
 */
export interface VulkanTextureFrame {
  /** The `VkImage`. */
  readonly image: VulkanNonDispatchableHandle;
  /** The `VkImageView`. */
  readonly imageView: VulkanNonDispatchableHandle;
  /** The image's `VkDevice`. */
  readonly device: bigint;
  /** The image's `VkFormat`. */
  readonly format: number;
  /** The `VkImageLayout` that the frame left the image in. */
  readonly layout: number;
  /** The `VkImage` that holds the frame's depth and stencil. */
  readonly depthImage?: VulkanNonDispatchableHandle;
  /** A `VkImageView` of the depth image's depth and stencil aspects. */
  readonly depthImageView?: VulkanNonDispatchableHandle;
  /** The depth image's `VkFormat`. */
  readonly depthFormat: number;
  /** The `VkImageLayout` that the frame left the depth image in. */
  readonly depthLayout: number;
}

/**
 * The WebGPU texture of an acquired frame.
 *
 * The depth members are set when the frame has a depth texture, as for {@link
 * MetalTextureFrame}. Otherwise they are none.
 */
export interface WebGpuTextureFrame {
  /** The `GPUTexture`. */
  readonly texture: object;
  /** The texture's `GPUDevice`. */
  readonly device: object;
  /** The texture's `GPUTextureFormat`. */
  readonly format: string;
  /** The `GPUTexture` that holds the frame's depth and stencil. */
  readonly depthTexture?: object;
  /** The depth texture's `GPUTextureFormat`. */
  readonly depthFormat?: string;
}

/**
 * The OpenGL texture of an acquired frame.
 *
 * The depth members are set when the frame has a depth texture, as for {@link
 * MetalTextureFrame}. Otherwise they are zero.
 */
export interface OpenGlTextureFrame {
  readonly texture: number;
  readonly target: number;
  /** The `GL_TEXTURE_2D` texture that holds the frame's depth and stencil. */
  readonly depthTexture?: number;
  /**
   * The depth texture's internal format, such as `GL_DEPTH24_STENCIL8`, or zero
   * for a borrowed ring's.
   */
  readonly depthInternalFormat: number;
}

/**
 * The WebGL2 texture of an acquired frame.
 *
 * The depth member is set when the frame has a depth texture: one of a borrowed
 * ring's {@link WebGlBorrowedTexturesTarget.depthTextures}.
 */
export interface WebGlTextureFrame {
  /** The `WebGLTexture`. */
  readonly texture: object;
  /** The texture's target (`GL_TEXTURE_2D`). */
  readonly target: number;
  /** The `WebGLTexture` that holds the frame's depth and stencil. */
  readonly depthTexture?: object;
}

/** The IOSurface of an exported ring's acquired frame. */
export interface IoSurfaceFrame {
  /** The `IOSurfaceRef`. */
  readonly surface: bigint;
}

/** Where one plane of a dmabuf keeps its data. */
export interface DmaBufPlane {
  /**
   * The file descriptor of the dmabuf that holds the plane. The planes of a
   * buffer often share one.
   */
  readonly fd: number;
  /** The bytes from the start of the dmabuf to the plane's first byte. */
  readonly offset: number;
  /** The bytes from the start of one row to the start of the next. */
  readonly stride: number;
}

/** The dmabuf of an exported ring's acquired frame. */
export interface DmaBufFrame {
  readonly fourcc: number;
  readonly modifier: bigint;
  /**
   * The buffer's planes, in the order that its fourcc and modifier define.
   * Import all of them, as `EGL_EXT_image_dma_buf_import_modifiers` planes 0
   * and up, or with one `zwp_linux_buffer_params_v1.add` call each.
   */
  readonly planes: readonly DmaBufPlane[];
}

/** The Android hardware buffer of an exported ring's acquired frame. */
export interface AndroidHardwareBufferFrame {
  /** The `AHardwareBuffer*`. */
  readonly buffer: bigint;
}

/**
 * The D3D12 texture of an acquired frame.
 *
 * The depth members are set when the frame has a depth texture, as for {@link
 * MetalTextureFrame}. Otherwise they are zero.
 */
export interface D3d12TextureFrame {
  /** The `ID3D12Resource`. */
  readonly resource: bigint;
  /** The resource's `ID3D12Device`. */
  readonly device: bigint;
  /** The resource's `DXGI_FORMAT`. */
  readonly format: number;
  /** The `D3D12_RESOURCE_STATES` that the frame left the resource in. */
  readonly state: number;
  /** The `ID3D12Resource` that holds the frame's depth and stencil. */
  readonly depthResource?: bigint;
  /** The depth resource's `DXGI_FORMAT`. */
  readonly depthFormat: number;
  /** The `D3D12_RESOURCE_STATES` that the frame left the depth resource in. */
  readonly depthState: number;
}

/** The DXGI shared texture of an exported ring's acquired frame. */
export interface DxgiSharedTextureFrame {
  /** The texture's `DXGI_FORMAT`. */
  readonly format: number;
  /** The texture's shared NT `HANDLE`. */
  readonly handle: bigint;
}

/**
 * The memory of an exported ring's acquired frame, as an opaque file
 * descriptor.
 *
 * The memory holds a 2D Vulkan image of `format`, with one mip level, one
 * layer, optimal tiling, and the usage `VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT`,
 * `VK_IMAGE_USAGE_SAMPLED_BIT`, and `VK_IMAGE_USAGE_TRANSFER_SRC_BIT`, which a
 * Vulkan image that imports it has too. In OpenGL, import it with
 * `glImportMemoryFdEXT()` and `GL_HANDLE_TYPE_OPAQUE_FD_EXT`, and make the
 * texture with `GL_TEXTURE_TILING_EXT` set to `GL_OPTIMAL_TILING_EXT` and
 * `glTexStorageMem2DEXT()` at offset 0. Each frame leaves the image in
 * `VK_IMAGE_LAYOUT_GENERAL`, released to `VK_QUEUE_FAMILY_EXTERNAL`.
 */
export interface OpaqueFdFrame {
  /** The file descriptor of the image's memory. */
  readonly fd: number;
  /** The size of the memory in bytes. */
  readonly allocationSize: bigint;
  /**
   * Whether the memory is the image's own, which an import says, such as with
   * `GL_DEDICATED_MEMORY_OBJECT_EXT`.
   */
  readonly dedicated: boolean;
  /**
   * The image's `VkFormat`: `VK_FORMAT_R8G8B8A8_UNORM`, OpenGL's `GL_RGBA8`.
   */
  readonly format: number;
  /**
   * The memory of the frame's depth image, with {@link
   * RenderSessionAttachOptions.keepDepth} on a device whose {@link
   * GpuDeviceCapabilities.depthExportKinds} has `"opaque-fd"`. None otherwise.
   */
  readonly depth?: OpaqueFdDepth;
}

/**
 * The memory of an exported ring's depth image, as an opaque file descriptor.
 *
 * The memory holds a 2D Vulkan image of `format`, with one mip level, one
 * layer, optimal tiling, and the usage
 * `VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT`, `VK_IMAGE_USAGE_SAMPLED_BIT`,
 * and `VK_IMAGE_USAGE_TRANSFER_SRC_BIT`. Each frame leaves it in
 * `VK_IMAGE_LAYOUT_GENERAL`, released to `VK_QUEUE_FAMILY_EXTERNAL`. In OpenGL,
 * import it as the frame's image, and make its texture with the internal format
 * that {@link DepthStencilFormats} names for `format`.
 */
export interface OpaqueFdDepth {
  /** The file descriptor of the depth image's memory. */
  readonly fd: number;
  /** The size of the memory in bytes. */
  readonly allocationSize: bigint;
  /** Whether the memory is the depth image's own. */
  readonly dedicated: boolean;
  /** The depth image's `VkFormat`. */
  readonly format: number;
}

// ---- runtime ----

/** What a query or operation takes last, to stop waiting for it. */
export interface Abortable {
  /**
   * Rejects the promise with the signal's reason once it aborts, and drops
   * the value; the library's work goes on.
   */
  readonly signal?: AbortSignal | undefined;
}

/**
 * The wakes that the library sends you, as an async iterator: its one
 * item stands for every wake that came since you took the last. Give it
 * where an options field takes a wake.
 */
export declare class Wake
  implements AsyncIterableIterator<void, undefined>, AsyncDisposable
{
  constructor();
  next(): Promise<IteratorResult<void, undefined>>;
  /** Ends it: later wakes are dropped. */
  return(): Promise<IteratorResult<void, undefined>>;
  [Symbol.asyncIterator](): this;
  /** Ends the wake, as {@link Wake.return} does. */
  [Symbol.asyncDispose](): Promise<void>;
}

/**
 * The items that the library sends, in order, as an async iterator. A
 * stream ends when the library stops sending, or once you end it, as a
 * `break` out of a `for await` loop or its disposal does, which revokes
 * what sends them. At most as many items wait as its function says, and a
 * full stream drops items, which {@link Stream.dropped} counts, or ends
 * with a {@link MapLibreError} with kind "stream-overflow".
 */
export declare class Stream<T>
  implements AsyncIterableIterator<T, undefined>, AsyncDisposable
{
  /** A stream comes only from the library. */
  private constructor();
  /** How many items the stream dropped because it was full. */
  get dropped(): number;
  next(): Promise<IteratorResult<T, undefined>>;
  /** Ends the stream, and revokes what sends its items. */
  return(): Promise<IteratorResult<T, undefined>>;
  [Symbol.asyncIterator](): this;
  /** Ends the stream, as {@link Stream.return} does. */
  [Symbol.asyncDispose](): Promise<void>;
}

// ---- browser ----

/** The backend that the browser build draws with: WebGPU, or WebGL2. */
export type Backend = "webgpu" | "webgl2";

/** How {@link init} loads the library. */
export interface InitOptions {
  /**
   * The backend that the library draws with. By default WebGPU where the
   * browser has it, and WebGL2 elsewhere.
   */
  readonly backend?: Backend | undefined;
  /**
   * The backend's WebAssembly module, or where to fetch it from, when it
   * isn't beside the package's scripts, as a bundler may move it.
   */
  readonly module?: WebAssembly.Module | URL | string | undefined;
  /**
   * How many Web Workers lay out the maps' tiles: by default one fewer than
   * the browser's logical processors, from one to four. With 0, the tiles
   * load on the library's own thread.
   */
  readonly tileWorkers?: number | undefined;
}

/**
 * Loads the library, which the package's other calls need, once. A later
 * call resolves once the first's load does, and rejects for another
 * backend.
 */
export declare function init(options?: InitOptions): Promise<void>;

/**
 * The native module's functions, once {@link init} has loaded them: the table
 * that the package's classes call, which a binding of another language over
 * the package calls in their place, as Kotlin's does in a browser.
 * tools/binding-gen generates the table and its callers from one model, so
 * such a binding comes from the same checkout as the package.
 */
export declare function nativeModule(): object;

/**
 * Serves the tile workers of the map at the other end of `port`, in a Web
 * Worker of your own that lays out the map's tiles with `registry`, which
 * the same calls as the map's registry built. Without one, the tiles lay out
 * with the default registry, as the package's own tile workers do.
 */
export declare function serveTileWorker(
  port: MessagePort,
  registry?: Registry,
): void;
