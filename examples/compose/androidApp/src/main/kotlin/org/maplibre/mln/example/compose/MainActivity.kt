package org.maplibre.mln.example.compose

import android.app.Application
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import org.maplibre.mln.MapLibre

class ExampleApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        // Once per process, before the first runtime.
        MapLibre.init(this)
    }
}

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent { MapApp() }
    }
}
