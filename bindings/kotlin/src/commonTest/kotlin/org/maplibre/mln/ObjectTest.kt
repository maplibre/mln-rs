package org.maplibre.mln

import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import kotlin.test.Test
import kotlin.test.assertFailsWith
import kotlin.test.assertSame
import kotlin.test.assertTrue

/** An object owns its handle until its teardown, which happens once. */
class ObjectTest {
    @Test
    fun aReleasedObjectRefusesCalls() =
        runTest {
            val runtime = MapLibreRuntime()
            runtime.release()
            val thrown = assertFailsWith<InvalidStateException> { runtime.release() }
            assertTrue(thrown.message.orEmpty().contains("released"))
        }

    @Test
    fun afterATeardownClosingDoesNothing() =
        runTest {
            val runtime = MapLibreRuntime()
            runtime.release()
            runtime.close()
            runtime.close()
        }

    @Test
    fun useDisposesTheObject() =
        runTest {
            val runtime = MapLibreRuntime().use { it }
            assertFailsWith<InvalidStateException> { runtime.release() }
        }

    @Test
    fun closingASinglePhaseObjectTwiceDoesNothing() {
        val expression = StyleExpression(JsonArray(listOf(JsonPrimitive("zoom"))))
        expression.close()
        expression.close()
    }

    @Test
    fun anObjectThatTheLibraryHandsBackIsTheOneItsOwnerHolds() =
        runTest {
            MapLibreRuntime().use { runtime ->
                val loaded =
                    async(start = CoroutineStart.UNDISPATCHED) {
                        runtime.events().first { it.eventType == RuntimeEventType.MAP_STYLE_LOADED }
                    }
                runtime
                    .createMap(
                        initialExtent = LogicalExtent(64u, 32u, 1.0),
                        mapMode = MapMode.STATIC,
                        eventMask = RuntimeEvents.MAP_STYLE_LOADED,
                    ).use { map ->
                        map.setStyleJson(RED)
                        assertSame(map, loaded.await().source)
                    }
            }
        }
}
