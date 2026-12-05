package org.maplibre.mln

/**
 * An object's C handle. A handle that the binding owns holds a finalizer token of the library's,
 * so that an object that its owner never closes is disposed once the garbage collector finds it.
 * A lent handle, which the library or another object owns, holds none.
 *
 * The binding doesn't check a handle before a call: the library rejects one that it has released.
 */
internal expect class ObjectHandle {
    /** The C handle, which outlives the binding's ownership of it. */
    val raw: Long

    /** Remembers [target] as the object of an owned handle, which a lent handle finds again. */
    fun bind(target: Any)

    /**
     * Ends the binding's ownership without disposing the object, as a release, a call that
     * consumes it or a method that retires it took it: true the first time for an owned handle.
     */
    fun retire(): Boolean
}

/** Runs [block] holding [lock]'s monitor, which no other thread holds meanwhile. */
internal expect inline fun <T> locked(
    lock: Any,
    block: () -> T,
): T

/**
 * Reports [error], which a callback of the caller's threw on a library thread, where nothing
 * else can catch it.
 */
internal expect fun reportCallbackFailure(error: Throwable)
