package org.maplibre.mln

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
import java.lang.foreign.Arena
import java.lang.foreign.MemoryLayout
import java.lang.foreign.MemorySegment
import java.lang.foreign.ValueLayout
import java.lang.ref.Reference
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

/**
 * A call's memory, which ends with the call: its arguments, its diagnostic, and the user data
 * that it gives the library, which become the library's once the call succeeds ([commit]).
 */
internal class Call : AutoCloseable {
    init {
        Library.load()
    }

    /** The call's memory. */
    val arena: Arena = Arena.ofConfined()

    /** The call's `mln_diagnostic`. */
    val diagnostic: MemorySegment =
        mln_diagnostic.allocate(arena).also { mln_diagnostic.size(it, mln_diagnostic.sizeof().toInt()) }

    private val handles = ArrayList<ObjectHandle>()
    private val given = ArrayList<Long>()
    private var committed = false

    /** The C handle of [handle], which the call keeps reachable until it ends. */
    fun handle(handle: ObjectHandle): Long {
        handles.add(handle)
        return handle.raw
    }

    /** Throws the exception of failing [status], with the diagnostic's message. */
    fun check(status: Int) {
        if (status != 0) {
            throw errorOf(status, mln_diagnostic.message(diagnostic).getString(0L))
        }
    }

    /** A new `mln_buffer_view` of [value]'s UTF-8, empty for none. */
    fun text(value: String?): MemorySegment = mln_buffer_view.allocate(arena).also { writeText(it, value) }

    /** A new `mln_buffer_view` of [value]'s JSON, empty for JSON's `null`. */
    fun json(value: JsonElement): MemorySegment = mln_buffer_view.allocate(arena).also { writeJson(it, value) }

    /** Writes [value]'s UTF-8 to `mln_buffer_view` [view], empty for none. */
    fun writeText(
        view: MemorySegment,
        value: String?,
    ) {
        val bytes = value?.encodeToByteArray() ?: ByteArray(0)
        mln_buffer_view.data(view, bytes(bytes))
        mln_buffer_view.size(view, bytes.size.toLong())
    }

    /** Writes [value]'s JSON to `mln_buffer_view` [view], empty for JSON's `null`. */
    fun writeJson(
        view: MemorySegment,
        value: JsonElement,
    ) = writeText(view, if (value == JsonNull) null else value.toString())

    /** [value]'s bytes, or null for none. */
    fun bytes(value: ByteArray): MemorySegment =
        if (value.isEmpty()) MemorySegment.NULL else arena.allocateFrom(ValueLayout.JAVA_BYTE, *value)

    /** An array of [items] of [layout], each of which [write] writes, or null for none. */
    fun <T> array(
        items: List<T>,
        layout: MemoryLayout,
        write: Call.(MemorySegment, T) -> Unit,
    ): MemorySegment {
        if (items.isEmpty()) return MemorySegment.NULL
        val array = arena.allocate(layout, items.size.toLong())
        items.forEachIndexed { index, item -> write(array.asSlice(index * layout.byteSize(), layout.byteSize()), item) }
        return array
    }

    /** Writes [items] of [layout] to the struct's array [array] of [capacity] items. */
    fun <T> writeArray(
        array: MemorySegment,
        items: List<T>,
        layout: MemoryLayout,
        capacity: Number,
        write: Call.(MemorySegment, T) -> Unit,
    ) {
        if (items.size > capacity.toLong()) {
            throw InvalidArgumentException("The list holds ${items.size} items, more than its $capacity.")
        }
        items.forEachIndexed { index, item -> write(array.asSlice(index * layout.byteSize(), layout.byteSize()), item) }
    }

    /** The user data of [target], which the library holds until it releases it. */
    fun userData(target: Any): MemorySegment {
        val id = UserData.put(target)
        given.add(id)
        return MemorySegment.ofAddress(id)
    }

    /** Writes `mln_wake` [view] of [wake], or none. */
    fun writeWake(
        view: MemorySegment,
        wake: Wake?,
    ) {
        if (wake == null) return
        mln_wake.callback(view, UserData.wake)
        mln_wake.user_data(view, userData(wake))
        mln_wake.release_user_data(view, UserData.release)
        mln_wake.queue(view, 0L)
    }

    /** A new `mln_completion` that ends [completion] with the value that [decode] reads. */
    fun <T> completion(
        completion: Completion<T>,
        decode: (MemorySegment) -> T,
    ): MemorySegment {
        val segment = mln_completion.allocate(arena)
        mln_completion.size(segment, mln_completion.sizeof().toInt())
        mln_completion.callback(segment, UserData.complete)
        mln_completion.user_data(segment, userData(PendingCall(completion, decode)))
        mln_completion.release_user_data(segment, UserData.release)
        mln_completion.queue(segment, 0L)
        return segment
    }

    /**
     * The text that [call] writes to its buffer, which it calls again with a larger buffer while
     * the text doesn't fit.
     */
    inline fun readTextResult(call: (MemorySegment, Long, MemorySegment) -> Int): String = readTextResultOrNull(call) ?: ""

    /** The text that [call] writes, as [readTextResult], or none for empty text. */
    inline fun readTextResultOrNull(call: (MemorySegment, Long, MemorySegment) -> Int): String? {
        var capacity = 256L
        val length = arena.allocate(ValueLayout.JAVA_LONG)
        while (true) {
            val buffer = arena.allocate(capacity)
            check(call(buffer, capacity, length))
            val written = length.get(ValueLayout.JAVA_LONG, 0L)
            if (written < capacity) {
                return if (written == 0L) null else buffer.asSlice(0L, written).toArray(ValueLayout.JAVA_BYTE).decodeToString()
            }
            capacity = written + 1
        }
    }

    /** The JSON that [call] writes, as [readTextResult], JSON's `null` for none. */
    inline fun readJsonResult(call: (MemorySegment, Long, MemorySegment) -> Int): JsonElement =
        readTextResultOrNull(call)?.let { Json.parseToJsonElement(it) } ?: JsonNull

    /** Gives the call's user data to the library, as the call succeeded. */
    fun commit() {
        committed = true
    }

    override fun close() {
        if (!committed) {
            for (id in given) UserData.remove(id)
        }
        arena.close()
        Reference.reachabilityFence(handles)
    }
}

/** Runs [block] with a new call's memory, which ends with it. */
internal inline fun <T> call(block: (Call) -> T): T = Call().use(block)

/**
 * A call that the library completes later, whose `mln_completion` carries it as user data. It
 * lets go of its completion once it ends, as the library may hold its user data for longer, and
 * the completion holds the waiting coroutine and what it holds.
 */
private class PendingCall<T>(
    completion: Completion<T>,
    private val decode: (MemorySegment) -> T,
) : Released {
    private val pending = AtomicReference<Completion<T>?>(completion)

    fun complete(result: MemorySegment) {
        val completion = pending.getAndSet(null) ?: return
        val status = mln_completion_result.status(result)
        if (status != 0) {
            completion.fail(errorOf(status, readText(mln_completion_result.diagnostic(result))))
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
        pending.getAndSet(null)?.fail(FailedException("The library dropped the call before it completed."))
    }
}

/** A user data that learns of the library's release of it. */
internal interface Released {
    fun released()
}

/**
 * The binding's objects that the library holds as user data, by the ids that it holds as their
 * pointers, and the C callbacks that find them.
 */
internal object UserData {
    private val targets = ConcurrentHashMap<Long, Any>()
    private val next = AtomicLong(1)

    fun put(target: Any): Long {
        val id = next.getAndIncrement()
        targets[id] = target
        return id
    }

    fun get(userData: MemorySegment): Any? = targets[userData.address()]

    fun remove(id: Long): Any? = targets.remove(id)

    /** The `mln_user_data_release` of every user data of the binding's. */
    val release: MemorySegment =
        mln_user_data_release.allocate({ userData ->
            try {
                val target = remove(userData.address())
                if (!Library.exiting && target is Released) target.released()
                if (!Library.exiting && target is StreamSink<*>) target.released()
            } catch (error: Throwable) {
                reportCallbackFailure(error)
            }
        }, Arena.global())

    /** The `mln_completion_callback` of every call. */
    val complete: MemorySegment =
        mln_completion_callback.allocate({ userData, result ->
            if (!Library.exiting) {
                try {
                    val call = get(userData) as PendingCall<*>
                    call.complete(result.reinterpret(mln_completion_result.sizeof()))
                } catch (error: Throwable) {
                    reportCallbackFailure(error)
                }
            }
        }, Arena.global())

    /** The `mln_wake_callback` of every wake. */
    val wake: MemorySegment =
        mln_wake_callback.allocate({ userData ->
            if (!Library.exiting) (get(userData) as? Wake)?.signal()
        }, Arena.global())
}

/** The text of `mln_buffer_view` [view]. */
internal fun readText(view: MemorySegment): String = readTextOrNull(view) ?: ""

/** The text of `mln_buffer_view` [view], or none for empty text. */
internal fun readTextOrNull(view: MemorySegment): String? {
    val size = mln_buffer_view.size(view)
    if (size == 0L) return null
    return mln_buffer_view
        .data(view)
        .reinterpret(size)
        .toArray(ValueLayout.JAVA_BYTE)
        .decodeToString()
}

/** The JSON of `mln_buffer_view` [view], JSON's `null` for empty text. */
internal fun readJson(view: MemorySegment): JsonElement = readTextOrNull(view)?.let { Json.parseToJsonElement(it) } ?: JsonNull

/** The [count] bytes at [data]. */
internal fun readBytes(
    data: MemorySegment,
    count: Long,
): ByteArray = if (count == 0L) ByteArray(0) else data.reinterpret(count).toArray(ValueLayout.JAVA_BYTE)

/** The [count] items at [items], [step] bytes apart, each of which [read] reads. */
internal inline fun <T> readList(
    items: MemorySegment,
    count: Long,
    step: Long,
    read: (MemorySegment) -> T,
): List<T> {
    if (count == 0L) return emptyList()
    val all = items.reinterpret(count * step)
    return List(count.toInt()) { index -> read(all.asSlice(index * step, step)) }
}

/** The items of list view [view], whose accessors are [items], [count] and [itemSize]. */
internal inline fun <T> readListView(
    view: MemorySegment,
    items: (MemorySegment) -> MemorySegment,
    count: (MemorySegment) -> Long,
    itemSize: (MemorySegment) -> Int,
    read: (MemorySegment) -> T,
): List<T> = readList(items(view), count(view), itemSize(view).toLong(), read)

/** The items of completion result [result]'s value, each a slice. */
internal fun completionItems(result: MemorySegment): List<MemorySegment> {
    val value = mln_completion_result.value(result)
    val count = mln_completion_result.value_count(result)
    val size = mln_completion_result.value_size(result).toLong()
    if (value.address() == 0L || count == 0L) return emptyList()
    return readList(value, count, size) { it }
}

/** The bytes of completion result [result]'s value. */
internal fun completionBytes(result: MemorySegment): ByteArray =
    readBytes(mln_completion_result.value(result), mln_completion_result.value_count(result))

/** The error of a value that the library gave and the binding doesn't know. */
internal fun unknownValue(
    type: String,
    raw: Long,
): FailedException = FailedException("The library gave a $type of a value that the binding doesn't know, $raw.")

/** Hands the item that [build] makes to the stream sink of [userData], on a library thread. */
internal inline fun <T> deliver(
    userData: MemorySegment,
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
    userData: MemorySegment,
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
    userData: MemorySegment,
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
    userData: MemorySegment,
    block: (T) -> Unit,
) {
    if (Library.exiting) return
    try {
        block(UserData.get(userData) as T)
    } catch (error: Throwable) {
        reportCallbackFailure(error)
    }
}

/** The status of a failure, which a callback that throws answers. */
internal val FAILED: Int = statusOf(ErrorKind.FAILED)
