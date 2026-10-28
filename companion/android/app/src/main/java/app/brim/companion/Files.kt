package app.brim.companion

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.widget.Toast
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONObject
import java.io.File
import java.io.InputStream
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/** A file the share sheet handed over: its name, its size (-1 if unknown) and how to read it. */
class Source(val name: String, val size: Long, val open: () -> InputStream)

/** How one file is getting on, for the share screen. */
data class Sending(val name: String, val size: Long, val sent: Long = 0, val done: Boolean = false, val error: String? = null)

/**
 * Files to Brim's shelf, one at a time: `file` (id, name, size), wait for `file_ok`, the chunks
 * in order, then `file_end` and wait for `file_done`. Brim may say `file_no` at any point.
 */
object Files {
  var items by mutableStateOf(listOf<Sending>())
    private set

  private val replies = ConcurrentHashMap<Int, LinkedBlockingQueue<JSONObject>>()
  private val ids = AtomicInteger((System.nanoTime() and 0xFFFF).toInt())
  private val worker = java.util.concurrent.Executors.newSingleThreadExecutor { Thread(it, "brim-files").apply { isDaemon = true } }

  /** Brim's answers, from the link's thread. */
  fun fromBrim(msg: JSONObject) {
    replies[msg.optInt("id", -1)]?.offer(msg)
  }

  /** The connection dropped: every transfer waiting on it fails. */
  fun linkLost() {
    replies.values.forEach { it.offer(JSONObject().put("t", "file_no").put("why", "disconnected")) }
  }

  /** Send [sources] in the background, after any already going. */
  fun send(context: Context, sources: List<Source>) {
    val app = context.applicationContext
    val first = synchronized(this) {
      val start = items.size
      items = items + sources.map { Sending(it.name, it.size) }
      start
    }
    worker.execute {
      var sent = 0
      var failed: String? = null
      sources.forEachIndexed { i, src ->
        val error = runCatching { sendOne(app, first + i, src) }.getOrElse { it.message ?: "failed" }
        update(first + i) { it.copy(done = error == null, error = error) }
        if (error == null) sent++ else if (failed == null) failed = "Couldn't send ${src.name}: $error"
      }
      val text = failed ?: if (sent == 1) "Sent to your PC's shelf" else "Sent $sent files to your PC's shelf"
      Handler(Looper.getMainLooper()).post { Toast.makeText(app, text, Toast.LENGTH_SHORT).show() }
    }
  }

  /** Forget finished transfers once nobody is watching. */
  fun clearFinished() = synchronized(this) {
    if (items.all { it.done || it.error != null }) items = emptyList()
  }

  private fun update(index: Int, change: (Sending) -> Sending) = synchronized(this) {
    items = items.toMutableList().also { if (index in it.indices) it[index] = change(it[index]) }
  }

  /** One file; null when Brim has it, else why not. */
  private fun sendOne(context: Context, index: Int, src: Source): String? {
    val gen = Link.connection()
    if (gen == 0) return "not connected"
    if (!Link.has("file")) return "this Brim can't take files; update it"
    // A size the provider doesn't know means a copy first: Brim needs it up front.
    var copy: File? = null
    val (size, open) = if (src.size >= 0) src.size to src.open else {
      val f = File.createTempFile("share", null, context.cacheDir).also { copy = it }
      src.open().use { input -> f.outputStream().use { input.copyTo(it) } }
      f.length() to { f.inputStream() }
    }
    val id = ids.incrementAndGet()
    val inbox = LinkedBlockingQueue<JSONObject>()
    replies[id] = inbox
    try {
      Link.send(JSONObject().put("t", "file").put("id", id).put("name", src.name).put("size", size))
      val ok = inbox.poll(15, TimeUnit.SECONDS) ?: return "no answer"
      if (ok.optString("t") != "file_ok") return ok.optString("why", "refused")
      val buf = ByteArray(Wire.CHUNK_SIZE)
      var offset = 0L
      open().use { input ->
        while (true) {
          val n = input.read(buf)
          if (n < 0) break
          if (offset + n > size) {
            Link.send(JSONObject().put("t", "file_cancel").put("id", id))
            return "it changed while sending"
          }
          inbox.poll()?.let { return it.optString("why", "refused") }
          if (!Link.sendChunk(gen, Wire.chunk(id, offset, buf, n))) return "disconnected"
          offset += n
          update(index) { it.copy(size = size, sent = offset) }
        }
      }
      Link.send(JSONObject().put("t", "file_end").put("id", id))
      val done = inbox.poll(60, TimeUnit.SECONDS) ?: return "no answer"
      return if (done.optString("t") == "file_done") null else done.optString("why", "refused")
    } finally {
      replies.remove(id)
      copy?.delete()
    }
  }
}
