package org.maplibre.mln

import android.os.Bundle
import androidx.test.runner.AndroidJUnitRunner

/** The device tests' runner, which sets the library up with the test app before any test. */
internal class TestRunner : AndroidJUnitRunner() {
    override fun onCreate(arguments: Bundle?) {
        MapLibre.init(targetContext)
        super.onCreate(arguments)
    }
}
