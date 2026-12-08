package org.maplibre.mln

import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.receiveAsFlow

/**
 * A wake that the library signals on its own threads, as a render session's when it has a frame
 * to draw. Wakes that come before a collector takes one are one wake: it learns that something
 * changed, not how often.
 */
public class Wake {
    private val channel = Channel<Unit>(Channel.CONFLATED)

    /** The wakes, which one collector at a time takes. */
    public val signals: Flow<Unit> = channel.receiveAsFlow()

    /** Signals the wake, from any thread. */
    internal fun signal() {
        channel.trySend(Unit)
    }
}
