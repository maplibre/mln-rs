// @maplibre/native in a React Native app: loading the TurboModule installs
// the binding's native module as `globalThis.__mlnNative`, which the
// package's React Native entry (its `react-native` condition) binds, before
// that entry loads, and the surface registry as `globalThis.__mlnSurfaces`.
// Import the binding from here.

import "./NativeMapLibreNative";
import type { LogicalSize, RenderTarget } from "@maplibre/native";

export * from "@maplibre/native";

export {
  default as MapLibreSurfaceView,
  type NativeProps as MapLibreSurfaceViewProps,
  type SurfaceEvent,
} from "./MapLibreSurfaceViewNativeComponent";

/** What the registry gives for a surface: its target, without a size. */
type SurfaceHandle =
  | { readonly kind: "android-window"; readonly window: bigint }
  | { readonly kind: "metal-layer"; readonly layer: bigint };

interface Registry {
  acquire(surface: number): SurfaceHandle | undefined;
  release(surface: number): void;
}

const registry = (globalThis as { __mlnSurfaces?: Registry }).__mlnSurfaces;

/**
 * The surfaces that `MapLibreSurfaceView`s lend: the view reports a
 * surface's ID when the platform gives it one, and again when the platform
 * takes it away. The package keeps a surface that you acquired until you
 * release it, even after its view lets go of it, so release it once its
 * render session no longer draws on it: after the session's release, or
 * after it draws on another target.
 */
export const surfaces = {
  /**
   * The render target of `surface`, a `"metal-layer"` on iOS and an
   * `"android-window"` on Android, at `logicalSize`, or none once its view
   * has withdrawn it.
   */
  acquire(surface: number, logicalSize: LogicalSize): RenderTarget | undefined {
    const handle = registry?.acquire(surface);
    return handle === undefined ? undefined : { ...handle, logicalSize };
  },

  /** Releases a surface that you acquired. */
  release(surface: number): void {
    registry?.release(surface);
  },
};
