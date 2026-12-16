package org.example.gradle.rust

import com.android.build.api.dsl.ApplicationExtension
import com.android.build.api.variant.ApplicationAndroidComponentsExtension
import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.api.file.FileTree
import org.gradle.api.provider.Provider
import org.gradle.kotlin.dsl.create
import org.gradle.kotlin.dsl.getByType
import org.gradle.kotlin.dsl.register

/**
 * Builds a Rust crate and its UniFFI Kotlin bindings as part of an Android
 * app's normal build, through AGP's Variant API:
 *
 * - `cargoBuild<Variant>`: builds the crate for every ABI with AGP's NDK and
 *   the variant's minSdk. It is registered as a generated **jniLibs** source,
 *   so AGP packages (and strips) the `.so` files.
 * - `uniffiBindings<Variant>`: runs UniFFI's official Kotlin generator on the
 *   built library. It is registered as a generated **Kotlin** source.
 * - `rustTest`: `cargo test --workspace`, a dependency of `check`.
 *
 * AGP wires the task dependencies from those registrations, so nothing hooks
 * `preBuild`, and outputs land in `build/generated/` like any generated code.
 * Every task declares its inputs, so it is up to date until Rust changes.
 * Debuggable variants build with `rustUniffi.debugProfile`, the others with
 * `releaseProfile`. The plugin also makes lint check the generated bindings.
 */
class RustUniffiPlugin : Plugin<Project> {
    override fun apply(project: Project) {
        val rust = project.extensions.create<RustUniffiExtension>("rustUniffi")
        rust.libraryName.convention(rust.crate)
        rust.debugProfile.convention("dev")
        rust.releaseProfile.convention("release")

        project.pluginManager.withPlugin("com.android.application") {
            configure(project, rust)
        }
        project.afterEvaluate {
            check(pluginManager.hasPlugin("com.android.application")) {
                "org.example.rust-uniffi needs the com.android.application plugin"
            }
        }
    }

    private fun configure(project: Project, rust: RustUniffiExtension) {
        val androidComponents = project.extensions.getByType<ApplicationAndroidComponentsExtension>()
        val cargoHomeDir: Provider<String> = project.providers.environmentVariable("CARGO_HOME")
            .orElse(project.providers.systemProperty("user.home").map { "$it/.cargo" })
        val rustSourceTree: Provider<FileTree> = rust.cargoWorkspace.map { ws ->
            ws.asFileTree.matching {
                include("**/*.rs", "**/Cargo.toml", "**/Cargo.lock", "**/uniffi.toml")
                exclude("**/target/**", "**/build/**", "**/.gradle/**")
            }
        }

        fun CargoTask.cargoWorkspace() {
            workspace.set(rust.cargoWorkspace)
            rustSources.from(rustSourceTree)
            cargoHome.set(cargoHomeDir)
        }

        // One source of truth for ABIs: the APK only contains ABIs that have the Rust library.
        androidComponents.finalizeDsl { android: ApplicationExtension ->
            android.defaultConfig.ndk.abiFilters.addAll(rust.abis.get())
            // The bindings are generated sources, which lint skips by default.
            // Lint caught an unguarded API-28 call in them once (minSdk is 28
            // because of it), so it has to keep checking them.
            android.lint.checkGeneratedSources = true
        }

        androidComponents.onVariants { variant ->
            val suffix = variant.name.replaceFirstChar(Char::uppercase)

            val build = project.tasks.register<CargoAndroidBuild>("cargoBuild$suffix") {
                group = "rust"
                description = "Builds the Rust library for the ${variant.name} variant's ABIs"
                cargoWorkspace()
                crate.set(rust.crate)
                libraryName.set(rust.libraryName)
                abis.set(rust.abis)
                profile.set(if (variant.debuggable) rust.debugProfile else rust.releaseProfile)
                minSdk.set(variant.minSdk.apiLevel)
                ndkDirectory.set(androidComponents.sdkComponents.ndkDirectory)
            }
            variant.sources.jniLibs?.addGeneratedSourceDirectory(build, CargoAndroidBuild::outputDir)

            val bindings = project.tasks.register<UniffiKotlinBindings>("uniffiBindings$suffix") {
                group = "rust"
                description = "Generates UniFFI Kotlin bindings for the ${variant.name} variant"
                cargoWorkspace()
                bindgenCrate.set(rust.bindgenCrate)
                library.set(
                    build.flatMap { task ->
                        task.outputDir.file(rust.abis.zip(rust.libraryName) { abis, lib -> "${abis.first()}/lib$lib.so" })
                    },
                )
            }
            val kotlinSources = checkNotNull(variant.sources.kotlin) { "AGP exposes no Kotlin sources for ${variant.name}" }
            kotlinSources.addGeneratedSourceDirectory(bindings, UniffiKotlinBindings::outputDir)
        }

        val rustTest = project.tasks.register<CargoTest>("rustTest") {
            group = "verification"
            description = "Runs the Rust workspace tests (cargo test --workspace)"
            cargoWorkspace()
            passedMarker.set(project.layout.buildDirectory.file("rust-test/passed"))
        }
        project.tasks.named("check") { dependsOn(rustTest) }
    }
}
