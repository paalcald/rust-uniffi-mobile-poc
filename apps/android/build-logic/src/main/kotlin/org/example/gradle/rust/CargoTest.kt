package org.example.gradle.rust

import org.gradle.api.file.RegularFileProperty
import org.gradle.api.tasks.OutputFile
import org.gradle.api.tasks.TaskAction

/**
 * `cargo test --workspace`. A failing Rust test fails the build. The marker
 * output makes the task up to date until a Rust source or manifest changes.
 */
abstract class CargoTest : CargoTask() {
    @get:OutputFile abstract val passedMarker: RegularFileProperty

    @TaskAction
    fun test() {
        cargo(listOf("test", "--workspace", "--locked"))
        passedMarker.get().asFile.writeText("cargo test passed\n")
    }
}
