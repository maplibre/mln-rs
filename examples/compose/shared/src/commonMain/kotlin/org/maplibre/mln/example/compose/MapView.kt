package org.maplibre.mln.example.compose

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import org.maplibre.mln.FrameDemand
import org.maplibre.mln.FrameDemandFlags
import org.maplibre.mln.LogicalExtent
import org.maplibre.mln.LogicalSize
import org.maplibre.mln.MapLibreMap
import org.maplibre.mln.RenderResult
import org.maplibre.mln.RenderSession
import kotlin.math.roundToInt

/** The map of [state], which the pointer's gestures move. It shows nothing until the map is made. */
@Composable
fun MapView(
    state: MapState,
    modifier: Modifier = Modifier,
) {
    val haptics = LocalHapticFeedback.current
    val gestures =
        Modifier.mapGestures(state.gestures) {
            // A notch, such as north on the bearing, ticks the phone.
            haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
        }
    Box(modifier.then(gestures)) {
        state.map?.let { map -> MapSurface(map, onFailure = state::fail, modifier = Modifier.fillMaxSize()) }
    }
}

/**
 * Renders [map] at the size of the composable, with a render session that lives as long as the
 * composable, and calls [onFailure] when the session fails.
 */
@Composable
internal expect fun MapSurface(
    map: MapLibreMap,
    onFailure: (String) -> Unit,
    modifier: Modifier = Modifier,
)

/** The demand that the app makes for a frame, as a redraw asks: one without flags. */
internal val REDRAW = FrameDemand(FrameDemandFlags.NONE, 0u)

/** The extent of [width] by [height] pixels at [density]. */
internal fun extentOf(
    width: Int,
    height: Int,
    density: Float,
): LogicalExtent {
    val size = logicalSizeOf(width, height, density)
    return LogicalExtent(size.width, size.height, density.toDouble())
}

/** The logical size of [width] by [height] pixels at [density]: at least one logical pixel. */
internal fun logicalSizeOf(
    width: Int,
    height: Int,
    density: Float,
): LogicalSize =
    LogicalSize(
        (width / density).roundToInt().coerceAtLeast(1).toUInt(),
        (height / density).roundToInt().coerceAtLeast(1).toUInt(),
    )

/** Takes the session's frame results, and reports whether one rendered; throws when one failed. */
internal fun RenderSession.takeFrameResults(): Boolean {
    val results = drainFrameResults()
    if (results.any { it.disposition == RenderResult.FAILED }) error("The map failed to render a frame: ${getFailure()}")
    return results.any { it.disposition == RenderResult.RENDERED }
}
