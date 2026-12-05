package org.maplibre.mln.gradle

import org.gradle.api.provider.Provider
import org.gradle.api.tasks.Input
import org.gradle.process.CommandLineArgumentProvider

/** The JVM argument that names the C library that a test loads, [path]. */
public class LibraryArgument(
    @get:Input
    public val path: Provider<String>,
) : CommandLineArgumentProvider {
    override fun asArguments(): Iterable<String> = listOf("-Dmaplibre.mln.library=${path.get()}")
}
