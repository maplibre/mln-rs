package org.maplibre.mln

/**
 * A server of [RED] at `/moved` on the loopback interface, which notes each request's path and its
 * `X-Test` header, and answers any other path with 404. A browser starts no server.
 */
expect class StyleServer() : AutoCloseable {
    /** The requests that the server has had, in order: each one's path and `X-Test` header. */
    val requests: List<Pair<String, String?>>

    /** The URL of [path] on the server. */
    fun url(path: String): String

    override fun close()
}

/**
 * Whether the library's threads call the callbacks that it waits for, as a resource transform: a
 * browser's library has one thread, which can't run a callback while it waits.
 */
expect val callbacksRunOnLibraryThreads: Boolean

/** The calling thread, which equals itself and no other thread. */
expect fun currentThread(): Any?

/** Collects garbage, so that the objects that nothing holds are found. */
expect fun collectGarbage()

/**
 * A new file of [text] in the temporary directory, which the caller deletes with [deleteFile], or
 * null where the platform has no files, as a browser hasn't.
 */
expect fun temporaryFile(text: String): String?

/** Deletes the file at [path]. */
expect fun deleteFile(path: String)

/**
 * Runs the program of [exits] named [name] with cache [cache] in a process of its own, and
 * returns its exit status and what it wrote to standard error, or null where the platform starts
 * no process.
 */
expect fun runExitProbe(
    name: String,
    cache: String,
): Pair<Int, String>?

/**
 * The path of the plugin-c crate's test plugin, a shared library, which `mise run kotlin:test`
 * names in MLN_DYNAMIC_TEST_PLUGIN, or null where the platform loads none in the suite.
 */
expect fun dynamicTestPlugin(): String?

/** A canvas of [width] by [height] pixels that a session can draw into, or null where none is. */
expect fun canvas(
    width: UInt,
    height: UInt,
): WebObject?

/** The pixels of [canvas], of [width] by [height] pixels, once a session drew into it. */
expect fun readCanvas(
    canvas: WebObject,
    width: UInt,
    height: UInt,
): PremultipliedRgba8Image
