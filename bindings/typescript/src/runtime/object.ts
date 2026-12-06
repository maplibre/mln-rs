// The classes of the package's objects, by their ids, so that the native
// module makes the one JavaScript object of each object the library returns
// as an instance of its class; and the teardown of two-phase objects.

import { native } from "./native.ts";

const classes = new Map<string, { readonly prototype: object }>();

/** Registers `type` as the class of the object type, or stream, `id`. */
export function register(
  id: string,
  type: { readonly prototype: object },
): void {
  classes.set(id, type);
}

/** A new instance of the class of `id`, whose constructor doesn't run. */
export function create(id: string): object {
  const type = classes.get(id);
  if (type === undefined) {
    throw new Error(`no class is registered for ${id}`);
  }
  return Object.create(type.prototype) as object;
}

/**
 * Releases `object` unless it was released or disposed already; when the
 * release fails, disposes of it and throws the release's error.
 */
export async function teardown(
  object: object,
  release: () => Promise<void>,
  dispose: () => void,
): Promise<void> {
  if (!native.objectIsLive(object)) {
    return;
  }
  try {
    await release();
  } catch (error) {
    dispose();
    throw error;
  }
}
