import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import org.maplibre.mln.gradle.LibraryArgument
import org.maplibre.mln.gradle.jniSources
import java.time.Duration

// The binding over its JNI library on the desktop's JVM, as Android calls it: the common tests,
// run where a test needs no device, against the host's build of bindings/kotlin/android.
plugins {
    id("org.maplibre.mln.jni")
}

val repositoryDir = layout.projectDirectory.dir("../../..")

kotlin {
    jvm {
        compilerOptions { jvmTarget.set(JvmTarget.fromTarget(libs.versions.java.get())) }
    }
    sourceSets {
        jvmMain { jniSources(this) }
        jvmTest { kotlin.srcDir(layout.projectDirectory.dir("../src/jvmTest/kotlin")) }
    }
}

// Cargo's target directory, whose dev profile's JNI library the tests load, as
// `mise run kotlin:test` builds it, unless -Pmaplibre.mln.library names another.
val cargoTarget: Provider<String> =
    providers.environmentVariable("CARGO_TARGET_DIR").orElse(repositoryDir.dir("target").asFile.path)

val library: Provider<String> =
    providers.gradleProperty("maplibre.mln.jni.library").orElse(
        cargoTarget.map { target ->
            val os = System.getProperty("os.name").lowercase()
            val name =
                when {
                    os.startsWith("mac") -> "libmln_kotlin.dylib"
                    os.startsWith("windows") -> "mln_kotlin.dll"
                    else -> "libmln_kotlin.so"
                }
            File(target).resolve("debug/$name").absolutePath
        },
    )

tasks.named<Test>("jvmTest") {
    timeout.set(Duration.ofMinutes(10))
    jvmArgs("--enable-native-access=ALL-UNNAMED")
    jvmArgumentProviders.add(LibraryArgument(library))
}
