package app.brim.companion

import android.content.Context
import android.net.Uri
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyPair
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** What Brim's QR code says: `brim://pair?v=1&h=<ips>&p=<port>&k=<Brim's key>&s=<secret>&n=<PC name>`. */
data class Invite(val hosts: List<String>, val port: Int, val brim: ByteArray, val secret: ByteArray, val name: String) {
  companion object {
    fun parse(text: String): Invite? {
      val uri = runCatching { Uri.parse(text.trim()) }.getOrNull() ?: return null
      if (uri.scheme != "brim" || uri.host != "pair" || uri.getQueryParameter("v") != "1") return null
      val hosts = uri.getQueryParameter("h")?.split(',')?.map { it.trim() }?.filter { it.isNotEmpty() }.orEmpty()
      val port = uri.getQueryParameter("p")?.toIntOrNull() ?: return null
      val brim = uri.getQueryParameter("k")?.let(Crypto::unb64)?.takeIf { it.size == 64 } ?: return null
      val secret = uri.getQueryParameter("s")?.let(Crypto::unb64)?.takeIf { it.size == 16 } ?: return null
      if (hosts.isEmpty()) return null
      return Invite(hosts, port, brim, secret, uri.getQueryParameter("n") ?: "PC")
    }
  }
}

/** The PC this phone is paired with: where it was, its key, and the key the pairing agreed. */
data class Paired(val hosts: List<String>, val port: Int, val brim: ByteArray, val pairKey: ByteArray, val name: String) {
  /** Brim's mDNS record carries this, so the phone can find the PC when its address changes. */
  val fingerprint: String get() = Crypto.sha256(brim).copyOf(8).joinToString("") { "%02x".format(it) }
}

/**
 * The phone's identity key and the pairing, in the app's private preferences. The secrets are sealed
 * with a key in the Android Keystore, which never leaves it.
 */
class Store(context: Context) {
  private val prefs = context.getSharedPreferences("brim", Context.MODE_PRIVATE)

  fun identity(): KeyPair {
    val private = prefs.getString("id_private", null)?.let(::unseal)
    val public = prefs.getString("id_public", null)?.let(Crypto::unb64)
    if (private != null && public != null) runCatching { return Crypto.decode(private, public) }
    val pair = Crypto.generate()
    val (priv, pub) = Crypto.encode(pair)
    prefs.edit().putString("id_private", seal(priv)).putString("id_public", Crypto.b64(pub)).apply()
    return pair
  }

  fun paired(): Paired? {
    val hosts = prefs.getString("hosts", null)?.split(',')?.filter { it.isNotEmpty() } ?: return null
    val brim = prefs.getString("brim", null)?.let(Crypto::unb64) ?: return null
    val key = prefs.getString("pair_key", null)?.let(::unseal) ?: return null
    return Paired(hosts, prefs.getInt("port", 47821), brim, key, prefs.getString("pc", "PC") ?: "PC")
  }

  fun save(p: Paired) {
    prefs.edit()
      .putString("hosts", p.hosts.joinToString(","))
      .putInt("port", p.port)
      .putString("brim", Crypto.b64(p.brim))
      .putString("pair_key", seal(p.pairKey))
      .putString("pc", p.name)
      .apply()
  }

  fun forget() {
    prefs.edit().remove("hosts").remove("port").remove("brim").remove("pair_key").remove("pc").apply()
  }

  private fun keystoreKey(): SecretKey {
    val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
    val spec = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
      .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
      .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
      .build()
    return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run { init(spec); generateKey() }
  }

  private fun seal(plain: ByteArray): String {
    val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, keystoreKey()) }
    return Crypto.b64(cipher.iv + cipher.doFinal(plain))
  }

  private fun unseal(text: String): ByteArray? = runCatching {
    val data = Crypto.unb64(text)!!
    val cipher = Cipher.getInstance("AES/GCM/NoPadding")
    cipher.init(Cipher.DECRYPT_MODE, keystoreKey(), GCMParameterSpec(128, data.copyOfRange(0, 12)))
    cipher.doFinal(data, 12, data.size - 12)
  }.getOrNull()

  private companion object {
    const val ALIAS = "brim-store"
  }
}
