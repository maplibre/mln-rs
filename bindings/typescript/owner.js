// The host owns a handle independently of the promise that reports readiness.
// Only successful submission consumes a releasing receiver.
export const discard = Symbol("discard");

// The registry must not root the client or any callbacks that capture an owner.
const abandoned = new FinalizationRegistry(({ finalize, id, client }) => {
  client.deref()?.subscriptions.delete(id);
  finalize(id);
});

export class Owner {
  #id;
  #retiring;
  #transferred = false;
  constructor(rpc, id, ready, parent) {
    if (typeof id !== "bigint" || id <= 0n || id > 0xffffffffffffffffn)
      throw new RangeError("Expected a nonzero handle");
    this.rpc = rpc;
    this.parent = parent;
    this.#id = id;
    const client = (rpc.ref ??= new WeakRef(rpc));
    abandoned.register(
      this,
      { finalize: rpc.finalizeHandle, id, client },
      this,
    );
    if (ready) {
      // Explicit disposal does not require the caller to observe readiness.
      ready.catch(() => {});
      this.ready = ready;
    }
  }
  get id() {
    if (!this.#id) throw new Error("Handle already consumed");
    return this.#id;
  }
  get disposed() {
    return this.#id === 0n;
  }
  get teardownId() {
    return this.#retiring ?? this.id;
  }
  get transferred() {
    return this.#transferred;
  }
  subscribe(kind, handler) {
    const id = this.id;
    if (!this.handlers) {
      this.handlers = new Map();
      this.rpc.subscriptions.set(id, new WeakRef(this));
    }
    const handlers = this.handlers;
    handlers.set(kind, handler);
    return () => {
      if (handlers.get(kind) === handler) handlers.delete(kind);
    };
  }
  consumed(reason) {
    abandoned.unregister(this);
    this.#transferred = reason === "transfer";
    if (reason === "release") this.#retiring = this.#id;
    else this.retired();
    this.#id = 0n;
  }
  retired() {
    this.parent = undefined;
    this.wakes = undefined;
    if (this.handlers) {
      this.rpc.subscriptions.delete(this.#retiring ?? this.#id);
      this.handlers.clear();
    }
    this.#retiring = undefined;
  }
  dispose() {
    if (!this.disposed) {
      this.rpc.dispose(this.#id);
      this.consumed();
    }
  }
  [Symbol.dispose]() {
    this.dispose();
  }
  async [Symbol.asyncDispose]() {
    if (this.disposed) return;
    try {
      if (this.release) await this.release();
    } finally {
      // A rejected submission leaves the owner responsible for the handle.
      this.dispose();
    }
  }
}

export function lifetime(rpc) {
  return {
    close: rpc.close,
    on(kind, callback) {
      rpc.handlers.set(kind, callback);
      return () => {
        if (rpc.handlers.get(kind) === callback) rpc.handlers.delete(kind);
      };
    },
    [Symbol.dispose]: rpc.close,
    get onNotice() {
      return rpc.onNotice;
    },
    set onNotice(callback) {
      rpc.onNotice = callback;
    },
  };
}
