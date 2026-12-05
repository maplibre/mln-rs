package org.maplibre.mln

/**
 * The completion of a call, which the library completes on its thread with the result's bytes,
 * which [read] reads, or with a failure's status and message.
 */
internal class JniCompletion<T>(
    private val completion: Completion<T>,
    private val read: Decoder.() -> T,
) {
    fun complete(value: ByteArray) {
        try {
            val decoded =
                try {
                    Decoder(value).read()
                } catch (error: Exception) {
                    completion.fail(error)
                    return
                }
            completion.complete(decoded)
        } catch (error: Throwable) {
            reportCallbackFailure(error)
        }
    }

    fun fail(
        status: Int,
        message: String,
    ) {
        try {
            completion.fail(errorOf(status, message))
        } catch (error: Throwable) {
            reportCallbackFailure(error)
        }
    }
}

/** A stream's sink, to which the library sends each item's bytes, which [read] reads. */
internal class JniSink<T>(
    private val sink: StreamSink<T>,
    private val read: Decoder.() -> T,
) {
    fun send(item: ByteArray) {
        try {
            sink.send(Decoder(item).read())
        } catch (error: Throwable) {
            reportCallbackFailure(error)
        }
    }

    fun sendAll(items: ByteArray) {
        try {
            sink.sendAll(Decoder(items).readList { read() })
        } catch (error: Throwable) {
            reportCallbackFailure(error)
        }
    }

    fun released() {
        sink.released()
    }
}

/**
 * A synchronous callback, which the library calls on its thread with its arguments' bytes, and
 * which answers with its result's, or with null where the caller's code threw, which it reports.
 */
internal class JniCallback(
    private val call: Decoder.(Encoder) -> Unit,
) {
    fun invoke(args: ByteArray): ByteArray? =
        try {
            val result = Encoder()
            Decoder(args).call(result)
            result.toByteArray()
        } catch (error: Throwable) {
            reportCallbackFailure(error)
            null
        }
}
