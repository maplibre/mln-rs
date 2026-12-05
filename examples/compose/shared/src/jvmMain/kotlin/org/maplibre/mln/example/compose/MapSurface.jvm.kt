package org.maplibre.mln.example.compose

import androidx.compose.foundation.Canvas
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.toComposeImageBitmap
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntSize
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import org.jetbrains.skia.ColorAlphaType
import org.jetbrains.skia.ColorType
import org.jetbrains.skia.Image
import org.jetbrains.skia.ImageInfo
import org.maplibre.mln.GpuSyncKinds
import org.maplibre.mln.InvalidStateException
import org.maplibre.mln.MapLibreMap
import org.maplibre.mln.OffscreenTarget
import org.maplibre.mln.PremultipliedRgba8Image
import org.maplibre.mln.RenderDriverKind
import org.maplibre.mln.RenderSession
import org.maplibre.mln.RenderTarget
import org.maplibre.mln.Wake
import kotlin.coroutines.cancellation.CancellationException

/**
 * The desktop's map: an offscreen session, whose each frame the composable reads back and draws.
 * The session asks for a frame when the map has something new to draw, and the composable demands
 * one at its next frame.
 */
@Composable
internal actual fun MapSurface(
    map: MapLibreMap,
    onFailure: (String) -> Unit,
    modifier: Modifier,
) {
    val density by rememberUpdatedState(LocalDensity.current.density)
    val reportFailure by rememberUpdatedState(onFailure)
    var size by remember { mutableStateOf(IntSize.Zero) }
    var frame by remember { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(map) {
        val first = snapshotFlow { size }.first { it != IntSize.Zero }
        val redraws = Wake()
        val frames = Wake()
        val session =
            map.attach(
                target = RenderTarget.Offscreen(OffscreenTarget(logicalSizeOf(first.width, first.height, density))),
                driver = RenderDriverKind.CORE_WORKER,
                producerSyncKinds = GpuSyncKinds.NONE,
                frameWake = frames,
                redrawWake = redraws,
                keepDepth = false,
            )
        try {
            coroutineScope {
                launch { snapshotFlow { extentOf(size.width, size.height, density) }.collect { session.resize(it) } }
                launch {
                    redraws.signals.collect {
                        withFrameNanos {}
                        session.demandFrame(REDRAW)
                    }
                }
                frames.signals.collect {
                    if (session.takeFrameResults()) session.readFrame()?.let { frame = it }
                }
            }
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            reportFailure(error.message ?: error.toString())
        } finally {
            session.close()
        }
    }
    Canvas(modifier.onSizeChanged { size = it }) {
        frame?.let { drawImage(it, dstSize = IntSize(this.size.width.toInt(), this.size.height.toInt())) }
    }
}

/**
 * The session's last frame, or null when the session resized after it rendered the frame, which
 * leaves it nothing to read until it renders the new size.
 */
private suspend fun RenderSession.readFrame(): ImageBitmap? =
    try {
        readTexture().toImageBitmap()
    } catch (_: InvalidStateException) {
        null
    }

private fun PremultipliedRgba8Image.toImageBitmap(): ImageBitmap {
    val info = ImageInfo(width.toInt(), height.toInt(), ColorType.RGBA_8888, ColorAlphaType.PREMUL)
    return Image.makeRaster(info, pixels, stride.toInt()).toComposeImageBitmap()
}
