package org.maplibre.mln

import kotlinx.cinterop.staticCFunction
import platform.posix.atexit
import kotlin.concurrent.Volatile

/** Whether the process has begun to exit, which an exit handler notes. */
@Volatile
private var exitStarted = false

/** The C library, which the program links, and whether the process is exiting. */
internal object Library {
    init {
        atexit(staticCFunction<Unit> { exitStarted = true })
    }

    /**
     * Whether the process is exiting, after which the library's calls into the binding return at
     * once: its threads may still run while the process tears down what they would call.
     */
    val exiting: Boolean get() = exitStarted

    /** Watches for the process's exit, if no call has yet. */
    fun load() {}
}
