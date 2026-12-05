@file:OptIn(ExperimentalJsNoRuntime::class)

package org.maplibre.mln

import kotlin.js.ExperimentalJsNoRuntime
import kotlin.js.JsNoRuntime

/**
 * A browser's object that a call lends the library, or that the library gives back, such as an
 * `OffscreenCanvas`, a `WebGL2RenderingContext` or a `GPUDevice`: in a browser, the JavaScript
 * object itself. Off the web nothing is one, and a call that takes or gives one throws
 * [UnsupportedException].
 */
@JsNoRuntime
public expect interface WebObject
