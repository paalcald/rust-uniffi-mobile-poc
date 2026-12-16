package org.example.gradle.rust

import org.gradle.api.file.DirectoryProperty
import org.gradle.api.provider.ListProperty
import org.gradle.api.provider.Property

/**
 * `rustUniffi { … }` in an Android app module: which Cargo crate to build,
 * for which ABIs, and which crate provides the UniFFI bindgen.
 */
abstract class RustUniffiExtension {
    /** Root of the Cargo workspace (the directory with the workspace `Cargo.toml`). */
    abstract val cargoWorkspace: DirectoryProperty

    /** Cargo package to build as the Android `.so` (`cargo build -p <crate>`). */
    abstract val crate: Property<String>

    /** Library name without `lib` prefix or extension, as in `lib<name>.so`. Defaults to [crate]. */
    abstract val libraryName: Property<String>

    /**
     * Cargo package with a `uniffi-bindgen` binary built against the same
     * `uniffi` version as [crate], so generator and library always match.
     */
    abstract val bindgenCrate: Property<String>

    /**
     * Android ABIs to build. This is the single source of truth: the plugin
     * also sets them as the app's `ndk.abiFilters`, so the APK never contains
     * an ABI without the Rust library.
     */
    abstract val abis: ListProperty<String>

    /** Cargo profile for debuggable variants. Default `dev`; a custom optimized profile is typical. */
    abstract val debugProfile: Property<String>

    /** Cargo profile for non-debuggable variants. Default `release`. */
    abstract val releaseProfile: Property<String>
}
