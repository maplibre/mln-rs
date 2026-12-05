@file:JsModule("@maplibre/native")

package org.maplibre.mln

import kotlin.js.JsAny
import kotlin.js.Promise

// The TypeScript binding's browser package, `@maplibre/native` (bindings/typescript), which loads
// the library and holds its native module.

/** Loads the library, once, with `options`, a plain object of the package's `InitOptions`. */
@JsName("init")
internal external fun initPackage(options: JsAny): Promise<JsAny?>

/** The native module's functions, once the package has loaded them. */
internal external fun nativeModule(): JsAny
