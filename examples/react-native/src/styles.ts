// The styles that the app offers, from examples/styles.json, which the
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
  readonly key: string;
  readonly name: string;
  readonly provider: string;
  /** Where the style loads from, unless the catalog holds the style itself. */
  readonly url?: string;
  readonly json?: object;
  /** Whether the style draws a dark map, which the app's controls follow. */
  readonly dark: boolean;
  readonly terrain?: Terrain;
  /** The plugins that draw the style, such as a projection's. */
  readonly plugins?: readonly string[];
  /** Where the camera goes for the style: a `[longitude, latitude]` center. */
  readonly camera?: {
    readonly center: [number, number];
    readonly zoom: number;
  };
}

/**
 * The catalog's styles, without those that need plugins: the binding's
 * default registry has none.
 */
export const styles: readonly Style[] = (
  catalog.styles as readonly Style[]
).filter((style) => style.plugins === undefined);

export const defaultStyle: Style =
  styles.find((style) => style.key === catalog.default) ?? styles[0]!;

export interface Provider {
  readonly title: string;
  readonly data: Style[];
}

/** The styles by provider, in the catalog's order. */
export const providers: readonly Provider[] = styles.reduce<Provider[]>(
  (groups, style) => {
    const group = groups.find(({ title }) => title === style.provider);
    if (group === undefined) {
      groups.push({ title: style.provider, data: [style] });
    } else {
      group.data.push(style);
    }
    return groups;
  },
  [],
);
