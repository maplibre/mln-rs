package org.maplibre.mln

import kotlinx.atomicfu.locks.SynchronizedObject
import kotlinx.atomicfu.locks.synchronized
import kotlinx.cinterop.Arena
import kotlinx.cinterop.ByteVar
import kotlinx.cinterop.COpaquePointer
import kotlinx.cinterop.CPointer
import kotlinx.cinterop.CValue
import kotlinx.cinterop.CVariable
import kotlinx.cinterop.StableRef
import kotlinx.cinterop.UByteVar
import kotlinx.cinterop.ULongVar
import kotlinx.cinterop.alloc
import kotlinx.cinterop.allocArray
import kotlinx.cinterop.allocArrayOf
import kotlinx.cinterop.asStableRef
import kotlinx.cinterop.cValue
import kotlinx.cinterop.interpretPointed
import kotlinx.cinterop.pointed
import kotlinx.cinterop.ptr
import kotlinx.cinterop.readBytes
import kotlinx.cinterop.reinterpret
import kotlinx.cinterop.sizeOf
import kotlinx.cinterop.staticCFunction
import kotlinx.cinterop.toKString
import kotlinx.cinterop.value
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import org.maplibre.mln.c.mln_buffer_view
import org.maplibre.mln.c.mln_completion
import org.maplibre.mln.c.mln_completion_callback
import org.maplibre.mln.c.mln_completion_result
import org.maplibre.mln.c.mln_diagnostic
import org.maplibre.mln.c.mln_user_data_release
import org.maplibre.mln.c.mln_wake
import org.maplibre.mln.c.mln_wake_callback

/**
 * A call's memory, which ends with the call: its arguments, its diagnostic, and the user data
 * that it gives the library, which become the library's once the call succeeds ([commit]).
 */
internal class Call : AutoCloseable {
    init {
        Library.load()
    }

    /** The call's memory. */
    val arena: Arena = Arena()

    /** The call's `mln_diagnostic`. */
    val diagnostic: CPointer<mln_diagnostic> =
        arena.alloc<mln_diagnostic>().also { it.size = sizeOf<mln_diagnostic>().toUInt() }.ptr

    // The objects whose handles the call passes, which it keeps reachable until it ends.
    private val handles = ArrayList<ObjectHandle>()
    private val given = ArrayList<StableRef<Any>>()
    private var committed = false

    /** The C handle of [handle], which the call keeps reachable until it ends. */
    fun handle(handle: ObjectHandle): ULong {
        handles.add(handle)
        return handle.raw.toULong()
    }

    /** Throws the exception of failing [status], with the diagnostic's message. */
    fun check(status: Int) {
        if (status != 0) {
            throw errorOf(status, diagnostic.pointed.message.toKString())
        }
    }

    /** An `mln_buffer_view` of [value]'s UTF-8, empty for none. */
    fun text(value: String?): CValue<mln_buffer_view> = cValue { writeText(this, value) }

    /** An `mln_buffer_view` of [value]'s JSON, empty for JSON's `null`. */
    fun json(value: JsonElement): CValue<mln_buffer_view> = cValue { writeJson(this, value) }

    /** Writes [value]'s UTF-8 to `mln_buffer_view` [view], empty for none. */
    fun writeText(
        view: mln_buffer_view,
        value: String?,
    ) {
        val bytes = value?.encodeToByteArray() ?: ByteArray(0)
        view.data = if (bytes.isEmpty()) null else arena.allocArrayOf(bytes)
        view.size = bytes.size.toULong()
    }

    /** Writes [value]'s JSON to `mln_buffer_view` [view], empty for JSON's `null`. */
    fun writeJson(
        view: mln_buffer_view,
        value: JsonElement,
    ) = writeText(view, if (value == JsonNull) null else value.toString())

    /** [value]'s bytes, or null for none. */
    fun bytes(value: ByteArray): CPointer<UByteVar>? = if (value.isEmpty()) null else arena.allocArrayOf(value).reinterpret()

    /** An array of [items], each of which [write] writes to its variable, or null for none. */
    inline fun <reified V : CVariable, T> array(
        items: List<T>,
        write: Call.(V, T) -> Unit,
    ): CPointer<V>? {
        if (items.isEmpty()) return null
        val array = arena.allocArray<V>(items.size)
        writeArray(array, items, items.size, write)
        return array
    }

    /** Writes [items] to the struct's array [array] of [capacity] items. */
    inline fun <reified V : CVariable, T> writeArray(
        array: CPointer<V>,
        items: List<T>,
        capacity: Int,
        write: Call.(V, T) -> Unit,
    ) {
        if (items.size > capacity) {
            throw InvalidArgumentException("The list holds ${items.size} items, more than its $capacity.")
        }
        items.forEachIndexed { index, item -> write(array.item(index, sizeOf<V>()), item) }
    }

    /** The user data of [target], which the library holds until it releases it. */
    fun userData(target: Any): COpaquePointer {
        val reference = StableRef.create(target)
        given.add(reference)
        return reference.asCPointer()
    }

    /** Writes `mln_wake` [view] of [wake], or none. */
    fun writeWake(
        view: mln_wake,
        wake: Wake?,
    ) {
        if (wake == null) return
        view.callback = UserData.wake
        view.user_data = userData(wake)
        view.release_user_data = UserData.release
        view.queue = 0uL
    }

    /** A new `mln_completion` that ends [completion] with the value that [decode] reads. */
    fun <T> completion(
        completion: Completion<T>,
        decode: (mln_completion_result) -> T,
    ): CPointer<mln_completion> {
        val segment = arena.alloc<mln_completion>()
        segment.size = sizeOf<mln_completion>().toUInt()
        segment.callback = UserData.complete
        segment.user_data = userData(PendingCall(completion, decode))
        segment.release_user_data = UserData.release
        segment.queue = 0uL
        return segment.ptr
    }

    /**
     * The text that [call] writes to its buffer, which it calls again with a larger buffer while
     * the text doesn't fit.
     */
    inline fun readTextResult(call: (CPointer<ByteVar>, ULong, CPointer<ULongVar>) -> Int): String = readTextResultOrNull(call) ?: ""

    /** The text that [call] writes, as [readTextResult], or none for empty text. */
    inline fun readTextResultOrNull(call: (CPointer<ByteVar>, ULong, CPointer<ULongVar>) -> Int): String? {
        var capacity = 256uL
        val length = arena.alloc<ULongVar>()
        while (true) {
            val buffer = arena.allocArray<ByteVar>(capacity.toLong())
            check(call(buffer, capacity, length.ptr))
            val written = length.value
            if (written < capacity) {
                return if (written == 0uL) null else buffer.readBytes(written.toInt()).decodeToString()
            }
            capacity = written + 1u
        }
    }

    /** The JSON that [call] writes, as [readTextResult], JSON's `null` for none. */
    inline fun readJsonResult(call: (CPointer<ByteVar>, ULong, CPointer<ULongVar>) -> Int): JsonElement =
        readTextResultOrNull(call)?.let { Json.parseToJsonElement(it) } ?: JsonNull

    /** Gives the call's user data to the library, as the call succeeded. */
    fun commit() {
        committed = true
    }

    override fun close() {
        if (!committed) {
            for (reference in given) reference.dispose()
        }
        arena.clear()
        handles.clear()
    }
}

/** Runs [block] with a new call's memory, which ends with it. */
internal inline fun <T> call(block: (Call) -> T): T = Call().use(block)

/** The variable of item [index] of the array at [this], whose items are [step] bytes apart. */
internal inline fun <reified V : CVariable> CPointer<*>.item(
    index: Int,
    step: Long,
): V = interpretPointed(rawValue + index * step)

/**
 * A call that the library completes later, whose `mln_completion` carries it as user data. It
 * lets go of its completion once it ends, as the library may hold its user data for longer, and
 * the completion holds the waiting coroutine and what it holds.
 */
private class PendingCall<T>(
    completion: Completion<T>,
    private val decode: (mln_completion_result) -> T,
) : SynchronizedObject(),
    Released {
    private var pending: Completion<T>? = completion

    private fun take(): Completion<T>? =
        synchronized(this) {
            val taken = pending
            pending = null
            taken
        }

    fun complete(result: mln_completion_result) {
        val completion = take() ?: return
        val status = result.status
        if (status != 0) {
            completion.fail(errorOf(status, readText(result.diagnostic)))
            return
        }
        val value =
            try {
                decode(result)
            } catch (error: Throwable) {
                completion.fail(error)
                return
            }
        completion.complete(value)
    }

    override fun released() {
        take()?.fail(FailedException("The library dropped the call before it completed."))
    }
}

/**
 * The binding's objects that the library holds as user data, each a [StableRef] that the library
 * releases, and the C callbacks that find them.
 */
internal object UserData {
    fun get(userData: COpaquePointer?): Any? = userData?.asStableRef<Any>()?.get()

    /** The `mln_user_data_release` of every user data of the binding's. */
    val release: mln_user_data_release =
        staticCFunction { userData: COpaquePointer? ->
            try {
                val reference = userData?.asStableRef<Any>()
                val target = reference?.get()
                reference?.dispose()
                if (!Library.exiting && target is Released) target.released()
                if (!Library.exiting && target is StreamSink<*>) target.released()
            } catch (error: Throwable) {
                reportCallbackFailure(error)
            }
        }

    /** The `mln_completion_callback` of every call. */
    val complete: mln_completion_callback =
        staticCFunction { userData: COpaquePointer?, result: CPointer<mln_completion_result>? ->
            if (!Library.exiting) {
                try {
                    val call = get(userData) as PendingCall<*>
                    call.complete(result!!.pointed)
                } catch (error: Throwable) {
                    reportCallbackFailure(error)
                }
            }
        }

    /** The `mln_wake_callback` of every wake. */
    val wake: mln_wake_callback =
        staticCFunction { userData: COpaquePointer? ->
            if (!Library.exiting) {
                try {
                    (get(userData) as? Wake)?.signal()
                } catch (error: Throwable) {
                    reportCallbackFailure(error)
                }
            }
        }
}

/** The text of `mln_buffer_view` [view]. */
internal fun readText(view: mln_buffer_view): String = readTextOrNull(view) ?: ""

/** The text of `mln_buffer_view` [view], or none for empty text. */
internal fun readTextOrNull(view: mln_buffer_view): String? {
    val size = view.size
    val data = view.data
    if (size == 0uL || data == null) return null
    return data.readBytes(size.toInt()).decodeToString()
}

/** The JSON of `mln_buffer_view` [view], JSON's `null` for empty text. */
internal fun readJson(view: mln_buffer_view): JsonElement = readTextOrNull(view)?.let { Json.parseToJsonElement(it) } ?: JsonNull

/** The [count] bytes at [data]. */
internal fun readBytes(
    data: CPointer<*>?,
    count: ULong,
): ByteArray = if (count == 0uL || data == null) ByteArray(0) else data.readBytes(count.toInt())

/** The variables of the [count] items at [items], each the size of its variable apart. */
internal inline fun <reified V : CVariable> readList(
    items: CPointer<*>?,
    count: ULong,
): List<V> = readList(items, count, sizeOf<V>())

/** The variables of the [count] items at [items], [step] bytes apart. */
internal inline fun <reified V : CVariable> readList(
    items: CPointer<*>?,
    count: ULong,
    step: Long,
): List<V> {
    if (count == 0uL || items == null) return emptyList()
    return List(count.toInt()) { index -> items.item(index, step) }
}

/** The variables of the items of completion result [result]'s value. */
internal inline fun <reified V : CVariable> completionItems(result: mln_completion_result): List<V> =
    readList(result.value, result.value_count, result.value_size.toLong())

/** The bytes of completion result [result]'s value. */
internal fun completionBytes(result: mln_completion_result): ByteArray = readBytes(result.value, result.value_count)

/** Hands the item that [build] makes to the stream sink of [userData], on a library thread. */
internal inline fun <T> deliver(
    userData: COpaquePointer?,
    build: () -> T,
) {
    if (Library.exiting) return
    try {
        @Suppress("UNCHECKED_CAST")
        val sink = UserData.get(userData) as StreamSink<T>
        sink.send(build())
    } catch (error: Throwable) {
        reportCallbackFailure(error)
    }
}

/** Hands the items that [build] makes to the stream sink of [userData], in order. */
internal inline fun <T> deliverAll(
    userData: COpaquePointer?,
    build: () -> List<T>,
) {
    if (Library.exiting) return
    try {
        @Suppress("UNCHECKED_CAST")
        val sink = UserData.get(userData) as StreamSink<T>
        sink.sendAll(build())
    } catch (error: Throwable) {
        reportCallbackFailure(error)
    }
}

/** The status of a synchronous callback's answer, which a throwing callback fails. */
internal inline fun <reified T : Any> answer(
    userData: COpaquePointer?,
    block: (T) -> Int,
): Int {
    if (Library.exiting) return FAILED
    return try {
        block(UserData.get(userData) as T)
    } catch (error: Throwable) {
        reportCallbackFailure(error)
        FAILED
    }
}

/** Calls a synchronous callback that answers nothing. */
internal inline fun <reified T : Any> callVoid(
    userData: COpaquePointer?,
    block: (T) -> Unit,
) {
    if (Library.exiting) return
    try {
        block(UserData.get(userData) as T)
    } catch (error: Throwable) {
        reportCallbackFailure(error)
    }
}
