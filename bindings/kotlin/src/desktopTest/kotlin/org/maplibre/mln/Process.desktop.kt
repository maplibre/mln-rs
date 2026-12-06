package org.maplibre.mln

import kotlinx.cinterop.toKString
import platform.posix.getenv
import platform.posix.system

actual fun runExitProbe(
    name: String,
    cache: String,
): Pair<Int, String>? {
    // The probe, which the build links from the tests, as `main` of ExitProbe.kt.
    val probe = checkNotNull(getenv("MLN_KOTLIN_EXIT_PROBE")?.toKString()) { "MLN_KOTLIN_EXIT_PROBE names no probe." }
    val errors = checkNotNull(temporaryFile("")) { "A desktop has files." }
    try {
        val command = listOf(probe, name, cache).joinToString(" ") { quoted(it) }
        val status = system("$command >/dev/null 2>${quoted(errors)}")
        // The shell's wait status, whose second byte is its exit status: the probe's, or 128 and
        // the signal that ended it.
        return (status shr 8 and 0xff) to readFile(errors)
    } finally {
        deleteFile(errors)
    }
}

actual fun dynamicTestPlugin(): String? =
    checkNotNull(getenv("MLN_DYNAMIC_TEST_PLUGIN")?.toKString()) {
        "MLN_DYNAMIC_TEST_PLUGIN names no dynamic_test_plugin library: run the suite with `mise run kotlin:test`."
    }

/** [word] as one word of the shell's, in single quotes. */
private fun quoted(word: String): String = "'" + word.replace("'", "'\\''") + "'"
