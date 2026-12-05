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
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.api.tasks.TaskAction
import org.gradle.process.ExecOperations
import javax.inject.Inject

/**
 * Generates the binding's Kotlin, its C header for jextract and its cinterop definition from the
 * binding model, with `binding-gen emit kotlin`, which Cargo builds and runs from [repository],
 * and formats the Kotlin with ktlint.
 */
@CacheableTask
public abstract class GenerateBindingTask : DefaultTask() {
    /** The checkout whose binding-gen runs. */
    @get:Internal
    public abstract val repository: DirectoryProperty

    /** The binding model, ffi/runtime/api.json. */
    @get:InputFile
    @get:PathSensitive(PathSensitivity.RELATIVE)
    public abstract val model: RegularFileProperty

    /** The emitter's sources, whose change changes what it writes. */
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.RELATIVE)
    public abstract val emitter: ConfigurableFileCollection

    /** ktlint, as the build finds it: by default, the one on the path, which mise pins. */
    @get:Input
    public abstract val ktlint: Property<String>

    @get:OutputDirectory
    public abstract val outputDir: DirectoryProperty

    @get:Inject
    protected abstract val exec: ExecOperations

    init {
        ktlint.convention("ktlint")
    }

    @TaskAction
    public fun generate() {
        val output = outputDir.get().asFile
        val formatter = ktlint.get()
        output.deleteRecursively()
        exec.exec {
            workingDir = repository.get().asFile
            commandLine("cargo", "run", "-q", "--locked", "-p", "mln-rs-binding-gen", "--")
            args("emit", "kotlin", "--out", output.absolutePath, "--model", model.get().asFile.absolutePath)
        }
        // A format can leave a line that a second one wraps, as a long argument that the first
        // moved to a line of its own, so the first's report is moot and the second's stands.
        for (final in listOf(false, true)) {
            exec.exec {
                workingDir = output
                commandLine(formatter, "--format", "--log-level=none", "**/*.kt")
                if (!final) standardOutput = java.io.OutputStream.nullOutputStream()
                isIgnoreExitValue = !final
            }
        }
    }
}
