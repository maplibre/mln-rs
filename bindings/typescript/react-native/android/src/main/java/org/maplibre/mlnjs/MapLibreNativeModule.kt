package org.maplibre.mlnjs

import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.module.annotations.ReactModule
import com.facebook.react.turbomodule.core.interfaces.BindingsInstallerHolder
import com.facebook.react.turbomodule.core.interfaces.TurboModuleWithJSIBindings
import java.util.concurrent.atomic.AtomicLong

/**
 * The TurboModule on Android: it installs the binding as JavaScript first loads it, and tears it
 * down as React Native invalidates it, after React Native stops the JavaScript thread and before it
 * destroys the runtime.
 */
@ReactModule(name = MapLibreNativeModule.NAME)
class MapLibreNativeModule(context: ReactApplicationContext) :
  NativeMapLibreNativeSpec(context), TurboModuleWithJSIBindings {

  /**
   * The key of this instance's environment: a reload's new instance installs its own, possibly
   * before React Native invalidates this one.
   */
  private val owner = instances.incrementAndGet()

  override fun getBindingsInstaller(): BindingsInstallerHolder = nativeBindingsInstaller(owner)

  override fun invalidate() {
    nativeCleanup(owner)
    super.invalidate()
  }

  companion object {
    const val NAME = "MapLibreNative"

    private val instances = AtomicLong()

    init {
      System.loadLibrary("mln_react_native")
    }

    @JvmStatic private external fun nativeBindingsInstaller(owner: Long): BindingsInstallerHolder

    @JvmStatic private external fun nativeCleanup(owner: Long)
  }
}
