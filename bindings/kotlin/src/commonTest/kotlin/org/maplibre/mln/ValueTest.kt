package org.maplibre.mln

import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** The public values cross to the library and back as they were. */
class ValueTest {
    @Test
    fun aCoordinateRoundTripsThroughItsProjection() {
        val coordinates = listOf(LatLng(0.0, 0.0), LatLng(37.8, -122.4), LatLng(-33.9, 151.2))
        for (coordinate in coordinates) {
            val back = Projection.unprojectMeters(Projection.projectLatLng(coordinate))
            assertTrue(abs(back.latitude - coordinate.latitude) < 1e-9, "$coordinate")
            assertTrue(abs(back.longitude - coordinate.longitude) < 1e-9, "$coordinate")
        }
    }

    @Test
    fun flagsCombineAsSets() {
        val both = RuntimeEvents.MAP_STYLE_LOADED + RuntimeEvents.MAP_LOADING_STARTED
        assertTrue(RuntimeEvents.MAP_STYLE_LOADED in both)
        assertFalse(RuntimeEvents.MAP_STYLE_LOADED in both - RuntimeEvents.MAP_STYLE_LOADED)
        assertTrue(RuntimeEvents.NONE in both)
    }

    @Test
    fun aNetworkModeRoundTripsThroughTheLibrary() {
        val before = MapLibreRuntime.getNetworkMode()
        try {
            for (mode in NetworkMode.entries) {
                MapLibreRuntime.setNetworkMode(mode)
                assertEquals(mode, MapLibreRuntime.getNetworkMode())
            }
            MapLibreRuntime.setNetworkMode(NetworkMode.OFFLINE)
            assertEquals(NetworkStatus.OFFLINE, MapLibreRuntime.getNetworkStatus())
        } finally {
            MapLibreRuntime.setNetworkMode(before)
        }
    }

    @Test
    fun aMapsSnapshotHoldsItsExtent() =
        runTest {
            MapLibreRuntime().use { runtime ->
                runtime.map(MapMode.STATIC, 48u, 24u).use { map ->
                    assertEquals(LogicalExtent(48u, 24u, 1.0), map.getSnapshot().view.extent)
                }
            }
        }

    @Test
    fun aWakeHoldsOneSignalUntilACollectorTakesIt() =
        runTest {
            val wake = Wake()
            wake.signal()
            wake.signal()
            wake.signals.first()
            val next = async(start = CoroutineStart.UNDISPATCHED) { wake.signals.first() }
            testScheduler.runCurrent()
            assertFalse(next.isCompleted)
            wake.signal()
            next.await()
        }
}
