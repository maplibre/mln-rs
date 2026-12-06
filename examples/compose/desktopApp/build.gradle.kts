import org.jetbrains.kotlin.gradle.dsl.JvmTarget

// The desktop app: a window with the shared app, on the JVM.
plugins {
    alias(libs.plugins.kotlin.jvm)
    alias(libs.plugins.compose.compiler)
    alias(libs.plugins.compose.multiplatform)
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.fromTarget(libs.versions.java.get()))
        allWarningsAsErrors.set(true)
    }
}

dependencies {
    implementation(project(":shared"))
    implementation(libs.compose.ui)
    implementation(libs.kotlinx.coroutines.swing)
}

// Cargo's target directory, and the C library that the binding's JVM target loads from it: the one
// of Cargo's dev profile, which `mise run compose:run desktop` builds, unless -Pmaplibre.mln.library
// names another.
val cargoTarget: Provider<String> =
    providers.environmentVariable("CARGO_TARGET_DIR").orElse(rootDir.resolve("../../target").path)
val library: String =
    providers
        .gradleProperty("maplibre.mln.library")
        .orElse(
            cargoTarget.map { target ->
                val os = System.getProperty("os.name").lowercase()
                val name =
                    when {
                        os.startsWith("mac") -> "libmaplibre_native_c.dylib"
                        os.startsWith("windows") -> "maplibre_native_c.dll"
                        else -> "libmaplibre_native_c.so"
                    }
                File(target).resolve("debug/$name").absolutePath
            },
        ).get()

compose.desktop {
    application {
        mainClass = "org.maplibre.mln.example.compose.MainKt"
        // The binding calls the C library through java.lang.foreign.
        jvmArgs("--enable-native-access=ALL-UNNAMED", "-Dmaplibre.mln.library=$library")
    }
}
