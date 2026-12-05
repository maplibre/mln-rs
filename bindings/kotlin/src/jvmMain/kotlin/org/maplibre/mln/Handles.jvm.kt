package org.maplibre.mln

import org.maplibre.mln.c.MapLibreC
import java.lang.foreign.MemorySegment
import java.lang.ref.Cleaner
import java.lang.ref.WeakReference
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean

internal actual class ObjectHandle private constructor(
    actual val raw: Long,
    token: MemorySegment?,
) {
    private val retired = AtomicBoolean(false)

    // The token's end: its destruction once the binding retires the handle, or else the
    // object's disposal, once the handle is unreachable.
    private val cleanable: Cleaner.Cleanable? =
        token?.let { cleaner.register(this, TokenEnd(raw, it, retired)) }

    /** Whether the binding owns the handle, until a release or a retire. */
    val owned: Boolean get() = cleanable != null && !retired.get()

    actual fun bind(target: Any) {
        if (owned) Objects.register(raw, target)
    }

    actual fun retire(): Boolean {
        val cleanable = cleanable ?: return false
        if (!retired.compareAndSet(false, true)) return false
        cleanable.clean()
        return true
    }

    /** Releases a single-phase object with its C release, once. */
    fun releaseWith(release: (Long) -> Unit) {
        if (retire()) release(raw)
    }

    /**
     * Disposes a two-phase object with its C dispose, or, where that fails, as the garbage
     * collector would, which any thread may.
     */
    fun disposeWith(dispose: (Long) -> Int) {
        if (!owned) return
        if (dispose(raw) == 0) {
            retire()
        } else {
            cleanable?.clean()
        }
    }

    private class TokenEnd(
        private val raw: Long,
        private val token: MemorySegment,
        private val retired: AtomicBoolean,
    ) : Runnable {
        override fun run() {
            Objects.forget(raw)
            if (Library.exiting) return
            if (retired.get()) {
                MapLibreC.mln_binding_owner_token_destroy(token)
            } else {
                MapLibreC.mln_binding_owner_finalize(token)
            }
        }
    }

    companion object {
        private val cleaner = Cleaner.create()

        /** A handle that the binding owns, from a call that gave it. */
        fun own(raw: Long): ObjectHandle {
            val token = MapLibreC.mln_binding_owner_token_create(raw)
            if (token.address() == 0L) {
                throw FailedException("The library couldn't track the object, and disposed of it.")
            }
            return ObjectHandle(raw, token)
        }

        /** A handle that something else owns. */
        fun lend(raw: Long): ObjectHandle = ObjectHandle(raw, null)
    }
}

/**
 * The objects that the binding owns, by their handles, so that a handle that the library lends
 * back, in a callback or a record, is the object that its owner holds.
 */
internal object Objects {
    private val owned = ConcurrentHashMap<Long, WeakReference<Any>>()

    fun register(
        raw: Long,
        target: Any,
    ) {
        owned[raw] = WeakReference(target)
    }

    fun forget(raw: Long) {
        owned.remove(raw)
    }

    /** The object that the binding owns for lent handle [raw], or else one that doesn't own it. */
    inline fun <reified T : Any> lent(
        raw: Long,
        wrap: (ObjectHandle) -> T,
    ): T = find(raw) as? T ?: wrap(ObjectHandle.lend(raw))

    /** An object of the caller's own, of handle [raw] that a call gave. */
    inline fun <T : Any> own(
        raw: Long,
        wrap: (ObjectHandle) -> T,
    ): T = wrap(ObjectHandle.own(raw))

    fun find(raw: Long): Any? = owned[raw]?.get()
}

internal actual inline fun <T> locked(
    lock: Any,
    block: () -> T,
): T = synchronized(lock, block)

internal actual fun reportCallbackFailure(error: Throwable) {
    System
        .getLogger("org.maplibre.mln")
        .log(System.Logger.Level.ERROR, "A callback threw on a library thread.", error)
}
