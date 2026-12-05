package org.maplibre.mln

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertIs

/** A call that the library completes later suspends until it does, with its value. */
class CompletionTest {
    @Test
    fun aCompletionEndsItsSuspensionWithItsValue() =
        runTest {
            MapLibreRuntime().use { runtime ->
                runtime.map(MapMode.STATIC).use { map ->
                    map.setStyleJson(RED)
                    val style = assertIs<JsonObject>(map.getLoadedStyleJson())
                    assertEquals(1, style.getValue("layers").jsonArray.size)
                }
            }
        }

    @Test
    fun callsRunTogether() =
        runTest {
            MapLibreRuntime().use { runtime ->
                runtime.map(MapMode.STATIC).use { map ->
                    val updates = listOf(RED, WEST_BLUE).map { style -> async { map.setStyleJson(style) } }
                    updates.awaitAll()
                }
            }
        }

    @Test
    fun aCallThatTheLibraryRefusesThrowsAtOnce() =
        runTest {
            val runtime = MapLibreRuntime()
            runtime.release()
            assertFailsWith<InvalidStateException> { runtime.map(MapMode.STATIC) }
        }

    @Test
    fun aCancelledWaitEndsAtOnceAndItsLateCompletionDoesNothing() =
        runTest {
            val completions = mutableListOf<Completion<Int>>()
            val wait = async(start = CoroutineStart.UNDISPATCHED) { awaitCompletion { completions += it } }
            wait.cancel()
            assertFailsWith<CancellationException> { wait.await() }
            completions.single().complete(1)
        }

    @Test
    fun cancellingAWaitLeavesTheCallToGoAhead() =
        runTest {
            val runtime = MapLibreRuntime()
            val release = async(start = CoroutineStart.UNDISPATCHED) { runtime.release() }
            release.cancel()
            // The library may have finished before the cancellation, so the wait's end varies.
            runCatching { release.await() }
            assertFailsWith<InvalidStateException> { runtime.release() }
        }
}
