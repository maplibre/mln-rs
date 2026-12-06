pluginManagement {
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

rootProject.name = "compose-example"

// The Kotlin binding, built from this checkout. An app outside the repository depends on the
// binding's library by its coordinates.
includeBuild("../../bindings/kotlin") {
    dependencySubstitution {
        substitute(module("org.maplibre:maplibre-native")).using(project(":"))
    }
}

include(":shared", ":desktopApp", ":androidApp")
