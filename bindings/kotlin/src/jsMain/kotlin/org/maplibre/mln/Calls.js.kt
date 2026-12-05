package org.maplibre.mln

import kotlin.js.JsAny

// Kotlin/JS catches what JavaScript throws as it is: a Kotlin exception is an instance of Kotlin's
// classes, and anything else JavaScript's own value.
internal actual fun thrownValue(error: Throwable): JsAny? = if (error is Exception || error is Error) null else error.unsafeCast<JsAny>()
