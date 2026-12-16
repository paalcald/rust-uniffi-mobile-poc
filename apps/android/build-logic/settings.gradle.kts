// Build logic for the Android app: the Rust/UniFFI Gradle plugin.
plugins {
    // Same as the app: downloads the JDK toolchain if it isn't installed.
    id("org.gradle.toolchains.foojay-resolver-convention") version "1.0.0"
}
dependencyResolutionManagement {
    repositories {
        google()
        mavenCentral()
    }
}
rootProject.name = "build-logic"
