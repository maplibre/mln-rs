package org.maplibre.mln

import kotlinx.cinterop.UByteVar
import kotlinx.cinterop.allocArray
import kotlinx.cinterop.cValue
import kotlinx.cinterop.get
import kotlinx.cinterop.memScoped
import kotlinx.cinterop.toCPointer
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import platform.IOSurface.IOSurfaceGetPixelFormat
import platform.IOSurface.IOSurfaceRef
import platform.Metal.MTLCreateSystemDefaultDevice
import platform.Metal.MTLPixelFormatBGRA8Unorm
import platform.Metal.MTLPixelFormatRGBA8Unorm
import platform.Metal.MTLRegion
import platform.Metal.MTLStorageModeShared
import platform.Metal.MTLTextureDescriptor
import platform.Metal.MTLTextureUsageShaderRead
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertIs

/** An exported frame is a GPU object of the platform's, which the caller's own device reads. */
class ExportedFrameTest {
    @Test
    fun anExportedFrameIsAnIOSurfaceThatMetalReads() =
        runTest {
            val device = MTLCreateSystemDefaultDevice()
            if (device == null) {
                println("Skipped: this machine has no Metal device.")
                return@runTest
            }
            val target =
                RenderTarget.ExportedRing(
                    ExportedRingTarget(LogicalSize(64u, 32u), 2u, GpuExportKinds.IO_SURFACE, emptyList(), 0uL),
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
                            println("Skipped: no device here exports an IOSurface.")
                            return@use
                        }
                    session.use {
                        session.demandFrame(FrameDemand(FrameDemandFlags.FORCE, 1u))
                        while (session.drainFrameResults().isEmpty()) frames.signals.first()
                        val frame = assertIs<AcquiredFrame>(session.acquireFrame())
                        val exported = frame.getIOSurface()
                        val surface: IOSurfaceRef = checkNotNull(exported.surface.toCPointer())
                        val format =
                            when (IOSurfaceGetPixelFormat(surface)) {
                                BGRA -> MTLPixelFormatBGRA8Unorm
                                else -> MTLPixelFormatRGBA8Unorm
                            }
                        val info = frame.getInfo()
                        val descriptor =
                            MTLTextureDescriptor.texture2DDescriptorWithPixelFormat(
                                format,
                                info.width.toULong(),
                                info.height.toULong(),
                                false,
                            )
                        descriptor.usage = MTLTextureUsageShaderRead
                        descriptor.storageMode = MTLStorageModeShared
                        val texture = checkNotNull(device.newTextureWithDescriptor(descriptor, surface, 0u))
                        val pixel =
                            memScoped {
                                val bytes = allocArray<UByteVar>(4)
                                val region =
                                    cValue<MTLRegion> {
                                        size.width = 1u
                                        size.height = 1u
                                        size.depth = 1u
                                    }
                                texture.getBytes(bytes, 4u, region, 0u)
                                (0 until 4).map { bytes[it].toInt() }
                            }
                        val rgba = if (format == MTLPixelFormatBGRA8Unorm) listOf(pixel[2], pixel[1], pixel[0], pixel[3]) else pixel
                        assertEquals(listOf(255, 0, 0, 255), rgba)
                        frame.release(GpuSync(GpuSyncKind.CPU_COMPLETE, 0uL, 0uL))
                    }
                }
            }
        }

    private companion object {
        /** The four-character code of IOSurface's BGRA pixels, `BGRA`. */
        const val BGRA: UInt = 0x42475241u
    }
}
