// The styles that the app offers, from examples/styles.json, which the
// examples share and the app carries as its raw file styles.json.

import common from '@ohos.app.ability.common';
import util from '@ohos.util';

/**
 * 3D terrain that the map adds to a style that has none once the style
 * loads: a `raster-dem` source, the style's `terrain` on it, and, if set, a
 * hillshade layer of it under the layer `before`, and a sky.
 */
export interface Terrain {
  source: Object;
  exaggeration: number;
  hillshade?: Hillshade;
  sky?: Object;
}

export interface Hillshade {
  paint?: Object;
  before?: string;
}

/** Where the camera goes for a style: a `[longitude, latitude]` center. */
export interface StyleCamera {
  center: number[];
  zoom: number;
}

export interface Style {
  key: string;
  name: string;
  provider: string;
  /** Where the style loads from, unless the catalog holds the style itself. */
  url?: string;
  json?: Object;
  /** Whether the style draws a dark map, which the app's controls follow. */
  dark: boolean;
  terrain?: Terrain;
  camera?: StyleCamera;
  /** The plugins that draw the style, such as a projection's. */
  plugins?: string[];
}

interface Catalog {
  default: string;
  styles: Style[];
}

export class Styles {
  readonly all: Style[];
  readonly default: Style;

  constructor(context: common.Context) {
    const bytes = context.resourceManager.getRawFileContentSync('styles.json');
    const text = new util.TextDecoder().decodeToString(bytes);
    const catalog = JSON.parse(text) as Catalog;
    // The binding's default registry has no plugins, so the styles that need
    // one are left out.
    this.all = catalog.styles.filter((style: Style) => style.plugins === undefined);
    this.default = this.all.find((style: Style) => style.key === catalog.default) ?? this.all[0];
  }
}
