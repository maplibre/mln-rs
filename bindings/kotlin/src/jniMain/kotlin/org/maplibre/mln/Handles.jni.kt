package org.maplibre.mln

import java.lang.ref.PhantomReference
import java.lang.ref.ReferenceQueue
import java.lang.ref.WeakReference
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean
import java.util.logging.Level
import java.util.logging.Logger

/**
 * An object's handle in the JNI library's table, whose entry holds the object until the garbage
 * collector finds the handle. A handle that the binding owns can dispose of its object, and
 * releases a single-phase one on `close`; a lent one, which the library or another object owns,
 * can't.
 */
internal actual class ObjectHandle private constructor(
    actual val raw: Long,
    private val owning: Boolean,
) {
    private val retired = AtomicBoolean(false)

    init {
        Handles.track(this, raw)
    }

    /** Whether the binding owns the handle, until a release or a retire. */
    val owned: Boolean get() = owning && !retired.get()

    actual fun bind(target: Any) {
        if (owned) Objects.register(raw, target)
    }

    actual fun retire(): Boolean {
        if (!owning || !retired.compareAndSet(false, true)) return false
        Objects.forget(raw)
        return true
    }

    /** Releases a single-phase object, once. */
    fun close() {
        if (retire()) JniRuntime.closeHandle(raw)
    }

    companion object {
        /** A handle that the binding owns, from a call that gave it. */
        fun own(raw: Long): ObjectHandle = ObjectHandle(raw, true)

        /** A handle that something else owns. */
        fun lend(raw: Long): ObjectHandle = ObjectHandle(raw, false)
    }
}

/**
 * The handles that the garbage collector hasn't found yet. A daemon thread drops the library's
 * entry of each one that it finds: a `java.lang.ref.Cleaner` does the same, but Android has one
 * only from API 33.
 */
private object Handles {
    private val queue = ReferenceQueue<ObjectHandle>()
    private val live: MutableSet<Tracked> = ConcurrentHashMap.newKeySet()

    private class Tracked(
        handle: ObjectHandle,
        val raw: Long,
    ) : PhantomReference<ObjectHandle>(handle, queue)

    init {
        val thread = Thread(::drop, "mln-kotlin-handles")
        thread.isDaemon = true
        thread.start()
    }

    fun track(
        handle: ObjectHandle,
        raw: Long,
    ) {
        live += Tracked(handle, raw)
    }

    private fun drop() {
        while (true) {
            val tracked =
                try {
                    queue.remove() as Tracked
                } catch (_: InterruptedException) {
                    continue
                }
            live -= tracked
            Objects.forget(tracked.raw)
            if (JniRuntime.isExiting) continue
            JniRuntime.dropHandle(tracked.raw)
        }
    }
}

/**
 * The objects that the binding owns, by their handles, so that an object that the library gives
 * back, in a callback or a record, is the one that its owner holds.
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

    fun find(raw: Long): Any? = owned[raw]?.get()
}

internal actual fun reportCallbackFailure(error: Throwable) {
    Logger.getLogger("org.maplibre.mln").log(Level.SEVERE, "A callback threw on a library thread.", error)
}
