package org.example.gradle.rust

import org.gradle.api.file.DirectoryProperty
import org.gradle.api.file.FileSystemOperations
import org.gradle.api.file.RegularFileProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.InputFile
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.api.tasks.TaskAction
import javax.inject.Inject

/**
 * Generates the Kotlin bindings with UniFFI's official generator, in library
 * mode: the API is read from the metadata compiled into [library]. AGP takes
 * [outputDir] as a generated Kotlin source directory.
 */
abstract class UniffiKotlinBindings : CargoTask() {
    @get:Inject
    protected abstract val fs: FileSystemOperations

    /** A built (unstripped) Rust library. Its metadata is identical for every ABI. */
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val library: RegularFileProperty

    @get:Input abstract val bindgenCrate: Property<String>

    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun generate() {
        fs.delete { delete(outputDir) }
        cargo(
            listOf(
                "run", "--locked", "-q", "-p", bindgenCrate.get(), "--",
                "generate", library.get().asFile.path,
                "--language", "kotlin",
                "--out-dir", outputDir.get().asFile.path,
                "--no-format",
            ),
        )
    }
}
