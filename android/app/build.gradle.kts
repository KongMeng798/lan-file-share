import org.gradle.api.tasks.testing.Test
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val localDebugKeystore = rootProject.file("../.local/android-keystore/debug.keystore")

android {
    namespace = "local.lanfileshare"
    compileSdk = 36
    buildToolsVersion = "36.0.0"

    defaultConfig {
        applicationId = "local.lanfileshare"
        minSdk = 26
        targetSdk = 36
        versionCode = 10
        versionName = "0.5.1"
    }

    signingConfigs {
        if (localDebugKeystore.exists()) {
            create("localDebug") {
                storeFile = localDebugKeystore
                storePassword = "android"
                keyAlias = "androiddebugkey"
                keyPassword = "android"
            }
        }
    }

    buildTypes {
        debug {
            // The signed distribution build only uses Bouncy Castle's lightweight SRP API.
            isMinifyEnabled = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            if (localDebugKeystore.exists()) {
                signingConfig = signingConfigs.getByName("localDebug")
            }
        }
        release {
            isMinifyEnabled = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        buildConfig = false
        viewBinding = false
    }

    packaging {
        resources.excludes += setOf(
            "META-INF/AL2.0",
            "META-INF/LGPL2.1",
            "META-INF/LICENSE*",
            "META-INF/NOTICE*",
        )
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_17)
    }
}

// The cross-platform tests are skipped when this executable is unavailable. Declare
// both the env value and the host binary as inputs so Gradle cannot reuse a skipped
// result after the host appears or is rebuilt.
val protocolCheckExe = providers.environmentVariable("LANFILE_PROTOCOL_CHECK_EXE")
val defaultProtocolCheckExe = rootProject.file("../windows/target/release/lanfile-protocol-check.exe")

tasks.withType<Test>().configureEach {
    val explicitHost = protocolCheckExe.orNull
    val hostExe = explicitHost?.let { rootProject.file(it) } ?: defaultProtocolCheckExe
    if (explicitHost != null || hostExe.isFile) {
        environment("LANFILE_PROTOCOL_CHECK_EXE", hostExe.absolutePath)
    }
    inputs.property("lanfileProtocolCheckExePath", hostExe.absolutePath)
    inputs.files(hostExe).withPropertyName("lanfileProtocolCheckExe")
}

dependencies {
    implementation("com.google.zxing:core:3.5.3")
    implementation("org.bouncycastle:bcprov-jdk18on:1.87")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
}
