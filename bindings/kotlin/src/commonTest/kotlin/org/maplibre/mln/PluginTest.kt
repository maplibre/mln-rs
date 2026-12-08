package org.maplibre.mln

import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFails
import kotlin.test.assertIs

/**
 * A registry builder loads a compiled plugin from a shared library, where [dynamicTestPlugin] has
 * one.
 */
class PluginTest {
    /** What the test plugin's `test.config-tag` expression returns: its configuration's tag. */
    private val config = """{"color": [0, 0, 1, 1], "tag": "kotlin-ok"}""".encodeToByteArray()

    private fun library(
        path: String,
        symbol: String? = null,
        config: ByteArray = ByteArray(0),
    ): PluginModule = PluginModule.LibraryPath(PluginLibraryPathModule(path, symbol, config))

    private fun evaluate(
        registry: Registry,
        vararg expression: JsonPrimitive,
    ): JsonPrimitive = StyleExpression(JsonArray(expression.toList()), registry = registry).use { it.evaluate().jsonPrimitive }

    @Test
    fun aPluginLibrarysExpressionsEvaluateWithItsConfiguration() {
        val path = dynamicTestPlugin() ?: return
        val cases = listOf(Triple(null, config, "kotlin-ok"), Triple("mln_plugin_entry", ByteArray(0), "default"))
        for ((symbol, config, tag) in cases) {
            val registry =
                RegistryBuilder().use { builder ->
                    builder.registerBuiltins()
                    builder.loadPlugin(library(path, symbol, config))
                    builder.build()
                }
            registry.use {
                assertEquals(42.0, evaluate(it, JsonPrimitive("test.double"), JsonPrimitive(21)).double)
                assertEquals(tag, evaluate(it, JsonPrimitive("test.config-tag")).content)
            }
        }
    }

    @Test
    fun aPluginThatFailsToLoadThrowsItsKind() {
        val path = dynamicTestPlugin() ?: return
        RegistryBuilder().use { builder ->
            val failures =
                listOf(
                    library("") to ErrorKind.INVALID_ARGUMENT,
                    library(path.substringBeforeLast('/') + "/no_such_plugin") to ErrorKind.NOT_FOUND,
                    library(path, "no_such_entry") to ErrorKind.NOT_FOUND,
                )
            for ((plugin, kind) in failures) {
                val thrown = assertFails { builder.loadPlugin(plugin) }
                assertEquals(kind, assertIs<MapLibreException>(thrown).kind, "$plugin")
            }
            // The builder is as it was: the plugin loads after the failures.
            builder.loadPlugin(library(path))
            builder.build().close()
            val thrown = assertFails { builder.loadPlugin(library(path)) }
            assertEquals(ErrorKind.INVALID_STATE, assertIs<MapLibreException>(thrown).kind)
        }
    }
}
