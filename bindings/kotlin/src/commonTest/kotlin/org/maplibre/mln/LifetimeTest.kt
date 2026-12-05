package org.maplibre.mln

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** An object lives until its owner closes it or drops it, and the process can exit while any do. */
class LifetimeTest {
    @Test
    fun anObjectThatItsOwnerDropsIsDisposed() =
        runTest {
            val runtime = MapLibreRuntime()
            // On a dispatcher of its own, as the test's scheduler can keep the last value that it
            // resumed with.
            withContext(Dispatchers.Default) { abandonMap(runtime) }
            // A runtime refuses its release while it has a map, so it releases once the collector
            // finds the dropped map and the binding disposes it, which finishes in the background.
            var released = false
            for (attempt in 1..1000) {
                collectGarbage()
                released =
                    withContext(Dispatchers.Default) {
                        try {
                            runtime.release()
                            true
                        } catch (_: InvalidStateException) {
                            false
                        }
                    }
                if (released) break
            }
            assertTrue(released)
        }

    @Test
    fun aRuntimeWithALiveMapRefusesItsRelease() =
        runTest {
            MapLibreRuntime().use { runtime ->
                runtime.map(MapMode.STATIC).use {
                    assertFailsWith<InvalidStateException> { runtime.release() }
                }
            }
        }

    @Test
    fun theProcessExitsWithTheLibraryLive() {
        for (name in exits.keys) {
            val cache = temporaryFile("not a database".repeat(100)) ?: return skip("this platform has no files")
            try {
                val (status, errors) =
                    runExitProbe(name, cache) ?: return skip("this platform starts no process of its own")
                assertEquals(0, status, "$name: $errors")
                assertFalse(errors.contains("Exception"), "$name: $errors")
            } finally {
                deleteFile(cache)
            }
        }
    }

    /** Creates a map of [runtime]'s that nothing holds once this returns. */
    private suspend fun abandonMap(runtime: MapLibreRuntime) {
        runtime.map(MapMode.STATIC)
    }
}
