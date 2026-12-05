// The native view that lends its surface to JavaScript: a `CAMetalLayer` on
// iOS, and a `SurfaceView`'s window on Android (index.ts).

import {
  type CodegenTypes,
  codegenNativeComponent,
  type HostComponent,
  type ViewProps,
} from "react-native";

/** A surface's ID, which `surfaces.acquire()` takes. */
export type SurfaceEvent = Readonly<{ surface: CodegenTypes.Int32 }>;

export interface NativeProps extends ViewProps {
  /** The platform gave the view a surface. */
  onSurfaceAvailable?: CodegenTypes.DirectEventHandler<SurfaceEvent>;
  /**
   * The platform took the view's surface away, as when the app goes to the
   * background.
   */
  onSurfaceLost?: CodegenTypes.DirectEventHandler<SurfaceEvent>;
}

export default codegenNativeComponent<NativeProps>(
  "MapLibreSurfaceView",
) as HostComponent<NativeProps>;
