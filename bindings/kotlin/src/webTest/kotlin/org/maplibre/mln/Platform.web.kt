package org.maplibre.mln

import kotlin.js.JsAny

// The browser, where the suite runs in a page of headless Chromium that Karma serves, with the
// library loaded before the first test (karma.config.d/maplibre.js).

actual class StyleServer actual constructor() : AutoCloseable {
    init {
        throw UnsupportedOperationException("A browser starts no server.")
    }

    actual val requests: List<Pair<String, String?>> get() = emptyList()

    actual fun url(path: String): String = path

    actual override fun close() {}
}

actual val callbacksRunOnLibraryThreads: Boolean = false

/** The browser's one thread. */
actual fun currentThread(): Any? = null

// Chromium exposes its collector with --js-flags=--expose-gc, as Karma launches it.
actual fun collectGarbage() {
    js("globalThis.gc()")
}

actual fun temporaryFile(text: String): String? = null

actual fun deleteFile(path: String) {}

actual fun runExitProbe(
    name: String,
    cache: String,
): Pair<Int, String>? = null

/** A browser loads no shared library. */
actual fun dynamicTestPlugin(): String? = null

actual fun canvas(
    width: UInt,
    height: UInt,
): WebObject? = offscreenCanvas(width.toInt(), height.toInt()).asWebObject()

actual fun readCanvas(
    canvas: WebObject,
    width: UInt,
    height: UInt,
): PremultipliedRgba8Image {
    val pixels = canvasPixels(canvas, width.toInt(), height.toInt()).asBytes()
    return PremultipliedRgba8Image(width, height, width * 4u, pixels)
}

private fun offscreenCanvas(
    width: Int,
    height: Int,
): JsAny = js("new OffscreenCanvas(width, height)")

// The canvas's frame, which a WebGPU canvas holds only until it presents, drawn into a 2D context's.
// The map's pixels are opaque, so their premultiplied values are these.
private fun canvasPixels(
    canvas: JsAny,
    width: Int,
    height: Int,
): JsAny =
    js(
        """(() => {
            const context = new OffscreenCanvas(width, height).getContext("2d");
            context.drawImage(canvas.transferToImageBitmap(), 0, 0);
            return new Uint8Array(context.getImageData(0, 0, width, height).data.buffer);
        })()""",
    )
