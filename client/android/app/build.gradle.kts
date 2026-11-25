// Android Gradle Kotlin DSL Configuration (US-031: ABI splits <= 35 MB, R8 shrinking).
import java.util.Properties

plugins {
    id("com.android.application")
    id("kotlin-android")
    id("dev.flutter.flutter-gradle-plugin")
}

val localProperties = Properties().apply {
    val localFile = rootProject.file("local.properties")
    if (localFile.exists()) {
        localFile.inputStream().use { load(it) }
    }
}

val releaseVersionCode = localProperties.getProperty("flutter.versionCode")?.toIntOrNull() ?: 1
val releaseVersionName = localProperties.getProperty("flutter.versionName") ?: "0.4.0"
val explicitAbis = project.findProperty("androidTargetAbis")?.toString()
    ?.split(",")
    ?.map { it.trim() }
    ?.filter { it.isNotEmpty() }
val includeEmulatorX86_64 = (project.findProperty("includeEmulatorX86_64")?.toString() == "true")
val isAppBundleBuild = gradle.startParameter.taskNames.any {
    it.contains("bundle", ignoreCase = true)
}
val targetAbis = explicitAbis?.takeIf { it.isNotEmpty() } ?: if (includeEmulatorX86_64) {
    listOf("arm64-v8a", "x86_64")
} else {
    listOf("arm64-v8a", "armeabi-v7a")
}
val excludedAbis = listOf("armeabi-v7a", "arm64-v8a", "x86", "x86_64").filter { it !in targetAbis }

android {
    namespace = "com.chatvideocall.client"
    compileSdk = 37
    ndkVersion = System.getenv("ANDROID_NDK_VERSION") ?: "27.2.12479018"

    compileOptions {
        isCoreLibraryDesugaringEnabled = true
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "com.chatvideocall.client"
        minSdk = 26
        targetSdk = 35
        versionCode = releaseVersionCode
        versionName = releaseVersionName

        if (isAppBundleBuild) {
            ndk {
                abiFilters += targetAbis
            }
        }
    }

    splits {
        abi {
            if (!isAppBundleBuild) {
                isEnable = true
                reset()
                include(*targetAbis.toTypedArray())
                isUniversalApk = false
            } else {
                isEnable = false
            }
        }
    }

    signingConfigs {
        create("release") {
            val keystorePath = System.getenv("ANDROID_KEYSTORE_PATH")
            if (!keystorePath.isNullOrBlank()) {
                storeFile = file(keystorePath)
                storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ANDROID_KEY_ALIAS")
                keyPassword = System.getenv("ANDROID_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        getByName("release") {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            signingConfig = if (!System.getenv("ANDROID_KEYSTORE_PATH").isNullOrBlank()) {
                signingConfigs.getByName("release")
            } else {
                signingConfigs.getByName("debug")
            }
            ndk {
                debugSymbolLevel = "SYMBOL_TABLE"
            }
        }
        getByName("debug") {
            isMinifyEnabled = false
            isShrinkResources = false
        }
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
            excludes += excludedAbis.map { "lib/$it/**" }
        }
        resources {
            excludes += setOf(
                "META-INF/LICENSE*",
                "META-INF/NOTICE*",
                "META-INF/*.kotlin_module"
            )
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    coreLibraryDesugaring("com.android.tools:desugar_jdk_libs:2.1.4")
}

flutter {
    source = "../.."
}
