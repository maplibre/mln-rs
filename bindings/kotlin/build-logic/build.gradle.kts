plugins {
    `kotlin-dsl`
}

dependencies {
    implementation(plugin(libs.plugins.kotlin.multiplatform))
    implementation(libs.android.gradle)
}

gradlePlugin {
    plugins {
        create("binding") {
            id = "org.maplibre.mln.binding"
            implementationClass = "org.maplibre.mln.gradle.BindingPlugin"
        }
        create("android") {
            id = "org.maplibre.mln.android"
            implementationClass = "org.maplibre.mln.gradle.AndroidTargetPlugin"
        }
        create("jni") {
            id = "org.maplibre.mln.jni"
            implementationClass = "org.maplibre.mln.gradle.JniBindingPlugin"
        }
    }
}

/** The Maven coordinates of a Gradle plugin, as its marker publishes it. */
fun plugin(plugin: Provider<PluginDependency>): Provider<String> =
    plugin.map { "${it.pluginId}:${it.pluginId}.gradle.plugin:${it.version.requiredVersion}" }
