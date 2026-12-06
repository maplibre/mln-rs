package org.maplibre.mln.gradle

import com.android.build.api.dsl.KotlinMultiplatformAndroidLibraryTarget
import com.android.build.api.variant.KotlinMultiplatformAndroidComponentsExtension
import org.gradle.api.GradleException
import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.api.artifacts.VersionCatalogsExtension
import org.gradle.api.provider.Provider
import org.gradle.api.tasks.Exec
import org.gradle.api.tasks.Sync
import org.gradle.kotlin.dsl.getByType
import org.gradle.kotlin.dsl.register
import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import org.jetbrains.kotlin.gradle.dsl.KotlinMultiplatformExtension
import java.io.File

/**
 * The binding's Android target, in the project of [BindingPlugin]: the common API over the JNI
 * library that bindings/kotlin/android's Cargo package builds, `libmln_kotlin`, which the build
 * compiles for each ABI with the NDK of the target-android environment and packages.
 *
 * The ABIs are, by Rust's target, every one that Android runs, or those that the Gradle property
 * `maplibre.mln.abis` names, as `mise run kotlin:android-test` names its device's.
 */
public class AndroidTargetPlugin : Plugin<Project> {
    override fun apply(project: Project) {
        project.pluginManager.apply("com.android.kotlin.multiplatform.library")
        val binding = project.extensions.getByType<BindingExtension>()
        val libs = project.extensions.getByType<VersionCatalogsExtension>().named("libs")
        val multiplatform = project.extensions.getByType<KotlinMultiplatformExtension>()
        multiplatform.extensions.getByType<KotlinMultiplatformAndroidLibraryTarget>().apply {
            namespace = "org.maplibre.mln"
            compileSdk =
                libs
                    .findVersion("android-compileSdk")
                    .get()
                    .requiredVersion
                    .toInt()
            minSdk =
                libs
                    .findVersion("android-minSdk")
                    .get()
                    .requiredVersion
                    .toInt()
            compilerOptions { jvmTarget.set(JvmTarget.JVM_17) }
            // The common tests, on a device, with a runner that sets the library up first.
            withDeviceTestBuilder { sourceSetTreeName = "test" }.configure {
                instrumentationRunner = "org.maplibre.mln.TestRunner"
            }
        }
        multiplatform.sourceSets.getByName("androidMain") {
            kotlin.srcDir(binding.runtime.dir("jniMain/kotlin"))
            kotlin.srcDir(binding.generated.dir("jniMain"))
        }
        multiplatform.sourceSets.getByName("androidDeviceTest") {
            dependencies { implementation(libs.findLibrary("androidx-test-runner").get()) }
        }

        val repository =
            project.rootProject.layout.projectDirectory
                .dir("../..")
        val cargoTarget: Provider<String> =
            project.providers
                .environmentVariable("CARGO_TARGET_DIR")
                .orElse(repository.dir("target").asFile.path)
        val abis: List<String> =
            project.providers
                .gradleProperty("maplibre.mln.abis")
                .map { it.split(',').map(String::trim).filter(String::isNotEmpty) }
                .getOrElse(RUST_TARGETS.keys.toList())
        // The JNI library of each ABI, which Cargo builds with the linker and C compilers that the
        // target-android environment names, into a directory of jniLibs' layout.
        val jniLibs = project.layout.buildDirectory.dir("generated/jniLibs")
        val buildJniLibraries =
            project.tasks.register("buildJniLibraries") {
                description = "Builds the JNI library for each packaged ABI with Cargo."
            }
        for (abi in abis) {
            val rustTarget = RUST_TARGETS[abi] ?: throw GradleException("No Rust target builds Android's ABI $abi.")
            val suffix = abi.replace("-", "").replace("_", "").replaceFirstChar(Char::uppercase)
            val cargo =
                project.tasks.register<Exec>("cargoBuild$suffix") {
                    description = "Builds the JNI library for $abi with Cargo."
                    workingDir(repository)
                    commandLine("cargo", "build", "-q", "--locked", "-p", "mln-rs-kotlin-android", "--target", rustTarget)
                    // Cargo knows what changed: the task runs each build, and Cargo's own is incremental.
                    outputs.upToDateWhen { false }
                }
            val copy =
                project.tasks.register<Sync>("jniLibrary$suffix") {
                    dependsOn(cargo)
                    from(cargoTarget.map { File(it).resolve("$rustTarget/debug/libmln_kotlin.so") })
                    into(jniLibs.map { it.dir(abi) })
                }
            buildJniLibraries.configure { dependsOn(copy) }
        }
        project.extensions.getByType<KotlinMultiplatformAndroidComponentsExtension>().onVariants { variant ->
            variant.sources.jniLibs?.addStaticSourceDirectory(jniLibs.get().asFile.path)
        }
        project.tasks.configureEach {
            if (name.startsWith("merge") && name.endsWith("JniLibFolders")) dependsOn(buildJniLibraries)
        }
    }

    private companion object {
        /** Each Android ABI's Rust target. */
        val RUST_TARGETS =
            mapOf(
                "arm64-v8a" to "aarch64-linux-android",
                "armeabi-v7a" to "armv7-linux-androideabi",
                "x86_64" to "x86_64-linux-android",
                "x86" to "i686-linux-android",
            )
    }
}
