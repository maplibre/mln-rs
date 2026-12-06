package org.maplibre.mln

import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlin.js.JsAny
import kotlin.js.Promise

// How a call of the native module's reaches Kotlin: what it throws as the exception of its error's
// kind, a promise as a completion, and a stream or a wake, the package's async iterators, as a
// stream's sink or a wake's signals. What the module hands back runs in a microtask once the code
// that runs returns, so no completion or item comes inside the call that started it.

/** Makes the call of [block], and throws what the native module throws as its exception. */
internal inline fun <T> call(block: () -> T): T =
    try {
        block().also { settleCallWakes(failed = false) }
    } catch (error: Throwable) {
        settleCallWakes(failed = true)
        throw errorOf(error)
    }

/**
 * Completes [completion] with the value that this promise resolves with, as [decode] decodes it,
 * or fails it with the exception of its error.
 */
internal fun <T> Promise<JsAny?>.settle(
    completion: Completion<T>,
    decode: (JsAny?) -> T,
) {
    whenSettled(
        this,
        { value ->
            try {
                completion.complete(decode(value))
            } catch (error: Throwable) {
                completion.fail(error)
            }
        },
        { reason -> completion.fail(errorOf(reason)) },
    )
}

/** Suspends until [promise] settles, and returns its value, or throws its error's exception. */
internal suspend fun awaitPromise(promise: Promise<JsAny?>): JsAny? =
    suspendCancellableCoroutine { continuation ->
        whenSettled(
            promise,
            { value -> continuation.resume(value) },
            { reason -> continuation.resumeWithException(errorOf(reason)) },
        )
    }

/**
 * Sends each item of this stream, one of the native module's of up to [capacity] items, to [sink],
 * as [decode] decodes it, until the stream ends, which releases the sink, or fails, which fails
 * [completion].
 */
internal fun <T> JsAny?.drainInto(
    sink: StreamSink<T>,
    capacity: Int,
    completion: Completion<Unit>,
    decode: (JsAny?) -> T,
) {
    val iterator = given()
    whenSettled(
        next(iterator),
        { result ->
            if (result["done"].asBoolean()) {
                sink.released()
            } else {
                try {
                    sink.send(decode(result["value"]))
                } catch (error: Throwable) {
                    reportCallbackFailure(error)
                }
                iterator.drainInto(sink, capacity, completion, decode)
            }
        },
        { reason ->
            val overflowed = reason?.let(::kindOf) == "stream-overflow"
            completion.fail(if (overflowed) StreamOverflowException(capacity) else errorOf(reason))
        },
    )
}

/**
 * The native module's wake for [wake], whose every signal signals [wake], or none for none. Each
 * call makes a single-use wake of its own, which ends once the library drops the wake that it took,
 * or once the call that it goes in throws, so that its loop ends with the library's use of it.
 */
internal fun jsWake(wake: Wake?): JsAny? {
    if (wake == null) return null
    val js = jsObject()
    library.wakeCreate(js, singleUse = true)
    callWakes.add(js)
    signal(js, wake)
    return js
}

/** The wakes that the call being made made, until it returns or throws. */
private val callWakes = ArrayList<JsAny>()

/**
 * Settles the wakes that the call that just returned made: the library took them, or, where the
 * call [failed], perhaps before the library took one, they end here.
 */
internal fun settleCallWakes(failed: Boolean) {
    if (callWakes.isEmpty()) return
    if (failed) callWakes.forEach { library.streamReturn(it) }
    callWakes.clear()
}

/** Signals [wake] with each item of [js], the native module's wake, until it ends. */
private fun signal(
    js: JsAny,
    wake: Wake,
) {
    whenSettled(
        next(js),
        { result ->
            if (!result["done"].asBoolean()) {
                wake.signal()
                signal(js, wake)
            }
        },
        {},
    )
}

/** The native module's own functions, beside those of the binding surface. */
internal external interface RuntimeModule : JsAny {
    /** Ends [target], a scoped object, now, as its `close` does. */
    fun objectClose(target: JsAny)

    /**
     * Makes [target] a wake, which an options field takes. A [singleUse] wake goes in one field, and
     * ends once the library drops the wake that it took.
     */
    fun wakeCreate(
        target: JsAny,
        singleUse: Boolean,
    )

    /** The next item of [iterator], a stream or wake, or a promise of it. */
    fun streamNext(iterator: JsAny): JsAny?

    /** Ends [iterator], a stream or wake. */
    fun streamReturn(iterator: JsAny): JsAny?
}

/** The next item of [iterator], a stream or wake of the native module's. */
private fun next(iterator: JsAny): Promise<JsAny?> = resolved(library.streamNext(iterator))

/**
 * The exception of [error], which a call of the native module's threw: the exception of a library
 * error's kind, with its message, or the exception itself where Kotlin threw it.
 */
internal fun errorOf(error: Throwable): Throwable = thrownValue(error)?.let(::errorOf) ?: error

/** The exception of [reason], the value that a promise rejected with or a call threw. */
internal fun errorOf(reason: JsAny?): Throwable {
    if (reason == null) return FailedException("The library failed.")
    val message = messageOf(reason)
    val kind = kindOf(reason)
    return when {
        kind != null -> errorOf(statusOf(errorKindOf(kind) ?: ErrorKind.FAILED), message)
        isRangeError(reason) -> InvalidArgumentException(message)
        else -> FailedException(message.ifEmpty { "The library failed." })
    }
}

/** The JavaScript value that [error] holds, which JavaScript threw, or null where Kotlin threw it. */
internal expect fun thrownValue(error: Throwable): JsAny?

/** Calls [resolved] with the value that [promise] resolves with, or [rejected] with its error. */
private fun whenSettled(
    promise: Promise<JsAny?>,
    resolved: (JsAny?) -> Unit,
    rejected: (JsAny?) -> Unit,
) {
    js("promise.then(resolved, rejected)")
}

/** A thrown value's `kind`, if it's a library error's. */
private fun kindOf(reason: JsAny): String? = js("reason instanceof Error && typeof reason.kind === 'string' ? reason.kind : null")

private fun messageOf(reason: JsAny): String = js("reason instanceof Error ? reason.message : String(reason)")

private fun isRangeError(reason: JsAny): Boolean = js("reason instanceof RangeError")

private fun resolved(value: JsAny?): Promise<JsAny?> = js("Promise.resolve(value)")
