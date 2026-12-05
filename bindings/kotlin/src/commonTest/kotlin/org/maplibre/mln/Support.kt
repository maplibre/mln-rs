package org.maplibre.mln

import kotlinx.atomicfu.locks.SynchronizedObject
import kotlinx.atomicfu.locks.synchronized
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement

/** A red background. */
val RED: JsonElement =
    Json.parseToJsonElement(
        """{"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}}]}""",
    )

/**
 * A red background with the western hemisphere filled blue, from inline GeoJSON, so that the map
 * loads nothing over the network.
 */
val WEST_BLUE: JsonElement =
    Json.parseToJsonElement(
        """
        {
          "version": 8,
          "sources": {
            "west": {
              "type": "geojson",
              "data": {
                "type": "Polygon",
                "coordinates": [[[-180, -85], [0, -85], [0, 85], [-180, 85], [-180, -85]]]
              }
            }
          },
          "layers": [
            {"id": "bg", "type": "background", "paint": {"background-color": "red"}},
            {"id": "west", "type": "fill", "source": "west", "paint": {"fill-color": "blue", "fill-antialias": false}}
          ]
        }
        """,
    )

/** An offscreen target of [width] by [height] logical pixels. */
fun offscreen(
    width: UInt,
    height: UInt,
): RenderTarget = RenderTarget.Offscreen(OffscreenTarget(LogicalSize(width, height)))

/** A map of [mode] on [runtime], [width] by [height] logical pixels. */
suspend fun MapLibreRuntime.map(
    mode: MapMode,
    width: UInt = 64u,
    height: UInt = 32u,
): MapLibreMap = createMap(initialExtent = LogicalExtent(width, height, 1.0), mapMode = mode)

/**
 * A target of [width] by [height] logical pixels that a session renders a still image into, which
 * [readBack] reads: a canvas where the platform has one, as a browser has, or else offscreen.
 */
fun stillTarget(
    width: UInt = 64u,
    height: UInt = 32u,
): RenderTarget =
    canvas(width, height)?.let { RenderTarget.WebCanvas(WebCanvasTarget(LogicalSize(width, height), it)) }
        ?: offscreen(width, height)

/** Attaches a session of [map]'s that renders into [target], which the library's core worker drives. */
suspend fun MapLibreMap.attachTo(
    target: RenderTarget,
    frames: Wake? = null,
): RenderSession =
    attach(
        target = target,
        driver = RenderDriverKind.CORE_WORKER,
        producerSyncKinds = GpuSyncKinds.NONE,
        frameWake = frames,
        keepDepth = false,
    )

/** Attaches an offscreen session of [map]'s, which the library's core worker drives. */
suspend fun MapLibreMap.attachOffscreen(
    width: UInt = 64u,
    height: UInt = 32u,
    frames: Wake? = null,
): RenderSession = attachTo(offscreen(width, height), frames)

/** The image that the session rendered into [target], read back. */
suspend fun RenderSession.readBack(target: RenderTarget): PremultipliedRgba8Image =
    when (target) {
        is RenderTarget.WebCanvas -> {
            readCanvas(target.value.canvas, target.value.logicalSize.width, target.value.logicalSize.height)
        }

        else -> {
            readTexture()
        }
    }

/** Notes that a test skips what it checks, which this platform can't run, for [reason]. */
fun skip(reason: String) {
    println("Skipped: $reason.")
}

/** The RGBA bytes of [image]'s pixel at ([x], [y]). */
fun PremultipliedRgba8Image.pixel(
    x: Int,
    y: Int,
): List<Int> {
    val start = y * stride.toInt() + x * 4
    return (start until start + 4).map { pixels[it].toInt() and 0xff }
}

/** The items that threads add, in the order that they add them. */
class Recorder<T> : SynchronizedObject() {
    private val added = mutableListOf<T>()

    /** The items so far. */
    val items: List<T> get() = synchronized(this) { added.toList() }

    /** Adds [item], from any thread. */
    fun add(item: T) {
        synchronized(this) { added += item }
    }
}
