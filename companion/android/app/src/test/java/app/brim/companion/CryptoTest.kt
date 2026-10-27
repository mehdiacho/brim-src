package app.brim.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

class CryptoTest {
  private fun hex(s: String) = s.chunked(2).map { it.toInt(16).toByte() }.toByteArray()

  @Test
  fun hkdfMatchesRfc5869CaseOne() {
    val okm = Crypto.hkdf(hex("000102030405060708090a0b0c"), hex("0b".repeat(22)), hex("f0f1f2f3f4f5f6f7f8f9"), 42)
    assertArrayEquals(hex("3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"), okm)
  }

  @Test
  fun bothSidesAgree() {
    val a = Crypto.generate()
    val b = Crypto.generate()
    val ab = Crypto.agree(a.private, Crypto.raw(b.public))
    val ba = Crypto.agree(b.private, Crypto.raw(a.public))
    assertEquals(32, ab.size)
    assertArrayEquals(ab, ba)
  }

  @Test
  fun rawKeysRoundTrip() {
    val k = Crypto.generate()
    val raw = Crypto.raw(k.public)
    assertEquals(64, raw.size)
    assertArrayEquals(raw, Crypto.raw(Crypto.publicKey(raw)))
    val (priv, pub) = Crypto.encode(k)
    assertArrayEquals(raw, Crypto.raw(Crypto.decode(priv, pub).public))
  }

  /** The nonce is 4 zero bytes then the frame's number, big-endian, as Brim's `Seal` makes it. */
  @Test
  fun framesUseCountedNonces() {
    val key = ByteArray(32) { it.toByte() }
    val seal = Seal(key)
    seal.seal("first".toByteArray())
    val second = seal.seal("second".toByteArray())
    val nonce = ByteArray(12).also { it[11] = 1 }
    val plain = Cipher.getInstance("AES/GCM/NoPadding").run {
      init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
      doFinal(second)
    }
    assertEquals("second", String(plain))

    // A replayed frame doesn't open: the other side has moved on to the next number.
    val open = Seal(key)
    val first = Seal(key).seal("x".toByteArray())
    open.open(first)
    assertThrows(Exception::class.java) { open.open(first) }
  }

  @Test
  fun base64IsUrlSafeWithoutPadding() {
    val data = byteArrayOf(-5, -1, 0x3e, 0x3f)
    val text = Crypto.b64(data)
    assertEquals(false, text.contains('=') || text.contains('+') || text.contains('/'))
    assertArrayEquals(data, Crypto.unb64(text))
  }
}
