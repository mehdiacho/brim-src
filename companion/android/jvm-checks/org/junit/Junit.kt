// A stand-in for the bits of JUnit 4 the unit tests use, so they run on the plain JVM while junit
// isn't in the Gradle cache. Delete this folder once `gradlew testDebugUnitTest` can run.
package org.junit

@Target(AnnotationTarget.FUNCTION)
@Retention(AnnotationRetention.RUNTIME)
annotation class Test

object Assert {
  @JvmStatic fun assertEquals(expected: Any?, actual: Any?) = check(expected == actual) { "expected $expected, got $actual" }
  @JvmStatic fun assertTrue(value: Boolean) = check(value) { "expected true" }
  @JvmStatic fun assertNull(value: Any?) = check(value == null) { "expected null, got $value" }
  @JvmStatic fun assertArrayEquals(expected: ByteArray?, actual: ByteArray?) =
    check(expected.contentEquals(actual)) { "arrays differ: ${expected?.toList()} vs ${actual?.toList()}" }
  @JvmStatic fun <T : Throwable> assertThrows(type: Class<T>, run: () -> Unit): T {
    try {
      run()
    } catch (t: Throwable) {
      if (type.isInstance(t)) return type.cast(t)!!
      throw t
    }
    error("expected ${type.simpleName}")
  }
}
