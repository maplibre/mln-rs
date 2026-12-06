package org.maplibre.mln

import kotlin.js.JsAny
import kotlin.js.JsReference
import kotlin.js.Promise
import kotlin.js.toJsReference

/**
 * An object's JavaScript object, which the native module made or took, and which disposes of the
 * object once the garbage collector finds it. A handle that the binding owns can dispose of its
 * object, and releases a single-phase one on `close`; a lent one, which the library or another
 * object owns, can't. A started object's handle has its JavaScript object only once the object is
 * ready.
 */
internal actual class ObjectHandle private constructor(
    private var value: JsAny?,
    private val owning: Boolean,
) {
    private var retired = false

    /** The object's dispose, if its owner disposed of it before it was ready. */
    private var abandoned: ((JsAny) -> Unit)? = null

    /** The object that the handle's owner bound before the object was ready. */
    private var target: Any? = null

    /** The JavaScript object. */
    val js: JsAny get() = value ?: throw InvalidStateException("The object isn't ready yet.")

    /** Whether the binding owns the handle, until a release or a retire. */
    val owned: Boolean get() = owning && !retired

    actual fun bind(target: Any) {
        if (!owned) return
        val js = value
        if (js == null) this.target = target else Objects.register(js, target)
    }

    actual fun retire(): Boolean {
        if (!owning || retired) return false
        retired = true
        value?.let(Objects::forget)
        return true
    }

    /** Disposes of an owned object with [dispose], once, as soon as it's ready. */
    fun dispose(dispose: (JsAny) -> Unit) {
        val js = value
        if (js == null) {
            if (owned) abandoned = dispose
            retired = true
            return
        }
        if (retire()) dispose(js)
    }

    /** Releases a single-phase object, once, as soon as it's ready. */
    fun close() = dispose { library.objectClose(it) }

    /** Gives a started object's handle its JavaScript object, once it's ready. */
    private fun ready(js: JsAny) {
        value = js
        abandoned?.let { dispose ->
            abandoned = null
            dispose(js)
            return
        }
        // A handle that a release retired before the object was ready lends it.
        target?.takeIf { owned }?.let { Objects.register(js, it) }
        target = null
    }

    companion object {
        /** A handle that the binding owns, of [js], which a call made. */
        fun own(js: JsAny): ObjectHandle = ObjectHandle(js, true)

        /** A handle of [js], which something else owns. */
        fun lend(js: JsAny): ObjectHandle = ObjectHandle(js, false)

        /**
         * The owned handle of the object that [started] gives once it's ready, which then completes
         * [completion]. A failed start ends the object, and fails [completion] with its error.
         */
        fun started(
            started: Promise<JsAny?>,
            completion: Completion<Unit>,
        ): ObjectHandle {
            val handle = ObjectHandle(null, true)
            started.settle(completion) { js ->
                handle.ready(js.given())
            }
            return handle
        }
    }
}

/**
 * The objects that the binding owns, by their JavaScript objects, so that an object that the
 * library gives back, in a stream's item or a record, is the one that its owner holds. The map
 * holds an object only as long as its JavaScript object lives.
 */
internal object Objects {
    private val owned: JsAny = weakMap()

    fun register(
        js: JsAny,
        target: Any,
    ) {
        weakMapSet(owned, js, target.toJsReference())
    }

    fun forget(js: JsAny) {
        weakMapDelete(owned, js)
    }

    fun find(js: JsAny): Any? = weakMapGet(owned, js)?.get()
}

/**
 * An object that the library gave: the one that the binding owns already, if any, or else a new one
 * of the caller's own when [owned], or lent.
 */
internal inline fun <reified T : Any> objectOf(
    value: JsAny?,
    owned: Boolean,
    wrap: (ObjectHandle) -> T,
): T {
    val js = value.given()
    return Objects.find(js) as? T ?: wrap(if (owned) ObjectHandle.own(js) else ObjectHandle.lend(js))
}

internal actual fun reportCallbackFailure(error: Throwable) {
    consoleError("A callback threw in a task of the library's.", error.stackTraceToString())
}

private fun weakMap(): JsAny = js("new WeakMap()")

private fun weakMapSet(
    map: JsAny,
    key: JsAny,
    value: JsReference<Any>,
) {
    js("map.set(key, value)")
}

private fun weakMapDelete(
    map: JsAny,
    key: JsAny,
) {
    js("map.delete(key)")
}

private fun weakMapGet(
    map: JsAny,
    key: JsAny,
): JsReference<Any>? = js("map.get(key)")

private fun consoleError(
    message: String,
    detail: String,
) {
    js("console.error(message, detail)")
}
