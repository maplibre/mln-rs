package org.maplibre.mln

/**
 * A server of [RED] at `/moved` on the loopback interface, which notes each request's path and its
 * `X-Test` header, and answers any other path with 404.
 */
expect class StyleServer() : AutoCloseable {
    /** The requests that the server has had, in order: each one's path and `X-Test` header. */
    val requests: List<Pair<String, String?>>

    /** The URL of [path] on the server. */
    fun url(path: String): String

    override fun close()
}

/** The calling thread, which equals itself and no other thread. */
expect fun currentThread(): Any?

/** Collects garbage, so that the objects that nothing holds are found. */
expect fun collectGarbage()

/** A new file of [text] in the temporary directory, which the caller deletes with [deleteFile]. */
expect fun temporaryFile(text: String): String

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
