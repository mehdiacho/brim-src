#!/usr/bin/env bash
# The app's unit tests (CryptoTest, WireTest, ProtocolVectorsTest) on the plain JVM, compiled with the Kotlin compiler
# from the Gradle cache against android.jar and the JUnit stand-in here. Needs JDK 21 and the
# Android SDK; run with the sandbox off (it hides %LOCALAPPDATA%\Android).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
app="$here/../app/src"
g="$HOME/.gradle/caches/modules-2/files-2.1"
jar() { cygpath -w "$(find "$g/$1" -name "$2" ! -name "*-sources.jar" | head -1)"; }
kotlin=2.4.10
sdk="${ANDROID_HOME:-$LOCALAPPDATA/Android/Sdk}"
android="$(cygpath -w "$sdk/platforms/android-36/android.jar")"
stdlib="$(jar org.jetbrains.kotlin/kotlin-stdlib/$kotlin kotlin-stdlib-$kotlin.jar)"
cp="$(jar org.jetbrains.kotlin/kotlin-compiler-embeddable/$kotlin "*.jar");$stdlib;$(jar org.jetbrains.kotlin/kotlin-script-runtime/$kotlin "*.jar");$(jar org.jetbrains.kotlin/kotlin-reflect/2.1.21 "*.jar");$(jar org.jetbrains.kotlin/kotlin-daemon-embeddable/$kotlin "*.jar");$(jar org.jetbrains.kotlinx/kotlinx-coroutines-core-jvm/1.10.2 "*.jar");$(jar org.jetbrains/annotations/13.0 "*.jar")"
out="$(cygpath -w "${TMPDIR:-/tmp}")\brim-jvm-checks"
rm -rf "$out"
java -cp "$cp" org.jetbrains.kotlin.cli.jvm.K2JVMCompiler -no-stdlib -jvm-target 17 -cp "$stdlib;$android" -d "$out" \
  "$app/main/java/app/brim/companion/Crypto.kt" "$app/main/java/app/brim/companion/Wire.kt" \
  "$app/test/java/app/brim/companion/CryptoTest.kt" "$app/test/java/app/brim/companion/WireTest.kt" \
  "$app/test/java/app/brim/companion/ProtocolVectorsTest.kt" \
  "$here/org/junit/Junit.kt" "$here/Run.kt"
# android.jar last: its stubs only fill in for what the JVM lacks (org.json is never called here).
# From here, so ProtocolVectorsTest finds protocol/vectors by walking up.
cd "$here"
java -cp "$out;$stdlib;$android" RunKt app.brim.companion.CryptoTest app.brim.companion.WireTest app.brim.companion.ProtocolVectorsTest
