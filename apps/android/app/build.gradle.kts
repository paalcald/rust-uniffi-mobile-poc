plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

// Rust outputs live outside the app module so generated code stays clearly
// separate from handwritten code (see scripts/build-android.sh).
val repoRoot = rootProject.layout.projectDirectory.dir("../..")
val bindingsDir = repoRoot.dir("bindings/android")

android {
    namespace = "org.example.audiopoc"
    // Used only to strip native libs at packaging; keep in sync with ANDROID_NDK_HOME.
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
        // Must match the ABIs scripts/build-android.sh builds (ANDROID_ABIS).
        // Without this filter, JNA's extra ABIs would make the APK install on
        // devices where libaudio_core.so is missing.
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }

    buildFeatures { compose = true }

    sourceSets {
        getByName("main") {
            kotlin.directories.add(bindingsDir.dir("kotlin").asFile.path)
            jniLibs.directories.add(bindingsDir.dir("jniLibs").asFile.path)
        }
    }
}

// Compile with a pinned JDK, provisioned automatically when absent.
kotlin { jvmToolchain(21) }

// Build the Rust library and regenerate the Kotlin bindings before every
// build. Cargo is incremental, so this is cheap when nothing changed.
// Skip with -PskipRust when iterating on Kotlin only.
val skipRust = providers.gradleProperty("skipRust").isPresent
// The NDK pinned by `ndkVersion` above, resolved by AGP from the SDK. Passing
// it explicitly means the build does not depend on the shell environment
// Android Studio happened to start with. The script adds ~/.cargo/bin to PATH.
val pinnedNdk = androidComponents.sdkComponents.ndkDirectory.orNull?.asFile
val buildRust = tasks.register<Exec>("buildRust") {
    group = "rust"
    description = "Builds audio_core for Android and generates Kotlin bindings"
    workingDir = repoRoot.asFile
    commandLine("bash", "scripts/build-android.sh")
    if (pinnedNdk != null && pinnedNdk.isDirectory) {
        environment("ANDROID_NDK_HOME", pinnedNdk.path)
    }
}
if (!skipRust) tasks.named("preBuild") { dependsOn(buildRust) }

dependencies {
    // Runtime used by the UniFFI-generated Kotlin bindings (no handwritten JNI).
    implementation("net.java.dev.jna:jna:5.19.1@aar")

    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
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
