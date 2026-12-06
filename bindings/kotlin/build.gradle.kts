import org.jetbrains.kotlin.gradle.ExperimentalKotlinGradlePluginApi
import org.jetbrains.kotlin.gradle.ExperimentalWasmDsl
import org.jetbrains.kotlin.gradle.plugin.mpp.KotlinNativeTarget
import org.jetbrains.kotlin.gradle.plugin.mpp.KotlinNativeTargetWithHostTests
import org.jetbrains.kotlin.gradle.plugin.mpp.NativeBuildType
import org.jetbrains.kotlin.gradle.targets.js.testing.KotlinJsTest
import org.jetbrains.kotlin.gradle.targets.native.tasks.KotlinNativeHostTest
import org.jetbrains.kotlin.gradle.targets.native.tasks.KotlinNativeSimulatorTest
import org.jetbrains.kotlin.konan.target.Family
import org.jetbrains.kotlin.konan.target.HostManager
import org.jetbrains.kotlin.konan.target.KonanTarget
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
    definition.set(generateMapLibreKotlin.flatMap { it.outputDir.file("nativeInterop/maplibre_native.def") })
    includeDirs.from(repositoryDir.dir("ffi/c/include"))
    runtime.set(layout.projectDirectory.dir("src"))
}

// The Android target, over the JNI library that android/'s Cargo package builds with the NDK that
// the target-android environment names (ANDROID_NDK_HOME). It applies only in that environment,
// which MLN_ANDROID_NDK marks: CI's Linux runners set ANDROID_NDK_HOME for an NDK of their own.
if (providers.environmentVariable("MLN_ANDROID_NDK").isPresent) {
    apply(plugin = "org.maplibre.mln.android")
}

kotlin {
    // The desktops' tests, which start processes of their own, as an iPhone's can't.
    @OptIn(ExperimentalKotlinGradlePluginApi::class)
    applyDefaultHierarchyTemplate {
        common {
            group("native") {
                group("desktop") {
                    withLinux()
                    withMacos()
                }
            }
        }
    }
    sourceSets {
        commonTest.dependencies {
            implementation(kotlin("test"))
            implementation(libs.kotlinx.coroutines.test)
        }
    }
}

// Cargo's target directory, whose dev profile's C library the tests use.
val cargoTarget: Provider<String> =
    providers.environmentVariable("CARGO_TARGET_DIR").orElse(repositoryDir.dir("target").asFile.path)

// The library that the JVM's tests load: the C library of Cargo's dev profile, which
// `mise run kotlin:test` builds, unless -Pmaplibre.mln.library names another.
val library: Provider<String> =
    providers.gradleProperty("maplibre.mln.library").orElse(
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
    )

// The host's Kotlin/Native target, if Kotlin/Native runs on the host: on one that it
// doesn't, such as Linux on Arm, only the JVM's tests run.
val nativeHost: KonanTarget? = runCatching { HostManager.host }.getOrNull()

// Rust's name of each Kotlin/Native target, whose C library Cargo builds into its own
// directory unless the target is the host's.
val rustTargets: kotlin.collections.Map<KonanTarget, String> =
    mapOf(
        KonanTarget.LINUX_X64 to "x86_64-unknown-linux-gnu",
        KonanTarget.LINUX_ARM64 to "aarch64-unknown-linux-gnu",
        KonanTarget.MACOS_ARM64 to "aarch64-apple-darwin",
        KonanTarget.IOS_ARM64 to "aarch64-apple-ios",
        KonanTarget.IOS_SIMULATOR_ARM64 to "aarch64-apple-ios-sim",
    )

kotlin {
    targets.withType<KotlinNativeTarget>().configureEach {
        val target = konanTarget
        val profile =
            cargoTarget.map { dir ->
                val triple = if (target == nativeHost) "" else "${rustTargets.getValue(target)}/"
                File(dir).resolve("${triple}debug")
            }
        // A desktop's programs link the shared C library, as the other bindings' do: on Linux,
        // Kotlin/Native links against its own older glibc, which the library's C and C++
        // dependencies, built for the host's, outgrow, so the system's loader resolves them.
        // An iPhone's link the static library, with what the cinterop definition adds for it.
        binaries.configureEach {
            val dir = profile.get()
            when (target.family) {
                Family.LINUX -> linkerOpts(dir.resolve("libmaplibre_native_c.so").path, "--allow-shlib-undefined")
                Family.OSX -> linkerOpts(dir.resolve("libmaplibre_native_c.dylib").path)
                else -> linkerOpts(dir.resolve("libmaplibre_native_c.a").path)
            }
        }
    }
}

tasks.named<Test>("jvmTest") {
    // A test that hangs fails the run rather than holding it.
    timeout.set(Duration.ofMinutes(10))
    jvmArgs("--enable-native-access=ALL-UNNAMED")
    jvmArgumentProviders.add(LibraryArgument(library))
}

// The program that the native tests start to exit with the library live: ExitProbe.kt's `main`.
// Only the host's target runs its tests, so only it links the program.
kotlin {
    targets.withType<KotlinNativeTargetWithHostTests>().matching { it.konanTarget == nativeHost }.configureEach {
        binaries.executable("exitProbe", listOf(NativeBuildType.DEBUG)) {
            compilation = compilations.getByName("test")
            entryPoint = "org.maplibre.mln.main"
        }
        val probe = binaries.getExecutable("exitProbe", NativeBuildType.DEBUG)
        tasks.named<KotlinNativeHostTest>("${name}Test") {
            dependsOn(probe.linkTaskProvider)
            environment("MLN_KOTLIN_EXIT_PROBE", probe.outputFile.absolutePath)
        }
    }
}

// The browser's tests run in headless Chromium, against the TypeScript binding's browser package,
// which `mise run typescript:web-build` builds, loaded with the backend that
// -Pmaplibre.mln.web.backend names: webgpu, the default, or webgl2 (karma.config.d/maplibre.js).
// -Pmaplibre.mln.chromium names the Chromium, as `mise run kotlin:js-test` and `kotlin:wasm-test`
// name examples/web's.
val webPackage: Provider<String> =
    providers
        .gradleProperty("maplibre.mln.web.package")
        .orElse(repositoryDir.dir("bindings/typescript/build/web").asFile.path)
val webBackend: Provider<String> = providers.gradleProperty("maplibre.mln.web.backend").orElse("webgpu")
val chromium: Provider<String> = providers.gradleProperty("maplibre.mln.chromium")

kotlin {
    js { browser { testTask { useKarma { useChromeHeadless() } } } }
    @OptIn(ExperimentalWasmDsl::class)
    wasmJs { browser { testTask { useKarma { useChromeHeadless() } } } }
}

tasks.withType<KotlinJsTest>().configureEach {
    inputs.dir(webPackage).withPropertyName("webPackage").withPathSensitivity(PathSensitivity.RELATIVE)
    inputs.property("webBackend", webBackend)
    environment("MLN_KOTLIN_WEB_PACKAGE", webPackage.get())
    environment("MLN_KOTLIN_WEB_BACKEND", webBackend.get())
    chromium.orNull?.let { environment("CHROME_BIN", it) }
}

// The simulator that `mise run kotlin:ios-test` runs the tests on, which devices-cli starts for
// this checkout, in place of one that the test task would boot.
providers.gradleProperty("maplibre.mln.simulator").orNull?.let { simulator ->
    tasks.withType<KotlinNativeSimulatorTest>().configureEach {
        device.set(simulator)
        standalone.set(false)
    }
}
