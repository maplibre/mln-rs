pluginManagement {
    includeBuild("build-logic")
    repositories {
        google()
        gradlePluginPortal()
        mavenCentral()
    }
}

dependencyResolutionManagement {
    repositoriesMode = RepositoriesMode.FAIL_ON_PROJECT_REPOS
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "maplibre-native"

// binding-gen's fixture binding, compiled against the fixture's headers.
include(":fixture")

// The fixture binding over its JNI library, compiled for the JVM.
include(":fixture-jni")

// The binding over its JNI library on the desktop's JVM, whose tests run Android's backend without
// a device.
include(":jni-host")
