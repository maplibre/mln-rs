plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

android {
    namespace = "org.maplibre.mln.example.flutter"
    compileSdk = flutter.compileSdkVersion
    // The NDK of the target-android environment, which builds the C library too.
    ndkVersion = providers.environmentVariable("MLN_ANDROID_NDK").getOrElse(flutter.ndkVersion)

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "org.maplibre.mln.example.flutter"
        // The C library calls AHardwareBuffer, which arrived in API 26.
        minSdk = maxOf(flutter.minSdkVersion, 26)
        targetSdk = flutter.targetSdkVersion
        versionCode = flutter.versionCode
        versionName = flutter.versionName
    }

    // The JNI library that sets the C library up with the app.
    externalNativeBuild {
        cmake { path = file("src/main/cpp/CMakeLists.txt") }
    }

    packaging {
        jniLibs {
            // Flutter's debug engine ships Vulkan's validation layer for
            // Impeller. Android's loader then layers it under the map's
            // Vulkan device too, where it crashes the emulator's driver
            // naming objects.
            excludes += "**/libVkLayer_khronos_validation.so"
        }
    }

    buildTypes {
        release {
            // An example, so its release build signs with the debug key to install anywhere.
            signingConfig = signingConfigs.getByName("debug")
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}
