package org.example.gradle.rust

import org.gradle.api.DefaultTask
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.InputFiles
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.process.ExecOperations
import java.io.File
import javax.inject.Inject

/**
 * Base for tasks that run Cargo in the workspace. The Rust sources and
 * manifests are declared as inputs, so Gradle skips these tasks when
 * nothing in Rust changed.
 */
abstract class CargoTask : DefaultTask() {
    @get:Inject
    protected abstract val exec: ExecOperations

    /** The Cargo workspace root. Not an input itself: [rustSources] tracks its content. */
    @get:Internal
    abstract val workspace: DirectoryProperty

    @get:InputFiles
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val rustSources: ConfigurableFileCollection

    /** `$CARGO_HOME` (default `~/.cargo`): machine-specific, so not an input. */
    @get:Internal
    abstract val cargoHome: Property<String>

    protected fun cargo(args: List<String>, env: Map<String, String> = emptyMap()) {
        val bin = File(cargoHome.get(), "bin")
        val cargo = File(bin, "cargo").takeIf { it.canExecute() }?.path ?: "cargo"
        exec.exec {
            workingDir = workspace.get().asFile
            executable = cargo
            args(args)
            // cargo starts rustc and other tools by name. An IDE started
            // without a shell PATH still finds rustup's toolchain this way.
            environment("PATH", bin.path + File.pathSeparator + (System.getenv("PATH") ?: ""))
            environment(env)
        }
    }
}
