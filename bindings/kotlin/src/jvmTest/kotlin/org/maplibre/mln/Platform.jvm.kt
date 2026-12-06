package org.maplibre.mln

import com.sun.net.httpserver.HttpServer
import java.io.File
import java.net.InetAddress
import java.net.InetSocketAddress
import java.nio.file.Files
import java.util.concurrent.ConcurrentLinkedQueue

actual class StyleServer actual constructor() : AutoCloseable {
    private val received = ConcurrentLinkedQueue<Pair<String, String?>>()
    private val server = HttpServer.create(InetSocketAddress(InetAddress.getLoopbackAddress(), 0), 0)

    init {
        server.createContext("/") { exchange ->
            exchange.use {
                received += it.requestURI.path to it.requestHeaders.getFirst("X-Test")
                val body = if (it.requestURI.path == "/moved") RED.toString().toByteArray() else null
                it.sendResponseHeaders(if (body == null) 404 else 200, body?.size?.toLong() ?: -1)
                body?.let { bytes -> it.responseBody.write(bytes) }
            }
        }
        server.start()
    }

    actual val requests: List<Pair<String, String?>> get() = received.toList()

    actual fun url(path: String): String = "http://127.0.0.1:${server.address.port}$path"

    actual override fun close() {
        server.stop(0)
    }
}

actual val callbacksRunOnLibraryThreads: Boolean = true

actual fun currentThread(): Any? = Thread.currentThread()

actual fun collectGarbage() {
    System.gc()
}

actual fun temporaryFile(text: String): String? =
    Files
        .createTempFile("mln-kotlin", ".tmp")
        .toFile()
        .also { it.writeText(text) }
        .path

actual fun deleteFile(path: String) {
    File(path).delete()
}

actual fun runExitProbe(
    name: String,
    cache: String,
): Pair<Int, String>? {
    val java = File(System.getProperty("java.home"), "bin/java").path
    val library = System.getProperty("maplibre.mln.library").orEmpty()
    val process =
        ProcessBuilder(
            java,
            "--enable-native-access=ALL-UNNAMED",
            "-Dmaplibre.mln.library=$library",
            "-cp",
            System.getProperty("java.class.path"),
            "org.maplibre.mln.ExitProbeKt",
            name,
            cache,
        ).redirectOutput(ProcessBuilder.Redirect.DISCARD)
            .start()
    val errors = process.errorStream.bufferedReader().readText()
    return process.waitFor() to errors
}

actual fun dynamicTestPlugin(): String? =
    checkNotNull(System.getenv("MLN_DYNAMIC_TEST_PLUGIN")) {
        "MLN_DYNAMIC_TEST_PLUGIN names no dynamic_test_plugin library: run the suite with `mise run kotlin:test`."
    }

actual fun canvas(
    width: UInt,
    height: UInt,
): WebObject? = null

actual fun readCanvas(
    canvas: WebObject,
    width: UInt,
    height: UInt,
): PremultipliedRgba8Image = throw UnsupportedOperationException("Only a browser has canvases.")
