package org.maplibre.mln.gradle

import org.gradle.api.DefaultTask
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.file.RegularFileProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.CacheableTask
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.InputFile
import org.gradle.api.tasks.InputFiles
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.api.tasks.TaskAction
import org.gradle.process.ExecOperations
import javax.inject.Inject

/**
 * Generates the JVM's Java bindings of the C library's headers with jextract: the functions,
 * structs, callbacks and constants that [header] declares in the files of [includeDirs], and none
 * of the system headers that they include.
 */
@CacheableTask
public abstract class JextractTask : DefaultTask() {
    /** The header whose declarations the bindings hold. */
    @get:InputFile
    @get:PathSensitive(PathSensitivity.RELATIVE)
    public abstract val header: RegularFileProperty

    /** The directories that the header's includes resolve in, in order. */
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.RELATIVE)
    public abstract val includeDirs: ConfigurableFileCollection

    /** The package of the generated classes. */
    @get:Input
    public abstract val targetPackage: Property<String>

    /** The class that holds the functions and constants. */
    @get:Input
    public abstract val headerClassName: Property<String>

    /** jextract, as the build finds it: by default, the one on the path, which mise pins. */
    @get:Input
    public abstract val executable: Property<String>

    @get:OutputDirectory
    public abstract val outputDir: DirectoryProperty

    @get:Inject
    protected abstract val exec: ExecOperations

    init {
        executable.convention("jextract")
    }

    @TaskAction
    public fun generate() {
        val output = outputDir.get().asFile
        output.deleteRecursively()
        output.mkdirs()
        val tool = executable.get()
        val includes = includeDirs.files.flatMap { listOf("-I", it.absolutePath) }
        // jextract lists every declaration that the header reaches, an option each; the bindings
        // keep the library's own, which its headers' directories hold. Its list can hold stray
        // lines, such as the tail of a long name on a line of its own, which aren't options.
        val dump = temporaryDir.resolve("includes.txt")
        exec.exec {
            commandLine(listOf(tool, "--dump-includes", dump.absolutePath) + includes + header.get().asFile.absolutePath)
        }
        val roots = includeDirs.files.map { it.canonicalPath }
        val kept =
            dump.readLines().filter { line ->
                val file = line.substringAfterLast("# header: ", "").trim()
                val canonical = if (file.isEmpty()) null else java.io.File(file).canonicalPath
                line.startsWith("--include-") && canonical != null && roots.any { canonical.startsWith(it) }
            }
        val arguments = temporaryDir.resolve("includes.args")
        arguments.writeText(kept.joinToString("\n", postfix = "\n") { it.substringBefore("#").trim() })
        exec.exec {
            commandLine(
                listOf(tool, "--target-package", targetPackage.get(), "--header-class-name", headerClassName.get()) +
                    listOf("--output", output.absolutePath, "@${arguments.absolutePath}") +
                    includes +
                    header.get().asFile.absolutePath,
            )
        }
    }
}
