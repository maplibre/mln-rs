package org.maplibre.mln

import kotlin.js.JsAny

/** The graphics API that the library draws with in a browser. */
public enum class WebBackend {
    /** WebGPU, where the browser has it. */
    WEBGPU,

    /** WebGL2. */
    WEBGL2,
}

/** The library's setup in a browser. */
public object MapLibre {
    private var module: NativeModule? = null

    /**
     * Loads the library, once, before any other call: the build of the TypeScript binding's browser
     * package, `@maplibre/native`, that draws with [backend], by default WebGPU where the browser
     * has it and WebGL2 elsewhere, and the Web Workers that lay out the maps' tiles, [tileWorkers]
     * of them, by default one fewer than the browser's logical processors, from one to four. A later
     * call returns once the first's load does, and fails for another backend. A page that loaded
     * the package with its own `init()` needs no other.
     *
     * The library runs on the thread that loads it, in tasks of its own between the page's or the
     * worker's, and never blocks it: load it in a dedicated Web Worker, so that the map's work
     * doesn't delay the page.
     */
    public suspend fun init(
        backend: WebBackend? = null,
        tileWorkers: Int? = null,
    ) {
        val name =
            when (backend) {
                WebBackend.WEBGPU -> "webgpu"
                WebBackend.WEBGL2 -> "webgl2"
                null -> null
            }
        val options =
            jsObject(
                "backend" to name?.let(::jsString),
                "tileWorkers" to tileWorkers?.let { jsNumber(it.toDouble()) },
            )
        awaitPromise(call { initPackage(options) })
    }

    /** The native module, once the package has loaded it. */
    internal val library: NativeModule
        get() =
            module ?: nativeModule().takeIf(::isLoaded)?.unsafeCast<NativeModule>()?.also { module = it }
                ?: throw InvalidStateException("The library isn't loaded: call MapLibre.init() first.")
}

/** The native module, once the package has loaded it. */
internal val library: NativeModule get() = MapLibre.library

/** Whether [module], the package's native module, holds its functions, as it does once it's loaded. */
private fun isLoaded(module: JsAny): Boolean = js("'objectClose' in module")
