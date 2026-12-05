import org.jetbrains.kotlin.gradle.dsl.JvmTarget

// The app's UI and its map, for the desktop's JVM and Android.
plugins {
    alias(libs.plugins.kotlin.multiplatform)
    alias(libs.plugins.android.kotlin.multiplatform.library)
    alias(libs.plugins.compose.compiler)
    alias(libs.plugins.compose.multiplatform)
    alias(libs.plugins.kotlin.serialization)
}

kotlin {
    jvm {
        compilerOptions { jvmTarget.set(JvmTarget.fromTarget(libs.versions.java.get())) }
    }
    android {
        namespace = "org.maplibre.mln.example.compose.shared"
        compileSdk =
            libs.versions.android.compileSdk
                .get()
                .toInt()
        minSdk =
            libs.versions.android.minSdk
                .get()
                .toInt()
        compilerOptions { jvmTarget.set(JvmTarget.JVM_17) }
        androidResources { enable = true }
    }
    compilerOptions { allWarningsAsErrors.set(true) }
    sourceSets {
        commonMain.dependencies {
            implementation(libs.maplibre.native)
            implementation(libs.compose.components.resources)
            implementation(libs.compose.foundation)
            implementation(libs.compose.material3)
            implementation(libs.kotlinx.serialization.json)
        }
    }
}

// The style catalog that every example offers, examples/styles.json, as a file of the app's
// resources.
val styles =
    tasks.register<Sync>("styles") {
        from(layout.projectDirectory.file("../../styles.json"))
        into(layout.buildDirectory.dir("styles/files"))
    }

compose.resources {
    packageOfResClass = "org.maplibre.mln.example.compose.resources"
    customDirectory("commonMain", styles.map { layout.buildDirectory.dir("styles").get() })
}
