package org.maplibre.mln

import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertIs

/** A render session attaches to a map, renders its frames, and reads them back. */
class RenderSessionTest {
    @Test
    fun aStaticMapRendersAStillImageAndReadsItBack() =
        runTest {
            MapLibreRuntime().use { runtime ->
                runtime.map(MapMode.STATIC).use { map ->
                    map.setStyleJson(WEST_BLUE)
                    val target = stillTarget()
                    val image =
                        map.attachTo(target).use { session ->
                            // The image waits for the GeoJSON source's tiles, which the library's
                            // threads make.
                            map.requestStillImage()
                            session.readBack(target)
                        }
                    assertEquals(64u to 32u, image.width to image.height)
                    assertEquals(listOf(0, 0, 255, 255), image.pixel(16, 16))
                    assertEquals(listOf(255, 0, 0, 255), image.pixel(48, 16))
                }
            }
        }

    @Test
    fun aContinuousSessionRendersADemandedFrameThatItsWakeAnnounces() =
        runTest {
            MapLibreRuntime().use { runtime ->
                runtime.map(MapMode.CONTINUOUS).use { map ->
                    map.setStyleJson(RED)
                    val frames = Wake()
                    val target = stillTarget()
                    val session = map.attachTo(target, frames)
                    session.demandFrame(FrameDemand(FrameDemandFlags.FORCE, 7u))
                    var results = session.drainFrameResults()
                    while (results.isEmpty()) {
                        frames.signals.first()
                        results = session.drainFrameResults()
                    }
                    assertEquals(listOf(7uL to RenderResult.RENDERED), results.map { it.token to it.disposition })
                    assertEquals(listOf(255, 0, 0, 255), session.readBack(target).pixel(0, 0))
                    session.release()
                }
            }
        }

    @Test
    fun aStillImagesSessionHasNoFramesToAcquire() =
        runTest {
            MapLibreRuntime().use { runtime ->
                runtime.map(MapMode.CONTINUOUS, 16u, 16u).use { map ->
                    map.attachTo(stillTarget(16u, 16u)).use { session ->
                        assertFailsWith<UnsupportedException> { session.acquireFrame() }
                    }
                }
            }
        }

    @Test
    fun anExportedRingLendsItsFramesUntilAReleaseOrDiscard() =
        runTest {
            // Without a device, the session renders on the first of the platform's backends whose
            // device exports one of the kinds: IOSurfaces on Apple's platforms, and Vulkan memory
            // elsewhere.
            val target =
                RenderTarget.ExportedRing(
                    ExportedRingTarget(LogicalSize(64u, 32u), 3u, GpuExportKinds.IO_SURFACE + GpuExportKinds.OPAQUE_FD, emptyList(), 0uL),
                )
            MapLibreRuntime().use { runtime ->
                runtime.map(MapMode.CONTINUOUS).use { map ->
                    map.setStyleJson(RED)
                    val frames = Wake()
                    val session =
                        try {
                            map.attach(
                                target = target,
                                driver = RenderDriverKind.CORE_WORKER,
                                producerSyncKinds = GpuSyncKinds.NONE,
                                frameWake = frames,
                                keepDepth = false,
                            )
                        } catch (error: UnsupportedException) {
                            skip("no device here exports an IOSurface or opaque memory")
                            return@use
                        }
                    session.use {
                        session.demandFrame(FrameDemand(FrameDemandFlags.FORCE, 1u))
                        while (session.drainFrameResults().isEmpty()) frames.signals.first()
                        val frame = assertIs<AcquiredFrame>(session.acquireFrame())
                        assertEquals(1uL, frame.getResult().token)
                        // A view holds the frame, so a release fails until the view ends.
                        frame.viewBegin().use {
                            assertFailsWith<BusyException> { frame.release(FINISHED) }
                        }
                        frame.release(FINISHED)
                        assertFailsWith<InvalidStateException> { frame.getResult() }
                    }
                }
            }
        }

    private companion object {
        val FINISHED = GpuSync(GpuSyncKind.CPU_COMPLETE, 0uL, 0uL)
    }
}
