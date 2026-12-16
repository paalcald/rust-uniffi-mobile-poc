package org.example.gradle.rust

/** An Android ABI with its Rust target triple and NDK clang target prefix. */
internal enum class AndroidAbi(val abi: String, val rustTarget: String, private val clangTarget: String) {
    ARM64("arm64-v8a", "aarch64-linux-android", "aarch64-linux-android"),
    ARMV7("armeabi-v7a", "armv7-linux-androideabi", "armv7a-linux-androideabi"),
    X86("x86", "i686-linux-android", "i686-linux-android"),
    X86_64("x86_64", "x86_64-linux-android", "x86_64-linux-android");

    /** NDK clang wrapper that targets this ABI at [minSdk], e.g. `aarch64-linux-android28-clang`. */
    fun clang(minSdk: Int): String = "$clangTarget$minSdk-clang"

    /** `CARGO_TARGET_<TRIPLE>_LINKER`, as Cargo spells it. */
    val linkerEnv: String get() = "CARGO_TARGET_${rustTarget.uppercase().replace('-', '_')}_LINKER"

    companion object {
        fun of(name: String): AndroidAbi = entries.firstOrNull { it.abi == name }
            ?: throw IllegalArgumentException(
                "Unsupported ABI '$name'; supported: ${entries.joinToString { it.abi }}",
            )
    }
}
