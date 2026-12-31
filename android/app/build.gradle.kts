// Meadow Sculpt for Android. The app is the Rust library libmeadow_sculpt.so, built by cargo-ndk into
// src/main/jniLibs before this runs (see .github/workflows/android.yml), in a small NativeActivity of our
// own that asks Android for the file picker, opened files and the clipboard.
plugins { id("com.android.application") }

val versionNameProp = (project.findProperty("meadowVersion") as String?) ?: "6.0.0"
// The Google Play listing was created as com.dm.meadowsculpt, so the Play bundle is built with that id
// (-PmeadowAppId=...). The APK on GitHub keeps the original id, so it still updates in place.
val appIdProp = (project.findProperty("meadowAppId") as String?) ?: "com.dartmeadow.sculpt"
val versionCodeProp = ((project.findProperty("meadowBuild") as String?) ?: "1").toInt()

android {
    namespace = "com.dartmeadow.sculpt"
    compileSdk = 36
    defaultConfig {
        applicationId = appIdProp
        minSdk = 26
        // Google Play takes new apps only at API 36 or higher (since August 31, 2026).
        targetSdk = 36
        versionCode = versionCodeProp
        versionName = versionNameProp
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    signingConfigs {
        create("meadow") {
            val ks = System.getenv("MEADOW_KEYSTORE")
            if (ks != null && file(ks).exists()) {
                storeFile = file(ks)
                storePassword = System.getenv("MEADOW_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("MEADOW_KEY_ALIAS") ?: "meadow"
                keyPassword = System.getenv("MEADOW_KEY_PASSWORD") ?: System.getenv("MEADOW_KEYSTORE_PASSWORD")
            }
        }
    }
    buildTypes {
        getByName("release") {
            isMinifyEnabled = false
            // The project's own key when the repository has one, otherwise the debug key (installable, but updates
            // between builds signed with different keys need an uninstall first).
            signingConfig = if (System.getenv("MEADOW_KEYSTORE") != null) signingConfigs.getByName("meadow") else signingConfigs.getByName("debug")
        }
    }
    packaging { jniLibs { useLegacyPackaging = true } }
}
