package org.maplibre.mln

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlin.test.AfterTest
import kotlin.test.BeforeTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertIs

/** The library's own streams keep the contracts of a stream callback's flow. */
class LibraryStreamTest {
    /** Logs every message on the thread that logs it, so that a stream has it by the time the call that logs it returns. */
    @BeforeTest
    fun logSynchronously() = Logging.setAsyncSeverityMask(LogSeverities.NONE)

    @AfterTest
    fun restoreLogging() {
        Logging.clearCallback()
        Logging.setAsyncSeverityMask(LogSeverities.DEFAULT)
    }

    /** Opens the cache database file at [path], which isn't a database, which the runtime logs about. */
    private suspend fun openCorruptCache(path: String) {
        MapLibreRuntime(cachePath = path).use { runtime ->
            runtime.runCacheDatabaseOperation(CacheDatabaseOperation.PACK)
            runtime.release()
        }
    }

    @Test
    fun endingAReplacedLogStreamKeepsItsReplacement() =
        runTest {
            val path = temporaryFile("not a database".repeat(100)) ?: return@runTest skip("this platform has no files")
            try {
                val replaced = async(start = CoroutineStart.UNDISPATCHED) { Logging.messages(LogSeverities.NONE).toList() }
                val replacement =
                    async(start = CoroutineStart.UNDISPATCHED) {
                        Logging.messages(LogSeverities.NONE).first { it.event == LogEvent.DATABASE }
                    }
                // The replacement's registration ends the replaced stream, whose end revokes nothing.
                assertEquals(emptyList(), replaced.await())
                openCorruptCache(path)
                assertEquals(LogSeverity.ERROR, replacement.await().severity)
            } finally {
                deleteFile(path)
            }
        }

    @Test
    fun aFullRuntimeEventStreamEndsWithAnOverflowAfterItsItems() =
        runTest {
            val gate = CompletableDeferred<Unit>()
            val received = mutableListOf<RuntimeEvent>()
            MapLibreRuntime().use { runtime ->
                val error =
                    async(start = CoroutineStart.UNDISPATCHED) {
                        var caught: Throwable? = null
                        runtime
                            .events()
                            .catch { caught = it }
                            .collect {
                                received += it
                                // The collector holds its first item until every style has loaded.
                                gate.await()
                            }
                        caught
                    }
                runtime
                    .createMap(
                        initialExtent = LogicalExtent(64u, 32u, 1.0),
                        mapMode = MapMode.STATIC,
                        eventMask = RuntimeEvents.MAP_STYLE_LOADED,
                    ).use { map ->
                        // Runtime events can't drop items: each style that loads sends one.
                        for (index in 0 until 1100) {
                            map.setStyleJson(Json.parseToJsonElement("""{"version":8,"name":"$index","sources":{},"layers":[]}"""))
                        }
                        map.release()
                    }
                runtime.release()
                gate.complete(Unit)
                assertIs<StreamOverflowException>(error.await())
            }
            // The item that the collector held, and the 1024 that the stream held.
            assertEquals(1025, received.size)
        }

    @Test
    fun aRegistrationThatTheLibraryRefusesEndsTheStreamWithItsError() =
        runTest {
            val runtime = MapLibreRuntime()
            runtime.release()
            assertFailsWith<InvalidStateException> { runtime.events().toList() }
        }
}
