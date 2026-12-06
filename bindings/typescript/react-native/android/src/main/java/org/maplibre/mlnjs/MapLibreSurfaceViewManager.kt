package org.maplibre.mlnjs

import com.facebook.react.module.annotations.ReactModule
import com.facebook.react.uimanager.SimpleViewManager
import com.facebook.react.uimanager.ThemedReactContext
import com.facebook.react.uimanager.ViewManagerDelegate
import com.facebook.react.viewmanagers.MapLibreSurfaceViewManagerDelegate
import com.facebook.react.viewmanagers.MapLibreSurfaceViewManagerInterface

/** The manager of [MapLibreSurfaceView]s, which codegen's delegate binds to the view's spec. */
@ReactModule(name = MapLibreSurfaceViewManager.NAME)
class MapLibreSurfaceViewManager :
  SimpleViewManager<MapLibreSurfaceView>(),
  MapLibreSurfaceViewManagerInterface<MapLibreSurfaceView> {
  private val delegate = MapLibreSurfaceViewManagerDelegate(this)

  override fun getDelegate(): ViewManagerDelegate<MapLibreSurfaceView> = delegate

  override fun getName(): String = NAME

  override fun createViewInstance(context: ThemedReactContext): MapLibreSurfaceView = MapLibreSurfaceView(context)

  override fun getExportedCustomDirectEventTypeConstants(): Map<String, Any> =
    mapOf(
      MapLibreSurfaceView.SURFACE_AVAILABLE to mapOf("registrationName" to "onSurfaceAvailable"),
      MapLibreSurfaceView.SURFACE_LOST to mapOf("registrationName" to "onSurfaceLost"),
    )

  companion object {
    const val NAME = "MapLibreSurfaceView"
  }
}
