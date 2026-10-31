plugins {
  alias(libs.plugins.android.application)
  alias(libs.plugins.kotlin.compose)
}

android {
  namespace = "app.brim.companion"
  // Compose from BOM 2026.09 needs compiling against 37; targetSdk stays at 36.
  compileSdk { version = release(37) { minorApiLevel = 0 } }

  defaultConfig {
    applicationId = "app.brim.companion"
    minSdk = 29
    targetSdk = 36
    versionCode = 1
    versionName = "0.1"
  }

  buildTypes {
    release {
      isMinifyEnabled = false
    }
  }

  buildFeatures { compose = true }

  // ML Kit's barcode reader is a native library of 3-6 MB per ABI, so each phone can take an APK
  // with only its own (app-arm64-v8a-*.apk on almost every phone), next to the universal one.
  splits {
    abi {
      isEnable = true
      reset()
      include("arm64-v8a", "armeabi-v7a", "x86_64", "x86")
      isUniversalApk = true
    }
  }
}

dependencies {
  implementation(libs.androidx.core.ktx)
  implementation(libs.androidx.activity.compose)
  implementation(libs.androidx.lifecycle.runtime.ktx)
  implementation(platform(libs.androidx.compose.bom))
  implementation(libs.androidx.compose.ui)
  implementation(libs.androidx.compose.material3)
  // "Scan the code on your PC" (#64): ML Kit with its model bundled, so no Play services needed (#49).
  implementation(libs.mlkit.barcode)
  testImplementation(libs.junit)
}
