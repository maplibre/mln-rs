package org.maplibre.mln

import kotlinx.atomicfu.locks.SynchronizedObject
import kotlinx.atomicfu.locks.synchronized
import kotlinx.cinterop.ByteVar
import kotlinx.cinterop.CPointer
import kotlinx.cinterop.CPointerVar
import kotlinx.cinterop.UByteVar
import kotlinx.cinterop.addressOf
import kotlinx.cinterop.alloc
import kotlinx.cinterop.allocArray
import kotlinx.cinterop.convert
import kotlinx.cinterop.get
import kotlinx.cinterop.memScoped
import kotlinx.cinterop.pointed
import kotlinx.cinterop.ptr
import kotlinx.cinterop.reinterpret
import kotlinx.cinterop.set
import kotlinx.cinterop.sizeOf
import kotlinx.cinterop.toKString
import kotlinx.cinterop.usePinned
import kotlinx.cinterop.value
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.IO
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import platform.posix.O_RDONLY
import platform.posix.SOCK_STREAM
import platform.posix.accept
import platform.posix.addrinfo
import platform.posix.bind
import platform.posix.close
import platform.posix.connect
import platform.posix.freeaddrinfo
import platform.posix.getaddrinfo
import platform.posix.getenv
import platform.posix.getsockname
import platform.posix.listen
import platform.posix.mkstemp
import platform.posix.open
import platform.posix.pthread_self
import platform.posix.read
import platform.posix.recv
import platform.posix.send
import platform.posix.sockaddr
import platform.posix.sockaddr_storage
import platform.posix.socket
import platform.posix.socklen_t
import platform.posix.socklen_tVar
import platform.posix.unlink
import platform.posix.write
import kotlin.concurrent.Volatile
import kotlin.native.runtime.GC

/**
 * A server over POSIX sockets, which serves one connection at a time on a thread of its own, and
 * closes each one after its response.
 */
actual class StyleServer actual constructor() : AutoCloseable {
    private val lock = SynchronizedObject()
    private val received = mutableListOf<Pair<String, String?>>()
    private val listener: Int
    private val port: Int

    @Volatile
    private var closing = false
    private val serving: Job

    init {
        listener = loopback(0) { socket, address, length -> bind(socket, address, length) }
        check(listen(listener, 16) == 0) { "The server can't listen." }
        port =
            memScoped {
                val bound = alloc<sockaddr_storage>()
                val length = alloc<socklen_tVar>()
                length.value = sizeOfStorage.convert()
                check(getsockname(listener, bound.ptr.reinterpret(), length.ptr) == 0) { "The server has no port." }
                // A sockaddr_in's port, in network order, follows its two bytes of family.
                val bytes = bound.ptr.reinterpret<UByteVar>()
                (bytes[2].toInt() shl 8) or bytes[3].toInt()
            }
        serving =
            CoroutineScope(Dispatchers.IO).launch {
                while (true) {
                    val client = accept(listener, null, null)
                    if (closing) {
                        if (client >= 0) close(client)
                        break
                    }
                    if (client >= 0) serve(client)
                }
            }
    }

    actual val requests: List<Pair<String, String?>> get() = synchronized(lock) { received.toList() }

    actual fun url(path: String): String = "http://127.0.0.1:$port$path"

    actual override fun close() {
        closing = true
        // A connection of its own wakes the thread that waits for one.
        close(loopback(port) { socket, address, length -> connect(socket, address, length) })
        runBlocking { serving.join() }
        close(listener)
    }

    /** Answers the request of connection [client], and closes it. */
    private fun serve(client: Int) {
        val request = StringBuilder()
        val buffer = ByteArray(4096)
        while (!request.contains("\r\n\r\n")) {
            val read = buffer.usePinned { recv(client, it.addressOf(0), buffer.size.convert(), 0) }
            if (read <= 0) break
            request.append(buffer.decodeToString(0, read.toInt()))
        }
        val lines = request.lines()
        val path = lines.first().split(" ").getOrElse(1) { "" }
        val header =
            lines
                .drop(1)
                .firstOrNull { it.startsWith("X-Test:", ignoreCase = true) }
                ?.substringAfter(":")
                ?.trim()
        synchronized(lock) { received += path to header }
        val body = if (path == "/moved") RED.toString() else ""
        val status = if (path == "/moved") "200 OK" else "404 Not Found"
        val response =
            "HTTP/1.1 $status\r\nContent-Length: ${body.encodeToByteArray().size}\r\nConnection: close\r\n\r\n$body"
                .encodeToByteArray()
        response.usePinned { send(client, it.addressOf(0), response.size.convert(), 0) }
        close(client)
    }

    private companion object {
        val sizeOfStorage: Int = sizeOf<sockaddr_storage>().toInt()
    }
}

/**
 * A new TCP socket that [use] binds or connects to [port] on the loopback interface, given the
 * port's address there, and that fails unless [use] returns 0.
 */
private fun loopback(
    port: Int,
    use: (socket: Int, address: CPointer<sockaddr>?, length: socklen_t) -> Int,
): Int =
    memScoped {
        val found = alloc<CPointerVar<addrinfo>>()
        check(getaddrinfo("127.0.0.1", port.toString(), null, found.ptr) == 0) { "The loopback has no address." }
        try {
            var info = found.value
            while (info != null && info.pointed.ai_socktype != SOCK_STREAM) info = info.pointed.ai_next
            val address = checkNotNull(info) { "The loopback has no stream address." }.pointed
            val socket = socket(address.ai_family, SOCK_STREAM, 0)
            check(socket >= 0) { "No socket." }
            check(use(socket, address.ai_addr, address.ai_addrlen) == 0) { "The socket can't reach port $port." }
            socket
        } finally {
            freeaddrinfo(found.value)
        }
    }

actual val callbacksRunOnLibraryThreads: Boolean = true

actual fun currentThread(): Any? = pthread_self()

actual fun collectGarbage() {
    GC.collect()
}

actual fun temporaryFile(text: String): String? =
    memScoped {
        val directory = getenv("TMPDIR")?.toKString()?.trimEnd('/') ?: "/tmp"
        val template = "$directory/mln-kotlin-XXXXXX".encodeToByteArray() + 0
        val path = allocArray<ByteVar>(template.size)
        template.forEachIndexed { index, byte -> path[index] = byte }
        val file = mkstemp(path)
        check(file >= 0) { "No temporary file." }
        val bytes = text.encodeToByteArray()
        if (bytes.isNotEmpty()) bytes.usePinned { write(file, it.addressOf(0), bytes.size.convert()) }
        close(file)
        path.toKString()
    }

actual fun deleteFile(path: String) {
    unlink(path)
}

/** The text of the file at [path]. */
fun readFile(path: String): String {
    val file = open(path, O_RDONLY)
    check(file >= 0) { "No file at $path." }
    val text = StringBuilder()
    val buffer = ByteArray(4096)
    try {
        while (true) {
            val read = buffer.usePinned { read(file, it.addressOf(0), buffer.size.convert()) }
            if (read <= 0) break
            text.append(buffer.decodeToString(0, read.toInt()))
        }
    } finally {
        close(file)
    }
    return text.toString()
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
