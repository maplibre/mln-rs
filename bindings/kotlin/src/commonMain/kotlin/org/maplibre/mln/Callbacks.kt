package org.maplibre.mln

/** A user data that learns of the library's release of it. */
internal interface Released {
    fun released()
}

/**
 * Reports [error], which a callback of the caller's threw on a library thread, where nothing
 * else can catch it.
 */
internal expect fun reportCallbackFailure(error: Throwable)

/** The status of a failure, which a callback that throws answers. */
internal val FAILED: Int = statusOf(ErrorKind.FAILED)

/** The error of a value that the library gave and the binding doesn't know. */
internal fun unknownValue(
    type: String,
    raw: Long,
): FailedException = FailedException("The library gave a $type of a value that the binding doesn't know, $raw.")
