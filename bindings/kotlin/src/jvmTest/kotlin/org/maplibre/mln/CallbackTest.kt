package org.maplibre.mln

import com.sun.net.httpserver.HttpServer
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import java.net.InetAddress
import java.net.InetSocketAddress
import java.util.concurrent.ConcurrentLinkedQueue
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotEquals
import kotlin.test.assertTrue

/** The library calls a runtime's callbacks on its own threads, and takes what they return. */
class CallbackTest {
    /** A server of [RED] at `/moved`, which notes each request's path and its `X-Test` header. */
    private class StyleServer : AutoCloseable {
        val requests = ConcurrentLinkedQueue<Pair<String, String?>>()
        private val server = HttpServer.create(InetSocketAddress(InetAddress.getLoopbackAddress(), 0), 0)

        init {
            server.createContext("/") { exchange ->
                exchange.use {
                    requests += it.requestURI.path to it.requestHeaders.getFirst("X-Test")
                    val body = if (it.requestURI.path == "/moved") RED.toString().toByteArray() else null
                    it.sendResponseHeaders(if (body == null) 404 else 200, body?.size?.toLong() ?: -1)
                    body?.let { bytes -> it.responseBody.write(bytes) }
                }
            }
            server.start()
        }

        fun url(path: String): String = "http://127.0.0.1:${server.address.port}$path"

        override fun close() {
            server.stop(0)
        }
    }

    /** Loads [url] as a map's style, and returns whether it loaded. */
    private suspend fun Runtime.loads(url: String): Boolean =
        coroutineScope {
            val outcome =
                async(start = CoroutineStart.UNDISPATCHED) {
                    events().first {
                        it.eventType == RuntimeEventType.MAP_STYLE_LOADED || it.eventType == RuntimeEventType.MAP_LOADING_FAILED
                    }
                }
            createMap(
                initialExtent = LogicalExtent(16u, 16u, 1.0),
                mapMode = MapMode.STATIC,
                eventMask = RuntimeEvents.MAP_STYLE_LOADED + RuntimeEvents.MAP_LOADING_FAILED,
            ).use { map ->
                map.setStyleUrl(url)
                outcome.await().eventType == RuntimeEventType.MAP_STYLE_LOADED
            }
        }

    @Test
    fun aResourceTransformRewritesARequestOnALibraryThread() =
        runTest {
            val test = Thread.currentThread()
            val threads = ConcurrentLinkedQueue<Thread>()
            StyleServer().use { server ->
                Runtime().use { runtime ->
                    runtime.setResourceTransform { kind, url ->
                        threads += Thread.currentThread()
                        if (kind == ResourceKind.STYLE) url.replace("/style", "/moved") else null
                    }
                    assertTrue(runtime.loads(server.url("/style")))
                    assertEquals(listOf("/moved"), server.requests.map { it.first })
                    assertTrue(threads.isNotEmpty())
                    threads.forEach { assertNotEquals(test, it) }
                }
            }
        }

    @Test
    fun aHeaderTransformAddsHeadersToARequest() =
        runTest {
            StyleServer().use { server ->
                Runtime().use { runtime ->
                    runtime.setHttpHeaderTransform { _, _ -> listOf(HttpHeader("X-Test", "added")) }
                    assertTrue(runtime.loads(server.url("/moved")))
                    assertEquals(listOf("/moved" to "added"), server.requests.toList())
                }
            }
        }

    @Test
    fun aCallbackThatThrowsLeavesTheRequestAsItWas() =
        runTest {
            StyleServer().use { server ->
                Runtime().use { runtime ->
                    runtime.setResourceTransform { _, _ -> throw IllegalStateException("a transform's own failure") }
                    runtime.setHttpHeaderTransform { _, _ -> throw IllegalStateException("a transform's own failure") }
                    assertTrue(runtime.loads(server.url("/moved")))
                    assertEquals(listOf("/moved" to null), server.requests.toList())
                }
            }
        }
}
