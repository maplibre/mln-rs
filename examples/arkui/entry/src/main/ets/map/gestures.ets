// The component's touches, which go to the map's gesture recognizer, which
// moves the camera: a drag pans, two fingers pinch, turn and tilt, and a
// double tap zooms in. A flick keeps the map gliding. Touch events are in the
// component's virtual pixels, the map's logical pixels.

import {
  GestureInput,
  GesturePointerFlags,
  GestureRecognizer,
  GestureResult,
  PointerKind,
  ScreenPoint,
} from '@maplibre/native';
import { FrameCallback, UIContext } from '@ohos.arkui.UIContext';
import systemDateTime from '@ohos.systemDateTime';

/** Milliseconds since the system started, the clock of every input and tick. */
function now(): number {
  return systemDateTime.getUptime(systemDateTime.TimeType.ACTIVE, true) / 1e6;
}

/** Ticks the recognizer at the display's next frame. */
class FrameTick extends FrameCallback {
  private readonly gestures: MapGestures;

  constructor(gestures: MapGestures) {
    super();
    this.gestures = gestures;
  }

  onFrame(frameTimeInNano: number): void {
    this.gestures.onFrame();
  }
}

export class MapGestures {
  private readonly recognizer: () => GestureRecognizer | undefined;
  private readonly context: UIContext;
  // The recognizer's next tick: each frame while the camera glides or eases,
  // or at a time, as when a press becomes a long press.
  private tickTimer: number | undefined = undefined;
  private tickOnFrame = false;

  constructor(recognizer: () => GestureRecognizer | undefined, context: UIContext) {
    this.recognizer = recognizer;
    this.context = context;
  }

  /** Each input takes the time that it arrives, on the ticks' clock. */
  onTouch(event: TouchEvent): void {
    const recognizer = this.recognizer();
    if (recognizer === undefined) {
      return;
    }
    const time = now();
    const kind: PointerKind = event.source === SourceType.Mouse ? 'mouse' : 'touch';
    // Touches pinch, and a held second tap zooms.
    const flags = kind === 'touch' ? GesturePointerFlags.ALLOW_PINCH | GesturePointerFlags.ALLOW_TAP_DRAG : 0;
    for (const touch of event.changedTouches) {
      const position: ScreenPoint = { x: touch.x, y: touch.y };
      let input: GestureInput;
      if (touch.type === TouchType.Down) {
        input = {
          kind: 'pointer-down',
          value: { id: touch.id, kind: kind, position: position, dragAction: 'pan', flags: flags },
        };
      } else if (touch.type === TouchType.Move) {
        input = { kind: 'pointer-move', id: touch.id, position: position };
      } else if (touch.type === TouchType.Up) {
        input = { kind: 'pointer-up', id: touch.id, position: position };
      } else if (touch.type === TouchType.Cancel) {
        input = { kind: 'pointer-cancel', id: touch.id, position: position };
      } else {
        continue;
      }
      this.scheduleTick(recognizer.handleInput(input, time));
    }
  }

  onFrame(): void {
    this.tickOnFrame = false;
    const recognizer = this.recognizer();
    if (recognizer !== undefined) {
      this.scheduleTick(recognizer.tick(now()));
    }
  }

  private scheduleTick(result: GestureResult): void {
    clearTimeout(this.tickTimer);
    if (result.nextTick === 'frame' && !this.tickOnFrame) {
      this.tickOnFrame = true;
      this.context.postFrameCallback(new FrameTick(this));
    } else if (result.nextTick === 'at') {
      this.tickTimer = setTimeout(() => this.onFrame(), result.nextTickMs - now());
    }
  }
}
