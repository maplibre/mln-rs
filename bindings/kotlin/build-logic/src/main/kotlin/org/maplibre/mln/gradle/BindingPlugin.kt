package org.maplibre.mln.gradle

import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.api.artifacts.VersionCatalogsExtension
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.file.RegularFileProperty
import org.gradle.api.tasks.bundling.Jar
import org.gradle.api.tasks.compile.JavaCompile
import org.gradle.api.tasks.testing.Test
import org.gradle.api.tasks.testing.logging.TestExceptionFormat
import org.gradle.kotlin.dsl.create
import org.gradle.kotlin.dsl.getByType
import org.gradle.kotlin.dsl.named
import org.gradle.kotlin.dsl.register
import org.gradle.kotlin.dsl.the
import org.gradle.kotlin.dsl.withType
import org.jetbrains.kotlin.gradle.ExperimentalWasmDsl
import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import org.jetbrains.kotlin.gradle.dsl.KotlinMultiplatformExtension
import org.jetbrains.kotlin.gradle.plugin.mpp.KotlinNativeTarget
import org.jetbrains.kotlin.gradle.targets.js.nodejs.NodeJsEnvSpec
import org.jetbrains.kotlin.gradle.targets.js.nodejs.NodeJsPlugin
import org.jetbrains.kotlin.gradle.targets.wasm.nodejs.WasmNodeJsEnvSpec
import org.jetbrains.kotlin.gradle.targets.wasm.nodejs.WasmNodeJsPlugin

/** Where a project of the binding finds its generated code. */
public abstract class BindingExtension {
    /**
     * The generated Kotlin, a directory of a source set's directory for each source set that has
     * some, such as `commonMain`.
     */
    public abstract val generated: DirectoryProperty

    /** The header whose declarations jextract binds for the JVM. */
    public abstract val header: RegularFileProperty

    /** The cinterop definition of the C library that Kotlin/Native binds. */
    public abstract val definition: RegularFileProperty

    /** The directories that the header's includes resolve in. */
    public abstract val includeDirs: ConfigurableFileCollection

    /** The handwritten runtime, the `src` directory of bindings/kotlin. */
    public abstract val runtime: DirectoryProperty
}

/**
 * The build of a project of the Kotlin binding: Kotlin Multiplatform over the handwritten runtime
 * and the generated code, with the JVM's Java bindings of the C headers and Kotlin/Native's
 * cinterop of them, a public API that names every visibility, and warnings as errors.
 */
public class BindingPlugin : Plugin<Project> {
    override fun apply(project: Project) {
        project.pluginManager.apply("org.jetbrains.kotlin.multiplatform")
        val binding = project.extensions.create<BindingExtension>("mapLibreBinding")
        val libs = project.extensions.getByType<VersionCatalogsExtension>().named("libs")
        val java = libs.findVersion("java").get().requiredVersion
        val jextract =
            project.tasks.register<JextractTask>("jextract") {
                description = "Generates the JVM's Java bindings of the C library's headers."
                header.set(binding.header)
                includeDirs.from(binding.includeDirs)
                targetPackage.set("org.maplibre.mln.c")
                headerClassName.set("MapLibreC")
                outputDir.set(project.layout.buildDirectory.dir("generated/jextract"))
            }
        // jextract's Java, which the JVM's Kotlin calls, compiled on its own.
        val compileJextract =
            project.tasks.register<JavaCompile>("compileJextract") {
                description = "Compiles jextract's Java bindings of the C library's headers."
                source(jextract.flatMap { it.outputDir })
                classpath = project.files()
                destinationDirectory.set(project.layout.buildDirectory.dir("classes/jextract"))
                options.release.set(java.toInt())
            }
        project.extensions.getByType<KotlinMultiplatformExtension>().apply {
            explicitApi()
            compilerOptions {
                allWarningsAsErrors.set(true)
                freeCompilerArgs.add("-Xexpect-actual-classes")
            }
            jvm {
                compilerOptions { jvmTarget.set(JvmTarget.fromTarget(java)) }
            }
            // Kotlin/Native's targets: those whose tests run on desktops, and Apple's phones.
            linuxX64()
            linuxArm64()
            macosArm64()
            iosArm64()
            iosSimulatorArm64()
            targets.withType<KotlinNativeTarget>().configureEach {
                compilations.getByName("main").cinterops.create("maplibre") {
                    definitionFile.set(binding.definition)
                    includeDirs(binding.includeDirs)
                }
            }
            // The browser's targets, which call the TypeScript binding's browser package, an ES
            // module, whose loader and workers' scripts its bundler must leave as they are.
            js {
                browser()
                useEsModules()
            }
            @OptIn(ExperimentalWasmDsl::class)
            wasmJs { browser() }
            sourceSets.getByName("commonMain") {
                kotlin.srcDir(binding.runtime.dir("commonMain/kotlin"))
                kotlin.srcDir(binding.generated.dir("commonMain"))
                dependencies {
                    api(libs.findLibrary("kotlinx-coroutines-core").get())
                    api(libs.findLibrary("kotlinx-serialization-json").get())
                    implementation(libs.findLibrary("kotlinx-atomicfu").get())
                }
            }
            sourceSets.getByName("jvmMain") {
                kotlin.srcDir(binding.runtime.dir("jvmMain/kotlin"))
                kotlin.srcDir(binding.generated.dir("jvmMain"))
                dependencies { implementation(project.files(compileJextract)) }
            }
            // The default hierarchy makes nativeMain once the targets are known.
            sourceSets.matching { it.name == "nativeMain" }.configureEach {
                kotlin.srcDir(binding.runtime.dir("nativeMain/kotlin"))
                kotlin.srcDir(binding.generated.dir("nativeMain"))
            }
            // The default hierarchy makes webMain, which Kotlin/JS and Kotlin/Wasm share.
            sourceSets.matching { it.name == "webMain" }.configureEach {
                kotlin.srcDir(binding.runtime.dir("webMain/kotlin"))
                kotlin.srcDir(binding.generated.dir("webMain"))
            }
            sourceSets.getByName("jsMain") { kotlin.srcDir(binding.runtime.dir("jsMain/kotlin")) }
            sourceSets.getByName("wasmJsMain") { kotlin.srcDir(binding.runtime.dir("wasmJsMain/kotlin")) }
            val web = listOf("web", "js", "wasmJs")
            val managed = listOf("common", "jvm", "android")
            sourceSets.configureEach {
                if (web.any { name.startsWith(it) }) {
                    // JavaScript's types, which Kotlin/JS and Kotlin/Wasm share.
                    languageSettings.optIn("kotlin.js.ExperimentalWasmJsInterop")
                } else if (managed.none { name.startsWith(it) }) {
                    // Kotlin/Native's: cinterop's API, and the native runtime's cleaners, weak
                    // references and GC.
                    languageSettings.optIn("kotlinx.cinterop.ExperimentalForeignApi")
                    languageSettings.optIn("kotlin.experimental.ExperimentalNativeApi")
                    languageSettings.optIn("kotlin.native.runtime.NativeRuntimeApi")
                }
            }
        }
        // The browser's targets build and test on the Node.js that mise pins, whose npm installs
        // their packages (gradle.properties' kotlin.js.yarn).
        project.plugins.withType<NodeJsPlugin> { project.the<NodeJsEnvSpec>().download.set(false) }
        project.plugins.withType<WasmNodeJsPlugin> { project.the<WasmNodeJsEnvSpec>().download.set(false) }
        // The JVM's library holds the Java bindings that its Kotlin calls, which an app that uses
        // the binding has no other way to load.
        project.tasks.named<Jar>("jvmJar") { from(compileJextract) }
        project.tasks.withType<Test>().configureEach {
            testLogging {
                exceptionFormat = TestExceptionFormat.FULL
                events("failed", "skipped")
            }
        }
    }
}
