package org.maplibre.mln

/**
 * The binding's JNI library, `mln_kotlin`: loaded once from the path that the
 * `maplibre.mln.library` system property names, or else from the library path, before the first
 * call.
 */
internal object JniRuntime {
    @Volatile
    private var exitStarted = false

    init {
        val path = System.getProperty("maplibre.mln.library")
        if (path.isNullOrEmpty()) {
            System.loadLibrary("mln_kotlin")
        } else {
            System.load(path)
        }
        java.lang.Runtime.getRuntime().addShutdownHook(
            Thread {
                exitStarted = true
                exiting()
            },
        )
    }

    /**
     * Whether the VM is exiting, after which the library's calls into the binding return at once:
     * its threads may still run while the VM tears down what they would call.
     */
    val isExiting: Boolean get() = exitStarted

    /** Loads the library, if no call has yet. */
    fun load() {}

    /** The exception of a failure of [status], which the library throws from a call. */
    @JvmStatic
    fun error(
        status: Int,
        message: String,
    ): Throwable = errorOf(status, message)

    /** Tells the library that the VM is exiting. */
    @JvmStatic
    external fun exiting()

    /** Drops the library's entry of a handle whose Kotlin object is gone. */
    @JvmStatic
    external fun dropHandle(handle: Long)

    /** Releases the single-phase object of [handle] at once, as its `close` does. */
    @JvmStatic
    external fun closeHandle(handle: Long)

    /** Gives the library the application's [context], an Android `Context`. */
    @JvmStatic
    external fun androidInit(context: Any)

    /** The `ANativeWindow*` of [surface], an Android `Surface`, with a reference of its own. */
    @JvmStatic
    external fun nativeWindowFromSurface(surface: Any): Long

    /** Gives back the reference to [window] that [nativeWindowFromSurface] took. */
    @JvmStatic
    external fun releaseNativeWindow(window: Long)
}
