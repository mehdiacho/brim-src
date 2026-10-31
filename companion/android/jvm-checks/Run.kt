// Runs every @Test in the classes named on the command line, and says which failed.
import kotlin.system.exitProcess

fun main(args: Array<String>) {
  var failed = 0
  var passed = 0
  for (name in args) {
    val type = Class.forName(name)
    for (m in type.declaredMethods.filter { it.isAnnotationPresent(org.junit.Test::class.java) }.sortedBy { it.name }) {
      try {
        m.invoke(type.getDeclaredConstructor().newInstance())
        passed++
        println("pass  ${type.simpleName}.${m.name}")
      } catch (e: java.lang.reflect.InvocationTargetException) {
        failed++
        println("FAIL  ${type.simpleName}.${m.name}: ${e.targetException}")
      }
    }
  }
  println("$passed passed, $failed failed")
  exitProcess(if (failed == 0) 0 else 1)
}
