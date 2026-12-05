package org.maplibre.mln

import kotlinx.atomicfu.locks.SynchronizedObject
import kotlinx.atomicfu.locks.synchronized
import kotlinx.cinterop.COpaquePointer
import org.maplibre.mln.c.mln_binding_owner_finalize
import org.maplibre.mln.c.mln_binding_owner_token_create
import org.maplibre.mln.c.mln_binding_owner_token_destroy
import platform.posix.fputs
import platform.posix.stderr
import kotlin.native.ref.Cleaner
import kotlin.native.ref.WeakReference
import kotlin.native.ref.createCleaner

internal actual class ObjectHandle private constructor(
    actual val raw: Long,
    token: COpaquePointer?,
) : SynchronizedObject() {
    // The token's end: its destruction once the binding retires the handle, or else the
    // object's disposal, once the handle is unreachable.
    private val end: TokenEnd? = token?.let { TokenEnd(raw, it) }

    @Suppress("unused")
    private val cleaner: Cleaner? = end?.let { createCleaner(it) { end -> end.run() } }

    /** Whether the binding owns the handle, until a release or a retire. */
    val owned: Boolean get() = end != null && !end.retired

    actual fun bind(target: Any) {
        if (owned) Objects.register(raw, target)
    }

    actual fun retire(): Boolean {
        val end = end ?: return false
        if (!end.retire()) return false
        end.run()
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
            end?.run()
        }
    }

    /** The end of a handle's token, which runs once: on a retire, a failed dispose or the cleaner. */
    private class TokenEnd(
        private val raw: Long,
        private val token: COpaquePointer,
    ) : SynchronizedObject() {
        var retired = false
            private set
        private var ran = false

        /** Notes the binding's retire: true the first time. */
        fun retire(): Boolean =
            synchronized(this) {
                val first = !retired && !ran
                retired = true
                first
            }

        fun run() {
            val retire =
                synchronized(this) {
                    if (ran) return
                    ran = true
                    retired
                }
            Objects.forget(raw)
            if (Library.exiting) return
            if (retire) {
                mln_binding_owner_token_destroy(token)
            } else {
                mln_binding_owner_finalize(token)
            }
        }
    }

    companion object {
        /** A handle that the binding owns, from a call that gave it. */
        fun own(raw: Long): ObjectHandle {
            Library.load()
            val token =
                mln_binding_owner_token_create(raw.toULong())
                    ?: throw FailedException("The library couldn't track the object, and disposed of it.")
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
internal object Objects : SynchronizedObject() {
    private val owned = HashMap<Long, WeakReference<Any>>()

    fun register(
        raw: Long,
        target: Any,
    ) {
        synchronized(this) { owned[raw] = WeakReference(target) }
    }

    fun forget(raw: Long) {
        synchronized(this) { owned.remove(raw) }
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

    fun find(raw: Long): Any? = synchronized(this) { owned[raw]?.get() }
}

internal actual fun reportCallbackFailure(error: Throwable) {
    fputs("org.maplibre.mln: a callback threw on a library thread: ${error.stackTraceToString()}\n", stderr)
}
