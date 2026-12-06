package org.maplibre.mln

import kotlin.js.JsAny
import kotlin.js.JsException

// Kotlin/Wasm catches what JavaScript throws as a JsException, which holds the thrown value.
internal actual fun thrownValue(error: Throwable): JsAny? = (error as? JsException)?.thrownValue
