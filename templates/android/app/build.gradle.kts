plugins {
    id("com.android.application")
}

android {
    namespace = "com.renzora.runtime"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.renzora.runtime"
        minSdk = 30
        targetSdk = 36
        versionCode = 1
        versionName = "0.2.0"

        ndk {
            // Only include ABIs that have native libs in jniLibs/
            // The build script populates one arch at a time for separate templates
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    buildFeatures {
        prefab = true
    }

    flavorDimensions += "device"
    productFlavors {
        create("standard") {
            dimension = "device"
        }
        create("firetv") {
            dimension = "device"
            applicationIdSuffix = ".firetv"
        }
        // What the editor's Play on a device installs. An app of its own, so
        // trying a project never replaces an exported game on the same phone,
        // and never leaves a pushed project behind for that game to load.
        create("play") {
            dimension = "device"
            applicationIdSuffix = ".play"
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
        }
    }

    lint {
        checkReleaseBuilds = false
    }

    sourceSets {
        getByName("main") {
            // Native library built by cargo ndk goes here
            jniLibs.srcDirs("src/main/jniLibs")
        }
    }
}

configurations.all {
    resolutionStrategy {
        force("org.jetbrains.kotlin:kotlin-stdlib:1.8.22")
        force("org.jetbrains.kotlin:kotlin-stdlib-jdk8:1.8.22")
    }
}

dependencies {
    implementation("androidx.games:games-activity:2.0.2")
    implementation("androidx.appcompat:appcompat:1.7.0")
}
