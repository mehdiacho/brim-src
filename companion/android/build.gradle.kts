// No `kotlin-android` plugin: AGP 9 brings Kotlin itself (same shape as the smartspend build).
plugins {
  alias(libs.plugins.android.application) apply false
  alias(libs.plugins.kotlin.compose) apply false
}
