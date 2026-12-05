package org.maplibre.mln

import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.runTest
import java.io.File
import java.nio.file.Files
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** An object lives until its owner closes it or drops it, and the JVM can exit while any do. */
class LifetimeTest {
    // runBlocking, not runTest, whose scheduler can keep the last value that it resumed with.
    @Test
    fun anObjectThatItsOwnerDropsIsDisposed() {
        val runtime = Runtime()
        runBlocking { abandonMap(runtime) }
        // A runtime refuses its release while it has a map, so it releases once the collector
        // finds the dropped map and the binding disposes it, which finishes in the background.
        var released = false
        for (attempt in 1..1000) {
            System.gc()
            released =
                try {
                    runBlocking { runtime.release() }
                    true
                } catch (_: InvalidStateException) {
                    false
                }
            if (released) break
        }
        assertTrue(released)
    }

    @Test
    fun aRuntimeWithALiveMapRefusesItsRelease() =
        runTest {
            Runtime().use { runtime ->
                runtime.map(MapMode.STATIC).use {
                    assertFailsWith<InvalidStateException> { runtime.release() }
                }
            }
        }

    @Test
    fun theJvmExitsWithTheLibraryLive() {
        val java = File(System.getProperty("java.home"), "bin/java").path
        val library = System.getProperty("maplibre.mln.library").orEmpty()
        for (name in exits.keys) {
            val cache = Files.createTempFile("mln-kotlin-exit", ".db").toFile()
            try {
                cache.writeText("not a database".repeat(100))
                val process =
                    ProcessBuilder(
                        java,
                        "--enable-native-access=ALL-UNNAMED",
                        "-Dmaplibre.mln.library=$library",
                        "-cp",
                        System.getProperty("java.class.path"),
                        "org.maplibre.mln.ExitProbeKt",
                        name,
                        cache.path,
                    ).redirectOutput(ProcessBuilder.Redirect.DISCARD)
                        .start()
                val errors = process.errorStream.bufferedReader().readText()
                assertEquals(0, process.waitFor(), "$name: $errors")
                assertFalse(errors.contains("Exception"), "$name: $errors")
            } finally {
                cache.delete()
            }
        }
    }

    /** Creates a map of [runtime]'s that nothing holds once this returns. */
    private suspend fun abandonMap(runtime: Runtime) {
        runtime.map(MapMode.STATIC)
    }
}
