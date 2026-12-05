package org.maplibre.mln

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.launch

/**
 * The ways that a program leaves the library live as its process exits, which [LifetimeTest] runs
 * each in a process of its own, by name. Each takes a cache database file that logs as it opens.
 */
internal val exits: Map<String, suspend (cache: String) -> Unit> =
    mapOf(
        "live objects and a stream nobody reads" to { cache ->
            background.launch(start = CoroutineStart.UNDISPATCHED) { Logging.messages(LogSeverities.ALL).collect() }
            repeat(8) { MapLibreRuntime(cachePath = cache) }
        },
        "a call never awaited and work still running" to { cache ->
            val runtime = MapLibreRuntime(cachePath = cache)
            background.launch(start = CoroutineStart.UNDISPATCHED) {
                runtime.runCacheDatabaseOperation(CacheDatabaseOperation.PACK)
            }
            background.launch(start = CoroutineStart.UNDISPATCHED) { runtime.map(MapMode.STATIC, 16u, 16u) }
        },
        "logs from the library's threads as it exits" to { cache ->
            Logging.setAsyncSeverityMask(LogSeverities.ALL)
            background.launch(start = CoroutineStart.UNDISPATCHED) { Logging.messages(LogSeverities.NONE).collect() }
            repeat(8) { MapLibreRuntime(cachePath = cache).close() }
        },
        "a render session attached" to { _ ->
            MapLibreRuntime().map(MapMode.CONTINUOUS, 16u, 16u).attachOffscreen(16u, 16u)
        },
    )

private val background = CoroutineScope(Dispatchers.Default)
