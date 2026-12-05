package org.maplibre.mln

import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.TestResult
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNotEquals
import kotlin.test.assertTrue

/** The library calls a runtime's callbacks on its own threads, and takes what they return. */
class CallbackTest {
    /** Runs [body] as a test where the library's threads call back, and skips it elsewhere. */
    private fun withLibraryThreads(body: suspend TestScope.() -> Unit): TestResult =
        runTest {
            if (callbacksRunOnLibraryThreads) body() else skip("the library has no threads that call back here")
        }

    @Test
    fun aCallbackThatTheLibraryWouldWaitForIsRefusedWhereNoThreadCanRunIt() =
        runTest {
            if (callbacksRunOnLibraryThreads) return@runTest skip("the library's threads call back here")
            MapLibreRuntime().use { runtime ->
                assertFailsWith<UnsupportedException> { runtime.setResourceTransform { _, url -> url } }
                assertFailsWith<UnsupportedException> { runtime.setHttpHeaderTransform { _, _ -> emptyList() } }
            }
        }

    /** Loads [url] as a map's style, and returns whether it loaded. */
    private suspend fun MapLibreRuntime.loads(url: String): Boolean =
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
        withLibraryThreads {
            val test = currentThread()
            val threads = Recorder<Any?>()
            StyleServer().use { server ->
                MapLibreRuntime().use { runtime ->
                    runtime.setResourceTransform { kind, url ->
                        threads.add(currentThread())
                        if (kind == ResourceKind.STYLE) url.replace("/style", "/moved") else null
                    }
                    assertTrue(runtime.loads(server.url("/style")))
                    assertEquals(listOf("/moved"), server.requests.map { it.first })
                    assertTrue(threads.items.isNotEmpty())
                    threads.items.forEach { assertNotEquals(test, it) }
                }
            }
        }

    @Test
    fun aHeaderTransformAddsHeadersToARequest() =
        withLibraryThreads {
            StyleServer().use { server ->
                MapLibreRuntime().use { runtime ->
                    runtime.setHttpHeaderTransform { _, _ -> listOf(HttpHeader("X-Test", "added")) }
                    assertTrue(runtime.loads(server.url("/moved")))
                    assertEquals(listOf("/moved" to "added"), server.requests)
                }
            }
        }

    @Test
    fun aCallbackThatThrowsLeavesTheRequestAsItWas() =
        withLibraryThreads {
            StyleServer().use { server ->
                MapLibreRuntime().use { runtime ->
                    runtime.setResourceTransform { _, _ -> throw IllegalStateException("a transform's own failure") }
                    runtime.setHttpHeaderTransform { _, _ -> throw IllegalStateException("a transform's own failure") }
                    assertTrue(runtime.loads(server.url("/moved")))
                    assertEquals(listOf("/moved" to null), server.requests)
                }
            }
        }
}
