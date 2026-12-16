plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    // Builds the Rust crate and its UniFFI bindings as part of this build (build-logic/).
    id("org.example.rust-uniffi")
}

rustUniffi {
    cargoWorkspace = rootProject.layout.projectDirectory.dir("../..")
    crate = "audio_core"
    bindgenCrate = "uniffi-bindgen"
    // Also applied as ndk.abiFilters, so the APK only contains ABIs that have the library.
    abis = listOf("arm64-v8a", "x86_64")
    // Optimized, with debug assertions (see [profile.android-dev] in Cargo.toml).
    debugProfile = "android-dev"
}

android {
    namespace = "org.example.audiopoc"
    // The NDK used both to link the Rust library and to strip it when packaging.
    ndkVersion = "29.0.14033849"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }

    defaultConfig {
        applicationId = "org.example.audiopoc"
        // 28: the UniFFI-generated bindings call Reference.reachabilityFence
        // (API 28) without a version guard.
        minSdk = 28
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    buildFeatures { compose = true }
}

// Compile with a pinned JDK, provisioned automatically when absent.
kotlin { jvmToolchain(21) }

dependencies {
    // Runtime used by the UniFFI-generated Kotlin bindings (no handwritten JNI).
    implementation("net.java.dev.jna:jna:5.19.1@aar")

    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    // Icons beyond the core set (scissors, waveform, crop…), versioned by the BOM.
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")

    // JVM unit tests (app/src/test): pure Kotlin logic, no device needed.
    testImplementation("junit:junit:4.13.2")

    // Instrumented tests (app/src/androidTest): run on a device or emulator
    // against the real native library through the generated bindings.
    androidTestImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.7.0")
    androidTestImplementation("androidx.test.espresso:espresso-intents:3.7.0")
    androidTestImplementation(platform("androidx.compose:compose-bom:2026.12.00"))
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
}
