package org.maplibre.mln

import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.ConcurrentLinkedQueue

/**
 * Android has no `com.sun.net.httpserver`: the server reads each request off its socket, on IPv4
 * loopback, where Android's loopback address is IPv6's.
 */
actual class StyleServer actual constructor() : AutoCloseable {
    private val received = ConcurrentLinkedQueue<Pair<String, String?>>()
    private val server = ServerSocket(0, 0, InetAddress.getByName("127.0.0.1"))

    init {
        val thread = Thread(::serve, "style-server")
        thread.isDaemon = true
        thread.start()
    }

    private fun serve() {
        while (!server.isClosed) {
            val socket =
                try {
                    server.accept()
                } catch (_: java.io.IOException) {
                    return
                }
            socket.use(::answer)
        }
    }

    private fun answer(socket: Socket) {
        val reader = socket.getInputStream().bufferedReader()
        val path = reader.readLine()?.split(' ')?.getOrNull(1) ?: return
        var test: String? = null
        while (true) {
            val line = reader.readLine() ?: break
            if (line.isEmpty()) break
            val (name, value) = line.split(':', limit = 2).let { it[0] to it.getOrNull(1)?.trim() }
            if (name.equals("X-Test", ignoreCase = true)) test = value
        }
        received += path to test
        val body = if (path == "/moved") RED.toString().toByteArray() else null
        val status = if (body == null) "404 Not Found" else "200 OK"
        val head = "HTTP/1.1 $status\r\nContent-Length: ${body?.size ?: 0}\r\nConnection: close\r\n\r\n"
        socket.getOutputStream().apply {
            write(head.toByteArray())
            body?.let(::write)
            flush()
        }
    }

    actual val requests: List<Pair<String, String?>> get() = received.toList()

    actual fun url(path: String): String = "http://127.0.0.1:${server.localPort}$path"

    actual override fun close() {
        server.close()
    }
}

actual val callbacksRunOnLibraryThreads: Boolean = true

actual fun currentThread(): Any? = Thread.currentThread()

actual fun collectGarbage() {
    System.gc()
}

actual fun temporaryFile(text: String): String? =
    File
        .createTempFile("mln-kotlin", ".tmp")
        .also { it.writeText(text) }
        .path

actual fun deleteFile(path: String) {
    File(path).delete()
}

/** An app's process can't start another of its own. */
actual fun runExitProbe(
    name: String,
    cache: String,
): Pair<Int, String>? = null

/** The suite's app packages no test plugin. */
actual fun dynamicTestPlugin(): String? = null

actual fun canvas(
    width: UInt,
    height: UInt,
): WebObject? = null

actual fun readCanvas(
    canvas: WebObject,
    width: UInt,
    height: UInt,
): PremultipliedRgba8Image = throw UnsupportedOperationException("Only a browser has canvases.")
