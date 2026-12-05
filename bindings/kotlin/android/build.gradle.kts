import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import org.maplibre.mln.gradle.jniSources

// The binding's Android target: the common API over the JNI library that this directory's Cargo
// package builds, `libmln_kotlin`, which the build compiles for each ABI with the NDK of the
// target-android environment and packages.
plugins {
    id("org.maplibre.mln.jni")
    id("com.android.kotlin.multiplatform.library")
}

val repositoryDir = layout.projectDirectory.dir("../../..")

// Each ABI that the build packages, by Rust's target: by default every one that Android runs,
// or those that -Pmaplibre.mln.abis names, as `mise run kotlin:android-test` names its device's.
val rustTargets =
    mapOf(
        "arm64-v8a" to "aarch64-linux-android",
        "armeabi-v7a" to "armv7-linux-androideabi",
        "x86_64" to "x86_64-linux-android",
        "x86" to "i686-linux-android",
    )
val abis: List<String> =
    providers
        .gradleProperty("maplibre.mln.abis")
        .map { it.split(',').map(String::trim).filter(String::isNotEmpty) }
        .getOrElse(rustTargets.keys.toList())

kotlin {
    android {
        namespace = "org.maplibre.mln"
        compileSdk =
            libs.versions.android.compileSdk
                .get()
                .toInt()
        minSdk =
            libs.versions.android.minSdk
                .get()
                .toInt()
        compilerOptions { jvmTarget.set(JvmTarget.JVM_17) }
        // The common tests, on a device, with a runner that sets the library up first.
        withDeviceTestBuilder { sourceSetTreeName = "test" }.configure {
            instrumentationRunner = "org.maplibre.mln.TestRunner"
        }
    }
    sourceSets {
        androidMain {
            jniSources(this)
            kotlin.srcDir(layout.projectDirectory.dir("../src/androidMain/kotlin"))
        }
        getByName("androidDeviceTest") {
            kotlin.srcDir(layout.projectDirectory.dir("../src/androidDeviceTest/kotlin"))
            dependencies {
                implementation(libs.androidx.test.runner)
            }
        }
    }
}

// The JNI library of each ABI, which Cargo builds with the linker and C compilers that the
// target-android environment names, into a directory of jniLibs' layout.
val jniLibs = layout.buildDirectory.dir("generated/jniLibs")
val cargoTarget: Provider<String> =
    providers.environmentVariable("CARGO_TARGET_DIR").orElse(repositoryDir.dir("target").asFile.path)
val buildJniLibraries =
    tasks.register("buildJniLibraries") {
        description = "Builds the JNI library for each packaged ABI with Cargo."
    }
for (abi in abis) {
    val rustTarget = rustTargets[abi] ?: throw GradleException("No Rust target builds Android's ABI $abi.")
    val cargo =
        tasks.register<Exec>("cargoBuild${abi.replace("-", "").replace("_", "").replaceFirstChar(Char::uppercase)}") {
            description = "Builds the JNI library for $abi with Cargo."
            workingDir(repositoryDir)
            commandLine("cargo", "build", "-q", "--locked", "-p", "mln-rs-kotlin-android", "--target", rustTarget)
            // Cargo knows what changed: the task runs each build, and Cargo's own is incremental.
            outputs.upToDateWhen { false }
        }
    val copy =
        tasks.register<Sync>("jniLibrary${abi.replace("-", "").replace("_", "").replaceFirstChar(Char::uppercase)}") {
            dependsOn(cargo)
            from(cargoTarget.map { File(it).resolve("$rustTarget/debug/libmln_kotlin.so") })
            into(jniLibs.map { it.dir(abi) })
        }
    buildJniLibraries.configure { dependsOn(copy) }
}

androidComponents {
    onVariants { variant ->
        variant.sources.jniLibs?.addStaticSourceDirectory(jniLibs.get().asFile.path)
    }
}

tasks.configureEach {
    if (name.startsWith("merge") && name.endsWith("JniLibFolders")) dependsOn(buildJniLibraries)
}
