package org.maplibre.mln

/**
 * An object's handle: its C handle, or in a browser its JavaScript object. A handle that the
 * binding owns disposes of its object once the garbage collector finds it, if its owner never
 * closes it. A lent handle, which the library or another object owns, doesn't.
 *
 * The binding doesn't check a handle before a call: the library rejects one that it has released.
 */
internal expect class ObjectHandle {
    /** Remembers [target] as the object of an owned handle, which a lent handle finds again. */
    fun bind(target: Any)

    /**
     * Ends the binding's ownership without disposing the object, as a release, a call that
     * consumes it or a method that retires it took it: true the first time for an owned handle.
     */
    fun retire(): Boolean
}
