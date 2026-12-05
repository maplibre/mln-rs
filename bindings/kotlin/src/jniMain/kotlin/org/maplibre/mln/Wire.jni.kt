package org.maplibre.mln

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull

/*
 * The values that cross between Kotlin and the JNI library, as bytes, which the library's Rust
 * (bindings/kotlin/android/src/runtime/wire.rs) reads and writes the same way: numbers
 * little-endian at their width, a Boolean as a byte, text as its UTF-8 after its length, a list or
 * bytes as their count and then each item, an optional value as a byte that is 1 when the value
 * follows, an object as its handle, and what the library calls back as its index in the call's
 * array of references.
 */

/** The bytes of a call's arguments, or of a callback's result. */
internal class Encoder {
    private var bytes = ByteArray(64)
    private var size = 0
    private val refs = ArrayList<Any?>()

    // The handles that the call names, which stay reachable until it returns, so that the
    // garbage collector can't drop their entries while the library looks them up.
    private val handles = ArrayList<ObjectHandle>()

    private fun reserve(count: Int): Int {
        if (size + count > bytes.size) bytes = bytes.copyOf(maxOf(bytes.size * 2, size + count))
        val start = size
        size += count
        return start
    }

    private fun putLong(
        value: Long,
        width: Int,
    ) {
        val start = reserve(width)
        for (index in 0 until width) bytes[start + index] = (value ushr (8 * index)).toByte()
    }

    fun writeByte(value: Byte): Unit = putLong(value.toLong(), 1)

    fun writeUByte(value: UByte): Unit = putLong(value.toLong(), 1)

    fun writeBoolean(value: Boolean): Unit = putLong(if (value) 1 else 0, 1)

    fun writeShort(value: Short): Unit = putLong(value.toLong(), 2)

    fun writeUShort(value: UShort): Unit = putLong(value.toLong(), 2)

    fun writeInt(value: Int): Unit = putLong(value.toLong(), 4)

    fun writeUInt(value: UInt): Unit = putLong(value.toLong(), 4)

    fun writeLong(value: Long): Unit = putLong(value, 8)

    fun writeULong(value: ULong): Unit = putLong(value.toLong(), 8)

    fun writeFloat(value: Float): Unit = writeInt(value.toRawBits())

    fun writeDouble(value: Double): Unit = writeLong(value.toRawBits())

    fun writeBytes(value: ByteArray) {
        writeInt(value.size)
        val start = reserve(value.size)
        value.copyInto(bytes, start)
    }

    fun writeString(value: String): Unit = writeBytes(value.encodeToByteArray())

    fun writeJson(value: JsonElement): Unit = writeString(value.toString())

    inline fun <T> writeList(
        items: List<T>,
        item: Encoder.(T) -> Unit,
    ) {
        writeInt(items.size)
        for (each in items) item(each)
    }

    inline fun <T : Any> writeOptional(
        value: T?,
        write: Encoder.(T) -> Unit,
    ) {
        writeBoolean(value != null)
        if (value != null) write(value)
    }

    fun writeHandle(handle: ObjectHandle) {
        handles += handle
        writeLong(handle.raw)
    }

    /** Writes [target], which the library calls back, as its index in the references. */
    fun writeRef(target: Any) {
        writeInt(refs.size)
        refs += target
    }

    fun writeWake(wake: Wake?) {
        writeBoolean(wake != null)
        if (wake != null) writeRef(Runnable { wake.signal() })
    }

    fun toByteArray(): ByteArray = bytes.copyOf(size)

    fun references(): Array<Any?>? = if (refs.isEmpty()) null else refs.toTypedArray()

    /** Lets the call's handles go, once it has returned. */
    fun done() {
        handles.clear()
    }
}

/** The bytes of a call's result, a stream's item or a callback's arguments. */
internal class Decoder(
    private val bytes: ByteArray,
) {
    private var position = 0

    private fun getLong(width: Int): Long {
        if (position + width > bytes.size) throw FailedException("The library's value ends too soon.")
        var value = 0L
        for (index in 0 until width) value = value or ((bytes[position + index].toLong() and 0xff) shl (8 * index))
        position += width
        return value
    }

    fun readByte(): Byte = getLong(1).toByte()

    fun readUByte(): UByte = getLong(1).toUByte()

    fun readBoolean(): Boolean = getLong(1) != 0L

    fun readShort(): Short = getLong(2).toShort()

    fun readUShort(): UShort = getLong(2).toUShort()

    fun readInt(): Int = getLong(4).toInt()

    fun readUInt(): UInt = getLong(4).toUInt()

    fun readLong(): Long = getLong(8)

    fun readULong(): ULong = getLong(8).toULong()

    fun readFloat(): Float = Float.fromBits(readInt())

    fun readDouble(): Double = Double.fromBits(readLong())

    fun readBytes(): ByteArray {
        val count = readInt()
        if (count < 0 || position + count > bytes.size) throw FailedException("The library's value ends too soon.")
        val value = bytes.copyOfRange(position, position + count)
        position += count
        return value
    }

    fun readString(): String = readBytes().decodeToString()

    /** JSON, where the library's empty text is JSON's null. */
    fun readJson(): JsonElement = readString().takeIf { it.isNotEmpty() }?.let { Json.parseToJsonElement(it) } ?: JsonNull

    inline fun <T> readList(item: Decoder.() -> T): List<T> = List(readInt()) { item() }

    inline fun <T> readOptional(value: Decoder.() -> T): T? = if (readBoolean()) value() else null

    fun readErrorKind(): ErrorKind {
        val status = readInt()
        return kindOf(status) ?: throw unknownValue("ErrorKind", status.toLong())
    }

    /** The handle of an object that a call made, which the caller owns. */
    fun readHandle(): ObjectHandle {
        readLong()
        return ObjectHandle.own(readLong())
    }

    /**
     * An object that the library gave: the one that the binding owns already, if any, or else a
     * new one of the caller's own when [owned], or lent.
     */
    inline fun <reified T : Any> readObject(
        owned: Boolean,
        wrap: (ObjectHandle) -> T,
    ): T {
        val owner = readLong()
        val raw = readLong()
        if (owner != 0L) {
            val found = Objects.find(owner) as? T
            if (found != null) {
                JniRuntime.dropHandle(raw)
                return found
            }
        }
        return wrap(if (owned) ObjectHandle.own(raw) else ObjectHandle.lend(raw))
    }
}

/**
 * Calls [external] with the values that [write] writes and the references that they name, and
 * returns a reader of its result.
 */
internal inline fun call(
    external: (ByteArray, Array<Any?>?) -> ByteArray?,
    write: Encoder.() -> Unit,
): Decoder {
    val encoder = Encoder()
    encoder.write()
    val result = external(encoder.toByteArray(), encoder.references())
    encoder.done()
    return Decoder(result ?: ByteArray(0))
}
