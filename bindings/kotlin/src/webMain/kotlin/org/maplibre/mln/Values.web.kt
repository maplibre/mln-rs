package org.maplibre.mln

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlin.js.JsAny

// The binding's values as the native module takes and gives them, the TypeScript binding's own: a
// record is a plain object of its fields, which leaves out a field of none; an integer of up to 32
// bits, a float or a size is a number, and a 64-bit integer a bigint; text is a string, bytes are a
// `Uint8Array`, JSON is the value that `JSON.parse` makes of it, and a list is an array. Each
// conversion is JavaScript of its own, so that Kotlin/JS and Kotlin/Wasm convert alike.

/** A web object as the native module takes it: the JavaScript object itself. */
public actual external interface WebObject : JsAny

/** This JavaScript object as a [WebObject], such as a canvas that a render target takes. */
public fun JsAny.asWebObject(): WebObject = unsafeCast<WebObject>()

/** A plain object of [entries], without those whose value is null, which the library reads as none. */
internal fun jsObject(vararg entries: Pair<String, JsAny?>): JsAny {
    val target = emptyObject()
    for ((key, value) in entries) {
        if (value != null) setProperty(target, key, value)
    }
    return target
}

/** [target] with its `kind`, [kind], as a union's variant holds it beside its payload's fields. */
internal fun withKind(
    target: JsAny,
    kind: String,
): JsAny {
    setProperty(target, "kind", jsString(kind))
    return target
}

/** The property [key] of this object, or null where it has none. */
internal operator fun JsAny?.get(key: String): JsAny? = property(given(), key)

internal fun jsBoolean(value: Boolean): JsAny = js("value")

internal fun jsNumber(value: Double): JsAny = js("value")

internal fun jsString(value: String): JsAny = js("value")

internal fun jsBigInt(value: Long): JsAny = bigInt(value.toString())

internal fun jsBigInt(value: ULong): JsAny = bigInt(value.toString())

internal fun jsBytes(value: ByteArray): JsAny {
    val bytes = uint8Array(value.size)
    for (index in value.indices) setByte(bytes, index, value[index].toInt())
    return bytes
}

/** [value] as the value that `JSON.parse` makes of it, or none for [JsonNull]. */
internal fun jsJson(value: JsonElement): JsAny? = if (value == JsonNull) null else parseJson(value.toString())

internal inline fun <T> jsArray(
    items: List<T>,
    item: (T) -> JsAny?,
): JsAny {
    val array = emptyArray()
    for (each in items) push(array, item(each))
    return array
}

internal fun JsAny?.asBoolean(): Boolean = booleanOf(given())

internal fun JsAny?.asDouble(): Double = numberOf(given())

internal fun JsAny?.asFloat(): Float = asDouble().toFloat()

internal fun JsAny?.asByte(): Byte = asDouble().toInt().toByte()

internal fun JsAny?.asShort(): Short = asDouble().toInt().toShort()

internal fun JsAny?.asInt(): Int = asDouble().toInt()

internal fun JsAny?.asUByte(): UByte = asDouble().toInt().toUByte()

internal fun JsAny?.asUShort(): UShort = asDouble().toInt().toUShort()

internal fun JsAny?.asUInt(): UInt = asDouble().toUInt()

/** A size, which the native module gives as a number. */
internal fun JsAny?.asSize(): ULong = asDouble().toULong()

internal fun JsAny?.asLong(): Long = digitsOf(given()).toLong()

internal fun JsAny?.asULong(): ULong = digitsOf(given()).toULong()

internal fun JsAny?.asString(): String = stringOf(given())

internal fun JsAny?.asBytes(): ByteArray {
    val bytes = given()
    return ByteArray(lengthOf(bytes)) { byteOf(bytes, it).toByte() }
}

/** JSON of this value, or [JsonNull] for none. */
internal fun JsAny?.asJson(): JsonElement = this?.let { Json.parseToJsonElement(stringify(it)) } ?: JsonNull

internal inline fun <T> JsAny?.asList(item: (JsAny?) -> T): List<T> {
    val array = given()
    return List(lengthOf(array)) { item(elementOf(array, it)) }
}

/** The error of a value of [type] that the library named [name], which the binding doesn't know. */
internal fun unknownName(
    type: String,
    name: String,
): FailedException = FailedException("The library gave a $type of a value that the binding doesn't know, \"$name\".")

/** This value, which the library gives where a value of the binding's is never none. */
internal fun JsAny?.given(): JsAny = this ?: throw FailedException("The library gave none where it gives a value.")

private fun emptyObject(): JsAny = js("({})")

private fun emptyArray(): JsAny = js("[]")

private fun setProperty(
    target: JsAny,
    key: String,
    value: JsAny,
) {
    js("target[key] = value")
}

private fun property(
    target: JsAny,
    key: String,
): JsAny? = js("target[key]")

private fun push(
    array: JsAny,
    value: JsAny?,
) {
    js("array.push(value === null ? undefined : value)")
}

private fun bigInt(digits: String): JsAny = js("BigInt(digits)")

private fun uint8Array(length: Int): JsAny = js("new Uint8Array(length)")

private fun setByte(
    bytes: JsAny,
    index: Int,
    value: Int,
) {
    js("bytes[index] = value")
}

private fun parseJson(text: String): JsAny = js("JSON.parse(text)")

private fun booleanOf(value: JsAny): Boolean = js("value")

private fun numberOf(value: JsAny): Double = js("value")

private fun digitsOf(value: JsAny): String = js("value.toString()")

private fun stringOf(value: JsAny): String = js("value")

private fun lengthOf(value: JsAny): Int = js("value.length")

private fun byteOf(
    bytes: JsAny,
    index: Int,
): Int = js("bytes[index]")

private fun elementOf(
    array: JsAny,
    index: Int,
): JsAny? = js("array[index]")

private fun stringify(value: JsAny): String = js("JSON.stringify(value)")
