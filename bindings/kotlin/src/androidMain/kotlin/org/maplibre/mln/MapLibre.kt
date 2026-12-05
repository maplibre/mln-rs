package org.maplibre.mln

import android.content.Context

/** The library's setup in an Android app. */
public object MapLibre {
    /**
     * Sets the library up with the app of [context], before any other call: the library fetches
     * HTTP(S) with the app's Java VM, loads `asset://` URLs from its assets, and looks up the
     * system's fonts for its languages. A later call sets it up again.
     */
    public fun init(context: Context) {
        JniRuntime.androidInit(context.applicationContext)
    }
}
