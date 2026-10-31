package app.brim.companion

import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer

/**
 * What rides in the sealed frames besides plain JSON, the same as Brim's `companion/wire.rs`.
 *
 * The handshake stays at v1. Stage 2 is negotiated inside the sealed channel: `hello` and
 * `welcome` each carry `v` (the message protocol) and `caps` (the stage-2 features that side
 * takes). A Brim that lists no caps is a stage-1 Brim and gets only stage-1 messages.
 *
 * Later features add caps, not versions. With `primary` (#66, several phones on one PC), Brim
 * says whether this phone is the primary one and how many are paired, and this phone can ask to be.
 */
object Wire {
  const val VERSION = 2

  /** What this app takes from Brim. `settings`: Brim's settings, changed from the phone. `primary`: which of the PC's phones is primary. */
  val CAPS = listOf("reply", "clip", "file", "settings", "primary")

  /** The first byte of a binary frame; JSON frames always start with `{`. */
  const val CHUNK: Byte = 1
  const val CHUNK_HEADER = 1 + 4 + 8
  /** Bytes of a file per frame. */
  const val CHUNK_SIZE = 64 * 1024
  /** Longest clipboard text either way, in UTF-8 bytes. */
  const val CLIP_MAX = 256 * 1024

  /** Where this phone stands, from Brim's `primary` message. */
  data class Primary(val on: Boolean, val count: Int)

  fun primary(json: JSONObject): Primary = Primary(json.optBoolean("on"), json.optInt("count", 1).coerceAtLeast(1))

  /** Ask Brim to make this phone the primary. */
  fun makePrimary(): JSONObject = JSONObject().put("t", "make_primary")

  fun caps(json: JSONObject): Set<String> {
    val a: JSONArray = json.optJSONArray("caps") ?: return emptySet()
    return (0 until minOf(a.length(), 16)).mapNotNull { a.optString(it).takeIf(String::isNotEmpty) }.toSet()
  }

  /** A file chunk as a frame's plain text: the kind byte, the transfer id and the offset, big-endian. */
  fun chunk(id: Int, offset: Long, data: ByteArray, length: Int = data.size): ByteArray =
    ByteBuffer.allocate(CHUNK_HEADER + length).put(CHUNK).putInt(id).putLong(offset).put(data, 0, length).array()

  /** (id, offset, data) from a chunk frame, or null. */
  fun parseChunk(frame: ByteArray): Triple<Int, Long, ByteArray>? {
    if (frame.size < CHUNK_HEADER || frame[0] != CHUNK) return null
    val b = ByteBuffer.wrap(frame)
    b.get()
    return Triple(b.int, b.long, frame.copyOfRange(CHUNK_HEADER, frame.size))
  }

  /** Clipboard text short enough to send, cut on a character if it isn't; null if blank. */
  fun clipText(text: String): String? {
    if (text.isBlank()) return null
    val bytes = text.toByteArray()
    if (bytes.size <= CLIP_MAX) return text
    var end = CLIP_MAX
    // Back up to the start of a UTF-8 character.
    while (end > 0 && (bytes[end].toInt() and 0xC0) == 0x80) end--
    return String(bytes, 0, end)
  }
}
