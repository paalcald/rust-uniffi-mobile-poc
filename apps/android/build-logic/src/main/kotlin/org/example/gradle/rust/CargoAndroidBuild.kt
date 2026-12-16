package org.example.gradle.rust

import org.gradle.api.file.DirectoryProperty
import org.gradle.api.file.FileSystemOperations
import org.gradle.api.provider.ListProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.TaskAction
import java.io.File
import javax.inject.Inject

/**
 * Builds the Rust crate for each Android ABI with the NDK that AGP resolved
 * (from `ndkVersion`), and lays the libraries out as `<abi>/lib<name>.so`.
 * AGP takes [outputDir] as a generated jniLibs directory, packages it and
 * strips the copies in the APK.
 */
abstract class CargoAndroidBuild : CargoTask() {
    @get:Inject
    protected abstract val fs: FileSystemOperations

    @get:Input abstract val crate: Property<String>
    @get:Input abstract val libraryName: Property<String>
    @get:Input abstract val abis: ListProperty<String>

    /** Cargo profile (`rustUniffi.debugProfile` or `releaseProfile`). */
    @get:Input abstract val profile: Property<String>
    @get:Input abstract val minSdk: Property<Int>

    /** The NDK directory: machine-specific. Its version (the directory name) is the input. */
    @get:Internal abstract val ndkDirectory: DirectoryProperty

    @get:Input
    val ndkVersion: String get() = ndkDirectory.get().asFile.name

    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun build() {
        val ndk = ndkDirectory.get().asFile
        val toolchain = File(ndk, "toolchains/llvm/prebuilt/${ndkHostTag()}/bin")
        check(toolchain.isDirectory) { "NDK toolchain not found at $toolchain (is NDK $ndkVersion installed?)" }
        val exe = if (isWindows()) ".cmd" else ""

        fs.delete { delete(outputDir) }
        for (abi in abis.get().map(AndroidAbi::of)) {
            val clang = File(toolchain, abi.clang(minSdk.get()) + exe).path
            cargo(
                listOf(
                    "build", "--locked", "-p", crate.get(), "--target", abi.rustTarget, "--profile", profile.get(),
                    // Explicit, so CARGO_TARGET_DIR or build.target-dir can't move the output elsewhere.
                    "--target-dir", workspace.get().dir("target").asFile.path,
                ),
                env = mapOf(
                    abi.linkerEnv to clang,
                    // For any build scripts that compile C (the `cc` crate).
                    "CC_${abi.rustTarget}" to clang,
                    "AR_${abi.rustTarget}" to File(toolchain, "llvm-ar$exe").path,
                ),
            )
            // Cargo's `dev` profile builds into `debug/`; every other profile into its own name.
            val profileDir = if (profile.get() == "dev") "debug" else profile.get()
            val lib = "lib${libraryName.get()}.so"
            val built = workspace.get().file("target/${abi.rustTarget}/$profileDir/$lib").asFile
            check(built.isFile) { "cargo succeeded but $built is missing" }
            fs.copy {
                from(built)
                into(outputDir.get().dir(abi.abi))
            }
        }
    }

    private fun isWindows() = System.getProperty("os.name").startsWith("Windows")

    /** NDK prebuilt host directory. macOS uses `darwin-x86_64` on Apple silicon too (universal binaries). */
    private fun ndkHostTag(): String = when {
        isWindows() -> "windows-x86_64"
        System.getProperty("os.name").startsWith("Mac") -> "darwin-x86_64"
        else -> "linux-x86_64"
    }
}
