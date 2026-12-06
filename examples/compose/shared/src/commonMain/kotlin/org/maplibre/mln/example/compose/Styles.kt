package org.maplibre.mln.example.compose

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import org.maplibre.mln.CameraOptions
import org.maplibre.mln.CameraUpdateMode
import org.maplibre.mln.LatLng
import org.maplibre.mln.MapLibreMap
import org.maplibre.mln.example.compose.resources.Res

/** The styles that every example offers: examples/styles.json. */
@Serializable
data class StyleCatalog(
    /** The [MapStyle.key] of the style that the app starts with. */
    val default: String,
    val styles: List<MapStyle>,
) {
    val defaultStyle: MapStyle get() = styles.first { it.key == default }

    companion object {
        private val json = Json { ignoreUnknownKeys = true }

        /**
         * Reads the catalog from the app's resources, without the styles that need plugins: the
         * binding's default registry has none.
         */
        suspend fun load(): StyleCatalog {
            val catalog = json.decodeFromString<StyleCatalog>(Res.readBytes("files/styles.json").decodeToString())
            return catalog.copy(styles = catalog.styles.filter { it.plugins.isEmpty() })
        }
    }
}

/** A style of the catalog: a style document's [url], or the document itself, [json]. */
@Serializable
data class MapStyle(
    val key: String,
    val name: String,
    val provider: String,
    val url: String? = null,
    val json: JsonObject? = null,
    /** Whether the style draws a dark map, which the app's controls match. */
    val dark: Boolean,
    /** Terrain that the app adds to the style once it loads. */
    val terrain: Terrain? = null,
    /** Where the camera jumps to for the style, such as a projection's own region. */
    val camera: StyleCamera? = null,
    /** The plugins that draw the style, such as a projection's. */
    val plugins: List<String> = emptyList(),
)

@Serializable
data class Terrain(
    /** The `raster-dem` source of the elevations. */
    val source: JsonObject,
    val exaggeration: Double,
    /** A hillshade layer of the source, with its `paint`, under the layer [Hillshade.before]. */
    val hillshade: Hillshade? = null,
    /** The style's `sky`, unless it has one. */
    val sky: JsonObject? = null,
)

@Serializable
data class Hillshade(
    val paint: JsonObject,
    val before: String? = null,
)

@Serializable
data class StyleCamera(
    /** Longitude and latitude, as a style's `center`. */
    val center: List<Double>,
    val zoom: Double,
)

/** Loads [style], and jumps to its camera, if it has one. */
internal suspend fun MapLibreMap.load(style: MapStyle) {
    when {
        style.url != null -> setStyleUrl(style.url)
        style.json != null -> setStyleJson(style.json)
    }
    style.camera?.let { camera ->
        val (longitude, latitude) = camera.center
        updateCamera(
            CameraUpdateMode.JUMP,
            CameraOptions(center = LatLng(latitude, longitude), zoom = camera.zoom, bearing = 0.0, pitch = 0.0),
        )
    }
}

private const val TERRAIN_SOURCE = "terrain"
private const val TERRAIN_HILLSHADE = "terrain-hillshade"

/** Adds [terrain] to the style that loaded: its source, hillshade and sky, and the style's `terrain`. */
internal suspend fun MapLibreMap.addTerrain(terrain: Terrain) {
    if (getStyleSource(TERRAIN_SOURCE) != null) return
    addStyleSourceJson(TERRAIN_SOURCE, terrain.source)
    terrain.hillshade?.let { hillshade ->
        val layer =
            buildJsonObject {
                put("id", TERRAIN_HILLSHADE)
                put("type", "hillshade")
                put("source", TERRAIN_SOURCE)
                put("paint", hillshade.paint)
            }
        addStyleLayerJson(layer, hillshade.before?.takeIf { getStyleLayer(it) != null })
    }
    setStyleRootProperty(
        "terrain",
        buildJsonObject {
            put("source", TERRAIN_SOURCE)
            put("exaggeration", terrain.exaggeration)
        },
    )
    if (terrain.sky != null && getStyleRootProperty("sky") == JsonNull) setStyleRootProperty("sky", terrain.sky)
}
