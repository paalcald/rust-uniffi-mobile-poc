plugins {
    `kotlin-dsl`
}

dependencies {
    // Compile against AGP's public API only (the app supplies the implementation).
    compileOnly("com.android.tools.build:gradle-api:9.5.3")
}

gradlePlugin {
    plugins {
        register("rustUniffi") {
            id = "org.example.rust-uniffi"
            implementationClass = "org.example.gradle.rust.RustUniffiPlugin"
        }
    }
}

kotlin { jvmToolchain(21) }
