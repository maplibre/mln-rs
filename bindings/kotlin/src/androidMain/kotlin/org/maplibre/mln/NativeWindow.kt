package org.maplibre.mln

import android.view.Surface
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The native window of [surface], such as a `SurfaceView`'s, which a render session presents to
 * through [target]. A session takes a reference to the window of its own, so close this once the
 * call that gives a session the target, such as [MapLibreMap.attach] or [RenderSession.setTarget],
 * returns.
 *
 * @throws InvalidArgumentException when [surface] has no window, as once it's released.
 */
public class NativeWindow(
    surface: Surface,
) : AutoCloseable {
    private val window = JniRuntime.nativeWindowFromSurface(surface)
    private val closed = AtomicBoolean(false)

    /**
     * The render target of the window, at [logicalSize].
     *
     * @throws IllegalStateException once this is closed.
     */
    public fun target(logicalSize: LogicalSize): RenderTarget {
        check(!closed.get()) { "The native window is closed." }
        return RenderTarget.AndroidWindow(AndroidWindowTarget(logicalSize, window))
    }

    /** Gives back the reference to the window, once. */
    override fun close() {
        if (closed.compareAndSet(false, true)) JniRuntime.releaseNativeWindow(window)
    }
}
