package org.maplibre.mln

import kotlinx.atomicfu.locks.SynchronizedObject
import kotlinx.atomicfu.locks.synchronized
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

/** The end of a call that the library completes later, which ends once. */
internal interface Completion<in T> {
    /** Ends the call with its value. */
    fun complete(value: T)

    /** Ends the call with its error. */
    fun fail(error: Throwable)
}

/** A completion that no one waits for, as a revocation's. */
internal object IgnoredCompletion : Completion<Any?> {
    override fun complete(value: Any?) {}

    override fun fail(error: Throwable) {}
}

/** A completion that resumes [continuation] once, which its cancellation leaves alone. */
private class ContinuationCompletion<T>(
    private val continuation: CancellableContinuation<T>,
) : SynchronizedObject(),
    Completion<T> {
    private var ended = false

    private fun end(): Boolean =
        synchronized(this) {
            val first = !ended
            ended = true
            first
        }

    override fun complete(value: T) {
        if (end()) continuation.resume(value)
    }

    override fun fail(error: Throwable) {
        if (end()) continuation.resumeWithException(error)
    }
}

/**
 * Makes the call that [call] makes with a completion, and suspends until the library completes it.
 * The call is sent before the coroutine suspends; cancelling it ends the wait, not the call.
 */
internal suspend fun <T> awaitCompletion(call: (Completion<T>) -> Unit): T =
    suspendCancellableCoroutine { continuation -> call(ContinuationCompletion(continuation)) }

/**
 * Starts an object with [start], which gives its handle at once and completes once it's ready,
 * and suspends until then. A failure, or the coroutine's cancellation, closes the object.
 */
internal suspend fun <T : AutoCloseable> awaitStarted(
    start: (Completion<Unit>) -> ObjectHandle,
    wrap: (ObjectHandle) -> T,
): T {
    var started: T? = null
    try {
        suspendCancellableCoroutine<Unit> { continuation ->
            started = wrap(start(ContinuationCompletion(continuation)))
        }
    } catch (error: Throwable) {
        started?.close()
        throw error
    }
    return started ?: throw FailedException("The library started no object.")
}
