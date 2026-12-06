// The app's native module (cpp/ohos_window.c).

/** A new reference to the window of an XComponent's surface. */
export const windowFromSurfaceId: (surfaceId: bigint) => bigint;

/** Releases a reference that `windowFromSurfaceId()` gave. */
export const releaseWindow: (window: bigint) => void;
