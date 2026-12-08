package org.maplibre.mln.example.flutter

import android.os.Bundle
import android.util.Log
import io.flutter.embedding.android.FlutterActivity

class MainActivity : FlutterActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        // The library fetches HTTP(S) through the app's Java VM, which it needs before the Dart
        // side makes its runtime.
        initMapLibre(applicationContext)?.let { Log.e("MapLibre", "Couldn't set the library up: $it") }
        super.onCreate(savedInstanceState)
    }

    private companion object {
        init {
            System.loadLibrary("maplibre_setup")
        }

        /** Sets the library up with [context], and returns why it couldn't, or null. */
        @JvmStatic
        external fun initMapLibre(context: android.content.Context): String?
    }
}
