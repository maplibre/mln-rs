import org.maplibre.mln.gradle.GenerateBindingTask
import org.maplibre.mln.gradle.LibraryArgument
import java.time.Duration

plugins {
    id("org.maplibre.mln.binding")
}

val repositoryDir = layout.projectDirectory.dir("../..")

val generateMapLibreKotlin =
    tasks.register<GenerateBindingTask>("generateMapLibreKotlin") {
        description = "Generates the binding's Kotlin, C header and cinterop definition from the binding model."
        repository.set(repositoryDir)
        model.set(repositoryDir.file("ffi/runtime/api.json"))
        emitter.from(repositoryDir.dir("tools/binding-gen/src"), repositoryDir.dir("ffi/model/src"))
        outputDir.set(layout.buildDirectory.dir("generated/mln"))
    }

mapLibreBinding {
    generated.set(generateMapLibreKotlin.flatMap { it.outputDir })
    header.set(generateMapLibreKotlin.flatMap { it.outputDir.file("jextract/maplibre_native.h") })
    includeDirs.from(repositoryDir.dir("ffi/c/include"))
    runtime.set(layout.projectDirectory.dir("src"))
}

kotlin {
    sourceSets {
        commonTest.dependencies {
            implementation(kotlin("test"))
            implementation(libs.kotlinx.coroutines.test)
        }
    }
}

// The library that the JVM's tests load: the C library of Cargo's dev profile, which
// `mise run kotlin:test` builds, unless -Pmaplibre.mln.library names another.
val library: Provider<String> =
    providers.gradleProperty("maplibre.mln.library").orElse(
        providers.environmentVariable("CARGO_TARGET_DIR").orElse(repositoryDir.dir("target").asFile.path).map { target ->
            val os = System.getProperty("os.name").lowercase()
            val name =
                when {
                    os.startsWith("mac") -> "libmaplibre_native_c.dylib"
                    os.startsWith("windows") -> "maplibre_native_c.dll"
                    else -> "libmaplibre_native_c.so"
                }
            File(target).resolve("debug/$name").absolutePath
        },
    )

tasks.named<Test>("jvmTest") {
    // A test that hangs fails the run rather than holding it.
    timeout.set(Duration.ofMinutes(10))
    jvmArgs("--enable-native-access=ALL-UNNAMED")
    jvmArgumentProviders.add(LibraryArgument(library))
}
