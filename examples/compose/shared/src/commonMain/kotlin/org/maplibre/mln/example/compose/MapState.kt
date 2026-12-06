package org.maplibre.mln.example.compose

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.launch
import org.maplibre.mln.CameraOptions
import org.maplibre.mln.CameraUpdateMode
import org.maplibre.mln.GestureRecognizer
import org.maplibre.mln.LatLng
import org.maplibre.mln.LogicalExtent
import org.maplibre.mln.MapLibreMap
import org.maplibre.mln.MapLibreRuntime
import org.maplibre.mln.MapMode
import org.maplibre.mln.RuntimeEvent
import org.maplibre.mln.RuntimeEventType
import org.maplibre.mln.RuntimeEvents
import kotlin.coroutines.cancellation.CancellationException

/** What the map is doing, which the app shows over it. */
sealed interface MapStatus {
    data class Loading(
        val message: String,
    ) : MapStatus

    data object Ready : MapStatus

    data class Failed(
        val message: String,
    ) : MapStatus
}

/** A [MapState] that lives as long as the composition that remembers it. */
@Composable
fun rememberMapState(): MapState {
    val scope = rememberCoroutineScope()
    val state = remember(scope) { MapState(scope) }
    DisposableEffect(state) { onDispose(state::close) }
    return state
}

/**
 * The app's map: a runtime with one continuous map, the gesture recognizer that moves the map's
 * camera, and the style catalog to pick the map's style from. [MapView] shows the map, which comes
 * once the runtime has made it. Every member runs on the main thread.
 */
@Stable
class MapState internal constructor(
    private val scope: CoroutineScope,
) : AutoCloseable {
    private val runtime = MapLibreRuntime()

    var map: MapLibreMap? by mutableStateOf(null)
        private set

    var gestures: GestureRecognizer? by mutableStateOf(null)
        private set

    var catalog: StyleCatalog? by mutableStateOf(null)
        private set

    var style: MapStyle? by mutableStateOf(null)
        private set

    var status: MapStatus by mutableStateOf(MapStatus.Loading("Loading the map…"))
        private set

    init {
        launchReporting { start() }
    }

    /** Runs [block] in the state's scope, and shows its failure. */
    private fun launchReporting(
        start: CoroutineStart = CoroutineStart.DEFAULT,
        block: suspend () -> Unit,
    ) = scope.launch(start = start) {
        try {
            block()
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            fail(error.message ?: error.toString())
        }
    }

    private suspend fun start() {
        // A surface gives the map its size once it has one.
        val map =
            runtime.createMap(
                initialExtent = LogicalExtent(1u, 1u, 1.0),
                mapMode = MapMode.CONTINUOUS,
                eventMask = RuntimeEvents.MAP_STYLE_LOADED + RuntimeEvents.MAP_LOADING_FAILED + RuntimeEvents.MAP_RENDER_ERROR,
            )
        // The state holds what it makes before it next suspends, so that a close meanwhile ends it.
        this.map = map
        gestures = map.createGestureRecognizer()
        // Collecting the events registers for them, before the style loads.
        launchReporting(CoroutineStart.UNDISPATCHED) {
            runtime.events().collect { event -> if (event.source == map) onEvent(map, event) }
        }
        map.updateCamera(
            CameraUpdateMode.JUMP,
            CameraOptions(center = LatLng(48.8584, 2.2945), zoom = 15.5, bearing = -30.0, pitch = 55.0),
        )
        val catalog = StyleCatalog.load()
        this.catalog = catalog
        select(catalog.defaultStyle)
    }

    /** Loads [style] into the map. */
    fun select(style: MapStyle) {
        val map = map ?: return
        this.style = style
        status = MapStatus.Loading("Loading ${style.name}…")
        launchReporting { map.load(style) }
    }

    private suspend fun onEvent(
        map: MapLibreMap,
        event: RuntimeEvent,
    ) {
        when (event.eventType) {
            RuntimeEventType.MAP_STYLE_LOADED -> {
                status = MapStatus.Ready
                val terrain = style?.terrain ?: return
                // A failed edit leaves the style as it loaded, and the events coming.
                try {
                    map.addTerrain(terrain)
                } catch (error: CancellationException) {
                    throw error
                } catch (error: Exception) {
                    fail("Couldn't add the terrain: ${error.message}")
                }
            }

            RuntimeEventType.MAP_LOADING_FAILED, RuntimeEventType.MAP_RENDER_ERROR -> {
                fail(event.message ?: "The map failed to load.")
            }

            else -> {}
        }
    }

    /** Shows [message] in place of the map's progress, until the next style loads. */
    fun fail(message: String) {
        status = MapStatus.Failed(message)
    }

    /** Ends the map and its runtime, whose teardown finishes in the background. */
    override fun close() {
        gestures?.close()
        map?.close()
        runtime.close()
    }
}
