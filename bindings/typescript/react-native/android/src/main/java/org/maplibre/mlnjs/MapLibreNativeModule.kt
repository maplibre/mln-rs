package org.maplibre.mlnjs

import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.module.annotations.ReactModule
import com.facebook.react.turbomodule.core.interfaces.BindingsInstallerHolder
import com.facebook.react.turbomodule.core.interfaces.TurboModuleWithJSIBindings

/**
 * The TurboModule on Android: it installs the binding as JavaScript first loads it, and tears it
 * down as React Native invalidates it, after React Native stops the JavaScript thread and before it
 * destroys the runtime.
 */
@ReactModule(name = MapLibreNativeModule.NAME)
class MapLibreNativeModule(context: ReactApplicationContext) :
  NativeMapLibreNativeSpec(context), TurboModuleWithJSIBindings {

  override fun getBindingsInstaller(): BindingsInstallerHolder = nativeBindingsInstaller()

  override fun invalidate() {
    nativeCleanup()
    super.invalidate()
  }

  companion object {
    const val NAME = "MapLibreNative"

    init {
      System.loadLibrary("mln_react_native")
    }

    @JvmStatic private external fun nativeBindingsInstaller(): BindingsInstallerHolder

    @JvmStatic private external fun nativeCleanup()
  }
}
