// The styles that the page offers, from examples/styles.json, which the
// examples share.

import catalog from "../../styles.json";

/**
 * 3D terrain that the map adds to a style that has none once the style
 * loads: a `raster-dem` source, the style's `terrain` on it, and, if set, a
 * hillshade layer of it under the layer `before`, and a sky.
 */
export interface Terrain {
  readonly source: object;
  readonly exaggeration: number;
  readonly hillshade?: { readonly paint?: object; readonly before?: string };
  readonly sky?: object;
}

export interface Style {
  /** Names the style in the page's URL, as `?style=`. */
  readonly key: string;
  readonly name: string;
  readonly provider: string;
  /** Where the style loads from, unless the catalog holds the style itself. */
  readonly url?: string;
  readonly json?: object;
  /** Whether the style draws a dark map, which the page's controls follow. */
  readonly dark: boolean;
  readonly terrain?: Terrain;
  /** Where the camera goes for the style: a `[longitude, latitude]` center. */
  readonly camera?: {
    readonly center: [number, number];
    readonly zoom: number;
  };
}

export const styles: readonly Style[] = catalog.styles as readonly Style[];

export const defaultStyle: Style =
  styles.find((style) => style.key === catalog.default) ?? styles[0]!;

/** The style of `key`, or the default one for an unknown key. */
export function styleFor(key: string | null): Style {
  return styles.find((style) => style.key === key) ?? defaultStyle;
}
