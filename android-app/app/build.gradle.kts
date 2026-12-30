plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

val rust = layout.buildDirectory.dir("rust") // filled by scripts/build-android.sh

android {
    namespace = "org.sensbridge.app"
    compileSdk { version = release(37) { minorApiLevel = 2 } }
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = "org.sensbridge.app"
        minSdk = 28
        // 37 makes access to the local network a permission of its own; not handled yet.
        targetSdk = 36
        val version = "0.1.0" // read by .github/workflows/apk.yml, too
        val build = providers.gradleProperty("buildNumber").orNull?.toInt()
        versionCode = build ?: 1
        versionName = if (build == null) version else "$version ($build)"
        // JNA also brings processors that the Rust library is not built for.
        ndk { abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64") }
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    sourceSets["main"].apply {
        kotlin.directories.add(rust.get().dir("kotlin").asFile.path)
        jniLibs.directories.add(rust.get().dir("jniLibs").asFile.path)
    }
    buildTypes {
        release {
            // Signed by scripts/sign-apk.sh: keys do not belong in the repository or the build.
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
    testOptions {
        unitTests.isIncludeAndroidResources = true
        unitTests.all {
            it.systemProperty("jna.library.path", rootDir.resolve("../target/debug").path)
            it.systemProperty("daemon", rootDir.resolve("../target/debug/sensbridge-pi").path)
            it.systemProperty("robolectric.graphicsMode", "NATIVE")
            // Robolectric downloads Android itself; as in settings.gradle.kts.
            it.systemProperty("robolectric.dependency.repo.url", "https://maven-central.storage-download.googleapis.com/maven2")
            // On GitHub the log is all there is to find out why a test failed.
            it.testLogging { exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL }
            providers.gradleProperty("shots").orNull?.let { d -> it.systemProperty("shots", d) } // -Pshots=DIR saves pictures
            // Android's cleaner uses a class that desktop Java keeps to itself.
            it.jvmArgs("--add-exports=java.base/jdk.internal.ref=ALL-UNNAMED")
            it.maxHeapSize = "3g"
            it.setForkEvery(1) // see OldestAndroidTest
        }
    }
    lint {
        warningsAsErrors = false
        abortOnError = true
    }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.core:core-ktx:1.20.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("androidx.navigation:navigation-compose:2.10.2")
    implementation("net.java.dev.jna:jna:5.19.1@aar")

    testImplementation("junit:junit:4.13.2")
    // Runs the app's own code on the PC, against the real Rust library.
    testImplementation("org.robolectric:robolectric:4.18.1")
    testImplementation("androidx.compose.ui:ui-test-junit4")
    testImplementation("net.java.dev.jna:jna:5.19.1")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
    androidTestImplementation(platform("androidx.compose:compose-bom:2026.12.00"))
    androidTestImplementation("androidx.compose.ui:ui-test-junit4-accessibility")
    androidTestImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test:core:1.7.0")
    androidTestImplementation("androidx.test:runner:1.7.0")
}
