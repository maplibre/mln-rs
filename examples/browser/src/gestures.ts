// The canvas's input, as the map's gesture recognizer takes it: a drag pans,
// a right or Ctrl drag turns and tilts, two fingers pinch, turn and tilt, the
// wheel and the keys zoom and pan, and a double click zooms in, or out with
// Shift. A flick keeps the map gliding. The recognizer runs in the map's
// worker; this sends it each event's inputs.

import type {
  GestureInput,
  GestureModes,
  PointerKind,
  ScreenPoint,
} from "@maplibre/native";

/** Sends the inputs of `event` to the recognizer. */
export type SendInputs = (
  event: Event,
  inputs: readonly GestureInput[],
) => void;

// The bits of GestureModes. The page imports only the package's types, so
// that the library loads in the worker alone.
const ROTATE: GestureModes = 0x1;
const ZOOM_OUT: GestureModes = 0x4;
// The bits of GesturePointerFlags.
const ALLOW_PINCH = 0x1;
const ALLOW_TAP_DRAG = 0x2;

const NO_PAN: ScreenPoint = { x: 0, y: 0 };

/** What the held keys do: Ctrl turns and tilts, and Shift zooms out. */
function modes(event: MouseEvent | KeyboardEvent): GestureInput {
  return {
    kind: "modes",
    value: (event.ctrlKey ? ROTATE : 0) | (event.shiftKey ? ZOOM_OUT : 0),
  };
}

/** A key's move: 100 logical pixels of pan, or a level of zoom. */
const KEYS: Readonly<Record<string, { pan?: ScreenPoint; zoom?: number }>> = {
  ArrowLeft: { pan: { x: 100, y: 0 } },
  ArrowRight: { pan: { x: -100, y: 0 } },
  ArrowUp: { pan: { x: 0, y: 100 } },
  ArrowDown: { pan: { x: 0, y: -100 } },
  "+": { zoom: 1 },
  "=": { zoom: 1 },
  "-": { zoom: -1 },
};

export function addGestures(canvas: HTMLCanvasElement, send: SendInputs): void {
  // The pointers that the recognizer tracks.
  const pointers = new Set<number>();

  const point = (event: MouseEvent): ScreenPoint => {
    const bounds = canvas.getBoundingClientRect();
    return { x: event.clientX - bounds.left, y: event.clientY - bounds.top };
  };

  canvas.addEventListener("pointerdown", (event) => {
    // The middle button does nothing, and the right one turns the map.
    if (event.button !== 0 && event.button !== 2) return;
    canvas.focus();
    canvas.setPointerCapture(event.pointerId);
    pointers.add(event.pointerId);
    const touch = event.pointerType === "touch";
    const kind: PointerKind = touch
      ? "touch"
      : event.pointerType === "pen"
        ? "pen"
        : "mouse";
    send(event, [
      modes(event),
      {
        kind: "pointer-down",
        value: {
          id: event.pointerId,
          kind,
          position: point(event),
          dragAction: event.button === 2 ? "rotate" : "pan",
          // Touches pinch, and a held second tap zooms.
          flags: touch ? ALLOW_PINCH | ALLOW_TAP_DRAG : 0,
        },
      },
    ]);
  });

  canvas.addEventListener("pointermove", (event) => {
    if (!pointers.has(event.pointerId)) return;
    send(event, [
      { kind: "pointer-move", id: event.pointerId, position: point(event) },
    ]);
  });

  canvas.addEventListener("pointerup", (event) => {
    if (!pointers.delete(event.pointerId)) return;
    send(event, [
      { kind: "pointer-up", id: event.pointerId, position: point(event) },
    ]);
  });

  // A pointer that the canvas loses without a release ends with no tap or
  // glide. One that it released is gone from `pointers` already.
  const cancel = (event: PointerEvent) => {
    if (!pointers.delete(event.pointerId)) return;
    send(event, [
      { kind: "pointer-cancel", id: event.pointerId, position: NO_PAN },
    ]);
  };
  canvas.addEventListener("pointercancel", cancel);
  canvas.addEventListener("lostpointercapture", cancel);

  canvas.addEventListener("blur", (event) => {
    const ids = [...pointers];
    pointers.clear();
    send(event, [
      { kind: "modes", value: 0 },
      ...ids.map((id): GestureInput => ({
        kind: "pointer-cancel",
        id,
        position: NO_PAN,
      })),
    ]);
  });
  canvas.addEventListener("contextmenu", (event) => event.preventDefault());

  canvas.addEventListener(
    "wheel",
    (event) => {
      event.preventDefault();
      // A mouse wheel's notches scroll by lines in some browsers, which ease
      // as discrete steps; pixels, from a trackpad or a wheel, apply at once.
      // A trackpad's pinch arrives as a wheel event with Ctrl held, in smaller
      // steps than a scroll's.
      const pixels =
        event.deltaMode === WheelEvent.DOM_DELTA_LINE
          ? (event.deltaY * 100) / 3
          : event.deltaMode === WheelEvent.DOM_DELTA_PAGE
            ? event.deltaY * canvas.clientHeight
            : event.deltaY;
      send(event, [
        {
          kind: "delta",
          anchor: point(event),
          discrete: event.deltaMode !== WheelEvent.DOM_DELTA_PIXEL,
          pan: NO_PAN,
          zoom: -pixels / (event.ctrlKey ? 100 : 300),
          bearing: 0,
          pitch: 0,
        },
      ]);
    },
    { passive: false },
  );

  const keyChanged = (event: KeyboardEvent) => {
    if (event.key === "Control" || event.key === "Shift") {
      send(event, [modes(event)]);
    }
  };
  canvas.addEventListener("keyup", keyChanged);
  canvas.addEventListener("keydown", (event) => {
    keyChanged(event);
    const key = KEYS[event.key];
    if (key === undefined) return;
    event.preventDefault();
    send(event, [
      {
        kind: "delta",
        discrete: true,
        pan: key.pan ?? NO_PAN,
        zoom: key.zoom ?? 0,
        bearing: 0,
        pitch: 0,
      },
    ]);
  });
}
