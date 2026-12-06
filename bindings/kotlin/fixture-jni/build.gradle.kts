import org.jetbrains.kotlin.gradle.dsl.JvmTarget

// binding-gen's fixture binding over its JNI library: the Kotlin emitter's snapshot of the shapes
// that the binding surface lacks, compiled with the JNI backend's runtime for the JVM. It loads
// nothing: tools/binding-gen/fixture-kotlin-android compiles the snapshot's Rust.
plugins {
    id("org.jetbrains.kotlin.multiplatform")
}

val repositoryDir = layout.projectDirectory.dir("../../..")
val snapshot = repositoryDir.dir("tools/binding-gen/tests/fixtures/surface/kotlin")
val runtime = layout.projectDirectory.dir("../src")

kotlin {
    explicitApi()
    compilerOptions {
        allWarningsAsErrors.set(true)
        freeCompilerArgs.add("-Xexpect-actual-classes")
    }
    jvm {
        compilerOptions { jvmTarget.set(JvmTarget.fromTarget(libs.versions.java.get())) }
    }
    sourceSets {
        commonMain {
            kotlin.srcDir(runtime.dir("commonMain/kotlin"))
            kotlin.srcDir(snapshot.dir("commonMain"))
            dependencies {
                api(libs.kotlinx.coroutines.core)
                api(libs.kotlinx.serialization.json)
                implementation(libs.kotlinx.atomicfu)
            }
        }
        jvmMain {
            kotlin.srcDir(runtime.dir("jniMain/kotlin"))
            kotlin.srcDir(snapshot.dir("jniMain"))
        }
    }
}
