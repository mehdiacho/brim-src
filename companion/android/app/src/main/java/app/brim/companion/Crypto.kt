package app.brim.companion

import java.math.BigInteger
import java.security.KeyFactory
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.PublicKey
import java.security.SecureRandom
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import java.security.spec.PKCS8EncodedKeySpec
import java.security.spec.X509EncodedKeySpec
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/** The handshake's building blocks, the same as Brim's `companion/crypto.rs`: P-256, HKDF-SHA256, AES-256-GCM. */
object Crypto {
  private val random = SecureRandom()

  fun random(n: Int): ByteArray = ByteArray(n).also { random.nextBytes(it) }

  fun sha256(vararg parts: ByteArray): ByteArray =
    MessageDigest.getInstance("SHA-256").run { parts.forEach { update(it) }; digest() }

  fun hmac(key: ByteArray, data: ByteArray): ByteArray =
    Mac.getInstance("HmacSHA256").run { init(SecretKeySpec(if (key.isEmpty()) ByteArray(32) else key, "HmacSHA256")); doFinal(data) }

  /** RFC 5869. */
  fun hkdf(salt: ByteArray, ikm: ByteArray, info: ByteArray, length: Int): ByteArray {
    val prk = hmac(salt, ikm)
    val out = java.io.ByteArrayOutputStream()
    var block = ByteArray(0)
    var i = 1
    while (out.size() < length) {
      block = hmac(prk, block + info + byteArrayOf(i.toByte()))
      out.write(block)
      i++
    }
    return out.toByteArray().copyOf(length)
  }

  fun generate(): KeyPair =
    KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }.generateKeyPair()

  /** A public key as Brim sends it: X then Y, 32 bytes each. */
  fun raw(key: PublicKey): ByteArray {
    val w = (key as ECPublicKey).w
    return fixed(w.affineX) + fixed(w.affineY)
  }

  fun publicKey(raw: ByteArray): PublicKey {
    require(raw.size == 64) { "a P-256 key is 64 bytes" }
    val params = (generate().public as ECPublicKey).params
    val point = ECPoint(BigInteger(1, raw.copyOfRange(0, 32)), BigInteger(1, raw.copyOfRange(32, 64)))
    return KeyFactory.getInstance("EC").generatePublic(ECPublicKeySpec(point, params))
  }

  fun agree(mine: PrivateKey, theirs: ByteArray): ByteArray =
    KeyAgreement.getInstance("ECDH").run { init(mine); doPhase(publicKey(theirs), true); generateSecret() }

  fun encode(pair: KeyPair): Pair<ByteArray, ByteArray> = pair.private.encoded to pair.public.encoded

  fun decode(private: ByteArray, public: ByteArray): KeyPair {
    val kf = KeyFactory.getInstance("EC")
    return KeyPair(kf.generatePublic(X509EncodedKeySpec(public)), kf.generatePrivate(PKCS8EncodedKeySpec(private)))
  }

  fun b64(data: ByteArray): String = Base64.getUrlEncoder().withoutPadding().encodeToString(data)

  fun unb64(text: String): ByteArray? = runCatching { Base64.getUrlDecoder().decode(text) }.getOrNull()

  private fun fixed(n: BigInteger): ByteArray {
    val b = n.toByteArray().dropWhile { it == 0.toByte() }.toByteArray()
    return ByteArray(32 - b.size) + b
  }
}

/** One direction of the link: AES-256-GCM with a counter for the nonce, so a frame can't be replayed. */
class Seal(key: ByteArray) {
  private val key = SecretKeySpec(key, "AES")
  private var counter = 0L

  private fun nonce(): ByteArray {
    val n = ByteArray(12)
    for (i in 0 until 8) n[11 - i] = (counter ushr (8 * i)).toByte()
    counter++
    return n
  }

  /** The tag goes on the end, as Brim expects. */
  fun seal(plain: ByteArray): ByteArray =
    Cipher.getInstance("AES/GCM/NoPadding").run { init(Cipher.ENCRYPT_MODE, key, GCMParameterSpec(128, nonce())); doFinal(plain) }

  fun open(sealed: ByteArray): ByteArray =
    Cipher.getInstance("AES/GCM/NoPadding").run { init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, nonce())); doFinal(sealed) }
}
