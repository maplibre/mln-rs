package org.maplibre.mln

/**
 * The C library: loaded once from the path that the `maplibre.mln.library` system property
 * names, or else from the library path as `maplibre_native_c`, before the first call.
 */
internal object Library {
    @Volatile
    private var exitStarted = false

    init {
        val path = System.getProperty("maplibre.mln.library")
        if (path.isNullOrEmpty()) {
            System.loadLibrary("maplibre_native_c")
        } else {
            System.load(path)
        }
        java.lang.Runtime
            .getRuntime()
            .addShutdownHook(Thread { exitStarted = true })
    }

    /**
     * Whether the JVM is exiting, after which the library's calls into the binding return at once:
     * its threads may still run while the JVM tears down what they would call.
     */
    val exiting: Boolean get() = exitStarted

    /** Loads the library, if no call has yet. */
    fun load() {}
}
