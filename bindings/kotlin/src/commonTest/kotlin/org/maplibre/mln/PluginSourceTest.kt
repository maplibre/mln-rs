package org.maplibre.mln

import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/** A plugin source type's tiles come from the collector of its registration's tile requests. */
class PluginSourceTest {
    private val style =
        Json.parseToJsonElement(
            """
            {
              "version": 8,
              "sources": {"plugin": {"type": "test-tiles"}},
              "layers": [
                {"id": "bg", "type": "background", "paint": {"background-color": "red"}},
                {"id": "fill", "type": "fill", "source": "plugin", "paint": {"fill-color": "blue", "fill-antialias": false}}
              ]
            }
            """,
        )

    private val world =
        Json.parseToJsonElement(
            """
            {
              "type": "Polygon",
              "coordinates": [[[-180, -85], [180, -85], [180, 85], [-180, 85], [-180, -85]]]
            }
            """,
        )

    @Test
    fun aPluginSourceDrawsTheTilesThatItsCollectorDelivers() =
        runTest {
            val requested = mutableListOf<PluginTileFetchInfo>()
            val builder = RegistryBuilder()
            builder.registerBuiltins()
            val tiles =
                launch(start = CoroutineStart.UNDISPATCHED) {
                    builder.tileRequests("test-tiles", PluginSourceKindOptions.Geometry(PluginGeometrySourceOptions())).collect {
                        requested += it.info
                        it.request.use { request ->
                            request.deliver(PluginTileResponse.GeoJson(PluginTileJson(world, PluginTileTimes())))
                        }
                    }
                }
            val registry = builder.build()
            builder.close()
            try {
                MapLibreRuntime(registry = registry).use { runtime ->
                    runtime.map(MapMode.STATIC).use { map ->
                        map.setStyleJson(style)
                        val target = stillTarget()
                        val image =
                            map.attachTo(target).use { session ->
                                map.requestStillImage()
                                session.readBack(target)
                            }
                        assertEquals(listOf(0, 0, 255, 255), image.pixel(32, 16))
                    }
                }
                assertTrue(requested.isNotEmpty())
                assertTrue(requested.all { it.sourceId == "plugin" })
            } finally {
                tiles.cancel()
                registry.close()
            }
        }
}
