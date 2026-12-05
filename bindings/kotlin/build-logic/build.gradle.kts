plugins {
    `kotlin-dsl`
}

dependencies {
    implementation(plugin(libs.plugins.kotlin.multiplatform))
}

gradlePlugin {
    plugins {
        create("binding") {
            id = "org.maplibre.mln.binding"
            implementationClass = "org.maplibre.mln.gradle.BindingPlugin"
        }
    }
}

/** The Maven coordinates of a Gradle plugin, as its marker publishes it. */
fun plugin(plugin: Provider<PluginDependency>): Provider<String> =
    plugin.map { "${it.pluginId}:${it.pluginId}.gradle.plugin:${it.version.requiredVersion}" }
