package app.brim.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test
import java.io.File
import java.math.BigInteger
import java.security.KeyFactory
import java.security.PrivateKey
import java.security.interfaces.ECPublicKey
import java.security.spec.ECPrivateKeySpec

/**
 * The handshake as `Link` runs it, against `protocol/vectors/`, which Brim's tests read too. The
 * folder is found by walking up from where the tests run, so it works in `brim-src` and, once the
 * app has its own repository, in that repository's copy.
 */
class ProtocolVectorsTest {
  private fun hex(s: String) = s.chunked(2).map { it.toInt(16).toByte() }.toByteArray()

  private val vectors: File by lazy {
    generateSequence(File(".").absoluteFile) { it.parentFile }
      .map { File(it, "protocol/vectors") }
      .firstOrNull { File(it, "handshake.json").isFile }
      ?: error("protocol/vectors not found above ${File(".").absolutePath}")
  }

  /** A string field of the flat handshake.json, by name. */
  private val fields: Map<String, String> by lazy {
    Regex("\"([a-z_]+)\": \"((?:[^\"\\\\]|\\\\.)*)\"").findAll(File(vectors, "handshake.json").readText())
      .associate { it.groupValues[1] to it.groupValues[2].replace("\\\"", "\"") }
  }

  private fun v(name: String) = fields[name] ?: error("no $name in handshake.json")

  private fun private(prefix: String): PrivateKey {
    val params = (Crypto.publicKey(hex(v("${prefix}_pub"))) as ECPublicKey).params
    return KeyFactory.getInstance("EC").generatePrivate(ECPrivateKeySpec(BigInteger(1, hex(v("${prefix}_d"))), params))
  }

  @Test
  fun handshakeMatchesTheVectors() {
    val id = hex(v("phone_static_pub"))
    val brim = hex(v("brim_static_pub"))
    val me = private("phone_static")
    for (mode in listOf("pair", "resume")) {
      val ePub = hex(v("${mode}_phone_ephemeral_pub"))
      val e = private("${mode}_phone_ephemeral")
      val f = hex(v("${mode}_brim_ephemeral_pub"))
      // The same order as Link: ephemeral–ephemeral, ephemeral–Brim, phone–ephemeral.
      val ikm = Crypto.agree(e, f) + Crypto.agree(e, brim) + Crypto.agree(me, f)
      assertArrayEquals(hex(v("${mode}_ee") + v("${mode}_es") + v("${mode}_se")), ikm)
      val th = Crypto.sha256("brim-companion/1".toByteArray(), id, ePub, brim, f)
      assertArrayEquals(hex(v("${mode}_th")), th)
      val okm = Crypto.hkdf(hex(v("${mode}_psk")), ikm, th, 96)
      assertArrayEquals(hex(v("${mode}_okm")), okm)
      val up = Seal(okm.copyOfRange(0, 32))
      assertArrayEquals(hex(v("${mode}_hello_sealed")), up.seal(v("${mode}_hello_text").toByteArray()))
      assertArrayEquals(hex(v("${mode}_ping_sealed")), up.seal(v("${mode}_ping_text").toByteArray()))
      val down = Seal(okm.copyOfRange(32, 64))
      assertEquals(v("${mode}_welcome_text"), String(down.open(hex(v("${mode}_welcome_sealed")))))
    }
    assertEquals(v("pair_pair_key"), v("resume_psk"))
  }

  @Test
  fun chunkMatchesTheVector() {
    val frame = File(vectors, "chunk.bin").readBytes()
    assertArrayEquals(frame, Wire.chunk(0x01020304, 0x05060708090A0B0CL, "hi".toByteArray()))
    val (id, offset, data) = Wire.parseChunk(frame)!!
    assertEquals(0x01020304, id)
    assertEquals(0x05060708090A0B0CL, offset)
    assertArrayEquals("hi".toByteArray(), data)
  }
}
