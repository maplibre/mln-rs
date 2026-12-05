package org.maplibre.mln

/** An app on an iPhone starts no process of its own. */
actual fun runExitProbe(
    name: String,
    cache: String,
): Pair<Int, String>? = null
