// The web globals that the suite uses and that Hermes and ArkTS lack, which
// React Native adds to Hermes: AbortController and AbortSignal, and
// TextEncoder where the engine has none. Minimal, as far as the suite uses
// them; a runner of those engines imports it first.

interface Listener {
  readonly callback: () => void;
  readonly once: boolean;
}

class HostAbortSignal {
  aborted = false;
  reason: unknown = undefined;
  #listeners: Listener[] = [];

  static abort(reason?: unknown): HostAbortSignal {
    const signal = new HostAbortSignal();
    signal.abortWith(reason);
    return signal;
  }

  addEventListener(
    _type: "abort",
    callback: () => void,
    options?: { readonly once?: boolean },
  ): void {
    this.#listeners.push({ callback, once: options?.once === true });
  }

  removeEventListener(_type: "abort", callback: () => void): void {
    this.#listeners = this.#listeners.filter(
      (listener) => listener.callback !== callback,
    );
  }

  throwIfAborted(): void {
    if (this.aborted) {
      throw this.reason;
    }
  }

  abortWith(reason: unknown): void {
    if (this.aborted) {
      return;
    }
    this.aborted = true;
    this.reason =
      reason === undefined ? new Error("This operation was aborted") : reason;
    const listeners = this.#listeners;
    this.#listeners = listeners.filter((listener) => !listener.once);
    for (const { callback } of listeners) {
      callback();
    }
  }
}

class HostAbortController {
  readonly signal: HostAbortSignal = new HostAbortSignal();

  abort(reason?: unknown): void {
    this.signal.abortWith(reason);
  }
}

/** UTF-8's encoding of `text`. */
function encode(text: string): Uint8Array {
  const bytes: number[] = [];
  for (const character of text) {
    let point = character.codePointAt(0) ?? 0;
    if (point < 0x80) {
      bytes.push(point);
      continue;
    }
    const tail: number[] = [];
    let lead = 0xc0;
    let room = 0x1f;
    while (point > room) {
      tail.unshift(0x80 | (point & 0x3f));
      point >>= 6;
      lead = 0x80 | (lead >> 1);
      room >>= 1;
    }
    bytes.push(lead | point, ...tail);
  }
  return Uint8Array.from(bytes);
}

const globals = globalThis as Record<string, unknown>;
globals["AbortController"] ??= HostAbortController;
globals["AbortSignal"] ??= HostAbortSignal;
globals["TextEncoder"] ??= class {
  encode(text: string): Uint8Array {
    return encode(text);
  }
};
