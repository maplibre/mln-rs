package org.maplibre.mln.example.compose

import android.view.Surface
import androidx.compose.foundation.AndroidExternalSurface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.launch
import org.maplibre.mln.GpuSyncKinds
import org.maplibre.mln.LogicalExtent
import org.maplibre.mln.LogicalSize
import org.maplibre.mln.MapLibreMap
import org.maplibre.mln.NativeWindow
import org.maplibre.mln.RenderDriverKind
import org.maplibre.mln.RenderSession
import org.maplibre.mln.Wake
import kotlin.coroutines.cancellation.CancellationException

/**
 * Android's map: a session that presents to the window of an [AndroidExternalSurface], which is a
 * `SurfaceView`'s, with the device's Vulkan or OpenGL ES. The session lives as long as the
 * composable, and moves to each surface that the view makes, as when the app comes back from the
 * background. The library paces its frames to the display.
 */
@Composable
internal actual fun MapSurface(
    map: MapLibreMap,
    onFailure: (String) -> Unit,
    modifier: Modifier,
) {
    val density by rememberUpdatedState(LocalDensity.current.density)
    val reportFailure by rememberUpdatedState(onFailure)
    val scope = rememberCoroutineScope()
    val presenter = remember(map) { Presenter(map, scope) }
    DisposableEffect(presenter) { onDispose(presenter::close) }
    LaunchedEffect(presenter) {
        try {
            presenter.frames.signals.collect { presenter.session?.takeFrameResults() }
        } catch (error: IllegalStateException) {
            reportFailure(error.message ?: error.toString())
        }
    }
    AndroidExternalSurface(modifier) {
        onSurface { surface, width, height ->
            try {
                presenter.present(surface, extentOf(width, height, density))
                surface.onChanged { newWidth, newHeight ->
                    launch { presenter.resize(extentOf(newWidth, newHeight, density)) }
                }
                // The platform is taking the window away: the session lets it go, without a wait.
                surface.onDestroyed { presenter.releaseTarget() }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                reportFailure(error.message ?: error.toString())
            }
        }
    }
}

/** [map]'s session, which the first surface attaches, and each later one becomes the target of. */
private class Presenter(
    private val map: MapLibreMap,
    private val scope: CoroutineScope,
) : AutoCloseable {
    /** The session's frame results, which wait for a drain. */
    val frames = Wake()

    var session: RenderSession? = null
        private set

    suspend fun present(
        surface: Surface,
        extent: LogicalExtent,
    ) {
        val size = LogicalSize(extent.width, extent.height)
        NativeWindow(surface).use { window ->
            val session = session
            if (session == null) {
                val attached =
                    map.attach(
                        target = window.target(size),
                        driver = RenderDriverKind.CORE_WORKER,
                        producerSyncKinds = GpuSyncKinds.NONE,
                        frameWake = frames,
                        keepDepth = false,
                    )
                this.session = attached
                // The library demands a frame at each of the display's refreshes that has
                // something new to draw.
                attached.setFramePacing()
            } else {
                session.setTarget(window.target(size))
            }
        }
        resize(extent)
    }

    suspend fun resize(extent: LogicalExtent) {
        session?.resize(extent)
    }

    /** Sends the release of the session's target, whose completion nobody waits for. */
    fun releaseTarget() {
        val session = session ?: return
        scope.launch(start = CoroutineStart.UNDISPATCHED) { session.releaseTarget() }
    }

    override fun close() {
        session?.close()
    }
}
