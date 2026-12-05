package org.maplibre.mln

import android.graphics.PixelFormat
import android.hardware.HardwareBuffer
import android.media.ImageReader
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

/** A session presents to the native window of an Android `Surface`. */
class NativeWindowTest {
    @Test
    fun aSessionPresentsToASurfacesWindow() =
        runTest {
            // A surface whose frames the test reads, as a view's would show them.
            val usage = HardwareBuffer.USAGE_GPU_COLOR_OUTPUT or HardwareBuffer.USAGE_CPU_READ_OFTEN
            ImageReader.newInstance(64, 32, PixelFormat.RGBA_8888, 2, usage).use { reader ->
                MapLibreRuntime().use { runtime ->
                    runtime.map(MapMode.CONTINUOUS).use { map ->
                        map.setStyleJson(RED)
                        val frames = Wake()
                        val session =
                            NativeWindow(reader.surface).use { window ->
                                map.attach(
                                    target = window.target(LogicalSize(64u, 32u)),
                                    driver = RenderDriverKind.CORE_WORKER,
                                    producerSyncKinds = GpuSyncKinds.NONE,
                                    frameWake = frames,
                                    keepDepth = false,
                                )
                            }
                        session.demandFrame(FrameDemand(FrameDemandFlags.FORCE, 1u))
                        var results = session.drainFrameResults()
                        while (results.isEmpty()) {
                            frames.signals.first()
                            results = session.drainFrameResults()
                        }
                        assertEquals(listOf(RenderResult.RENDERED), results.map { it.disposition })
                        session.release()
                    }
                }
                val image = reader.acquireLatestImage()
                image.use {
                    val plane = it.planes[0]
                    val pixel = (0 until 4).map { index -> plane.buffer.get(index).toInt() and 0xff }
                    assertEquals(listOf(255, 0, 0, 255), pixel)
                }
            }
        }

    @Test
    fun aReleasedSurfaceHasNoWindow() {
        val reader = ImageReader.newInstance(16, 16, PixelFormat.RGBA_8888, 1)
        val surface = reader.surface
        surface.release()
        assertFailsWith<InvalidArgumentException> { NativeWindow(surface) }
        reader.close()
    }
}
