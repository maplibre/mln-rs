// The view's touches, which go to the map's gesture recognizer, which moves
// the camera: a drag pans, two fingers pinch, turn and tilt, and a double tap
// zooms in. A flick keeps the map gliding.

import {
  type GestureInput,
  GesturePointerFlags,
  type GestureRecognizer,
  type GestureResult,
} from "@maplibre/native-react-native";
import type { GestureResponderEvent, ViewProps } from "react-native";

// React Native has the monotonic performance.now(), which its types leave
// out.
declare const performance: { now(): number };

type TouchKind =
  | "pointer-down"
  | "pointer-move"
  | "pointer-up"
  | "pointer-cancel";

/** The view's touch handlers, which pass its touches to `recognizer`. */
export function mapGestures(
  recognizer: () => GestureRecognizer | undefined,
): ViewProps {
  // The recognizer's next tick: each frame while the camera glides or eases,
  // or at a time, as when a press becomes a long press.
  let tickTimer: ReturnType<typeof setTimeout> | undefined;
  let tickOnFrame = false;

  const scheduleTick = ({ nextTick, nextTickMs }: GestureResult) => {
    clearTimeout(tickTimer);
    if (nextTick === "frame" && !tickOnFrame) {
      tickOnFrame = true;
      requestAnimationFrame(() => {
        tickOnFrame = false;
        tick();
      });
    } else if (nextTick === "at") {
      tickTimer = setTimeout(tick, nextTickMs - performance.now());
    }
  };

  const tick = () => {
    const result = recognizer()?.tick(performance.now());
    if (result !== undefined) scheduleTick(result);
  };

  // Each input takes the time that it arrives, on the ticks' clock.
  const handle = (kind: TouchKind) => (event: GestureResponderEvent) => {
    const current = recognizer();
    if (current === undefined) return;
    const time = performance.now();
    for (const touch of event.nativeEvent.changedTouches) {
      const id = Number(touch.identifier);
      const position = { x: touch.locationX, y: touch.locationY };
      const input: GestureInput =
        kind === "pointer-down"
          ? {
              kind,
              value: {
                id,
                kind: "touch",
                position,
                dragAction: "pan",
                // Touches pinch, and a held second tap zooms.
                flags:
                  GesturePointerFlags.ALLOW_PINCH |
                  GesturePointerFlags.ALLOW_TAP_DRAG,
              },
            }
          : { kind, id, position };
      scheduleTick(current.handleInput(input, time));
    }
  };

  return {
    onTouchStart: handle("pointer-down"),
    onTouchMove: handle("pointer-move"),
    onTouchEnd: handle("pointer-up"),
    onTouchCancel: handle("pointer-cancel"),
  };
}
