package org.maplibre.mln.gradle

import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.api.artifacts.VersionCatalogsExtension
import org.gradle.api.tasks.testing.Test
import org.gradle.api.tasks.testing.logging.TestExceptionFormat
import org.gradle.kotlin.dsl.getByType
import org.gradle.kotlin.dsl.register
import org.gradle.kotlin.dsl.withType
import org.jetbrains.kotlin.gradle.dsl.KotlinMultiplatformExtension
import org.jetbrains.kotlin.gradle.plugin.KotlinSourceSet

/**
 * The build of a project of the Kotlin binding over its JNI library (bindings/kotlin/android's
 * `mln_kotlin`) on the desktop's JVM, as `:jni-host` is, for the tests of Android's backend
 * without a device: Kotlin Multiplatform over the common runtime and the generated Kotlin, a public
 * API that names every visibility, and warnings as errors. A project adds its targets, and gives
 * the source set that calls the library [jniSources].
 */
public class JniBindingPlugin : Plugin<Project> {
    override fun apply(project: Project) {
        project.pluginManager.apply("org.jetbrains.kotlin.multiplatform")
        val libs = project.extensions.getByType<VersionCatalogsExtension>().named("libs")
        val kotlinDir = project.rootProject.layout.projectDirectory
        val repository = kotlinDir.dir("../..")
        val output = project.layout.buildDirectory.dir("generated/mln")
        val generate =
            project.tasks.register<GenerateBindingTask>("generateMapLibreKotlin") {
                description = "Generates the binding's Kotlin from the binding model."
                this.repository.set(repository)
                model.set(repository.file("ffi/runtime/api.json"))
                emitter.from(repository.dir("tools/binding-gen/src"), repository.dir("ffi/model/src"))
                outputDir.set(output)
            }
        // A source set's generated directory, which the generation builds.
        val generated = { name: String -> project.files(output.map { it.dir(name) }).builtBy(generate) }
        val runtime = kotlinDir.dir("src")
        project.extensions.extraProperties["mapLibreJniSources"] =
            listOf(runtime.dir("jniMain/kotlin"), generated("jniMain"))
        project.extensions.getByType<KotlinMultiplatformExtension>().apply {
            explicitApi()
            compilerOptions {
                allWarningsAsErrors.set(true)
                freeCompilerArgs.add("-Xexpect-actual-classes")
            }
            sourceSets.getByName("commonMain") {
                kotlin.srcDir(runtime.dir("commonMain/kotlin"))
                kotlin.srcDir(generated("commonMain"))
                dependencies {
                    api(libs.findLibrary("kotlinx-coroutines-core").get())
                    api(libs.findLibrary("kotlinx-serialization-json").get())
                    implementation(libs.findLibrary("kotlinx-atomicfu").get())
                }
            }
            sourceSets.getByName("commonTest") {
                kotlin.srcDir(runtime.dir("commonTest/kotlin"))
                dependencies {
                    implementation(kotlin("test"))
                    implementation(libs.findLibrary("kotlinx-coroutines-test").get())
                }
            }
        }
        project.tasks.withType<Test>().configureEach {
            testLogging {
                exceptionFormat = TestExceptionFormat.FULL
                events("failed", "skipped")
            }
        }
    }
}

/** Adds the JNI backend's Kotlin, handwritten and generated, to [sourceSet]. */
public fun Project.jniSources(sourceSet: KotlinSourceSet) {
    @Suppress("UNCHECKED_CAST")
    val dirs = extensions.extraProperties["mapLibreJniSources"] as List<Any>
    for (dir in dirs) sourceSet.kotlin.srcDir(dir)
}
