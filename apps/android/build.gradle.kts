plugins {
    // `base` gives the root project the standard `check` lifecycle task, so
    // `./gradlew check` also verifies the Rust component below.
    base
    id("com.android.application") version "9.5.3" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.5.0" apply false
}

// ---- Rust component -------------------------------------------------------
// The Rust workspace (crates/) is shared by both platforms, so its tests are
// registered at the root rather than in :app. Its *build* for Android stays in
// :app (`buildRust`), because only that module consumes the .so files.

val repoRoot = layout.projectDirectory.dir("../..")
val cargoHome = providers.environmentVariable("CARGO_HOME")
    .orElse(providers.systemProperty("user.home").map { "$it/.cargo" })

val rustTest = tasks.register<Exec>("rustTest") {
    group = LifecycleBasePlugin.VERIFICATION_GROUP
    description = "Runs the Rust workspace tests (cargo test): audio_core unit, integration and workflow tests"
    workingDir = repoRoot.asFile
    // Use rustup's toolchain even when the IDE was started without a shell
    // PATH. cargo itself starts rustc and other tools by name, so the bin dir
    // goes on PATH (as scripts/build-android.sh does), not only into `executable`.
    val cargoBin = cargoHome.map { File(it, "bin") }.get()
    val inheritedPath = providers.environmentVariable("PATH").orElse("").get()
    environment("PATH", cargoBin.path + File.pathSeparator + inheritedPath)
    executable = File(cargoBin, "cargo").takeIf { it.canExecute() }?.path ?: "cargo"
    args("test", "--workspace", "--locked")

    // Up-to-date checking: rerun only when Rust sources or manifests change.
    inputs.files(
        fileTree(repoRoot.dir("crates")) { include("**/*.rs", "**/Cargo.toml", "**/uniffi.toml") },
        repoRoot.file("Cargo.toml"),
        repoRoot.file("Cargo.lock"),
    ).withPathSensitivity(PathSensitivity.RELATIVE).withPropertyName("rustSources")
    val marker = layout.buildDirectory.file("rust-test/passed")
    outputs.file(marker).withPropertyName("passedMarker")
    doLast { marker.get().asFile.writeText("cargo test passed\n") }
}

tasks.named("check") { dependsOn(rustTest) }
