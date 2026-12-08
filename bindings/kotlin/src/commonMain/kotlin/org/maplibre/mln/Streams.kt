package org.maplibre.mln

import kotlinx.atomicfu.locks.SynchronizedObject
import kotlinx.atomicfu.locks.synchronized
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow

/** What a stream does with an item that comes when it holds as many as it can. */
internal enum class StreamOverflow {
    /** Drops its oldest item for the new one. */
    DROP_OLDEST,

    /** Drops the new item. */
    DROP_NEWEST,

    /** Ends with a [StreamOverflowException] once its collector takes the items that it holds. */
    FAIL,
}

/**
 * Where the library's calls of a stream callback go: its registration's user data. The library
 * calls it on its own threads, which it never blocks.
 */
internal class StreamSink<in T>(
    private val channel: Channel<@UnsafeVariance T>,
    private val capacity: Int,
    private val overflow: StreamOverflow,
    private val discard: ((@UnsafeVariance T) -> Unit)?,
) {
    /** Adds [item], or drops it as the stream's overflow says. */
    fun send(item: T) {
        val sent = channel.trySend(item)
        if (sent.isSuccess) return
        discard?.invoke(item)
        if (!sent.isClosed && overflow == StreamOverflow.FAIL) {
            channel.close(StreamOverflowException(capacity))
        }
    }

    /** Adds each of [items] in order. */
    fun sendAll(items: List<T>) {
        for (item in items) send(item)
    }

    /** Ends the stream, as the library's release of the registration or a later one does. */
    fun released() {
        channel.close()
    }

    /** The completion of a registration that the library makes later, which ends the stream on failure. */
    val completion: Completion<Unit> =
        object : Completion<Unit> {
            override fun complete(value: Unit) {}

            override fun fail(error: Throwable) {
                channel.close(error)
            }
        }
}

/**
 * A registration that a call revokes, of key [key], which names the revoking function, and of
 * [receiver], the object that the registration is of, if any. A later registration of the same
 * key and receiver replaces it, so that the end of a replaced stream revokes nothing.
 */
internal class Revocation(
    private val key: String,
    private val receiver: Any?,
    private val revoke: () -> Unit,
) {
    private val id: Pair<String, Any?> get() = key to receiver

    /**
     * Notes a new registration, whose serial it returns. The caller holds [registrations] while it
     * notes and makes the registration, so that no revocation comes between the two.
     */
    fun begin(): Long {
        val serial = ++lastSerial
        serials[id] = serial
        return serial
    }

    /** Revokes the registration of [serial], unless a later one replaced it. */
    fun end(serial: Long) {
        // Under the lock that a registration holds, so that a revocation can't clear a
        // registration that began after its check.
        synchronized(registrations) {
            if (serials[id] != serial) return
            serials.remove(id)
            try {
                revoke()
            } catch (error: RuntimeException) {
                // The registration's object is gone, and its registrations with it.
                if (error !is MapLibreException) throw error
            }
        }
    }

    private companion object {
        /**
         * The serial of the latest registration of every key and receiver. Serials never repeat,
         * so a stream that ended long ago never matches a later registration of its key.
         */
        private var lastSerial = 0L
        private val serials = HashMap<Pair<String, Any?>, Long>()
    }
}

/** Held while a flow registers its callback or revokes it, and while [Revocation] notes either. */
private val registrations = SynchronizedObject()

/**
 * A cold flow of a stream callback's calls, each an item: collecting it registers the callback
 * with [register], and the end of the collection revokes it with [revocation]. It holds up to
 * [capacity] items until the collector takes them, and then does as [overflow] says; [discard]
 * drops an item that no one collects, closing the objects that it owns.
 */
internal fun <T> eventStream(
    capacity: Int,
    overflow: StreamOverflow,
    discard: ((T) -> Unit)?,
    revocation: Revocation?,
    register: (StreamSink<T>) -> Unit,
): Flow<T> =
    flow {
        val channel =
            Channel(
                capacity = capacity,
                onBufferOverflow =
                    when (overflow) {
                        StreamOverflow.DROP_OLDEST -> BufferOverflow.DROP_OLDEST
                        StreamOverflow.DROP_NEWEST -> BufferOverflow.DROP_LATEST
                        StreamOverflow.FAIL -> BufferOverflow.SUSPEND
                    },
                onUndeliveredElement = discard,
            )
        val sink = StreamSink(channel, capacity, overflow, discard)
        val serial =
            synchronized(registrations) {
                val serial = revocation?.begin()
                register(sink)
                serial
            }
        try {
            for (item in channel) emit(item)
        } finally {
            channel.close()
            if (revocation != null && serial != null) revocation.end(serial)
            channel.cancel()
        }
    }
