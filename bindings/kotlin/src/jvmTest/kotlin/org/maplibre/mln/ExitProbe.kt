package org.maplibre.mln

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlin.system.exitProcess

/**
 * A program that leaves the library live as the JVM exits, in the way that its first argument
 * names, for [LifetimeTest]. Its second argument is a cache database file that logs as it opens.
 */
internal val exits: kotlin.collections.Map<String, suspend (cache: String) -> Unit> =
    mapOf(
        "live objects and a stream nobody reads" to { cache ->
            background.launch(start = CoroutineStart.UNDISPATCHED) { Logging.messages(LogSeverities.ALL).collect() }
            repeat(8) { Runtime(cachePath = cache) }
        },
        "a call never awaited and work still running" to { cache ->
            val runtime = Runtime(cachePath = cache)
            background.launch(start = CoroutineStart.UNDISPATCHED) {
                runtime.runCacheDatabaseOperation(CacheDatabaseOperation.PACK)
            }
            background.launch(start = CoroutineStart.UNDISPATCHED) { runtime.map(MapMode.STATIC, 16u, 16u) }
        },
        "logs from the library's threads as it exits" to { cache ->
            Logging.setAsyncSeverityMask(LogSeverities.ALL)
            background.launch(start = CoroutineStart.UNDISPATCHED) { Logging.messages(LogSeverities.NONE).collect() }
            repeat(8) { Runtime(cachePath = cache).dispose() }
        },
        "a render session attached" to { _ ->
            Runtime().map(MapMode.CONTINUOUS, 16u, 16u).attachOffscreen(16u, 16u)
        },
    )

private val background = CoroutineScope(Dispatchers.Default)

internal fun main(arguments: Array<String>) {
    runBlocking { exits.getValue(arguments[0])(arguments[1]) }
    exitProcess(0)
}
